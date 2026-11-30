//! The log sinks' connection to their server (fit's `sync/internal/fibrest`, as the loki and
//! otlp_logs sinks use it): its URLs tried in turn, its credentials and headers, TLS, the client
//! on akio's asynchronous HTTP client, and requests sent again on 408, 429 and 5xx with a backoff
//! or what `Retry-After` asks.

use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use akio::Engine;
use akio::tls::{Certificate, ClientConfig, PrivateKey, RootCerts};
use akio_crypto::base64::STANDARD;
use akio_http::Method;
use akio_http::client::{CancelToken, Client, ClientOptions, ClientRequest, RedirectPolicy};
use akit_config::sync::LogConn;
use akit_sync::{Ctx, Stopped};

/// The most bytes of an answer read: past it the request fails (fit's
/// `fibrest.DefaultMaxResponseBytes`, 16 MiB).
pub const MAX_RESPONSE_BYTES: usize = 16 << 20;

/// How many times a request is sent in all while it fails to be answered or is answered 408,
/// 429 or 5xx (fit's `fibrest.DefaultAttempts`).
pub const DEFAULT_ATTEMPTS: u32 = 5;

/// The first backoff between tries, doubling (fit's `fibrest.BackoffFirst`).
pub const BACKOFF_FIRST: Duration = Duration::from_millis(200);

/// The longest backoff, and the most a `Retry-After` is waited (fit's `fibrest.BackoffMost`).
pub const BACKOFF_MOST: Duration = Duration::from_secs(30);

/// How long past the request's own timeout the waiting thread gives up on an answer the client
/// never hands over.
const GRACE: Duration = Duration::from_secs(5);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The start of an answer's body, for an error (fit's `fibrest.Clip`: 300 bytes).
#[must_use]
pub fn clip(b: &[u8]) -> String {
    const N: usize = 300;
    match b.get(..N) {
        Some(head) if b.len() > N => format!("{}...", String::from_utf8_lossy(head)),
        _ => String::from_utf8_lossy(b).into_owned(),
    }
}

/// A request to the server.
#[derive(Debug, Clone)]
pub struct Request {
    /// The method.
    pub method: Method,
    /// Put after each URL's path.
    pub path: String,
    /// Header fields sent beside the connection's.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

/// A request's answer.
#[derive(Debug, Clone, Default)]
pub struct Response {
    /// The status.
    pub status: u16,
    /// Its `Content-Type`.
    pub content_type: String,
    /// Its `Retry-After`.
    pub retry_after: String,
    /// Its body.
    pub body: Vec<u8>,
}

/// A request's failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The server answered what the request did not want (fit's `fibrest.ResponseError`).
    Status {
        /// What was asked: `the push`, `the export`.
        what: &'static str,
        /// The status.
        status: u16,
        /// The answer's body.
        body: Vec<u8>,
    },
    /// No answer: a connection's error, a timeout, the pipeline stopping.
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Status { what, status, body } => {
                write!(f, "{what} answered {status}: {}", clip(body))
            }
            Error::Failed(e) => f.write_str(e),
        }
    }
}

impl Error {
    /// Whether the server answered one of `statuses` (fit's `fibrest.IsStatus`).
    #[must_use]
    pub fn is_status(&self, statuses: &[u16]) -> bool {
        matches!(self, Error::Status { status, .. } if statuses.contains(status))
    }
}

/// Whether an answer of `status` may pass when the request is sent again: 408, 429 and 5xx
/// (fit's `fibrest.Transient`).
#[must_use]
pub fn transient(status: u16) -> bool {
    status == 408 || status == 429 || status >= 500
}

/// Whether a server's answer sends the request on to the next URL.
fn unavailable(status: u16) -> bool {
    matches!(status, 502..=504)
}

/// One of the server's URLs.
#[derive(Debug)]
struct Url {
    base: String,
    host: String,
}

#[derive(Default)]
struct State {
    client: Option<Client>,
    tls: Option<ClientConfig>,
    own: Option<Arc<Engine>>,
}

/// A connection to the server: the client, the URL in use, the headers every request carries.
/// Shared by the threads that write at once.
pub struct Conn {
    urls: Vec<Url>,
    headers: Vec<(String, String)>,
    server_name: String,
    timeout: Duration,
    max_response: usize,
    backoff: (Duration, Duration),
    engine: Option<Arc<Engine>>,
    state: Mutex<State>,
    cur: AtomicUsize,
}

impl fmt::Debug for Conn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conn")
            .field("urls", &self.urls)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

/// The `Authorization` of `c`'s credentials (fit's `fibrest.Authorization`): basic, of
/// `username` and the password in `password_env` (none when empty), or bearer, of the token in
/// `bearer_token_env`; `None` for none.
fn authorization(
    c: &LogConn,
    env: &dyn Fn(&str) -> Option<String>,
    errs: &mut Vec<String>,
) -> Option<String> {
    let mut secret = |field: &str, name: &str| match env(name) {
        Some(v) if v.contains(['\r', '\n', '\0']) => {
            errs.push(format!(
                "{field}: the environment variable {name} holds a line break or NUL"
            ));
            None
        }
        Some(v) if !v.is_empty() => Some(v),
        _ => {
            errs.push(format!(
                "{field}: the environment variable {name} is not set, or empty"
            ));
            None
        }
    };
    if !c.bearer_token_env.is_empty() {
        return secret("bearer_token_env", &c.bearer_token_env).map(|t| format!("Bearer {t}"));
    }
    if c.username.is_empty() {
        return None;
    }
    let pw = if c.password_env.is_empty() {
        String::new()
    } else {
        secret("password_env", &c.password_env)?
    };
    let mut b = String::from("Basic ");
    STANDARD.encode_to(format!("{}:{pw}", c.username).as_bytes(), &mut b);
    Some(b)
}

impl Conn {
    /// Reads the secrets and the TLS files (on the thread that loads the pipeline); nothing is
    /// sent until the first request. `headers` are sent with every request beside the
    /// credentials. Its client runs on `engine`, or on an engine of its own when none is given.
    ///
    /// # Errors
    ///
    /// A variable unset or empty, a TLS file that does not read or holds no certificate or key,
    /// no URLs: each named by its field.
    pub fn new(
        c: &LogConn,
        headers: Vec<(String, String)>,
        engine: Option<&Arc<Engine>>,
    ) -> Result<Conn, String> {
        Conn::with_env(c, headers, engine, &|name| std::env::var(name).ok())
    }

    /// [`new`](Conn::new), the secrets read by `env`: the tests', which cannot set the process's
    /// environment (Rust's `set_var` is `unsafe`, which akit forbids).
    ///
    /// # Errors
    ///
    /// As [`new`](Conn::new)'s.
    pub fn with_env(
        c: &LogConn,
        mut headers: Vec<(String, String)>,
        engine: Option<&Arc<Engine>>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Conn, String> {
        let mut errs = Vec::new();
        if let Some(a) = authorization(c, env, &mut errs) {
            headers.push(("Authorization".into(), a));
        }
        let tls = match tls(c) {
            Ok(t) => t,
            Err(e) => {
                errs.push(e);
                None
            }
        };
        if c.urls.is_empty() {
            errs.push("urls: no URLs".into());
        }
        if !errs.is_empty() {
            return Err(errs.join("; "));
        }
        let urls = c
            .urls
            .iter()
            .map(|u| {
                let rest = u.split_once("://").map_or(u.as_str(), |(_, r)| r);
                Url {
                    base: u.trim_end_matches('/').to_owned(),
                    host: rest.split('/').next().unwrap_or_default().to_owned(),
                }
            })
            .collect();
        Ok(Conn {
            urls,
            headers,
            server_name: c.server_name.clone(),
            timeout: c.timeout(),
            max_response: MAX_RESPONSE_BYTES,
            backoff: (BACKOFF_FIRST, BACKOFF_MOST),
            engine: engine.cloned(),
            state: Mutex::new(State {
                tls,
                ..State::default()
            }),
            cur: AtomicUsize::new(0),
        })
    }

    /// The connection with the backoff between tries from `first`, doubling, to `most`: the
    /// tests', which shorten it (fit's `fibrest.BackoffFirst` and `BackoffMost`).
    #[doc(hidden)]
    #[must_use]
    pub fn with_backoff(mut self, first: Duration, most: Duration) -> Conn {
        self.backoff = (first, most);
        self
    }

    /// The connection with answers of up to `n` bytes read, in place of [`MAX_RESPONSE_BYTES`]
    /// (fit's `fibrest.Params.MaxResponseBytes`: the embed transform's 64 MiB of vectors).
    #[must_use]
    pub fn with_max_response_bytes(mut self, n: usize) -> Conn {
        self.max_response = n;
        self
    }

    /// The connection with `tls` in place of what its params' files make (fit's
    /// `fibrest.Params.PinnedCert`: the embed transform pins llm.proxy's certificate). Before
    /// the first request.
    #[must_use]
    pub fn with_tls(self, tls: ClientConfig) -> Conn {
        lock(&self.state).tls = Some(tls);
        self
    }

    /// The index of the URL in use (the one that answered last).
    #[must_use]
    pub fn current(&self) -> usize {
        self.cur.load(Ordering::Relaxed)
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
                    .map_err(|e| format!("the sink's HTTP client's engine: {e}"))?;
                e.start()
                    .map_err(|e| format!("the sink's HTTP client's engine: {e}"))?;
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

    /// Sends `r` once and waits for its answer (fit's `fibrest.Client.Do`): to the URL that
    /// answered last, then to each other in turn while one fails to answer (a connection's
    /// error, a timeout, 502, 503 or 504). It returns the first answer, the last of those
    /// statuses when every URL gave one, or the last error. It waits on the caller's thread
    /// (never an I/O thread), and gives up once `ctx` is done, with [`Stopped`]'s error.
    ///
    /// # Errors
    ///
    /// Every URL failing to answer, or `ctx` done.
    pub fn send(&self, ctx: &Ctx, r: &Request) -> Result<Response, String> {
        if ctx.is_done() {
            return Err(Stopped.to_string());
        }
        let client = self.client()?;
        let n = self.urls.len();
        let start = self.cur.load(Ordering::Relaxed).checked_rem(n).unwrap_or(0);
        let mut last: Result<Response, String> = Err("no URL to send to".into());
        for i in 0..n {
            let k = start.saturating_add(i).checked_rem(n).unwrap_or(0);
            let Some(u) = self.urls.get(k) else { break };
            let res = self.one(ctx, &client, u, r);
            if ctx.is_done() {
                return Err(Stopped.to_string());
            }
            match res {
                Ok(resp) if !unavailable(resp.status) => {
                    self.cur.store(k, Ordering::Relaxed);
                    return Ok(resp);
                }
                Ok(resp) => last = Ok(resp),
                Err(e) => last = Err(format!("{}: {e}", u.host)),
            }
        }
        self.cur.store(
            start.saturating_add(1).checked_rem(n).unwrap_or(0),
            Ordering::Relaxed,
        );
        last
    }

    /// Sends `r`, and again, up to `attempts` times in all ([`DEFAULT_ATTEMPTS`] when 0), while
    /// it fails to be answered or is answered 408, 429 or 5xx, waiting a backoff between tries
    /// or what a `Retry-After` of seconds asks, at most the longest backoff (fit's
    /// `fibrest.DoRetry`). It returns the last answer, whatever its status, or the last error
    /// when none came.
    ///
    /// # Errors
    ///
    /// No answer to the last try, or `ctx` done.
    pub fn send_retry(&self, ctx: &Ctx, r: &Request, attempts: u32) -> Result<Response, String> {
        let attempts = if attempts == 0 {
            DEFAULT_ATTEMPTS
        } else {
            attempts
        };
        let (first, most) = self.backoff;
        let mut round: u32 = 0;
        loop {
            let res = self.send(ctx, r);
            if ctx.is_done() {
                return Err(Stopped.to_string());
            }
            let again = match &res {
                Err(_) => true,
                Ok(resp) => transient(resp.status),
            };
            round = round.saturating_add(1);
            if !again || round >= attempts {
                return res;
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
                return Err(Stopped.to_string());
            }
        }
    }

    /// One request to one URL.
    fn one(&self, ctx: &Ctx, client: &Client, u: &Url, r: &Request) -> Result<Response, String> {
        let url = format!("{}{}", u.base, r.path);
        let token = CancelToken::new();
        let mut req = ClientRequest::new(r.method.clone(), &url)
            .timeout(self.timeout)
            .cancel_with(&token);
        for (k, v) in self.headers.iter().chain(r.headers.iter()) {
            req = req.header(k, v);
        }
        req = req.body(r.body.clone());
        // Room for the outcome and the stop: neither sender ever waits.
        let (tx, rx) = mpsc::sync_channel(2);
        let (stop_tx, stop_token) = (tx.clone(), token.clone());
        // On the thread that stops the pipeline: cancels the request and wakes the wait.
        let hook = ctx.on_cancel(move || {
            stop_token.cancel();
            let _ = stop_tx.try_send(None);
        });
        // On the client's thread (or the canceller's): hands the outcome over.
        client.request(req, move |res| {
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
                content_type: resp
                    .headers
                    .get("Content-Type")
                    .unwrap_or_default()
                    .to_owned(),
                retry_after: resp
                    .headers
                    .get("Retry-After")
                    .unwrap_or_default()
                    .to_owned(),
                body: resp.body,
            }),
            Ok(Some(Err(e))) => Err(e.to_string()),
            Ok(None) => Err(Stopped.to_string()),
            Err(RecvTimeoutError::Disconnected) => {
                Err("the HTTP client dropped the request".into())
            }
            Err(RecvTimeoutError::Timeout) => {
                token.cancel();
                Err("timeout".into())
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
/// when the server asks for a certificate; `None` when `c` names no file. The check of the
/// server's certificate cannot be turned off.
fn tls(c: &LogConn) -> Result<Option<ClientConfig>, String> {
    if c.ca_file.is_empty() && c.cert_file.is_empty() {
        return Ok(None);
    }
    let read =
        |field: &str, path: &str| std::fs::read(path).map_err(|e| format!("{field}: {path}: {e}"));
    let roots = if c.ca_file.is_empty() {
        RootCerts::system().map_err(|e| format!("the system's CAs: {e}"))?
    } else {
        let pem = read("ca_file", &c.ca_file)?;
        let mut r = RootCerts::empty();
        if !matches!(r.add_pem(&pem), Ok(n) if n > 0) {
            return Err(format!("ca_file: {} holds no PEM certificate", c.ca_file));
        }
        r
    };
    let mut b = ClientConfig::builder().roots(roots);
    if !c.cert_file.is_empty() {
        let (cert, key) = (&c.cert_file, &c.key_file);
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
