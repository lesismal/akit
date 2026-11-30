//! The sink's connection to the servers' HTTP ports (fit's `sync/internal/fibrest`, as the
//! doris sink uses it): its URLs tried in turn, basic authentication, TLS, `properties` sent with
//! every request, redirects followed with the credentials (never from https to http), and tries
//! again with a backoff on 408, 429, 5xx and failures to answer.
//!
//! akio's client drops `Authorization` on a redirect to another origin, as browsers do, while
//! a frontend's Stream Load redirect to a backend must carry it (curl's `--location-trusted`):
//! the redirects are followed here, as fit's `fibrest` follows them, not by the client.
//!
//! A request with `Expect: 100-continue` (a Stream Load) sends its head alone and holds the
//! body for the server's `100 Continue`, at most [`EXPECT_CONTINUE_TIMEOUT`] (akio's A332, as
//! fit's `fibrest` waits): a frontend's redirect comes back before the body was sent, which then
//! goes once, to the backend.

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
use akit_config::sync::DorisSink as Conf;
use akit_sync::{Ctx, Stopped};

/// The most bytes of an answer read: past it the request fails (fit's
/// `fibrest.DefaultMaxResponseBytes`, 16 MiB).
pub const MAX_RESPONSE_BYTES: usize = 16 << 20;

/// The most redirects a request follows (fit's `fibrest.MaxRedirects`).
pub const MAX_REDIRECTS: usize = 3;

/// How many times a load is sent in all while it fails to be answered or is answered 408, 429
/// or 5xx (fit's `fibrest.DefaultAttempts`).
pub const ATTEMPTS: usize = 5;

/// How long a request with `Expect: 100-continue` holds its body for the server's
/// `100 Continue` before sending it anyway (fit's `fibrest`, Go's `ExpectContinueTimeout`: 1s).
pub(crate) const EXPECT_CONTINUE_TIMEOUT: Duration = Duration::from_secs(1);

/// How long past the request's own timeout the waiting thread gives up on an answer the client
/// never hands over.
const GRACE: Duration = Duration::from_secs(5);

/// An answer.
#[derive(Debug, Clone, Default)]
pub struct Response {
    /// The HTTP status.
    pub status: u16,
    /// The body, up to [`MAX_RESPONSE_BYTES`].
    pub body: Vec<u8>,
    /// What a 429's or 503's `Retry-After` of seconds asks.
    pub retry_after: Option<Duration>,
    /// `Location`, of a redirect.
    pub location: String,
    /// The host that answered, after any redirect.
    pub host: String,
}

/// A request to the servers.
#[derive(Debug, Clone)]
pub struct Request {
    /// The method.
    pub method: Method,
    /// Put after the base URL's path.
    pub path: String,
    /// Sent beside the connection's own (the credentials and `properties`).
    pub headers: Vec<(String, String)>,
    /// The body; none when empty.
    pub body: Vec<u8>,
    /// How many redirects to follow, at most [`MAX_REDIRECTS`]; 0 returns the redirect.
    pub redirects: usize,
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

/// Whether an answer of `status` may pass when the request is sent again: 408, 429 and 5xx
/// (fit's `fibrest.Transient`).
#[must_use]
pub fn transient(status: u16) -> bool {
    status == 408 || status == 429 || status >= 500
}

/// Whether a node's answer sends the request on to the next URL.
fn unavailable(status: u16) -> bool {
    matches!(status, 502..=504)
}

/// One of the servers' URLs: its scheme, its host (and port) and its path, without a trailing
/// `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Url {
    pub(crate) scheme: String,
    pub(crate) host: String,
    pub(crate) path: String,
}

impl Url {
    /// Splits an `http` or `https` URL; `None` for anything else.
    pub(crate) fn parse(s: &str) -> Option<Url> {
        let (scheme, rest) = s.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        let (host, path) = match rest.find(['/', '?']) {
            Some(i) => (rest.get(..i)?, rest.get(i..)?),
            None => (rest, ""),
        };
        if host.is_empty() || host.contains(['@', ' ']) {
            return None;
        }
        let path = if path.starts_with('?') {
            format!("/{path}")
        } else {
            path.to_owned()
        };
        Some(Url {
            scheme,
            host: host.to_owned(),
            path,
        })
    }

    fn text(&self) -> String {
        format!("{}://{}{}", self.scheme, self.host, self.path)
    }

    /// The URL a redirect's `Location` names from this one (Go's `url.Parse` of it, resolved):
    /// absolute, scheme-relative, or a path on this host.
    pub(crate) fn resolve(&self, loc: &str) -> Option<Url> {
        if let Some((scheme, rest)) = loc.split_once("://") {
            return Url::parse(&format!("{scheme}://{}", without_user(rest)));
        }
        if let Some(rest) = loc.strip_prefix("//") {
            return Url::parse(&format!("{}://{}", self.scheme, without_user(rest)));
        }
        if loc.starts_with('/') {
            return Some(Url {
                path: loc.to_owned(),
                ..self.clone()
            });
        }
        if loc.is_empty() {
            return None;
        }
        // A path relative to this one's directory.
        let path = self.path.split('?').next().unwrap_or_default();
        let dir = path
            .rfind('/')
            .map_or("", |i| path.get(..=i).unwrap_or("/"));
        let dir = if dir.is_empty() { "/" } else { dir };
        Some(Url {
            path: format!("{dir}{loc}"),
            ..self.clone()
        })
    }
}

/// An authority and path without the user information a redirect's `Location` may carry: a
/// Doris frontend's names the user (`http://root:@be:8040/...`), which the request's own
/// `Authorization` stands for, as Go's client sends it.
fn without_user(rest: &str) -> &str {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    match rest.get(..end).and_then(|auth| auth.rfind('@')) {
        Some(at) => rest.get(at.saturating_add(1)..).unwrap_or(rest),
        None => rest,
    }
}

#[derive(Default)]
struct State {
    client: Option<Client>,
    tls: Option<ClientConfig>,
    own: Option<Arc<Engine>>,
}

/// The connection: the client and the URL in use, shared by the threads that write at once.
pub struct Conn {
    urls: Vec<Url>,
    /// The credentials and `properties`, sent with every request.
    headers: Vec<(String, String)>,
    server_name: String,
    timeout: Duration,
    engine: Option<Arc<Engine>>,
    state: Mutex<State>,
    cur: AtomicUsize,
    /// The backoff between tries: doubling from the first to the most (fit's `BackoffFirst`
    /// and `BackoffMost`, 200ms and 30s); the tests shorten them.
    backoff: Mutex<(Duration, Duration)>,
}

impl fmt::Debug for Conn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conn")
            .field("urls", &self.urls)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Conn {
    /// Reads the password and the TLS files (on the thread that loads the pipeline); nothing is
    /// sent until the first request. The password is read by `env`.
    pub(crate) fn with_env(
        p: &Conf,
        engine: Option<&Arc<Engine>>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Conn, String> {
        let mut errs = Vec::new();
        let mut password = String::new();
        if !p.password_env.is_empty() {
            match env(&p.password_env) {
                Some(v) if v.contains(['\r', '\n', '\0']) => errs.push(format!(
                    "password_env: the environment variable {} holds a line break or NUL",
                    p.password_env
                )),
                Some(v) if !v.is_empty() => password = v,
                _ => errs.push(format!(
                    "password_env: the environment variable {} is not set, or empty",
                    p.password_env
                )),
            }
        }
        let mut headers: Vec<(String, String)> = p
            .properties
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut auth = String::from("Basic ");
        STANDARD.encode_to(format!("{}:{password}", p.username).as_bytes(), &mut auth);
        headers.push(("Authorization".into(), auth));
        let tls = match tls(p) {
            Ok(t) => t,
            Err(e) => {
                errs.push(e);
                None
            }
        };
        let mut urls = Vec::new();
        for u in &p.urls {
            match Url::parse(u.trim_end_matches('/')) {
                Some(u) => urls.push(u),
                None => errs.push(format!("urls: {u:?} is not an http or https URL")),
            }
        }
        if urls.is_empty() && errs.is_empty() {
            errs.push("urls: no URLs".into());
        }
        if !errs.is_empty() {
            return Err(errs.join("; "));
        }
        Ok(Conn {
            urls,
            headers,
            server_name: p.server_name.clone(),
            timeout: p.timeout(),
            engine: engine.cloned(),
            state: Mutex::new(State {
                tls,
                ..State::default()
            }),
            cur: AtomicUsize::new(0),
            backoff: Mutex::new((Duration::from_millis(200), Duration::from_secs(30))),
        })
    }

    /// Sets the backoff between tries: doubling from `first` up to `most` (200ms and 30s by
    /// default, as fit's).
    pub fn set_backoff(&self, first: Duration, most: Duration) {
        *lock(&self.backoff) = (first, most);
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
                    .map_err(|e| format!("the doris client's engine: {e}"))?;
                e.start()
                    .map_err(|e| format!("the doris client's engine: {e}"))?;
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
        // Only requests with `Expect: 100-continue` wait (A332).
        opts.expect_continue_timeout = Some(EXPECT_CONTINUE_TIMEOUT);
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

    /// Sends `r` once and waits for its answer, on the caller's thread (never an I/O thread):
    /// to the URL that answered last, then to each other in turn while one fails to answer (a
    /// connection's error, a timeout, 502, 503 or 504). It returns the first answer, the last
    /// of those statuses when every URL gave one, or the last error (fit's `Client.Do`).
    ///
    /// # Errors
    ///
    /// Every URL failing to answer, a redirect it cannot follow, or `ctx` done ([`Stopped`]'s
    /// error).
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
            let Some(base) = self.urls.get(k) else { break };
            let mut u = base.clone();
            u.path.push_str(&r.path);
            let res = self.follow(ctx, &client, u, r);
            if ctx.is_done() {
                return Err(Stopped.to_string());
            }
            match res {
                Ok(resp) if !unavailable(resp.status) => {
                    self.cur.store(k, Ordering::Relaxed);
                    return Ok(resp);
                }
                Ok(resp) => last = Ok(resp),
                Err(e) => last = Err(format!("{}: {e}", base.host)),
            }
        }
        self.cur.store(
            start.saturating_add(1).checked_rem(n).unwrap_or(0),
            Ordering::Relaxed,
        );
        last
    }

    /// Sends `r` to `u`, and to each redirect's `Location` while `r` allows (fit's `follow`).
    fn follow(
        &self,
        ctx: &Ctx,
        client: &Client,
        mut u: Url,
        r: &Request,
    ) -> Result<Response, String> {
        let mut hop = 0usize;
        loop {
            let mut resp = self.one(ctx, client, &u, r)?;
            resp.host.clone_from(&u.host);
            if !matches!(resp.status, 301 | 302 | 303 | 307 | 308)
                || hop >= r.redirects.min(MAX_REDIRECTS)
            {
                return Ok(resp);
            }
            let loc = resp.location.clone();
            let Some(next) = u.resolve(&loc) else {
                return Err(format!("a redirect to {loc:?}, not an http or https URL"));
            };
            if u.scheme == "https" && next.scheme == "http" {
                return Err(format!(
                    "a redirect from https to {loc:?}, which would send the credentials and the body in the clear: name that server's own URL in urls to send to it over http"
                ));
            }
            u = next;
            hop = hop.saturating_add(1);
        }
    }

    /// One request to one URL.
    fn one(&self, ctx: &Ctx, client: &Client, u: &Url, r: &Request) -> Result<Response, String> {
        let token = CancelToken::new();
        let mut req = ClientRequest::new(r.method.clone(), &u.text())
            .timeout(self.timeout)
            .cancel_with(&token);
        for (k, v) in self.headers.iter().chain(&r.headers) {
            req = req.header(k, v);
        }
        if !r.body.is_empty() {
            req = req.body(r.body.clone());
        }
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
            Ok(Some(Ok(resp))) => {
                let retry_after = resp
                    .headers
                    .get("Retry-After")
                    .and_then(|v| v.trim().parse::<u64>().ok())
                    .map(Duration::from_secs);
                Ok(Response {
                    status: resp.status,
                    location: resp.headers.get("Location").unwrap_or_default().to_owned(),
                    retry_after,
                    body: resp.body,
                    host: String::new(),
                })
            }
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

    /// Sends `r`, and again, up to `attempts` times in all, while it fails to be answered or is
    /// answered 408, 429 or 5xx, waiting a backoff between tries, or what a `Retry-After` asks,
    /// up to the most (fit's `Client.DoRetry`). It returns the last answer, whatever its
    /// status, or the last error when none came.
    ///
    /// # Errors
    ///
    /// The last try's failure to be answered, or `ctx` done.
    pub fn send_retry(&self, ctx: &Ctx, r: &Request, attempts: usize) -> Result<Response, String> {
        let attempts = attempts.max(1);
        let (first, most) = *lock(&self.backoff);
        let mut round = 0usize;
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
            let shift = u32::try_from(round.saturating_sub(1).min(20)).unwrap_or(20);
            let mut wait = first.saturating_mul(1u32 << shift).min(most);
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
fn tls(p: &Conf) -> Result<Option<ClientConfig>, String> {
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
