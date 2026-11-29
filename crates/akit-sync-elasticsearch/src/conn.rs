//! The connection to the cluster (fit's `syncelastic.Conn`): its URLs, credentials and TLS, the
//! client, the URL in use, and what the cluster is.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use akio::Engine;
use akio::tls::{Certificate, ClientConfig, PrivateKey, RootCerts};
use akio_crypto::base64::STANDARD;
use akio_http::Method;
use akio_http::client::{
    CancelToken, Client, ClientError, ClientOptions, ClientRequest, RedirectPolicy,
};
use akit_config::sync::{ElasticsearchSink as SinkConf, ElasticsearchSource as SourceConf};
use akit_sync::{Ctx, Stopped};

/// The most bytes of an answer read: past it the request fails (fit's
/// `DefaultMaxResponseBytes`, 64 MiB).
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 64 << 20;

/// How long past the request's own timeout the waiting thread gives up on an answer the client
/// never hands over.
const GRACE: Duration = Duration::from_secs(5);

/// A connector's params for reaching the cluster (fit's `ConnParams`): its URLs, credentials and
/// TLS. The sink and the source (I176) both give them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnParams {
    /// The cluster's endpoints, checked by akit-config, without a trailing `/`.
    pub urls: Vec<String>,
    /// The user for basic authentication, with `password_env`.
    pub username: String,
    /// The variable holding the password.
    pub password_env: String,
    /// The variable holding an API key.
    pub api_key_env: String,
    /// The CA's PEM file, in place of the system's roots.
    pub ca_file: String,
    /// A client certificate's PEM file.
    pub cert_file: String,
    /// Its key's PEM file.
    pub key_file: String,
    /// The name the cluster's certificate must have, and the SNI sent.
    pub server_name: String,
    /// One request's timeout, from connecting to the end of its answer.
    pub timeout: Duration,
}

impl ConnParams {
    /// The sink's connection params.
    #[must_use]
    pub fn of_sink(c: &SinkConf) -> ConnParams {
        ConnParams {
            urls: c.urls.clone(),
            username: c.username.clone(),
            password_env: c.password_env.clone(),
            api_key_env: c.api_key_env.clone(),
            ca_file: c.ca_file.clone(),
            cert_file: c.cert_file.clone(),
            key_file: c.key_file.clone(),
            server_name: c.server_name.clone(),
            timeout: c.timeout(),
        }
    }

    /// The source's connection params.
    #[must_use]
    pub fn of_source(c: &SourceConf) -> ConnParams {
        ConnParams {
            urls: c.urls.clone(),
            username: c.username.clone(),
            password_env: c.password_env.clone(),
            api_key_env: c.api_key_env.clone(),
            ca_file: c.ca_file.clone(),
            cert_file: c.cert_file.clone(),
            key_file: c.key_file.clone(),
            server_name: c.server_name.clone(),
            timeout: c.timeout(),
        }
    }
}

/// What the cluster's root endpoint says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// `elasticsearch` or `opensearch`.
    pub distribution: String,
    /// The cluster's version, as `8.15.0`.
    pub version: String,
}

impl Info {
    /// Whether the cluster is OpenSearch.
    #[must_use]
    pub fn open_search(&self) -> bool {
        self.distribution == "opensearch"
    }
}

/// A request's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// The status.
    pub status: u16,
    /// The body, whole (at most [`DEFAULT_MAX_RESPONSE_BYTES`]).
    pub body: Vec<u8>,
}

/// One of the cluster's URLs.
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
    info: Option<Info>,
}

/// A connection to the cluster: the client, the URL in use and what the cluster is. Shared by the
/// threads that write at once.
pub struct Conn {
    urls: Vec<Url>,
    auth: Option<String>,
    server_name: String,
    timeout: Duration,
    engine: Option<Arc<Engine>>,
    state: Mutex<State>,
    cur: AtomicUsize,
}

impl std::fmt::Debug for Conn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Conn")
            .field("urls", &self.urls)
            .field("auth", &self.auth.as_ref().map(|_| "..."))
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The start of an answer's body, for an error.
pub(crate) fn clip(b: &[u8]) -> String {
    const N: usize = 300;
    match b.get(..N) {
        Some(head) if b.len() > N => format!("{}...", String::from_utf8_lossy(head)),
        _ => String::from_utf8_lossy(b).into_owned(),
    }
}

/// A request's failure: what went wrong, and whether it was an answer past
/// [`DEFAULT_MAX_RESPONSE_BYTES`] (fit's `fibhttp.ErrResponseBodyTooLarge`).
#[derive(Debug, Clone)]
pub(crate) struct Fail {
    pub(crate) msg: String,
    pub(crate) too_large: bool,
}

impl Fail {
    fn of(msg: String) -> Fail {
        Fail {
            msg,
            too_large: false,
        }
    }
}

/// Whether a node's answer sends the request on to the next URL.
fn unavailable(status: u16) -> bool {
    matches!(status, 502..=504)
}

impl Conn {
    /// Reads the secrets and the TLS files (on the thread that loads the pipeline); nothing is
    /// sent until the first request. Its client runs on `engine`, or on an engine of its own when
    /// none is given.
    ///
    /// # Errors
    ///
    /// A secret's variable unset or empty, a TLS file that does not read or holds no
    /// certificate or key: each named by its field.
    pub fn new(p: &ConnParams, engine: Option<&Arc<Engine>>) -> Result<Conn, String> {
        Conn::with_env(p, engine, &|name| std::env::var(name).ok())
    }

    /// [`new`](Conn::new), the secrets read by `env`: the tests', which cannot set the
    /// process's environment (Rust's `set_var` is `unsafe`, which akit forbids).
    pub(crate) fn with_env(
        p: &ConnParams,
        engine: Option<&Arc<Engine>>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Conn, String> {
        let mut errs = Vec::new();
        let secret = |field: &str, name: &str, errs: &mut Vec<String>| -> String {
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
        let auth = if !p.api_key_env.is_empty() {
            Some(format!(
                "ApiKey {}",
                secret("api_key_env", &p.api_key_env, &mut errs)
            ))
        } else if !p.username.is_empty() {
            let pw = secret("password_env", &p.password_env, &mut errs);
            let mut b = String::from("Basic ");
            STANDARD.encode_to(format!("{}:{pw}", p.username).as_bytes(), &mut b);
            Some(b)
        } else {
            None
        };
        let tls = match tls(p) {
            Ok(t) => t,
            Err(e) => {
                errs.push(e);
                None
            }
        };
        if !errs.is_empty() {
            return Err(errs.join("; "));
        }
        let urls = p
            .urls
            .iter()
            .map(|u| {
                let rest = u.split_once("://").map_or(u.as_str(), |(_, r)| r);
                Url {
                    base: u.clone(),
                    host: rest.split('/').next().unwrap_or_default().to_owned(),
                }
            })
            .collect::<Vec<_>>();
        if urls.is_empty() {
            return Err("urls: no URLs".into());
        }
        Ok(Conn {
            urls,
            auth,
            server_name: p.server_name.clone(),
            timeout: if p.timeout.is_zero() {
                akit_config::sync::DEFAULT_ES_TIMEOUT
            } else {
                p.timeout
            },
            engine: engine.cloned(),
            state: Mutex::new(State {
                tls,
                ..State::default()
            }),
            cur: AtomicUsize::new(0),
        })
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
                    .map_err(|e| format!("the elasticsearch client's engine: {e}"))?;
                e.start()
                    .map_err(|e| format!("the elasticsearch client's engine: {e}"))?;
                let e = Arc::new(e);
                g.own = Some(Arc::clone(&e));
                e
            }
        };
        let mut opts = ClientOptions::default();
        opts.max_body_bytes = DEFAULT_MAX_RESPONSE_BYTES;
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

    /// Sends a request to the cluster: to the URL that answered last, then to each other in
    /// turn while one fails to answer (a connection's error, a timeout, 502, 503 or 504). It
    /// returns the first answer, or the last error, or the last of those statuses when every URL
    /// gave one. It waits for the answer, on the caller's thread (never an I/O thread), and
    /// gives up once `ctx` is done, with [`Stopped`]'s error.
    ///
    /// # Errors
    ///
    /// Every URL failed to answer (the last one's host and error), or `ctx` is done.
    pub fn send(
        &self,
        ctx: &Ctx,
        method: Method,
        path: &str,
        query: &str,
        body: &[u8],
        content_type: &str,
    ) -> Result<Response, String> {
        self.request(ctx, None, method, path, query, body, content_type)
            .map_err(|f| f.msg)
    }

    /// [`send`](Conn::send), its error telling an answer past [`DEFAULT_MAX_RESPONSE_BYTES`]
    /// from the others (the source's searches ask again for fewer documents).
    /// `limit`, when given and shorter, bounds each try in place of `timeout`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn request(
        &self,
        ctx: &Ctx,
        limit: Option<Duration>,
        method: Method,
        path: &str,
        query: &str,
        body: &[u8],
        content_type: &str,
    ) -> Result<Response, Fail> {
        if ctx.is_done() {
            return Err(Fail::of(Stopped.to_string()));
        }
        let client = self.client().map_err(Fail::of)?;
        let n = self.urls.len();
        let start = self.cur.load(Ordering::Relaxed).checked_rem(n).unwrap_or(0);
        let mut last: Option<Response> = None;
        let mut last_err = Fail::of(String::new());
        for i in 0..n {
            let k = start.saturating_add(i).checked_rem(n).unwrap_or(0);
            let Some(u) = self.urls.get(k) else { break };
            let res = self.one(
                ctx,
                limit,
                &client,
                u,
                method.clone(),
                path,
                query,
                body,
                content_type,
            );
            if ctx.is_done() {
                return Err(Fail::of(Stopped.to_string()));
            }
            match res {
                Ok(r) if !unavailable(r.status) => {
                    self.cur.store(k, Ordering::Relaxed);
                    return Ok(r);
                }
                Ok(r) => last = Some(r),
                Err(e) => {
                    last = None;
                    last_err = Fail {
                        msg: format!("{}: {}", u.host, e.msg),
                        too_large: e.too_large,
                    };
                }
            }
        }
        self.cur.store(
            start.saturating_add(1).checked_rem(n).unwrap_or(0),
            Ordering::Relaxed,
        );
        last.ok_or(last_err)
    }

    #[allow(clippy::too_many_arguments)]
    fn one(
        &self,
        ctx: &Ctx,
        limit: Option<Duration>,
        client: &Client,
        u: &Url,
        method: Method,
        path: &str,
        query: &str,
        body: &[u8],
        content_type: &str,
    ) -> Result<Response, Fail> {
        let timeout = limit.map_or(self.timeout, |l| l.min(self.timeout));
        let mut url = format!("{}{path}", u.base);
        if !query.is_empty() {
            url.push('?');
            url.push_str(query);
        }
        let token = CancelToken::new();
        let mut r = ClientRequest::new(method, &url)
            .timeout(timeout)
            .cancel_with(&token)
            .header("Accept", "application/json");
        if !content_type.is_empty() {
            r = r.header("Content-Type", content_type);
        }
        if let Some(a) = &self.auth {
            r = r.header("Authorization", a);
        }
        if !body.is_empty() {
            r = r.body(body.to_vec());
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
        client.request(r, move |res| {
            let _ = tx.try_send(Some(res));
        });
        let got = rx.recv_timeout(timeout.saturating_add(GRACE));
        if let Some(k) = hook {
            ctx.forget(k);
        }
        if ctx.is_done() {
            token.cancel();
            return Err(Fail::of(Stopped.to_string()));
        }
        match got {
            Ok(Some(Ok(resp))) => Ok(Response {
                status: resp.status,
                body: resp.body,
            }),
            Ok(Some(Err(e))) => Err(Fail {
                msg: e.to_string(),
                too_large: matches!(e, ClientError::TooLarge(_)),
            }),
            Ok(None) => Err(Fail::of(Stopped.to_string())),
            Err(RecvTimeoutError::Disconnected) => {
                Err(Fail::of("the HTTP client dropped the request".into()))
            }
            Err(RecvTimeoutError::Timeout) => {
                token.cancel();
                Err(Fail::of("timeout".into()))
            }
        }
    }

    /// What the cluster is: asked of its root endpoint once, and again after a failure.
    ///
    /// # Errors
    ///
    /// As [`test`](Conn::test).
    pub fn info(&self, ctx: &Ctx) -> Result<Info, String> {
        if let Some(i) = &lock(&self.state).info {
            return Ok(i.clone());
        }
        self.root(ctx)
    }

    /// Asks the root endpoint again, whatever was asked before: the cluster answers, the
    /// credentials are taken, and it is Elasticsearch or OpenSearch (fit's `Conn.Test`, for the
    /// connection tests to come, fit's I188b).
    ///
    /// # Errors
    ///
    /// The cluster does not answer, answers other than 200 or with what is not a cluster's
    /// root, or is OpenSearch given an API key.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        self.root(ctx).map(|_| ())
    }

    fn root(&self, ctx: &Ctx) -> Result<Info, String> {
        let resp = self.send(ctx, Method::Get, "/", "", &[], "")?;
        let api_key = self.auth.as_ref().is_some_and(|a| a.starts_with("ApiKey "));
        if resp.status != 200 {
            let hint = if resp.status == 401 && api_key {
                " (an OpenSearch cluster, which has no API keys, answers so to one)"
            } else {
                ""
            };
            return Err(format!(
                "the root endpoint answered {}{hint}: {}",
                resp.status,
                clip(&resp.body)
            ));
        }
        let not = || {
            format!(
                "the root endpoint's answer is not Elasticsearch's or OpenSearch's: {}",
                clip(&resp.body)
            )
        };
        let doc = std::str::from_utf8(&resp.body)
            .ok()
            .and_then(|s| akit_config::value::parse(s).ok())
            .ok_or_else(not)?;
        let version = doc.get("version");
        let text = |k: &str| match version.and_then(|v| v.get(k)) {
            Some(akit_config::value::Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        let number = text("number");
        if number.is_empty() {
            return Err(not());
        }
        let info = Info {
            distribution: if text("distribution") == "opensearch" {
                "opensearch".into()
            } else {
                "elasticsearch".into()
            },
            version: number,
        };
        if info.open_search() && api_key {
            return Err("OpenSearch has no API keys: use username and password_env".into());
        }
        lock(&self.state).info = Some(info.clone());
        Ok(info)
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
/// when the cluster asks for a certificate; `None` when `p` names no file. The check of the
/// cluster's certificate cannot be turned off.
fn tls(p: &ConnParams) -> Result<Option<ClientConfig>, String> {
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
