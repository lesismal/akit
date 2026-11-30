//! The client the time series sinks share (fit's `sync/internal/fibrest`, one URL): akio's
//! asynchronous HTTP client, on the role's engine or one of its own, its TLS, the header fields
//! every request carries, a request's timeout, answers read up to a bound, 408, 429 and 5xx
//! tried again with a backoff (and `Retry-After`), and [`write_finding`], which writes a
//! refused batch again record by record to find the record refused. The `tdengine` sink
//! (`akit-sync-tdengine`) uses it too.
//!
//! I177's `conn.rs` pattern, copied (ClickHouse's and the http sink's are untouched): the
//! caller's thread (a writer's, never an I/O thread) waits for the answer on a channel, bounded
//! by the request's timeout, and gives up once its `Ctx` is done, cancelling the request.

use std::fmt;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use akio::Engine;
use akio::tls::{Certificate, ClientConfig, PrivateKey, RootCerts};
use akio_http::Method;
use akio_http::client::{CancelToken, Client, ClientOptions, ClientRequest, RedirectPolicy};
use akit_sync::{Ctx, Stopped, WriteError};

/// fit's `DefaultAttempts`: the tries of [`Conn::send_retry`].
pub const DEFAULT_ATTEMPTS: usize = 5;
/// fit's `BackoffFirst`: the wait before the second try.
pub const BACKOFF_FIRST: Duration = Duration::from_millis(200);
/// fit's `BackoffMost`: the longest wait between tries, `Retry-After`'s too.
pub const BACKOFF_MOST: Duration = Duration::from_secs(30);

/// How long past the request's own timeout the waiting thread gives up on an answer the client
/// never hands over.
const GRACE: Duration = Duration::from_secs(5);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The start of an answer's body, for an error (fit's `Clip`: 300 bytes).
#[must_use]
pub fn clip(b: &[u8]) -> String {
    const N: usize = 300;
    match b.get(..N) {
        Some(head) if b.len() > N => format!("{}...", String::from_utf8_lossy(head)),
        _ => String::from_utf8_lossy(b).into_owned(),
    }
}

/// Whether a status is worth trying again (fit's `Transient`): 408, 429 and 5xx.
#[must_use]
pub fn transient(status: u16) -> bool {
    status == 408 || status == 429 || status >= 500
}

/// fit's `Backoff`: `first` doubled each round, `most` at most.
#[must_use]
pub fn backoff(first: Duration, most: Duration, round: usize) -> Duration {
    let shift = u32::try_from(round.min(20)).unwrap_or(20);
    first
        .checked_mul(1u32.checked_shl(shift).unwrap_or(u32::MAX))
        .unwrap_or(most)
        .min(most)
}

/// `Retry-After` in seconds (fit's `retryAfter`); a date is not read.
fn retry_after(v: &str) -> Option<Duration> {
    v.trim().parse::<u64>().ok().map(Duration::from_secs)
}

/// `pairs` as Go's `url.Values.Encode` writes them: sorted by key, each escaped as a query's.
#[must_use]
pub fn encode_query(pairs: &[(&str, &str)]) -> String {
    let mut sorted: Vec<&(&str, &str)> = pairs.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut out = String::new();
    for (k, v) in sorted {
        if !out.is_empty() {
            out.push('&');
        }
        escape(&mut out, k, Mode::Query);
        out.push('=');
        escape(&mut out, v, Mode::Query);
    }
    out
}

/// `s` as Go's `url.PathEscape` escapes a path's segment.
#[must_use]
pub fn path_escape(s: &str) -> String {
    let mut out = String::new();
    escape(&mut out, s, Mode::Segment);
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Query,
    Segment,
}

/// Go's `url.escape` of `encodeQueryComponent` and `encodePathSegment`.
fn escape(out: &mut String, s: &str, mode: Mode) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let hex = |n: u8| char::from(HEX.get(usize::from(n & 15)).copied().unwrap_or(b'0'));
    for c in s.bytes() {
        let keep = c.is_ascii_alphanumeric()
            || matches!(c, b'-' | b'_' | b'.' | b'~')
            || (mode == Mode::Segment && matches!(c, b'$' | b'&' | b'+' | b':' | b'=' | b'@'));
        if keep {
            out.push(char::from(c));
        } else if c == b' ' && mode == Mode::Query {
            out.push('+');
        } else {
            out.push('%');
            out.push(hex(c >> 4));
            out.push(hex(c));
        }
    }
}

/// The connection's params (fit's `fibrest.Params`, one URL).
#[derive(Debug, Clone, Default)]
pub struct Params {
    /// The server's base URL, `http` or `https`, without a trailing `/`; paths are added to it.
    pub url: String,
    /// A PEM file of the CAs the server's certificate is checked against, in place of the
    /// system's.
    pub ca_file: String,
    /// A PEM file of a client certificate, with `key_file`.
    pub cert_file: String,
    /// `cert_file`'s private key.
    pub key_file: String,
    /// The name the server's certificate must have, and the SNI sent.
    pub server_name: String,
    /// One request, from connecting to the end of its answer.
    pub timeout: Duration,
    /// The most bytes of an answer read.
    pub max_response_bytes: usize,
    /// The header fields every request carries.
    pub headers: Vec<(String, String)>,
}

/// A request (fit's `fibrest.Request`).
#[derive(Debug, Clone)]
pub struct Request {
    /// Its method.
    pub method: Method,
    /// The path after the base URL's, from `/`; empty for the base URL itself.
    pub path: String,
    /// The query, escaped; empty for none.
    pub query: String,
    /// Header fields besides the connection's.
    pub headers: Vec<(String, String)>,
    /// The body; `None` for none.
    pub body: Option<Vec<u8>>,
}

impl Request {
    /// A request of `method` to `path`.
    #[must_use]
    pub fn new(method: Method, path: &str) -> Request {
        Request {
            method,
            path: path.to_owned(),
            query: String::new(),
            headers: Vec::new(),
            body: None,
        }
    }

    /// With `query`, escaped.
    #[must_use]
    pub fn query(mut self, query: &str) -> Request {
        query.clone_into(&mut self.query);
        self
    }

    /// With the header field `name`.
    #[must_use]
    pub fn header(mut self, name: &str, value: &str) -> Request {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// With `body`.
    #[must_use]
    pub fn body(mut self, body: Vec<u8>) -> Request {
        self.body = Some(body);
        self
    }
}

/// An answer (fit's `fibrest.Response`): its status, `Retry-After`, and the start of its body.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    /// The status.
    pub status: u16,
    /// `Retry-After`, in seconds, when it says one.
    pub retry_after: Option<Duration>,
    /// The body, read up to the connection's bound.
    pub body: Vec<u8>,
}

impl Response {
    /// fit's `StatusError`: "`what` answered `status`: `body`".
    #[must_use]
    pub fn error(&self, what: &str) -> String {
        format!("{what} answered {}: {}", self.status, clip(&self.body))
    }
}

/// A write's failure: refused (fit's `Refused`) when sending it again cannot cure it, which
/// [`write_finding`] then looks into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// What went wrong.
    pub error: String,
    /// The server refused what was sent.
    pub refused: bool,
}

impl Failed {
    /// An error sending again may cure.
    #[must_use]
    pub fn other(error: impl Into<String>) -> Failed {
        Failed {
            error: error.into(),
            refused: false,
        }
    }

    /// A refusal of what was sent.
    #[must_use]
    pub fn refused(error: impl Into<String>) -> Failed {
        Failed {
            error: error.into(),
            refused: true,
        }
    }
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.error)
    }
}

/// Writes records `0..n` with `write(lo, hi)` (fit's `WriteFinding`): all at once, and when the
/// server refuses them, one by one to find the one refused, which fails for good at its index,
/// those before it written. Safe because the time series sinks' writes are idempotent. Another
/// error fails the batch (or, past the first record alone, at its record) for the pipeline to
/// try again.
///
/// # Errors
///
/// The record refused, or what went wrong.
pub fn write_finding(
    n: usize,
    write: &mut dyn FnMut(usize, usize) -> Result<(), Failed>,
) -> Result<(), WriteError> {
    if n == 0 {
        return Ok(());
    }
    let err = match write(0, n) {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    if !err.refused {
        return Err(WriteError::whole(err.error));
    }
    if n == 1 {
        return Err(WriteError::at(0, err.error).permanent());
    }
    for i in 0..n {
        if let Err(e) = write(i, i.saturating_add(1)) {
            let w = WriteError::at(i, e.error);
            return Err(if e.refused { w.permanent() } else { w });
        }
    }
    Ok(())
}

#[derive(Default)]
struct State {
    client: Option<Client>,
    tls: Option<ClientConfig>,
    own: Option<Arc<Engine>>,
}

/// A connection to one server: its client, made at the first request.
pub struct Conn {
    base: String,
    host: String,
    headers: Vec<(String, String)>,
    server_name: String,
    timeout: Duration,
    max_response: usize,
    backoff: (Duration, Duration),
    engine: Option<Arc<Engine>>,
    state: Mutex<State>,
}

impl fmt::Debug for Conn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conn")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl Conn {
    /// Reads the TLS files (on the thread that loads the pipeline); nothing is sent until the
    /// first request, on `engine`, or on an engine of the connection's own when it is `None`.
    ///
    /// # Errors
    ///
    /// A TLS file that does not read or holds no certificate or key, named by its field.
    pub fn new(p: &Params, engine: Option<Arc<Engine>>) -> Result<Conn, String> {
        let tls = tls(p)?;
        let rest = p.url.split_once("://").map_or(p.url.as_str(), |(_, r)| r);
        let host = rest.split('/').next().unwrap_or_default().to_owned();
        Ok(Conn {
            base: p.url.trim_end_matches('/').to_owned(),
            host,
            headers: p.headers.clone(),
            server_name: p.server_name.clone(),
            timeout: if p.timeout.is_zero() {
                Duration::from_secs(30)
            } else {
                p.timeout
            },
            max_response: if p.max_response_bytes == 0 {
                1 << 20
            } else {
                p.max_response_bytes
            },
            backoff: (BACKOFF_FIRST, BACKOFF_MOST),
            engine,
            state: Mutex::new(State {
                tls,
                ..State::default()
            }),
        })
    }

    /// The waits between tries of [`send_retry`](Conn::send_retry): `first` doubled each
    /// round, `most` at most (the tests' are short).
    #[must_use]
    pub fn with_backoff(mut self, first: Duration, most: Duration) -> Conn {
        self.backoff = (first, most);
        self
    }

    /// The server's host and port, as the URL names them.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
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
                    .map_err(|e| format!("the client's engine: {e}"))?;
                e.start().map_err(|e| format!("the client's engine: {e}"))?;
                let e = Arc::new(e);
                g.own = Some(Arc::clone(&e));
                e
            }
        };
        let mut opts = ClientOptions::default();
        opts.max_body_bytes = self.max_response;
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

    /// Sends `r` once and waits for its answer (fit's `Do`), on the caller's thread (never an
    /// I/O thread), giving up once `ctx` is done.
    ///
    /// # Errors
    ///
    /// [`Stopped`]'s once `ctx` is done; a timeout; the connection's or TLS's error, naming the
    /// host.
    pub fn send(&self, ctx: &Ctx, r: &Request) -> Result<Response, String> {
        if ctx.is_done() {
            return Err(Stopped.to_string());
        }
        let client = self.client()?;
        let mut url = format!("{}{}", self.base, r.path);
        if !r.query.is_empty() {
            url.push('?');
            url.push_str(&r.query);
        }
        let mut cr = ClientRequest::new(r.method.clone(), &url);
        for (k, v) in self.headers.iter().chain(r.headers.iter()) {
            cr = cr.header(k, v);
        }
        if let Some(b) = &r.body {
            cr = cr.body(b.clone());
        }
        let token = CancelToken::new();
        let cr = cr.timeout(self.timeout).cancel_with(&token);
        // Room for the outcome and the stop: neither sender ever waits.
        let (tx, rx) = mpsc::sync_channel(2);
        let (stop_tx, stop_token) = (tx.clone(), token.clone());
        // On the thread that stops the pipeline: cancels the request and wakes the wait.
        let hook = ctx.on_cancel(move || {
            stop_token.cancel();
            let _ = stop_tx.try_send(None);
        });
        // On the client's thread (or the canceller's): hands the outcome over.
        client.request(cr, move |res| {
            let _ = tx.try_send(Some(res));
        });
        let got = rx.recv_timeout(self.timeout.saturating_add(GRACE));
        if let Some(k) = hook {
            ctx.forget(k);
        }
        if ctx.is_done() {
            token.cancel();
            return Err(Stopped.to_string());
        }
        match got {
            Ok(Some(Ok(resp))) => Ok(Response {
                status: resp.status,
                retry_after: resp.headers.get("Retry-After").and_then(retry_after),
                body: resp.body,
            }),
            Ok(Some(Err(e))) => Err(format!("{}: {e}", self.host)),
            Ok(None) => Err(Stopped.to_string()),
            Err(RecvTimeoutError::Disconnected) => Err(format!(
                "{}: the HTTP client dropped the request",
                self.host
            )),
            Err(RecvTimeoutError::Timeout) => {
                token.cancel();
                Err(format!("{}: timeout", self.host))
            }
        }
    }

    /// Sends `r` (fit's `DoRetry`), again after a backoff (or the answer's `Retry-After`,
    /// [`BACKOFF_MOST`] at most) while it fails to connect or `again` says so of the answer, up
    /// to `attempts` tries ([`DEFAULT_ATTEMPTS`] when 0): the last answer, or the last error.
    ///
    /// # Errors
    ///
    /// The last try's error; [`Stopped`]'s once `ctx` is done.
    pub fn send_retry(
        &self,
        ctx: &Ctx,
        r: &Request,
        attempts: usize,
        again: &dyn Fn(&Response) -> bool,
    ) -> Result<Response, String> {
        let attempts = if attempts == 0 {
            DEFAULT_ATTEMPTS
        } else {
            attempts
        };
        let (first, most) = self.backoff;
        let mut round = 0usize;
        loop {
            let res = self.send(ctx, r);
            if ctx.is_done() {
                return Err(Stopped.to_string());
            }
            let retry = match &res {
                Ok(resp) => again(resp),
                Err(_) => true,
            };
            round = round.saturating_add(1);
            if !retry || round >= attempts {
                return res;
            }
            let mut wait = backoff(first, most, round.saturating_sub(1));
            if let Ok(Response {
                retry_after: Some(d),
                ..
            }) = &res
            {
                wait = (*d).min(most);
            }
            if !ctx.sleep(wait) {
                return Err(Stopped.to_string());
            }
        }
    }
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

/// The client's TLS: `ca_file`'s CAs in place of the system's, `cert_file` and `key_file` sent
/// when the server asks for a certificate; `None` when `p` names no file. The check of the
/// server's certificate cannot be turned off.
fn tls(p: &Params) -> Result<Option<ClientConfig>, String> {
    if p.ca_file.is_empty() && p.cert_file.is_empty() {
        return Ok(None);
    }
    let read =
        |field: &str, path: &str| std::fs::read(path).map_err(|e| format!("{field}: {path}: {e}"));
    let roots = if p.ca_file.is_empty() {
        RootCerts::system().map_err(|e| format!("the system's CAs: {e}"))?
    } else {
        let pem = read("ca_file", &p.ca_file)?;
        let mut r = RootCerts::empty();
        if !matches!(r.add_pem(&pem), Ok(n) if n > 0) {
            return Err(format!("ca_file: {} holds no PEM certificate", p.ca_file));
        }
        r
    };
    let mut b = ClientConfig::builder().roots(roots);
    if !p.cert_file.is_empty() {
        let (cert, key) = (&p.cert_file, &p.key_file);
        let chain = Certificate::from_pem(&read("cert_file", cert)?)
            .map_err(|e| format!("cert_file: {cert}: {e}"))?;
        if chain.is_empty() {
            return Err(format!("cert_file: {cert}: no PEM certificate found"));
        }
        let k = PrivateKey::from_pem(&read("key_file", key)?)
            .map_err(|e| format!("cert_file: {key}: {e}"))?;
        b = b.client_cert(chain, k);
    }
    b.build().map(Some).map_err(|e| format!("cert_file: {e}"))
}

/// Reads the variable `name` of `field` (fit's `Secret`), by `env`: set, not empty, with no
/// line break or NUL.
///
/// # Errors
///
/// What is wrong with it, naming `field`.
pub fn secret(
    field: &str,
    name: &str,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<String, String> {
    match env(name) {
        Some(v) if v.contains(['\r', '\n', '\0']) => Err(format!(
            "{field}: the environment variable {name} holds a line break or NUL"
        )),
        Some(v) if !v.is_empty() => Ok(v),
        _ => Err(format!(
            "{field}: the environment variable {name} is not set, or empty"
        )),
    }
}
