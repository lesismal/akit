//! The sink `influxdb` (fit's `syncinflux.Sink`): records written as points of the line protocol
//! to InfluxDB 2's `/api/v2/write`, 3's `/api/v3/write_lp` or 1's `/write`, gzipped, through
//! [`Conn`].

use std::fmt;
use std::sync::Arc;

use akio_crypto::base64::STANDARD;
use akio_http::Method;
use akit_config::sync::{InfluxApi, InfluxSink as Params, TsdbDeletes, TsdbPrecision};
use akit_sync::{Ctx, Op, Record, Registry, Sink, Time, Value, WriteError, parse_plain};

use crate::point::{Flavor, Mapping, append_line};
use crate::rest::{self, Conn, Failed, Request, transient, write_finding};

/// The most bytes of an answer read (fit's `MaxResponseBytes`, 1 MiB).
pub const MAX_RESPONSE_BYTES: usize = 1 << 20;

/// The sink `influxdb`.
pub struct InfluxSink {
    conn: Conn,
    api: InfluxApi,
    org: String,
    bucket: String,
    mapping: Mapping,
    prec: TsdbPrecision,
    flavor: Flavor,
    path: &'static str,
    query: String,
    gzip: bool,
    deletes: TsdbDeletes,
    max_request: usize,
}

impl fmt::Debug for InfluxSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InfluxSink")
            .field("conn", &self.conn)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl InfluxSink {
    /// Reads the secret and the TLS files (on the thread that loads the pipeline); nothing is
    /// sent until the first write. Its client runs on the registry's engine, or on an engine of
    /// its own when it has none.
    ///
    /// # Errors
    ///
    /// A variable unset or empty, a secret holding a line break, a TLS file that does not read
    /// or holds no certificate or key: each named by its field.
    pub fn new(p: &Params, reg: &Registry) -> Result<InfluxSink, String> {
        InfluxSink::with_env(p, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](InfluxSink::new), the secrets read by `env`: the tests', which cannot set the
    /// process's environment (Rust's `set_var` is `unsafe`, which akit forbids).
    ///
    /// # Errors
    ///
    /// As [`new`](InfluxSink::new)'s.
    pub fn with_env(
        p: &Params,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<InfluxSink, String> {
        let mut errs = Vec::new();
        let mut headers = Vec::new();
        if !p.token_env.is_empty() {
            match rest::secret("token_env", &p.token_env, env) {
                Ok(tok) => {
                    let scheme = if p.api == InfluxApi::V3 {
                        "Bearer "
                    } else {
                        "Token "
                    };
                    headers.push(("Authorization".to_owned(), format!("{scheme}{tok}")));
                }
                Err(e) => errs.push(e),
            }
        } else if !p.username.is_empty() && !p.password_env.is_empty() {
            match rest::secret("password_env", &p.password_env, env) {
                Ok(pw) => {
                    let mut b = String::from("Basic ");
                    STANDARD.encode_to(format!("{}:{pw}", p.username).as_bytes(), &mut b);
                    headers.push(("Authorization".to_owned(), b));
                }
                Err(e) => errs.push(e),
            }
        }
        let mapping = match Mapping::new(&p.measurement, &p.tags, &p.fields, &p.time_field) {
            Ok(m) => Some(m),
            Err(e) => {
                errs.push(e);
                None
            }
        };
        let conn = match Conn::new(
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
        ) {
            Ok(c) => Some(c),
            Err(e) => {
                errs.push(e);
                None
            }
        };
        let (Some(conn), Some(mapping), true) = (conn, mapping, errs.is_empty()) else {
            return Err(errs.join("; "));
        };
        let prec = p.precision;
        let (path, flavor, query) = match p.api {
            InfluxApi::V2 => {
                let mut q = vec![("bucket", p.bucket.as_str()), ("precision", prec.name())];
                if !p.org.is_empty() {
                    q.push(("org", p.org.as_str()));
                }
                ("/api/v2/write", Flavor::Influx, rest::encode_query(&q))
            }
            InfluxApi::V3 => {
                let unit = match prec {
                    TsdbPrecision::Nanoseconds => "nanosecond",
                    TsdbPrecision::Microseconds => "microsecond",
                    TsdbPrecision::Milliseconds => "millisecond",
                    TsdbPrecision::Seconds => "second",
                };
                let q = [
                    ("db", p.database.as_str()),
                    ("precision", unit),
                    ("accept_partial", "false"),
                ];
                ("/api/v3/write_lp", Flavor::Influx, rest::encode_query(&q))
            }
            InfluxApi::V1 => {
                let unit = match prec {
                    TsdbPrecision::Nanoseconds => "n",
                    TsdbPrecision::Microseconds => "u",
                    TsdbPrecision::Milliseconds => "ms",
                    TsdbPrecision::Seconds => "s",
                };
                let mut q = vec![("db", p.database.as_str()), ("precision", unit)];
                if !p.retention_policy.is_empty() {
                    q.push(("rp", p.retention_policy.as_str()));
                }
                ("/write", Flavor::Influx1, rest::encode_query(&q))
            }
        };
        Ok(InfluxSink {
            conn,
            api: p.api,
            org: p.org.clone(),
            bucket: p.bucket.clone(),
            mapping,
            prec,
            flavor,
            path,
            query,
            gzip: p.gzip(),
            deletes: p.deletes,
            max_request: usize::try_from(p.max_request_bytes()).unwrap_or(usize::MAX),
        })
    }

    /// The waits between tries of a request the server answered 408, 429 or 5xx (the tests'
    /// are short).
    #[must_use]
    pub fn with_backoff(mut self, first: std::time::Duration, most: std::time::Duration) -> Self {
        self.conn = self.conn.with_backoff(first, most);
        self
    }

    /// `r`'s line, `None` for a record left out (DDL, and deletes unless `deletes` fails them).
    fn line(&self, r: &Record, now: Time) -> Result<Option<Vec<u8>>, String> {
        match r.op {
            Some(Op::Ddl) => return Ok(None),
            Some(Op::Delete) => {
                if self.deletes == TsdbDeletes::Fail {
                    return Err(
                        "a delete, which the line protocol cannot write (deletes fail)".into(),
                    );
                }
                return Ok(None);
            }
            Some(Op::Insert | Op::Update | Op::Message) => {}
            None => return Err("a record of no operation".into()),
        }
        let p = self.mapping.point(r, now)?;
        let mut b = Vec::new();
        append_line(&mut b, &p, self.prec, self.flavor)?;
        if b.len() > self.max_request {
            return Err(format!(
                "the point is {} bytes, more than max_request_bytes",
                b.len()
            ));
        }
        Ok(Some(b))
    }

    /// Writes `lines` in requests of at most `max_request_bytes`, in order (fit's `send`).
    fn send(&self, ctx: &Ctx, lines: &[Option<Vec<u8>>]) -> Result<(), Failed> {
        let mut body: Vec<u8> = Vec::new();
        for l in lines.iter().flatten() {
            if body.len().saturating_add(l.len()) > self.max_request && !body.is_empty() {
                self.post(ctx, std::mem::take(&mut body))?;
            }
            body.extend_from_slice(l);
        }
        if body.is_empty() {
            return Ok(());
        }
        self.post(ctx, body)
    }

    /// Sends one request of lines (fit's `post`): 2xx writes them; 400, 413 and 422 refuse
    /// them; any other answer, past the tries of a 408, 429 or 5xx, is an error the pipeline
    /// tries again.
    fn post(&self, ctx: &Ctx, body: Vec<u8>) -> Result<(), Failed> {
        let mut r = Request::new(Method::Post, self.path)
            .query(&self.query)
            .header("Content-Type", "text/plain; charset=utf-8");
        let body = if self.gzip {
            r = r.header("Content-Encoding", "gzip");
            akio_deflate::compress(
                akio_deflate::Format::Gzip,
                akio_deflate::Level::DEFAULT,
                &body,
            )
        } else {
            body
        };
        let r = r.body(body);
        let resp = self
            .conn
            .send_retry(ctx, &r, 0, &|resp| transient(resp.status))
            .map_err(Failed::other)?;
        match resp.status {
            200..=299 => Ok(()),
            400 | 413 | 422 => Err(Failed::refused(resp.error("the write"))),
            _ => Err(Failed::other(resp.error("the write"))),
        }
    }

    /// Checks the server answers, with the sink's credentials (fit's `Test`): api v2 lists the
    /// bucket, v3 the databases, v1 `SHOW DATABASES`. It writes nothing.
    ///
    /// # Errors
    ///
    /// What the server answered, or why it did not.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let r = match self.api {
            InfluxApi::V2 => {
                let mut q = vec![("name", self.bucket.as_str())];
                if !self.org.is_empty() {
                    q.push(("org", self.org.as_str()));
                }
                Request::new(Method::Get, "/api/v2/buckets").query(&rest::encode_query(&q))
            }
            InfluxApi::V3 => {
                Request::new(Method::Get, "/api/v3/configure/database").query("format=json")
            }
            InfluxApi::V1 => Request::new(Method::Get, "/query")
                .query(&rest::encode_query(&[("q", "SHOW DATABASES")])),
        };
        let resp = self.conn.send(ctx, &r)?;
        if resp.status != 200 {
            return Err(resp.error(&r.path));
        }
        if self.api == InfluxApi::V2 && !has_buckets(&resp.body) {
            return Err(format!(
                "the bucket {} is not there, or the token cannot see it: {}",
                self.bucket,
                rest::clip(&resp.body)
            ));
        }
        Ok(())
    }
}

/// Whether an answer of `/api/v2/buckets` lists a bucket.
fn has_buckets(body: &[u8]) -> bool {
    let Ok(Value::Map(fields)) = std::str::from_utf8(body)
        .map_err(|e| e.to_string())
        .and_then(parse_plain)
    else {
        return false;
    };
    let b = fields.iter().find(|f| f.name == "buckets").or_else(|| {
        fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("buckets"))
    });
    matches!(b.map(|f| &f.value), Some(Value::Array(a)) if !a.is_empty())
}

impl Sink for InfluxSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Writes the batch's points in requests of at most `max_request_bytes`, in order (fit's
    /// `Write`). A record that cannot be a point, or that the server refuses, fails for good at
    /// its index, those before it written.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let now = Time::now();
        let mut lines = Vec::with_capacity(batch.len());
        let mut bad = None;
        for (i, r) in batch.iter().enumerate() {
            match self.line(r, now) {
                Ok(l) => lines.push(l),
                Err(e) => {
                    bad = Some((i, e));
                    break;
                }
            }
        }
        write_finding(lines.len(), &mut |lo, hi| {
            self.send(ctx, lines.get(lo..hi).unwrap_or_default())
        })?;
        match bad {
            Some((i, e)) => Err(WriteError::at(i, e).permanent()),
            None => Ok(()),
        }
    }

    /// A job may write through several writers at once: a point is its series and time,
    /// whatever the order.
    fn parallel_writes(&self) -> bool {
        true
    }
}
