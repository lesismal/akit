//! The sink `tdengine` (fit's `synctdengine.Sink`): rows written through taosAdapter's REST
//! interface, as schemaless lines (`/influxdb/v1/write`) or as SQL `INSERT`s into subtables of
//! super tables (`/rest/sql`), through `akit-sync-influxdb`'s client.

use std::fmt;
use std::fmt::Write as _;
use std::sync::Arc;

use akio_crypto::base64::STANDARD;
use akio_crypto::hash::Md5;
use akio_http::Method;
use akit_config::sync::{
    TdMode, TdengineSink as Params, TsdbDeletes, TsdbPart, TsdbPrecision, parse_tsdb_template,
};
use akit_sync::json::append_float;
use akit_sync::text_of;
use akit_sync::{Ctx, Op, Record, Registry, Sink, Time, Value, WriteError, parse_plain, row_of};
use akit_sync_influxdb::point::{
    Flavor, Mapping, Point, append_line, decimal_float, expand, stamp,
};
use akit_sync_influxdb::rest::{
    self, Conn, Failed, Request, Response, path_escape, transient, write_finding,
};

/// The most bytes of an answer read (fit's `MaxResponseBytes`, 1 MiB).
pub const MAX_RESPONSE_BYTES: usize = 1 << 20;

const INSERT_HEAD: &[u8] = b"INSERT INTO";

/// The sink `tdengine`.
pub struct TdengineSink {
    conn: Conn,
    mapping: Mapping,
    subtable: Option<Vec<TsdbPart>>,
    sql: bool,
    database: String,
    time_column: String,
    prec: TsdbPrecision,
    deletes: TsdbDeletes,
    query: String,
    max_request: usize,
}

impl fmt::Debug for TdengineSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TdengineSink")
            .field("conn", &self.conn)
            .field("database", &self.database)
            .finish_non_exhaustive()
    }
}

impl TdengineSink {
    /// Reads the password and the TLS files (on the thread that loads the pipeline); nothing is
    /// sent until the first write. Its client runs on the registry's engine, or on an engine of
    /// its own when it has none.
    ///
    /// # Errors
    ///
    /// The variable unset or empty, a password holding a line break, a TLS file that does not
    /// read or holds no certificate or key: each named by its field.
    pub fn new(p: &Params, reg: &Registry) -> Result<TdengineSink, String> {
        TdengineSink::with_env(p, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](TdengineSink::new), the password read by `env`: the tests', which cannot set the
    /// process's environment (Rust's `set_var` is `unsafe`, which akit forbids).
    ///
    /// # Errors
    ///
    /// As [`new`](TdengineSink::new)'s.
    pub fn with_env(
        p: &Params,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<TdengineSink, String> {
        let mut errs = Vec::new();
        let mut headers = Vec::new();
        match rest::secret("password_env", &p.password_env, env) {
            Ok(pw) => {
                let mut b = String::from("Basic ");
                STANDARD.encode_to(format!("{}:{pw}", p.username).as_bytes(), &mut b);
                headers.push(("Authorization".to_owned(), b));
            }
            Err(e) => errs.push(e),
        }
        let mapping = Mapping::new(p.measurement(), &p.tags, &p.fields, &p.time_field)
            .map_err(|e| errs.push(e))
            .ok();
        let sql = p.mode == TdMode::Sql;
        let subtable = if sql && !p.subtable.is_empty() {
            parse_tsdb_template(&p.subtable)
                .map_err(|e| errs.push(format!("subtable: {e}")))
                .ok()
        } else {
            None
        };
        let conn = Conn::new(
            &rest::Params {
                url: p.url.clone(),
                ca_file: p.ca_file.clone(),
                cert_file: p.cert_file.clone(),
                key_file: p.key_file.clone(),
                server_name: p.server_name.clone(),
                timeout: p.timeout(),
                max_response_bytes: MAX_RESPONSE_BYTES,
                headers,
            },
            reg.engine_ref().cloned(),
        )
        .map_err(|e| errs.push(e))
        .ok();
        let (Some(conn), Some(mapping), true) = (conn, mapping, errs.is_empty()) else {
            return Err(errs.join("; "));
        };
        let query = if sql {
            String::new()
        } else {
            rest::encode_query(&[
                ("db", p.database.as_str()),
                ("precision", p.precision.name()),
            ])
        };
        Ok(TdengineSink {
            conn,
            mapping,
            subtable,
            sql,
            database: p.database.clone(),
            time_column: p.time_column().to_owned(),
            prec: p.precision,
            deletes: p.deletes,
            query,
            max_request: usize::try_from(p.max_request_bytes()).unwrap_or(usize::MAX),
        })
    }

    /// The waits between tries of a request the server answered 408, 429 or 5xx it does not
    /// explain (the tests' are short).
    #[must_use]
    pub fn with_backoff(mut self, first: std::time::Duration, most: std::time::Duration) -> Self {
        self.conn = self.conn.with_backoff(first, most);
        self
    }

    /// What `r` adds to a request (fit's `part`): a line, or an `INSERT`'s clause; `None` for a
    /// record left out.
    fn part(&self, r: &Record, now: Time) -> Result<Option<Vec<u8>>, String> {
        match r.op {
            Some(Op::Ddl) => return Ok(None),
            Some(Op::Delete) => {
                if self.deletes == TsdbDeletes::Fail {
                    return Err("a delete, which the sink does not write (deletes fail)".into());
                }
                return Ok(None);
            }
            Some(Op::Insert | Op::Update | Op::Message) => {}
            None => return Err("a record of no operation".into()),
        }
        let p = self.mapping.point(r, now)?;
        let b = if self.sql {
            self.clause(r, &p)?
        } else {
            let mut b = Vec::new();
            append_line(&mut b, &p, self.prec, Flavor::Tdengine)?;
            b
        };
        if b.len().saturating_add(INSERT_HEAD.len()) > self.max_request {
            return Err(format!(
                "the row is {} bytes, more than max_request_bytes",
                b.len()
            ));
        }
        Ok(Some(b))
    }

    /// `r`'s clause of an `INSERT` (fit's `clause`): `` `db`.`sub` USING `db`.`stable`
    /// (tags) TAGS (values) (ts, columns) VALUES (stamp, values)``, after a space.
    fn clause(&self, r: &Record, p: &Point<'_>) -> Result<Vec<u8>, String> {
        let row = row_of(r);
        let sub = self.subtable_of(r, row, p)?;
        let errs: Vec<String> = [check_ident(&sub), check_ident(&p.measurement)]
            .into_iter()
            .filter_map(Result::err)
            .collect();
        if !errs.is_empty() {
            return Err(errs.join("\n"));
        }
        let db = self.database.as_bytes();
        let mut b = vec![b' '];
        append_name(&mut b, db, &sub);
        b.extend_from_slice(b" USING ");
        append_name(&mut b, db, &p.measurement);
        let tags = self.mapping.tag_names();
        if !tags.is_empty() {
            b.extend_from_slice(b" (");
            for (i, t) in tags.iter().enumerate() {
                check_ident(t.as_bytes())?;
                if i > 0 {
                    b.extend_from_slice(b", ");
                }
                append_ident(&mut b, t.as_bytes());
            }
            b.extend_from_slice(b") TAGS (");
            for (i, t) in tags.iter().enumerate() {
                if i > 0 {
                    b.extend_from_slice(b", ");
                }
                let v = row.get(t).unwrap_or(&Value::Null);
                append_literal(&mut b, v).map_err(|e| format!("the tag {t}: {e}"))?;
            }
            b.push(b')');
        }
        b.extend_from_slice(b" (");
        append_ident(&mut b, self.time_column.as_bytes());
        for f in &p.fields {
            check_ident(f.name.as_bytes())?;
            b.extend_from_slice(b", ");
            append_ident(&mut b, f.name.as_bytes());
        }
        b.extend_from_slice(b") VALUES (");
        b.extend_from_slice(stamp(&p.time, self.prec).to_string().as_bytes());
        for f in &p.fields {
            b.extend_from_slice(b", ");
            append_literal(&mut b, &f.value).map_err(|e| format!("the field {}: {e}", f.name))?;
        }
        b.push(b')');
        Ok(b)
    }

    /// `r`'s subtable (fit's `subtableOf`): `subtable`'s template, or `t_` and the MD5, in hex,
    /// of the super table and the tags.
    fn subtable_of(&self, r: &Record, row: &Value, p: &Point<'_>) -> Result<Vec<u8>, String> {
        if let Some(t) = &self.subtable {
            return expand(t, r, row).map_err(|e| format!("subtable: {e}"));
        }
        let mut h = Md5::new();
        h.update(&p.measurement);
        for t in &p.tags {
            h.update(b"\x00");
            h.update(t.key.as_bytes());
            h.update(b"=");
            h.update(&t.value);
        }
        let mut s = String::from("t_");
        for c in h.finalize() {
            let _ = write!(s, "{c:02x}");
        }
        Ok(s.into_bytes())
    }

    /// Writes `parts` in requests of at most `max_request_bytes`, in order (fit's `send`).
    fn send(&self, ctx: &Ctx, parts: &[Option<Vec<u8>>]) -> Result<(), Failed> {
        let mut body: Vec<u8> = Vec::new();
        for p in parts.iter().flatten() {
            if !body.is_empty() && body.len().saturating_add(p.len()) > self.max_request {
                self.post(ctx, std::mem::take(&mut body))?;
            }
            if self.sql && body.is_empty() {
                body.extend_from_slice(INSERT_HEAD);
            }
            body.extend_from_slice(p);
        }
        if body.is_empty() {
            return Ok(());
        }
        self.post(ctx, body)
    }

    /// Sends one request (fit's `post`).
    fn post(&self, ctx: &Ctx, body: Vec<u8>) -> Result<(), Failed> {
        let r = if self.sql {
            Request::new(Method::Post, "/rest/sql")
        } else {
            Request::new(Method::Post, "/influxdb/v1/write").query(&self.query)
        };
        let r = r
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(body);
        let resp = self.send_retry(ctx, &r).map_err(Failed::other)?;
        answer("the write", &resp)
    }

    /// Sends `r`, again while the server answers 408, 429 or 5xx with no error of TDengine's
    /// that sending again does not cure (fit's `do`).
    fn send_retry(&self, ctx: &Ctx, r: &Request) -> Result<Response, String> {
        self.conn.send_retry(ctx, r, 0, &|resp| {
            let (code, _) = error_of(resp);
            transient(resp.status) && !(code > 0 && refused(code))
        })
    }

    /// Runs `SELECT SERVER_VERSION()` in the database, with the sink's credentials (fit's
    /// `Test`): the server answers, the user is taken and the database is there. It writes
    /// nothing.
    ///
    /// # Errors
    ///
    /// What the server answered, or why it did not.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let r = Request::new(
            Method::Post,
            &format!("/rest/sql/{}", path_escape(&self.database)),
        )
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(b"SELECT SERVER_VERSION()".to_vec());
        let resp = self.conn.send(ctx, &r)?;
        answer("SELECT SERVER_VERSION()", &resp).map_err(|f| f.error)
    }
}

impl Sink for TdengineSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Writes the batch's rows in requests of at most `max_request_bytes`, in order (fit's
    /// `Write`). A record that cannot be a row, or that the server refuses, fails for good at its
    /// index, those before it written.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let now = Time::now();
        let mut parts = Vec::with_capacity(batch.len());
        let mut bad = None;
        for (i, r) in batch.iter().enumerate() {
            match self.part(r, now) {
                Ok(p) => parts.push(p),
                Err(e) => {
                    bad = Some((i, e));
                    break;
                }
            }
        }
        write_finding(parts.len(), &mut |lo, hi| {
            self.send(ctx, parts.get(lo..hi).unwrap_or_default())
        })?;
        match bad {
            Some((i, e)) => Err(WriteError::at(i, e).permanent()),
            None => Ok(()),
        }
    }

    /// A job may write through several writers at once: a row is its subtable and timestamp,
    /// whatever the order.
    fn parallel_writes(&self) -> bool {
        true
    }
}

/// Turns an answer into the write's error (fit's `answer`): none for success, a refusal for an
/// error of what was sent.
pub(crate) fn answer(what: &str, resp: &Response) -> Result<(), Failed> {
    let (code, msg) = error_of(resp);
    if code == 0 && (200..300).contains(&resp.status) {
        return Ok(());
    }
    if code > 0 && refused(code) {
        return Err(Failed::refused(format!(
            "{what}: TDengine refused it (0x{code:x}): {msg}"
        )));
    }
    if code > 0 {
        return Err(Failed::other(format!(
            "{what}: TDengine answered 0x{code:x}: {msg}"
        )));
    }
    Err(Failed::other(resp.error(what)))
}

/// The member `name` of `fields`, as Go's `json.Unmarshal` finds a struct's field: by its name,
/// or else regardless of case.
fn member<'v>(fields: &'v [akit_sync::Field], name: &str) -> Option<&'v Value> {
    fields
        .iter()
        .rfind(|f| f.name == name)
        .or_else(|| fields.iter().rfind(|f| f.name.eq_ignore_ascii_case(name)))
        .map(|f| &f.value)
}

/// Reads TDengine's error code from an answer (fit's `errorOf`): 0 for none, -1 when the answer
/// is not TDengine's. `/rest/sql` answers 200 with `{"code": n, "desc": ...}`; the schemaless
/// endpoint 500 with `{"message": "[0xn] ..."}`.
pub(crate) fn error_of(resp: &Response) -> (i64, String) {
    if resp.body.is_empty() {
        return if (200..300).contains(&resp.status) {
            (0, String::new())
        } else {
            (-1, String::new())
        };
    }
    let Ok(Value::Map(fields)) = std::str::from_utf8(&resp.body)
        .map_err(|e| e.to_string())
        .and_then(parse_plain)
    else {
        return (-1, String::new());
    };
    let text = |name: &str| -> Result<String, ()> {
        match member(&fields, name) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(s)) => Ok(s.clone()),
            Some(_) => Err(()),
        }
    };
    let (Ok(desc), Ok(message)) = (text("desc"), text("message")) else {
        return (-1, String::new());
    };
    if let Some(Value::Int(n)) = member(&fields, "code") {
        return (*n, desc);
    }
    if let Some((code, msg)) = code_in_message(&message) {
        return (code, msg);
    }
    (-1, String::new())
}

/// fit's `^\[0x([0-9a-fA-F]+)\]\s*(.*)`: the code and the rest of its line.
fn code_in_message(m: &str) -> Option<(i64, String)> {
    let rest = m.strip_prefix("[0x")?;
    let n = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
    let hex = rest.get(..n).filter(|h| !h.is_empty())?;
    let rest = rest.get(n..)?.strip_prefix(']')?;
    // Go's ParseInt(.., 16, 32): past int32, its largest.
    let code = u64::from_str_radix(hex, 16)
        .ok()
        .and_then(|c| i32::try_from(c).ok())
        .unwrap_or(i32::MAX);
    let rest = rest.trim_start_matches([' ', '\t', '\n', '\x0c', '\r']);
    let msg = rest.split('\n').next().unwrap_or_default();
    Some((i64::from(code), msg.to_owned()))
}

/// Whether TDengine's error code is about what was sent, which sending it again does not cure
/// (fit's `refused`): SQL syntax and values (0x216, 0x2600 to 0x26ff but a table or database
/// that does not exist), and schemaless lines (0x3000 to 0x3fff).
#[must_use]
pub fn refused(code: i64) -> bool {
    match code {
        0x216 => true,
        0x2603 | 0x2662 => false,
        0x2600..=0x26ff | 0x3000..=0x3fff => true,
        _ => false,
    }
}

/// fit's `checkIdent` of a name made from a record.
fn check_ident(s: &[u8]) -> Result<(), String> {
    if s.is_empty() || s.iter().any(|&c| matches!(c, b'`' | b'\r' | b'\n' | 0)) || s.len() > 192 {
        return Err(format!(
            "{:?} is not a name TDengine takes quoted: empty, too long, or with a backquote or line break",
            String::from_utf8_lossy(s)
        ));
    }
    Ok(())
}

fn append_ident(b: &mut Vec<u8>, s: &[u8]) {
    b.push(b'`');
    b.extend_from_slice(s);
    b.push(b'`');
}

fn append_name(b: &mut Vec<u8>, db: &[u8], table: &[u8]) {
    append_ident(b, db);
    b.push(b'.');
    append_ident(b, table);
}

/// Appends `v` as an SQL literal (fit's `appendLiteral`): NULL, numbers and bools as such, a
/// decimal as its text, any other value a quoted string of its text (a time in RFC 3339, bytes
/// in base64, maps and arrays as JSON).
fn append_literal(b: &mut Vec<u8>, v: &Value) -> Result<(), String> {
    match v {
        Value::Null => b.extend_from_slice(b"NULL"),
        Value::Bool(x) => b.extend_from_slice(if *x { b"true" } else { b"false" }),
        Value::Int(n) => b.extend_from_slice(n.to_string().as_bytes()),
        Value::Uint(u) => b.extend_from_slice(u.to_string().as_bytes()),
        Value::Float(f) => {
            if !f.is_finite() {
                let what = if f.is_nan() {
                    "NaN"
                } else if *f > 0.0 {
                    "+Inf"
                } else {
                    "-Inf"
                };
                return Err(format!("{what} is not a number TDengine takes"));
            }
            let mut s = String::new();
            append_float(&mut s, *f);
            b.extend_from_slice(s.as_bytes());
        }
        Value::Decimal(s) => {
            decimal_float(s)?;
            b.extend_from_slice(s.as_bytes());
        }
        _ => {
            let text = text_of(v);
            let mut enc = String::new();
            let s: &[u8] = if let Value::Bytes(x) = v {
                STANDARD.encode_to(x, &mut enc);
                enc.as_bytes()
            } else {
                &text
            };
            b.push(b'\'');
            for &c in s {
                match c {
                    b'\'' | b'\\' => {
                        b.push(b'\\');
                        b.push(c);
                    }
                    0 => return Err("a string with NUL".into()),
                    _ => b.push(c),
                }
            }
            b.push(b'\'');
        }
    }
    Ok(())
}
