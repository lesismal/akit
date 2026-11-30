//! The sink `qdrant` (fit's `syncqdrant.Sink`): records upserted as points, by an ID made from
//! the record's key, and deleted, over Qdrant's REST API.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use akio_crypto::hash::Sha256;
use akio_http::Method;
use akit_config::sync::{CollectionPart, QdrantSink as Params, static_collection};
use akit_sync::json::{append_string, compact};
use akit_sync::{Ctx, Op, Record, Registry, Sink, Value, WriteError, append_plain, parse_plain};
use akit_sync_loki::rest::{Conn, Request};

use crate::vecutil::{
    Fail, connect, expand, key_text, last, secret, single, status_error, write_finding,
};

/// A record as a write: a point's JSON, or an ID's to delete.
#[derive(Debug, Clone, Default)]
pub(crate) struct PointOp {
    collection: String,
    /// The ID's JSON.
    id: String,
    /// `None` for a delete.
    point: Option<String>,
    skip: bool,
}

/// The sink `qdrant`.
pub struct QdrantSink {
    conn: Conn,
    collection: Vec<CollectionPart>,
    vector_field: String,
    vector_name: String,
    payload: Vec<String>,
    max_request: usize,
}

impl fmt::Debug for QdrantSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QdrantSink")
            .field("conn", &self.conn)
            .field("collection", &self.collection)
            .finish_non_exhaustive()
    }
}

/// `s` escaped as a URL's path segment, as Go's `url.PathEscape`: letters, digits, `-_.~` and
/// `$&+:=@` as they are, any other byte `%XX`.
#[must_use]
pub fn path_escape(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut b = String::with_capacity(s.len());
    for c in s.bytes() {
        if c.is_ascii_alphanumeric() || b"-_.~$&+:=@".contains(&c) {
            b.push(char::from(c));
        } else {
            b.push('%');
            for n in [c >> 4, c & 0xf] {
                b.push(char::from(HEX.get(usize::from(n)).copied().unwrap_or(b'0')));
            }
        }
    }
    b
}

/// The text of `id` when it is a UUID in its 36 characters' form, lowercase.
fn uuid(s: &str) -> Option<String> {
    let b = s.as_bytes();
    if b.len() != 36 {
        return None;
    }
    let ok = b.iter().enumerate().all(|(i, c)| match i {
        8 | 13 | 18 | 23 => *c == b'-',
        _ => c.is_ascii_hexdigit(),
    });
    ok.then(|| s.to_ascii_lowercase())
}

/// A key's point ID, as JSON (fit's `PointID`): a single int not below 0, or uint, as it is; a
/// single string that is a UUID as it is, lowercase; any other key a UUID made from the first 16
/// bytes of the SHA-256 of its text ([`key_text`]), its version 8 and its variant RFC 9562's,
/// the same each time.
///
/// # Errors
///
/// A null key.
pub fn point_id(key: &Value) -> Result<String, String> {
    match single(key) {
        Some(Value::Int(n)) if *n >= 0 => return Ok(n.to_string()),
        Some(Value::Uint(n)) => return Ok(n.to_string()),
        Some(Value::String(s)) => {
            if let Some(u) = uuid(s) {
                return Ok(format!("\"{u}\""));
            }
        }
        _ => {}
    }
    let t = key_text(key).ok_or("the record has no key to make the point's ID of")?;
    let mut h = Sha256::digest(t.as_bytes());
    if let Some(b) = h.get_mut(6) {
        *b = (*b & 0x0f) | 0x80;
    }
    if let Some(b) = h.get_mut(8) {
        *b = (*b & 0x3f) | 0x80;
    }
    let x: String = h.iter().take(16).map(|b| format!("{b:02x}")).collect();
    let part = |a: usize, b: usize| x.get(a..b).unwrap_or_default();
    Ok(format!(
        "\"{}-{}-{}-{}-{}\"",
        part(0, 8),
        part(8, 12),
        part(12, 16),
        part(16, 20),
        part(20, 32)
    ))
}

/// `v` as a JSON array of numbers (fit's `Vector`): an array of ints, uints, floats and
/// decimals, or JSON of an array of numbers.
///
/// # Errors
///
/// Anything else, an empty array, a NaN or an infinity.
pub fn vector(v: &Value) -> Result<String, String> {
    match v {
        Value::Array(es) => {
            if es.is_empty() {
                return Err("an empty vector".into());
            }
            let mut b = String::from("[");
            for (i, e) in es.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                match e {
                    Value::Float(f) if !f.is_finite() => {
                        let t = if f.is_nan() {
                            "NaN"
                        } else if *f > 0.0 {
                            "+Inf"
                        } else {
                            "-Inf"
                        };
                        return Err(format!("element {i} is {t}"));
                    }
                    Value::Int(_) | Value::Uint(_) | Value::Float(_) | Value::Decimal(_) => {
                        append_plain(&mut b, e)?;
                    }
                    other => {
                        return Err(format!("element {i} is a {}, not a number", other.kind()));
                    }
                }
            }
            b.push(']');
            Ok(b)
        }
        Value::Json(doc) => {
            let numbers = match parse_plain(doc) {
                Ok(Value::Array(es)) => {
                    !es.is_empty()
                        && es
                            .iter()
                            .all(|e| matches!(e, Value::Int(_) | Value::Uint(_) | Value::Float(_)))
                }
                _ => false,
            };
            if !numbers {
                return Err("JSON that is not an array of numbers".into());
            }
            compact(doc)
        }
        other => Err(format!("a {}, not an array of numbers", other.kind())),
    }
}

impl QdrantSink {
    /// Reads the secret and the TLS files (on the thread that loads the pipeline); nothing is
    /// sent until the first write.
    ///
    /// # Errors
    ///
    /// A variable unset or empty, a TLS file that does not read: each named by its field.
    pub fn new(p: &Params, reg: &Registry) -> Result<QdrantSink, String> {
        QdrantSink::with_env(p, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](QdrantSink::new), the secrets read by `env`: the tests', which cannot set the
    /// process's environment (Rust's `set_var` is `unsafe`, which akit forbids).
    ///
    /// # Errors
    ///
    /// As [`new`](QdrantSink::new)'s.
    pub fn with_env(
        p: &Params,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<QdrantSink, String> {
        let mut errs = Vec::new();
        let mut headers = Vec::new();
        if !p.api_key_env.is_empty() {
            if let Some(k) = secret("api_key_env", &p.api_key_env, env, &mut errs) {
                headers.push(("api-key".to_owned(), k));
            }
        }
        let conn = connect(&p.conn, headers, reg.engine_ref(), errs)?;
        Ok(QdrantSink {
            conn,
            collection: p.collection.clone(),
            vector_field: p.vector_field().to_owned(),
            vector_name: p.vector_name.clone(),
            payload: p.payload.clone(),
            max_request: usize::try_from(p.max_request_bytes()).unwrap_or(usize::MAX),
        })
    }

    /// The sink with the backoff between tries from `first`, doubling, to `most`: the tests'.
    #[doc(hidden)]
    #[must_use]
    pub fn with_backoff(mut self, first: std::time::Duration, most: std::time::Duration) -> Self {
        self.conn = self.conn.with_backoff(first, most);
        self
    }

    /// `r`'s write.
    pub(crate) fn op(&self, r: &Record) -> Result<PointOp, String> {
        match r.op {
            Some(Op::Ddl) => {
                return Ok(PointOp {
                    skip: true,
                    ..PointOp::default()
                });
            }
            Some(Op::Insert | Op::Update | Op::Delete | Op::Message) => {}
            None => return Err("a record of no operation".into()),
        }
        let id = point_id(&r.key)?;
        let row = akit_sync::row_of(r);
        let collection =
            expand(&self.collection, r, row).map_err(|e| format!("collection: {e}"))?;
        if collection.is_empty() || collection.contains(['/', '\\', '?', '#']) {
            return Err(format!("{collection:?} is not a collection's name"));
        }
        let mut o = PointOp {
            collection,
            id,
            point: None,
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
        let vf = self.vector_field.as_str();
        let vec = match row.get(vf) {
            Some(v) if !v.is_null() => vector(v).map_err(|e| format!("{vf}: {e}"))?,
            _ => return Err(format!("the row has no vector in {vf}")),
        };
        let mut b = String::from(r#"{"id":"#);
        b.push_str(&o.id);
        b.push_str(r#","vector":"#);
        if !self.vector_name.is_empty() {
            b.push('{');
            append_string(&mut b, &self.vector_name);
            b.push(':');
        }
        b.push_str(&vec);
        if !self.vector_name.is_empty() {
            b.push('}');
        }
        b.push_str(r#","payload":{"#);
        let mut n = 0usize;
        for f in fields {
            if f.name == vf || (!self.payload.is_empty() && !self.payload.contains(&f.name)) {
                continue;
            }
            if n > 0 {
                b.push(',');
            }
            n = n.saturating_add(1);
            append_string(&mut b, &f.name);
            b.push(':');
            append_plain(&mut b, &f.value).map_err(|e| format!("{}: {e}", f.name))?;
        }
        b.push_str("}}");
        if b.len().saturating_add(64) > self.max_request {
            return Err(format!(
                "the point is {} bytes, more than max_request_bytes",
                b.len()
            ));
        }
        o.point = Some(b);
        Ok(o)
    }

    /// Writes `ops`, each ID's last, in requests by collection: deletes, then upserts.
    fn send(&self, ctx: &Ctx, ops: &[PointOp]) -> Result<(), Fail> {
        let keys: Vec<String> = ops
            .iter()
            .enumerate()
            .map(|(i, o)| {
                if o.skip {
                    format!("\u{1}{i}")
                } else {
                    format!("{}\u{0}{}", o.collection, o.id)
                }
            })
            .collect();
        let mut order: Vec<(&str, Vec<&str>, Vec<&str>)> = Vec::new();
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
            match &o.point {
                Some(pt) => p.1.push(pt),
                None => p.2.push(&o.id),
            }
        }
        for (c, upserts, deletes) in &order {
            let path = format!("/collections/{}/points", path_escape(c));
            self.chunks(ctx, &path, deletes, true)?;
            self.chunks(ctx, &path, upserts, false)?;
        }
        Ok(())
    }

    /// Sends `items`, IDs or points, in requests of at most `max_request_bytes`: deletes to
    /// `path/delete`, upserts to `path`.
    fn chunks(&self, ctx: &Ctx, path: &str, items: &[&str], del: bool) -> Result<(), Fail> {
        const HEAD: &str = r#"{"points":["#;
        let mut body = String::from(HEAD);
        let flush = |body: &mut String| -> Result<(), Fail> {
            if body.len() == HEAD.len() {
                return Ok(());
            }
            body.push_str("]}");
            let r = self.request(ctx, path, std::mem::take(body).into_bytes(), del);
            body.push_str(HEAD);
            r
        };
        for it in items {
            if body.len() > HEAD.len()
                && body.len().saturating_add(it.len()).saturating_add(3) > self.max_request
            {
                flush(&mut body)?;
            }
            if body.len() > HEAD.len() {
                body.push(',');
            }
            body.push_str(it);
        }
        flush(&mut body)
    }

    /// Sends one upsert or delete, waiting for it to be applied.
    fn request(&self, ctx: &Ctx, path: &str, body: Vec<u8>, del: bool) -> Result<(), Fail> {
        let (method, path) = if del {
            (Method::Post, format!("{path}/delete"))
        } else {
            (Method::Put, path.to_owned())
        };
        let r = Request {
            method,
            path: format!("{path}?wait=true"),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body,
        };
        let resp = self.conn.send_retry(ctx, &r, 0).map_err(Fail::error)?;
        match resp.status {
            200..=299 => Ok(()),
            400 | 413 | 422 => Err(Fail::refused(status_error(&path, resp.status, &resp.body))),
            st => Err(Fail::error(status_error(&path, st, &resp.body))),
        }
    }

    /// Asks for the collection, or the list of them when `collection` is a template, with the
    /// sink's API key (fit's `Test`). It writes nothing.
    ///
    /// # Errors
    ///
    /// What Qdrant answered, or why it did not.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut path = String::from("/collections");
        if let Some(c) = static_collection(&self.collection) {
            path.push('/');
            path.push_str(&path_escape(&c));
        }
        let r = Request {
            method: Method::Get,
            path: path.clone(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        let resp = self.conn.send(ctx, &r)?;
        if resp.status != 200 {
            return Err(status_error(&path, resp.status, &resp.body));
        }
        Ok(())
    }
}

impl Sink for QdrantSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Writes the batch: each ID's last record, upserts and deletes, in requests of at most
    /// `max_request_bytes` per collection. A record that cannot be a point, or that Qdrant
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
