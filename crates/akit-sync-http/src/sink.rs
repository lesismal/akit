//! The sink `http` (fit's `httpsync.Sink`): batches posted as NDJSON or a JSON array (or a
//! codec's format) through akio's asynchronous HTTP client, with the config's headers and
//! authentication and an idempotency key made from the request's records and its body.

use std::fmt;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use akio::Engine;
use akio::tls::{Certificate, ClientConfig, PrivateKey, RootCerts};
use akio_crypto::base64::STANDARD;
use akio_crypto::hash::Sha256;
use akio_http::Method;
use akio_http::client::{CancelToken, Client, ClientOptions, ClientRequest, RedirectPolicy};
use akit_config::sync::{HttpForm, HttpFormat, HttpMethod, HttpSink as Params, JsonForm};
use akit_sync::{Codec, Ctx, JsonCodec, Record, Registry, Sink, Stopped, WriteError};

/// The most bytes of an answer read (fit's `maxResponseBytes`, 1 MiB).
pub const MAX_RESPONSE_BYTES: usize = 1 << 20;

/// How long past the request's own timeout the waiting thread gives up on an answer the client
/// never hands over.
const GRACE: Duration = Duration::from_secs(5);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The start of an answer's body, for an error (fit's `clip`: 300 bytes).
pub(crate) fn clip(b: &[u8]) -> String {
    const N: usize = 300;
    match b.get(..N) {
        Some(head) if b.len() > N => format!("{}...", String::from_utf8_lossy(head)),
        _ => String::from_utf8_lossy(b).into_owned(),
    }
}

/// `name` as Go's `textproto.CanonicalMIMEHeaderKey` writes it (`x-tenant` as `X-Tenant`), as
/// fit's `http.Header.Set` sends it.
pub(crate) fn canonical(name: &str) -> String {
    let mut up = true;
    name.chars()
        .map(|c| {
            let o = if up {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            };
            up = c == '-';
            o
        })
        .collect()
}

/// The idempotency key a request of `recs` with `body` carries (fit's `IdempotencyKey`): 32 hex
/// digits of a SHA-256 of each record's origin ([`Record::append_origin`]), or its position when
/// it has none, length first, then the body's, so that a request sent again carries the same,
/// two of the same body at different positions differ, and an origin keeps the key where a
/// source's position does not; and last the lineage of the pipeline's checkpoint
/// ([`Record::lineage`]), so that the records a new job from the source's start reads again are
/// sent with new keys. A checkpoint saved before lineages has none, and its keys stay as they
/// were.
#[must_use]
pub fn idempotency_key<R: AsRef<Record>>(recs: &[R], body: &[u8]) -> String {
    let mut h = Sha256::new();
    let mut o = Vec::with_capacity(96);
    let len = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    for r in recs {
        let r = r.as_ref();
        o.clear();
        r.append_origin(&mut o);
        if o.is_empty() {
            let p = r.position.as_deref().unwrap_or_default().as_bytes();
            h.update(&len(p.len()).to_be_bytes());
            h.update(p);
        } else {
            h.update(&(1u64 << 63 | len(o.len())).to_be_bytes());
            h.update(&o);
        }
    }
    h.update(&len(body.len()).to_be_bytes());
    h.update(body);
    if let Some(l) = recs.first().and_then(|r| r.as_ref().lineage()) {
        h.update(l.as_bytes());
    }
    h.finalize()
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A request's failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failed {
    pub(crate) error: String,
    /// Sending it again cannot cure it.
    pub(crate) permanent: bool,
}

#[derive(Default)]
struct State {
    client: Option<Client>,
    tls: Option<ClientConfig>,
    own: Option<Arc<Engine>>,
}

/// The sink `http`.
pub struct HttpSink {
    url: String,
    host: String,
    method: Method,
    form_json: bool,
    codec: Option<Arc<dyn Codec>>,
    json: JsonCodec,
    content_type: String,
    headers: Vec<(String, String)>,
    auth: Option<String>,
    idem: String,
    server_name: String,
    timeout: Duration,
    max_request_bytes: usize,
    engine: Option<Arc<Engine>>,
    state: Mutex<State>,
}

impl fmt::Debug for HttpSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpSink")
            .field("url", &self.url)
            .field("auth", &self.auth.as_ref().map(|_| "..."))
            .finish_non_exhaustive()
    }
}

impl HttpSink {
    /// Reads the secrets and the TLS files (on the thread that loads the pipeline); nothing is
    /// sent until the first write. Its client runs on the registry's engine, or on an engine of
    /// its own when it has none.
    ///
    /// # Errors
    ///
    /// A variable unset or empty, a secret holding a line break, a TLS file that does not read
    /// or holds no certificate or key, a codec that does not load: each named by its field.
    pub fn new(p: &Params, reg: &Registry) -> Result<HttpSink, String> {
        HttpSink::with_env(p, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](HttpSink::new), the secrets read by `env`: the tests', which cannot set the
    /// process's environment (Rust's `set_var` is `unsafe`, which akit forbids).
    pub(crate) fn with_env(
        p: &Params,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<HttpSink, String> {
        let mut errs = Vec::new();
        let mut secret = |field: &str, name: &str| match env(name) {
            Some(v) if !v.is_empty() => v,
            _ => {
                errs.push(format!(
                    "{field}: the environment variable {name} is not set, or empty"
                ));
                String::new()
            }
        };
        let auth = if !p.bearer_token_env.is_empty() {
            Some(format!(
                "Bearer {}",
                secret("bearer_token_env", &p.bearer_token_env)
            ))
        } else if !p.username.is_empty() {
            let pw = secret("password_env", &p.password_env);
            let mut b = String::from("Basic ");
            STANDARD.encode_to(format!("{}:{pw}", p.username).as_bytes(), &mut b);
            Some(b)
        } else {
            None
        };
        if auth
            .as_ref()
            .is_some_and(|a| a.contains(['\r', '\n', '\0']))
        {
            errs.push("bearer_token_env: the token holds a line break or NUL".into());
        }
        let codec = match &p.codec {
            Some(c) => match reg.codec_of(Some(c)) {
                Ok(c) => Some(c),
                Err(e) => {
                    errs.push(format!("codec: {e}"));
                    None
                }
            },
            None => None,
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
        let rest = p.url.split_once("://").map_or(p.url.as_str(), |(_, r)| r);
        let host = rest.split(['/', '?']).next().unwrap_or_default().to_owned();
        Ok(HttpSink {
            url: p.url.clone(),
            host,
            method: match p.method {
                HttpMethod::Post => Method::Post,
                HttpMethod::Put => Method::Put,
            },
            form_json: p.codec.is_none() && p.format == HttpFormat::Json,
            codec,
            json: JsonCodec::new(match p.form {
                HttpForm::Plain => JsonForm::Plain,
                HttpForm::Record => JsonForm::Record,
            }),
            content_type: p.content_type().to_owned(),
            headers: p
                .headers
                .iter()
                .map(|(k, v)| (canonical(k), v.clone()))
                .collect(),
            auth,
            idem: p.idempotency_header().to_owned(),
            server_name: p.server_name.clone(),
            timeout: p.timeout(),
            max_request_bytes: usize::try_from(p.max_request_bytes()).unwrap_or(usize::MAX),
            engine: reg.engine_ref().cloned(),
            state: Mutex::new(State {
                tls,
                ..State::default()
            }),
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
                    .map_err(|e| format!("the http sink's engine: {e}"))?;
                e.start()
                    .map_err(|e| format!("the http sink's engine: {e}"))?;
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

    /// Sends one request and waits for its answer, on the caller's thread (never an I/O
    /// thread), giving up once `ctx` is done: its status and the start of its body.
    fn exchange(&self, ctx: &Ctx, r: ClientRequest) -> Result<(u16, Vec<u8>), String> {
        if ctx.is_done() {
            return Err(Stopped.to_string());
        }
        let client = self.client()?;
        let token = CancelToken::new();
        let r = r.timeout(self.timeout).cancel_with(&token);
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
        let got = rx.recv_timeout(self.timeout.saturating_add(GRACE));
        if let Some(k) = hook {
            ctx.forget(k);
        }
        if ctx.is_done() {
            token.cancel();
            return Err(Stopped.to_string());
        }
        match got {
            Ok(Some(Ok(resp))) => Ok((resp.status, resp.body)),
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

    /// The request's header fields, the body's and the idempotency key aside.
    fn request(&self, method: Method) -> ClientRequest {
        let mut r = ClientRequest::new(method, &self.url);
        for (k, v) in &self.headers {
            r = r.header(k, v);
        }
        if let Some(a) = &self.auth {
            r = r.header("Authorization", a);
        }
        r
    }

    /// Sends one request of `recs` with `body` (fit's `send`): a 2xx acknowledges them; a 5xx,
    /// 408, 429, a timeout or a connection's error is sent again by the pipeline's retry; any
    /// other answer fails them for good, a 3xx among them since the client does not follow
    /// redirects.
    pub(crate) fn send(
        &self,
        ctx: &Ctx,
        recs: &[Arc<Record>],
        body: Vec<u8>,
    ) -> Result<(), Failed> {
        let key = idempotency_key(recs, &body);
        let r = self
            .request(self.method.clone())
            .header("Content-Type", &self.content_type)
            .header(&self.idem, &key)
            .body(body);
        let (status, b) = self.exchange(ctx, r).map_err(|error| Failed {
            error,
            permanent: false,
        })?;
        let error = format!("{} answered {status}: {}", self.host, clip(&b));
        match status {
            200..=299 => Ok(()),
            408 | 429 | 500.. => Err(Failed {
                error,
                permanent: false,
            }),
            _ => Err(Failed {
                error,
                permanent: true,
            }),
        }
    }

    /// Appends one record as the body has it.
    fn encode(&self, b: &mut Vec<u8>, r: &Arc<Record>) -> Result<(), String> {
        let recs = std::slice::from_ref(r);
        match &self.codec {
            Some(c) => c.encode(b, recs),
            None => self.json.encode(b, recs),
        }
    }

    /// Sends the URL a `HEAD` request, with the sink's headers and credentials and no body,
    /// which by HTTP's rules changes nothing and which no receiver takes as a batch (fit's
    /// `Test`, I188b's). It passes when the endpoint answers 2xx, or 4xx other than 401, 403
    /// and 407: an ingest endpoint routing only its method may answer `HEAD` 404 or 405, which
    /// still says that the host, its TLS and the path's server are there. A redirect fails it,
    /// as it fails a write; so do 5xx and a connection's or TLS's error.
    ///
    /// # Errors
    ///
    /// What the endpoint answered, or why it did not.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let (status, _) = self.exchange(ctx, self.request(Method::Head))?;
        let host = &self.host;
        match status {
            401 | 403 | 407 => Err(format!(
                "{host} answered HEAD {status}: the credentials are refused"
            )),
            300..=399 => Err(format!(
                "{host} answered HEAD {status}: a redirect, which the sink does not follow"
            )),
            500.. => Err(format!("{host} answered HEAD {status}")),
            _ => Ok(()),
        }
    }
}

impl Sink for HttpSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Sends the batch in requests of up to `max_request_bytes`, in order. A request that fails
    /// ends the write, naming its first record when those before it were sent.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let max = self.max_request_bytes;
        let mut body: Vec<u8> = Vec::new();
        let mut one: Vec<u8> = Vec::new();
        let mut start = 0usize;
        let flush = |start: &mut usize, end: usize, body: &mut Vec<u8>| -> Result<(), WriteError> {
            if end == *start {
                return Ok(());
            }
            if self.form_json {
                body.push(b']');
            }
            let recs = batch.get(*start..end).unwrap_or_default();
            let res = self.send(ctx, recs, std::mem::take(body));
            if let Err(f) = res {
                let e = if *start > 0 {
                    WriteError::at(*start, f.error)
                } else {
                    WriteError::whole(f.error)
                };
                return Err(if f.permanent { e.permanent() } else { e });
            }
            *start = end;
            Ok(())
        };
        for (i, r) in batch.iter().enumerate() {
            one.clear();
            if let Err(e) = self.encode(&mut one, r) {
                flush(&mut start, i, &mut body)?;
                return Err(WriteError::at(i, format!("encoding the record: {e}")).permanent());
            }
            if self.form_json && one.last() == Some(&b'\n') {
                one.pop();
            }
            if one.len().saturating_add(2) > max {
                flush(&mut start, i, &mut body)?;
                return Err(WriteError::at(
                    i,
                    format!(
                        "the record's {} bytes are more than max_request_bytes",
                        one.len()
                    ),
                )
                .permanent());
            }
            if i > start && body.len().saturating_add(one.len()).saturating_add(2) > max {
                flush(&mut start, i, &mut body)?;
            }
            if self.form_json {
                body.push(if i == start { b'[' } else { b',' });
            }
            body.extend_from_slice(&one);
        }
        flush(&mut start, batch.len(), &mut body)
    }

    /// A job may write through several writers at once.
    fn parallel_writes(&self) -> bool {
        true
    }
}

impl Drop for HttpSink {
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
/// when the endpoint asks for a certificate; `None` when `p` names no file. The check of the
/// endpoint's certificate cannot be turned off.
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
