//! The connection to a bucket (fit's `syncs3.Conn`): the endpoint, the addressing, the signer
//! and TLS, the client; the server's errors; `PUT`, ranged `GET` and `ListObjectsV2`.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akio::Engine;
use akio::tls::{ClientConfig, RootCerts};
use akio_http::Method;
use akio_http::client::{
    CancelToken, Client, ClientError, ClientOptions, ClientRequest, ClientResponse, RedirectPolicy,
    RequestBody,
};
use akit_config::sync::S3Conn;
use akit_sync::{Ctx, Stopped, Time};

use crate::sigv4::{self, EMPTY_SHA256, Headers, Signer, Target, encode_query, escape, set_header};
use crate::times::{parse_http_date, parse_rfc3339};
use crate::xml;

/// The most bytes of an answer read: a listing's page, an error, a range of an object (fit's
/// `maxResponseBytes`, 80 MiB, past the largest `range_bytes`).
pub const MAX_RESPONSE_BYTES: usize = 80 << 20;

/// A body larger is sent as it is written to the connection, in pieces as the connection drains,
/// rather than copied whole into the request.
pub(crate) const STREAM_FROM: usize = 1 << 20;

/// The piece of a streamed body written at once, and the bytes queued on the connection past
/// which the writing waits for it to drain.
const PIECE: usize = 256 << 10;
const HIGH_WATER: usize = 1 << 20;

/// How long past the request's own timeout the waiting thread gives up on an answer the client
/// never hands over.
const GRACE: Duration = Duration::from_secs(5);

/// The server's answer to a request that failed: its HTTP status and S3's error code and
/// message (fit's `Error`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3Error {
    /// The HTTP status.
    pub status: u16,
    /// S3's code, as `NoSuchKey`; empty when the answer had none.
    pub code: String,
    /// S3's message, or the start of the answer's body.
    pub message: String,
}

impl fmt::Display for S3Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.code.is_empty() {
            write!(f, "S3 answered {}: {}", self.status, self.message)
        } else {
            write!(
                f,
                "S3 answered {} {}: {}",
                self.status, self.code, self.message
            )
        }
    }
}

/// A request's failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The server answered with a status other than 2xx.
    Server(S3Error),
    /// No answer: a connection's error, a timeout, the pipeline stopping, an answer that does
    /// not read.
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Server(e) => e.fmt(f),
            Error::Failed(e) => f.write_str(e),
        }
    }
}

impl Error {
    /// The server's error, when it answered one.
    #[must_use]
    pub fn server(&self) -> Option<&S3Error> {
        match self {
            Error::Server(e) => Some(e),
            Error::Failed(_) => None,
        }
    }

    /// Whether the server answered with `status`.
    #[must_use]
    pub fn is_status(&self, status: u16) -> bool {
        self.server().is_some_and(|e| e.status == status)
    }
}

/// The start of an answer's body, for an error (fit's `clip`: 300 bytes).
pub(crate) fn clip(b: &[u8]) -> String {
    const N: usize = 300;
    match b.get(..N) {
        Some(head) if b.len() > N => format!("{}...", String::from_utf8_lossy(head)),
        _ => String::from_utf8_lossy(b).into_owned(),
    }
}

/// A range of an object's bytes, and what the answer said of the object (fit's `Part`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    /// The bytes.
    pub data: Vec<u8>,
    /// The object's size; `None` when the answer did not say.
    pub size: Option<u64>,
    /// The object's `ETag`.
    pub etag: String,
    /// The object's last modification.
    pub last_modified: Option<Time>,
}

/// An object as a listing has it (fit's `Object`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Object {
    /// The key.
    pub key: String,
    /// The size.
    pub size: u64,
    /// The `ETag`.
    pub etag: String,
    /// The last modification.
    pub last_modified: Option<Time>,
}

/// An answer: its status, its headers and its body.
#[derive(Debug)]
pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) headers: akio_http::Headers,
    pub(crate) body: Vec<u8>,
}

#[derive(Default)]
struct State {
    client: Option<Client>,
    tls: Option<ClientConfig>,
    own: Option<Arc<Engine>>,
}

/// A connection to a bucket: the client and the signer. Shared by the threads that write or read
/// at once.
pub struct Conn {
    scheme: String,
    host: String,
    bucket: String,
    virtual_host: bool,
    signer: Option<Signer>,
    server_name: String,
    timeout: Duration,
    engine: Option<Arc<Engine>>,
    state: Mutex<State>,
}

impl fmt::Debug for Conn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conn")
            .field("endpoint", &format!("{}://{}", self.scheme, self.host))
            .field("bucket", &self.bucket)
            .field("virtual_host", &self.virtual_host)
            .field("signer", &self.signer)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

impl Conn {
    /// Reads the secrets from their environment variables and the CA file (on the thread that
    /// loads the pipeline); nothing is sent until the first request. Its client runs on
    /// `engine`, or on an engine of its own when none is given.
    ///
    /// # Errors
    ///
    /// A secret's variable unset or empty, a CA file that does not read or holds no certificate:
    /// each named by its field.
    pub fn new(p: &S3Conn, engine: Option<&Arc<Engine>>) -> Result<Conn, String> {
        Conn::with_env(p, engine, &|name| std::env::var(name).ok())
    }

    /// [`new`](Conn::new), the secrets read by `env`: the tests', which cannot set the process's
    /// environment (Rust's `set_var` is `unsafe`, which akit forbids).
    pub(crate) fn with_env(
        p: &S3Conn,
        engine: Option<&Arc<Engine>>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Conn, String> {
        let mut errs = Vec::new();
        let mut read = |field: &str, name: &str| -> String {
            if name.is_empty() {
                return String::new();
            }
            match env(name) {
                Some(v) if !v.is_empty() => v,
                _ => {
                    errs.push(format!(
                        "{field}: the environment variable {name} is not set, or empty"
                    ));
                    String::new()
                }
            }
        };
        let secret = read("secret_access_key_env", &p.secret_access_key_env);
        let token = read("session_token_env", &p.session_token_env);
        let tls = match tls(p) {
            Ok(t) => t,
            Err(e) => {
                errs.push(e);
                None
            }
        };
        let endpoint = p.endpoint();
        let Some((scheme, host)) = akit_config::sync::parse_s3_endpoint(&endpoint) else {
            errs.push(format!(
                "endpoint: {endpoint:?} is not an http or https URL of a host"
            ));
            return Err(errs.join("; "));
        };
        if !errs.is_empty() {
            return Err(errs.join("; "));
        }
        let signer = (!p.access_key_id.is_empty())
            .then(|| Signer::new(&p.access_key_id, &secret, &token, p.region(), "s3"));
        Ok(Conn {
            scheme,
            host,
            bucket: p.bucket.clone(),
            virtual_host: p.virtual_host,
            signer,
            server_name: p.server_name.clone(),
            timeout: p.timeout(),
            engine: engine.cloned(),
            state: Mutex::new(State {
                tls,
                ..State::default()
            }),
        })
    }

    /// The request's timeout.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// The client, made at the first request, on an engine of its own when the pipeline has
    /// none.
    fn client(&self) -> Result<Client, String> {
        let mut g = lock(&self.state);
        if let Some(c) = &g.client {
            return Ok(c.clone());
        }
        let engine = match &self.engine {
            Some(e) => Arc::clone(e),
            None => {
                let mut cfg = akio::Config::default();
                cfg.shutdown_timeout = Duration::from_secs(1);
                let e = Engine::builder()
                    .client_threads(1)
                    .config(cfg)
                    .build()
                    .map_err(|e| format!("the s3 client's engine: {e}"))?;
                e.start()
                    .map_err(|e| format!("the s3 client's engine: {e}"))?;
                let e = Arc::new(e);
                g.own = Some(Arc::clone(&e));
                e
            }
        };
        let mut opts = ClientOptions::default();
        opts.max_body_bytes = MAX_RESPONSE_BYTES;
        opts.max_idle_per_host = 16;
        opts.max_idle = 16;
        opts.idle_timeout = Some(Duration::from_secs(90));
        opts.response_header_timeout = Some(self.timeout);
        // fit's DialTimeout: the request's timeout, 10s at most.
        opts.happy_eyeballs.connect_timeout = self.timeout.min(Duration::from_secs(10));
        let mut c = Client::new(engine)
            .with_options(opts)
            .with_redirects(RedirectPolicy::none())
            .with_timeout(self.timeout);
        if let Some(t) = g.tls.take() {
            c = c.with_tls(t);
        }
        if !self.server_name.is_empty() {
            c = c.with_tls_server_name(self.server_name.clone());
        }
        g.client = Some(c.clone());
        Ok(c)
    }

    /// The host, the escaped path and the query of `key` in the bucket (the bucket's own for an
    /// empty key), with the query `q` (fit's `objectURL`).
    #[must_use]
    pub fn object_url(&self, key: &str, q: &[(&str, &str)]) -> (String, String, String) {
        let (host, path) = if self.virtual_host {
            (format!("{}.{}", self.bucket, self.host), format!("/{key}"))
        } else if key.is_empty() {
            (self.host.clone(), format!("/{}", self.bucket))
        } else {
            (self.host.clone(), format!("/{}/{key}", self.bucket))
        };
        (host, escape(&path, false), encode_query(q))
    }

    /// The URL of `key`, as it is sent.
    #[must_use]
    pub fn url_of(&self, key: &str, q: &[(&str, &str)]) -> String {
        let (host, path, query) = self.object_url(key, q);
        let mut u = format!("{}://{host}{path}", self.scheme);
        if !query.is_empty() {
            u.push('?');
            u.push_str(&query);
        }
        u
    }

    /// Sends a request, signed, and waits for its answer, on the caller's thread (never an I/O
    /// thread), giving up once `ctx` is done. A status other than 2xx is an [`Error::Server`].
    pub(crate) fn send(
        &self,
        ctx: &Ctx,
        method: Method,
        key: &str,
        q: &[(&str, &str)],
        mut headers: Headers,
        body: Option<Vec<u8>>,
    ) -> Result<Response, Error> {
        if ctx.is_done() {
            return Err(Error::Failed(Stopped.to_string()));
        }
        let client = self.client().map_err(Error::Failed)?;
        let (host, path, query) = self.object_url(key, q);
        let mut url = format!("{}://{host}{path}", self.scheme);
        if !query.is_empty() {
            url.push('?');
            url.push_str(&query);
        }
        set_header(&mut headers, "Host", &host);
        if let Some(s) = &self.signer {
            let hash = body
                .as_deref()
                .map_or_else(|| EMPTY_SHA256.to_owned(), sigv4::payload_hash);
            let t = Target {
                method: method.as_str(),
                path: &path,
                query: &query,
                host: &host,
            };
            s.sign(&t, &mut headers, &hash, now_secs());
        }
        let token = CancelToken::new();
        let mut r = ClientRequest::new(method.clone(), &url)
            .timeout(self.timeout)
            .cancel_with(&token);
        for (k, v) in &headers {
            r = r.header(k, v);
        }
        // Room for the outcome and the stop: neither sender ever waits.
        let (tx, rx) = mpsc::sync_channel(2);
        let (stop_tx, stop_token) = (tx.clone(), token.clone());
        // On the thread that stops the pipeline: cancels the request and wakes the wait.
        let hook = ctx.on_cancel(move || {
            stop_token.cancel();
            let _ = stop_tx.try_send(None);
        });
        let done = move |res: Result<ClientResponse, ClientError>| {
            let _ = tx.try_send(Some(res));
        };
        match body {
            Some(b) if b.len() > STREAM_FROM => {
                let len = u64::try_from(b.len()).unwrap_or(u64::MAX);
                let pump = Arc::new(Pump {
                    feed: Mutex::new(Feed {
                        body: b,
                        off: 0,
                        rb: None,
                    }),
                    again: AtomicBool::new(false),
                });
                client.request_streamed(
                    r.streamed(Some(len)),
                    move |rb| {
                        lock(&pump.feed).rb = Some(rb);
                        pump_body(&pump);
                    },
                    done,
                );
            }
            Some(b) => client.request(r.body(b), done),
            None => client.request(r, done),
        }
        let got = rx.recv_timeout(self.timeout.saturating_add(GRACE));
        if let Some(k) = hook {
            ctx.forget(k);
        }
        if ctx.is_done() {
            token.cancel();
            return Err(Error::Failed(Stopped.to_string()));
        }
        let resp = match got {
            Ok(Some(Ok(resp))) => resp,
            Ok(Some(Err(e))) => {
                return Err(Error::Failed(format!("{} {host}: {e}", method.as_str())));
            }
            Ok(None) => return Err(Error::Failed(Stopped.to_string())),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Error::Failed(format!(
                    "{} {host}: the HTTP client dropped the request",
                    method.as_str()
                )));
            }
            Err(RecvTimeoutError::Timeout) => {
                token.cancel();
                return Err(Error::Failed(format!(
                    "{} {host}: timeout",
                    method.as_str()
                )));
            }
        };
        if resp.status / 100 == 2 {
            return Ok(Response {
                status: resp.status,
                headers: resp.headers,
                body: resp.body,
            });
        }
        let mut e = S3Error {
            status: resp.status,
            code: String::new(),
            message: String::new(),
        };
        match xml::parse(&resp.body) {
            Ok(x) => {
                e.code = x.text_of("Code").to_owned();
                e.message = x.text_of("Message").to_owned();
            }
            Err(_) => e.message = clip(&resp.body),
        }
        Err(Error::Server(e))
    }

    /// Writes an object, whole: S3 makes it visible only once all of it has arrived, and checks
    /// the body against its SHA-256 in the signature (fit's `Put`).
    ///
    /// # Errors
    ///
    /// The server's error, no answer, or `ctx` done.
    pub fn put(
        &self,
        ctx: &Ctx,
        key: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> Result<(), Error> {
        let mut h = Headers::new();
        if !content_type.is_empty() {
            set_header(&mut h, "Content-Type", content_type);
        }
        self.send(ctx, Method::Put, key, &[], h, Some(body))
            .map(|_| ())
    }

    /// Reads the bytes of `key` from `off`, `n` of them at most, and only while the object's
    /// `ETag` is `etag`, when it is not empty. A range past the object's end is no bytes (fit's
    /// `Get`).
    ///
    /// # Errors
    ///
    /// The server's error (412 when the object changed, 404 when it is gone), no answer, or
    /// `ctx` done.
    pub fn get(&self, ctx: &Ctx, key: &str, etag: &str, off: u64, n: u64) -> Result<Part, Error> {
        let mut h = Headers::new();
        let last = off.saturating_add(n.max(1)).saturating_sub(1);
        set_header(&mut h, "Range", &format!("bytes={off}-{last}"));
        if !etag.is_empty() {
            set_header(&mut h, "If-Match", etag);
        }
        let res = match self.send(ctx, Method::Get, key, &[], h, None) {
            Err(e) if e.is_status(416) => {
                return Ok(Part {
                    size: Some(off),
                    etag: etag.to_owned(),
                    ..Part::default()
                });
            }
            r => r?,
        };
        let get = |name: &str| res.headers.get(name).unwrap_or_default().trim().to_owned();
        let mut p = Part {
            etag: get("ETag"),
            last_modified: parse_http_date(&get("Last-Modified")),
            ..Part::default()
        };
        let cr = get("Content-Range");
        if !cr.is_empty() {
            p.size = cr.rsplit_once('/').and_then(|(_, s)| s.parse().ok());
            p.data = res.body;
        } else if res.status == 200 {
            // The whole object, from a server that ignores ranges.
            let size = u64::try_from(res.body.len()).unwrap_or(u64::MAX);
            let from = usize::try_from(off.min(size)).unwrap_or(usize::MAX);
            let to = usize::try_from(off.saturating_add(n).min(size)).unwrap_or(usize::MAX);
            p.size = Some(size);
            p.data = res
                .body
                .get(from..to)
                .map(<[u8]>::to_vec)
                .unwrap_or_default();
        } else {
            p.data = res.body;
        }
        Ok(p)
    }

    /// A page of the objects under `prefix` whose keys come after `after`, in key order, `max`
    /// at most, and the next page's token, empty at the last (fit's `List`, `ListObjectsV2`).
    ///
    /// # Errors
    ///
    /// The server's error, no answer, an answer that does not read, or `ctx` done.
    pub fn list(
        &self,
        ctx: &Ctx,
        prefix: &str,
        after: &str,
        token: &str,
        max: usize,
    ) -> Result<(Vec<Object>, String), Error> {
        let max = max.to_string();
        let mut q: Vec<(&str, &str)> = vec![("list-type", "2"), ("max-keys", &max)];
        if !prefix.is_empty() {
            q.push(("prefix", prefix));
        }
        if !token.is_empty() {
            q.push(("continuation-token", token));
        } else if !after.is_empty() {
            q.push(("start-after", after));
        }
        let res = self.send(ctx, Method::Get, "", &q, Headers::new(), None)?;
        parse_listing(&res.body)
            .map_err(|e| Error::Failed(format!("the listing: {e}: {}", clip(&res.body))))
    }
}

/// A listing's objects and next token (empty when it is not truncated).
pub(crate) fn parse_listing(body: &[u8]) -> Result<(Vec<Object>, String), String> {
    let x = xml::parse(body)?;
    let mut objs = Vec::new();
    for c in x.all("Contents") {
        let size = c.text_of("Size").trim();
        let modified = c.text_of("LastModified").trim();
        objs.push(Object {
            key: c.text_of("Key").to_owned(),
            size: if size.is_empty() {
                0
            } else {
                size.parse()
                    .map_err(|_| format!("the size {size:?} is not a number"))?
            },
            etag: c.text_of("ETag").to_owned(),
            last_modified: if modified.is_empty() {
                None
            } else {
                Some(
                    parse_rfc3339(modified)
                        .ok_or_else(|| format!("the time {modified:?} does not read"))?,
                )
            },
        });
    }
    let truncated = x.text_of("IsTruncated").trim();
    let truncated = match truncated {
        "" | "false" | "0" => false,
        "true" | "1" => true,
        t => return Err(format!("IsTruncated {t:?} is not a boolean")),
    };
    let next = x.text_of("NextContinuationToken").to_owned();
    if !truncated {
        return Ok((objs, String::new()));
    }
    if next.is_empty() {
        return Err("the listing is truncated with no continuation token".into());
    }
    Ok((objs, next))
}

impl Drop for Conn {
    fn drop(&mut self) {
        let own = {
            let mut g = lock(&self.state);
            g.client = None;
            g.own.take()
        };
        if let Some(e) = own {
            akit_observe::stop_client_engine(&e);
        }
    }
}

/// A streamed body being written: the bytes, how far, and the request's body once the head is
/// written.
struct Feed {
    body: Vec<u8>,
    off: usize,
    rb: Option<RequestBody>,
}

struct Pump {
    feed: Mutex<Feed>,
    /// A drain came while the feed was being written (its waiter called at once): write on.
    again: AtomicBool,
}

/// Writes the body's pieces while the connection's queue is below the high water, then waits
/// for it to drain; on the connection's I/O thread, never blocking it.
fn pump_body(p: &Arc<Pump>) {
    let Ok(mut g) = p.feed.try_lock() else {
        p.again.store(true, Ordering::Release);
        return;
    };
    loop {
        p.again.store(false, Ordering::Release);
        let f = &mut *g;
        let Some(rb) = f.rb.as_ref() else { return };
        if f.off >= f.body.len() {
            if let Some(rb) = f.rb.take() {
                let _ = rb.finish();
            }
            return;
        }
        if rb.queued_bytes() >= HIGH_WATER {
            let again = Arc::clone(p);
            rb.on_drain(move || pump_body(&again));
            if p.again.swap(false, Ordering::AcqRel) {
                continue;
            }
            return;
        }
        let end = f.off.saturating_add(PIECE).min(f.body.len());
        let piece = f.body.get(f.off..end).unwrap_or_default();
        if rb.write(piece).is_err() {
            f.rb = None;
            return;
        }
        f.off = end;
    }
}

/// The client's TLS: `ca_file`'s CAs in place of the system's; `None` when `p` names none. The
/// check of the server's certificate cannot be turned off.
fn tls(p: &S3Conn) -> Result<Option<ClientConfig>, String> {
    if p.ca_file.is_empty() {
        return Ok(None);
    }
    let pem = std::fs::read(&p.ca_file).map_err(|e| format!("ca_file: {}: {e}", p.ca_file))?;
    let mut r = RootCerts::empty();
    if !matches!(r.add_pem(&pem), Ok(n) if n > 0) {
        return Err(format!("ca_file: {} holds no PEM certificate", p.ca_file));
    }
    ClientConfig::builder()
        .roots(r)
        .build()
        .map(Some)
        .map_err(|e| format!("ca_file: {e}"))
}
