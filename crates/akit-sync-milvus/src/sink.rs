//! The sink `milvus` (fit's `syncmilvus.Sink`): records upserted as entities and deleted by
//! primary key over Milvus's RESTful API v2.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use akio_http::Method;
use akit_config::sync::{CollectionPart, MilvusSink as Params, static_collection};
use akit_sync::json::append_string;
use akit_sync::{
    Ctx, Op, Record, Registry, Sink, Stopped, Value, WriteError, append_plain, parse_plain, row_of,
};
use akit_sync_loki::rest::{
    BACKOFF_FIRST, BACKOFF_MOST, Conn, DEFAULT_ATTEMPTS, Request, Response, transient,
};
use akit_sync_qdrant::vecutil::{
    Fail, connect, expand, key_text, last, secret, single, status_error, write_finding,
};

/// The most collections whose primary key's type the sink keeps (fit keeps every one): the
/// collections come from records, through `collection`'s template, so the table is bounded;
/// past it, it is emptied and filled again as deletes come.
pub const MAX_DESCRIBED: usize = 1024;

const DESCRIBE: &str = "/v2/vectordb/collections/describe";
const LIST: &str = "/v2/vectordb/collections/list";
const UPSERT: &str = "/v2/vectordb/entities/upsert";
const DELETE: &str = "/v2/vectordb/entities/delete";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A record as a write: an entity's JSON, or a primary key's literal in a filter, to delete.
#[derive(Debug, Clone, Default)]
struct EntityOp {
    collection: String,
    /// The key's literal in a filter expression.
    pk: String,
    /// `None` for a delete.
    entity: Option<String>,
    skip: bool,
}

/// The sink `milvus`.
pub struct MilvusSink {
    conn: Conn,
    collection: Vec<CollectionPart>,
    /// `database` as JSON, `None` when left out.
    db: Option<String>,
    primary_key: String,
    fields: Vec<String>,
    max_request: usize,
    backoff: (Duration, Duration),
    /// A collection's primary key's type, from describe.
    pk_types: Mutex<HashMap<String, String>>,
}

impl fmt::Debug for MilvusSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MilvusSink")
            .field("conn", &self.conn)
            .field("collection", &self.collection)
            .finish_non_exhaustive()
    }
}

/// A key's primary key value, as JSON (fit's `PrimaryKey`): a single int or uint as a number,
/// any other key its text ([`key_text`]) as a string.
///
/// # Errors
///
/// A null key.
pub fn primary_key(key: &Value) -> Result<String, String> {
    match single(key) {
        Some(Value::Int(n)) => return Ok(n.to_string()),
        Some(Value::Uint(n)) => return Ok(n.to_string()),
        _ => {}
    }
    let t = key_text(key).ok_or("the record has no key to make the primary key of")?;
    let mut b = String::new();
    append_string(&mut b, &t);
    Ok(b)
}

/// A primary key's JSON as a filter's literal of the field's type (fit's `literalFor`): a number
/// quoted for a `VarChar`, a string of an int64's digits unquoted for an `Int64`; as it is
/// otherwise.
#[must_use]
pub fn literal_for(typ: &str, pk: &str) -> String {
    match typ {
        "VarChar" if !pk.is_empty() && !pk.starts_with('"') => {
            let mut b = String::new();
            append_string(&mut b, pk);
            b
        }
        "Int64" if pk.starts_with('"') => match parse_plain(pk) {
            Ok(Value::String(t)) => t.parse::<i64>().map_or(pk.to_owned(), |n| n.to_string()),
            _ => pk.to_owned(),
        },
        _ => pk.to_owned(),
    }
}

/// Whether a Milvus error code says the server is busy or not ready, which may pass (fit's
/// `busy`): 1 to 9 (not ready, unavailable, memory, rate, quota and disk limits).
#[must_use]
pub fn busy(code: i64) -> bool {
    (1..=9).contains(&code)
}

/// Whether a Milvus error code is about what was sent (fit's `refused`): a parameter (1100) or
/// the data (1800 to 1899).
#[must_use]
pub fn refused(code: i64) -> bool {
    code == 1100 || (1800..=1899).contains(&code)
}

/// The RESTful API's answer, its body a JSON object: its code (0 when it has none) and message,
/// and the whole. `None` when the body is not such JSON (fit's `json.Unmarshal` failing).
fn milvus_answer(body: &[u8]) -> Option<(i64, String, Value)> {
    let v = parse_plain(std::str::from_utf8(body).ok()?).ok()?;
    if !matches!(v, Value::Map(_)) {
        return None;
    }
    let code = match v.get("code") {
        None | Some(Value::Null) => 0,
        Some(Value::Int(n)) => *n,
        Some(_) => return None,
    };
    let msg = match v.get("message") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return None,
    };
    Some((code, msg, v))
}

/// An answer as the write's result (fit's `answer`): `Ok` for code 0, a refusal for an error of
/// what was sent.
fn answer(what: &str, resp: &Response) -> Result<(), Fail> {
    let a = if resp.status == 200 {
        milvus_answer(&resp.body)
    } else {
        None
    };
    let Some((code, msg, _)) = a else {
        let e = status_error(what, resp.status, &resp.body);
        return Err(if matches!(resp.status, 400 | 413) {
            Fail::refused(e)
        } else {
            Fail::error(e)
        });
    };
    match code {
        0 => Ok(()),
        c if refused(c) => Err(Fail::refused(format!(
            "{what}: Milvus refused it ({c}): {msg}"
        ))),
        c => Err(Fail::error(format!("{what}: Milvus answered {c}: {msg}"))),
    }
}

impl MilvusSink {
    /// Reads the secrets and the TLS files (on the thread that loads the pipeline); nothing is
    /// sent until the first write.
    ///
    /// # Errors
    ///
    /// A variable unset or empty, a TLS file that does not read: each named by its field.
    pub fn new(p: &Params, reg: &Registry) -> Result<MilvusSink, String> {
        MilvusSink::with_env(p, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](MilvusSink::new), the secrets read by `env`: the tests', which cannot set the
    /// process's environment (Rust's `set_var` is `unsafe`, which akit forbids).
    ///
    /// # Errors
    ///
    /// As [`new`](MilvusSink::new)'s.
    pub fn with_env(
        p: &Params,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<MilvusSink, String> {
        let mut errs = Vec::new();
        let mut headers = Vec::new();
        if !p.token_env.is_empty() {
            if let Some(t) = secret("token_env", &p.token_env, env, &mut errs) {
                headers.push(("Authorization".to_owned(), format!("Bearer {t}")));
            }
        } else if !p.username.is_empty() && !p.password_env.is_empty() {
            if let Some(pw) = secret("password_env", &p.password_env, env, &mut errs) {
                headers.push((
                    "Authorization".to_owned(),
                    format!("Bearer {}:{pw}", p.username),
                ));
            }
        }
        let conn = connect(&p.conn, headers, reg.engine_ref(), errs)?;
        let db = (!p.database.is_empty()).then(|| {
            let mut b = String::new();
            append_string(&mut b, &p.database);
            b
        });
        Ok(MilvusSink {
            conn,
            collection: p.collection.clone(),
            db,
            primary_key: p.primary_key().to_owned(),
            fields: p.fields.clone(),
            max_request: usize::try_from(p.max_request_bytes()).unwrap_or(usize::MAX),
            backoff: (BACKOFF_FIRST, BACKOFF_MOST),
            pk_types: Mutex::new(HashMap::new()),
        })
    }

    /// The sink with the backoff between tries from `first`, doubling, to `most`: the tests'.
    #[doc(hidden)]
    #[must_use]
    pub fn with_backoff(mut self, first: Duration, most: Duration) -> Self {
        self.backoff = (first, most);
        self
    }

    /// `r`'s write.
    fn op(&self, r: &Record) -> Result<EntityOp, String> {
        match r.op {
            Some(Op::Ddl) => {
                return Ok(EntityOp {
                    skip: true,
                    ..EntityOp::default()
                });
            }
            Some(Op::Insert | Op::Update | Op::Delete | Op::Message) => {}
            None => return Err("a record of no operation".into()),
        }
        let pk = primary_key(&r.key)?;
        let row = row_of(r);
        let collection =
            expand(&self.collection, r, row).map_err(|e| format!("collection: {e}"))?;
        if collection.is_empty() {
            return Err("the collection's name is empty".into());
        }
        let mut o = EntityOp {
            collection,
            pk,
            entity: None,
            skip: false,
        };
        if r.op == Some(Op::Delete) {
            return Ok(o);
        }
        let Value::Map(fields) = row else {
            return Err(format!(
                "a {}'s row is a {}, not a map",
                r.op.map_or("", |o| o.name()),
                row.kind()
            ));
        };
        let mut b = String::from("{");
        append_string(&mut b, &self.primary_key);
        b.push(':');
        b.push_str(&o.pk);
        for f in fields {
            if f.name == self.primary_key
                || (!self.fields.is_empty() && !self.fields.contains(&f.name))
            {
                continue;
            }
            b.push(',');
            append_string(&mut b, &f.name);
            b.push(':');
            append_plain(&mut b, &f.value).map_err(|e| format!("{}: {e}", f.name))?;
        }
        b.push('}');
        if b.len().saturating_add(256) > self.max_request {
            return Err(format!(
                "the entity is {} bytes, more than max_request_bytes",
                b.len()
            ));
        }
        o.entity = Some(b);
        Ok(o)
    }

    /// Writes `ops`, each key's last, in requests by collection: deletes, then upserts.
    fn send(&self, ctx: &Ctx, ops: &[EntityOp]) -> Result<(), Fail> {
        let keys: Vec<String> = ops
            .iter()
            .enumerate()
            .map(|(i, o)| {
                if o.skip {
                    format!("\u{1}{i}")
                } else {
                    format!("{}\u{0}{}", o.collection, o.pk)
                }
            })
            .collect();
        let mut order: Vec<(&str, Vec<String>, Vec<String>)> = Vec::new();
        let mut by: HashMap<&str, usize> = HashMap::new();
        for i in last(&keys) {
            let Some(o) = ops.get(i).filter(|o| !o.skip) else {
                continue;
            };
            let k = *by.entry(o.collection.as_str()).or_insert_with(|| {
                order.push((o.collection.as_str(), Vec::new(), Vec::new()));
                order.len().saturating_sub(1)
            });
            let Some(p) = order.get_mut(k) else { continue };
            match &o.entity {
                Some(e) => p.1.push(e.clone()),
                None => p.2.push(o.pk.clone()),
            }
        }
        for (c, upserts, mut deletes) in order {
            let mut head = String::from(r#"{"collectionName":"#);
            append_string(&mut head, c);
            if let Some(db) = &self.db {
                head.push_str(r#","dbName":"#);
                head.push_str(db);
            }
            if !deletes.is_empty() {
                let typ = self.pk_type(ctx, c, &head)?;
                for d in &mut deletes {
                    *d = literal_for(&typ, d);
                }
            }
            let del = format!(r#"{head},"filter":"#);
            let open = format!("{} in [", self.primary_key);
            self.chunks(ctx, DELETE, &del, &open, "]", &deletes, true)?;
            let ups = format!(r#"{head},"data":["#);
            self.chunks(ctx, UPSERT, &ups, "", "]}", &upserts, false)?;
        }
        Ok(())
    }

    /// The type of collection `c`'s primary key, `VarChar` or `Int64`, describing `c` at its
    /// first delete (fit's `pkType`): a delete's filter must hold the key as the field's type,
    /// where an upsert's entity is converted. Empty when Milvus does not say (a token that may
    /// not describe), the key then as it is; not kept when the collection is not there (yet).
    fn pk_type(&self, ctx: &Ctx, c: &str, head: &str) -> Result<String, Fail> {
        if let Some(t) = lock(&self.pk_types).get(c) {
            return Ok(t.clone());
        }
        let resp = self.post(ctx, DESCRIBE, format!("{head}}}").into_bytes())?;
        let a = if resp.status == 200 {
            milvus_answer(&resp.body)
        } else {
            None
        };
        let (code, _, v) = match a {
            Some(a) if !busy(a.0) => a,
            // Not answered, after the tries: the pipeline tries again.
            _ => return Err(Fail::error(status_error(DESCRIBE, resp.status, &resp.body))),
        };
        if code == 100 {
            // No collection (yet): the delete's own answer tells.
            return Ok(String::new());
        }
        let mut typ = String::new();
        if let Some(Value::Array(fs)) = v.get("data").and_then(|d| d.get("fields")) {
            for f in fs {
                if f.get("primaryKey") == Some(&Value::Bool(true)) {
                    if let Some(Value::String(t)) = f.get("type") {
                        typ.clone_from(t);
                    }
                }
            }
        }
        let mut g = lock(&self.pk_types);
        if g.len() >= MAX_DESCRIBED {
            g.clear();
        }
        g.insert(c.to_owned(), typ.clone());
        Ok(typ)
    }

    /// Sends `items` in requests of at most `max_request_bytes`: `head`, then for a delete a
    /// JSON string of `open`, the items and `close`, or for an upsert the items and `close`.
    #[allow(clippy::too_many_arguments)]
    fn chunks(
        &self,
        ctx: &Ctx,
        path: &str,
        head: &str,
        open: &str,
        close: &str,
        items: &[String],
        del: bool,
    ) -> Result<(), Fail> {
        let mut list = String::new();
        let mut n = 0usize;
        let flush = |list: &mut String, n: &mut usize| -> Result<(), Fail> {
            if *n == 0 {
                return Ok(());
            }
            let mut body = String::from(head);
            if del {
                append_string(&mut body, &format!("{open}{list}{close}"));
                body.push('}');
            } else {
                body.push_str(list);
                body.push_str(close);
            }
            list.clear();
            *n = 0;
            let resp = self.post(ctx, path, body.into_bytes())?;
            answer(path, &resp)
        };
        for it in items {
            let size = head
                .len()
                .saturating_add(list.len())
                .saturating_add(it.len())
                .saturating_add(open.len())
                .saturating_add(close.len())
                .saturating_add(16);
            if n > 0 && size > self.max_request {
                flush(&mut list, &mut n)?;
            }
            if n > 0 {
                list.push(',');
            }
            list.push_str(it);
            n = n.saturating_add(1);
        }
        flush(&mut list, &mut n)
    }

    /// Sends a request of JSON, and again while it is not answered, or answered 408, 429, 5xx or
    /// with a Milvus error of a busy server, five times in all, waiting a backoff between tries
    /// or what a `Retry-After` of seconds asks (fit's `post`, through `fibrest.DoRetry` with its
    /// `Retry`). It returns the last answer.
    fn post(&self, ctx: &Ctx, path: &str, body: Vec<u8>) -> Result<Response, Fail> {
        let r = Request {
            method: Method::Post,
            path: path.to_owned(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body,
        };
        let (first, most) = self.backoff;
        let mut round: u32 = 0;
        loop {
            let res = self.conn.send(ctx, &r);
            if ctx.is_done() {
                return Err(Fail::error(Stopped.to_string()));
            }
            let again = match &res {
                Err(_) => true,
                Ok(resp) => {
                    transient(resp.status) || milvus_answer(&resp.body).is_some_and(|a| busy(a.0))
                }
            };
            round = round.saturating_add(1);
            if !again || round >= DEFAULT_ATTEMPTS {
                return res.map_err(Fail::error);
            }
            let mut wait = first
                .checked_mul(1u32 << round.saturating_sub(1).min(20))
                .unwrap_or(most)
                .min(most);
            if let Ok(resp) = &res {
                if let Ok(s) = resp.retry_after.trim().parse::<u64>() {
                    wait = Duration::from_secs(s).min(most);
                }
            }
            if !ctx.sleep(wait) {
                return Err(Fail::error(Stopped.to_string()));
            }
        }
    }

    /// Describes the collection, or lists the collections when `collection` is a template, with
    /// the sink's credentials (fit's `Test`). It writes nothing.
    ///
    /// # Errors
    ///
    /// What Milvus answered, or why it did not.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let (path, mut body) = match static_collection(&self.collection) {
            Some(c) => {
                let mut b = String::from(r#"{"collectionName":"#);
                append_string(&mut b, &c);
                (DESCRIBE, b)
            }
            None => (LIST, String::from("{")),
        };
        if let Some(db) = &self.db {
            if body.len() > 1 {
                body.push(',');
            }
            body.push_str(r#""dbName":"#);
            body.push_str(db);
        }
        body.push('}');
        let r = Request {
            method: Method::Post,
            path: path.to_owned(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.into_bytes(),
        };
        let resp = self.conn.send(ctx, &r)?;
        answer(path, &resp).map_err(|f| f.msg)
    }
}

impl Sink for MilvusSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Writes the batch: each key's last record, upserts and deletes, in requests of at most
    /// `max_request_bytes` per collection. A record that cannot be an entity, or that Milvus
    /// refuses, fails for good at its index, those before it written.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut ops = Vec::with_capacity(batch.len());
        let mut bad = None;
        for (i, r) in batch.iter().enumerate() {
            match self.op(r) {
                Ok(o) => ops.push(o),
                Err(e) => {
                    bad = Some(WriteError::at(i, e).permanent());
                    break;
                }
            }
        }
        write_finding(ops.len(), &mut |lo, hi| {
            self.send(ctx, ops.get(lo..hi).unwrap_or_default())
        })?;
        bad.map_or(Ok(()), Err)
    }

    /// A key goes to one writer, so several may write at once (fit's `ParallelWrites`).
    fn parallel_writes(&self) -> bool {
        true
    }
}
