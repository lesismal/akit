//! Microsoft Entra ID's access tokens for Azure SQL (fit's `entra.go`), by the security token
//! flavour of FEDAUTH, with no Azure SDK: a service principal's, by OAuth 2's client credentials
//! flow against the tenant's token endpoint (a client secret, or a certificate signing an RS256
//! client assertion named by its SHA-1 thumbprint, `x5t`), or a managed identity's, from the
//! host's identity endpoint (Azure's instance metadata service, or App Service's
//! `IDENTITY_ENDPOINT` with `IDENTITY_HEADER`). [`EntraClient::token`] is a
//! [`Config::access_token`](super::Config::access_token); a token is kept until five minutes
//! before it expires.
//!
//! The requests go through akio's HTTP client on the connector's engine; the caller's thread (the
//! pipeline's, never an I/O thread) waits for the answer, woken by its context's end through a
//! hook on it.

use std::fmt::{self, Write as _};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akio_crypto::base64::URL_SAFE_NO_PAD;
use akio_crypto::hash::Sha1;
use akio_crypto::pkey::PrivateKey;
use akio_crypto::rsa::{self, HashAlg};
use akio_http::Method;
use akio_http::client::{CancelToken, Client, ClientOptions, ClientRequest, RedirectPolicy};
use akit_sync::json::append_string;
use akit_sync::{Ctx, Stopped, Value, parse_plain};
use akit_sync_net::Net;

/// The token endpoint's origin when [`EntraClient::authority`] is empty.
pub const DEFAULT_ENTRA_AUTHORITY: &str = "https://login.microsoftonline.com";
/// The token's audience when the client names no resource: Azure SQL.
pub const DEFAULT_ENTRA_RESOURCE: &str = "https://database.windows.net/";
/// Azure's instance metadata service's token endpoint, which a VM's (or AKS node's, or container
/// instance's) managed identity answers on.
pub const DEFAULT_IMDS_ENDPOINT: &str = "http://169.254.169.254/metadata/identity/oauth2/token";

/// How long before its expiry a kept token is replaced, in seconds.
const TOKEN_SLACK: i64 = 5 * 60;
/// A token's life when its answer says none, in seconds.
const DEFAULT_LIFE: i64 = 10 * 60;
/// One request's bound, from connecting to the end of its answer.
pub const DEFAULT_ENTRA_TIMEOUT: Duration = Duration::from_secs(30);
/// How long past the request's own timeout the waiting thread gives up on an answer the client
/// never hands over.
const GRACE: Duration = Duration::from_secs(5);
/// The most bytes of an answer read.
const MAX_BODY: usize = 1 << 20;

/// Reads an environment variable: the process's, or the tests' (Rust's `set_var` is `unsafe`,
/// which akit forbids).
pub type Env = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;
/// The clock, in Unix seconds.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The process's environment.
#[must_use]
pub fn process_env() -> Env {
    Arc::new(|name| std::env::var(name).ok())
}

fn system_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// A service principal's certificate and its RSA private key, which sign its client assertion.
#[derive(Clone)]
pub struct ClientCertificate {
    der: Vec<u8>,
    key: rsa::PrivateKey,
}

impl fmt::Debug for ClientCertificate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientCertificate")
            .field("der_len", &self.der.len())
            .finish_non_exhaustive()
    }
}

impl ClientCertificate {
    /// The first certificate of `pem` and its RSA private key (PKCS#1 or PKCS#8), as one PEM
    /// file holds them.
    ///
    /// # Errors
    ///
    /// No certificate, no private key, or a key that is not RSA.
    pub fn from_pem(pem: &[u8]) -> Result<ClientCertificate, String> {
        let der = akio_crypto::pem::decode_label(pem, "CERTIFICATE")
            .ok()
            .and_then(|c| c.into_iter().next())
            .ok_or_else(|| "no PEM certificate".to_owned())?;
        let key = match PrivateKey::from_pem(pem) {
            Ok(PrivateKey::Rsa(k)) => *k,
            Ok(_) => return Err("the certificate's key is not RSA".to_owned()),
            Err(e) => return Err(format!("no PEM private key: {e}")),
        };
        Ok(ClientCertificate { der, key })
    }

    /// The certificate's SHA-1 thumbprint, base64url: the assertion's `x5t`.
    #[must_use]
    pub fn x5t(&self) -> String {
        URL_SAFE_NO_PAD.encode(Sha1::digest(&self.der))
    }
}

#[derive(Default)]
struct Kept {
    token: String,
    /// When it expires, in Unix seconds.
    expires: i64,
    client: Option<Client>,
}

/// Gets Entra ID access tokens for Azure SQL (fit's `EntraClient`): a service principal's (a
/// client secret, or a certificate), or the host's managed identity's. Shared by a connector's
/// connections; a token is kept until five minutes before it expires.
pub struct EntraClient {
    /// The service principal's directory (tenant) ID or domain.
    pub tenant_id: String,
    /// The service principal's application (client) ID; with `managed_identity`, a user-assigned
    /// identity's client ID (the system-assigned identity when empty).
    pub client_id: String,
    /// The service principal's secret.
    pub client_secret: String,
    /// The certificate signing a client assertion in place of a secret.
    pub certificate: Option<ClientCertificate>,
    /// The token is the host's managed identity's.
    pub managed_identity: bool,
    /// The token endpoint's origin; [`DEFAULT_ENTRA_AUTHORITY`] when empty (another cloud's:
    /// `https://login.microsoftonline.us`, ...).
    pub authority: String,
    /// The token's audience; [`DEFAULT_ENTRA_RESOURCE`] when empty. The client credentials flow
    /// asks for its scope, `resource/.default`.
    pub resource: String,
    /// The managed identity's token endpoint: App Service's `IDENTITY_ENDPOINT` (with
    /// `IDENTITY_HEADER`) when the environment has both, [`DEFAULT_IMDS_ENDPOINT`] otherwise.
    pub identity_endpoint: String,
    /// One request's bound; [`DEFAULT_ENTRA_TIMEOUT`] when zero.
    pub timeout: Duration,
    net: Net,
    env: Env,
    now: Clock,
    kept: Mutex<Kept>,
}

impl fmt::Debug for EntraClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntraClient")
            .field("tenant_id", &self.tenant_id)
            .field("client_id", &self.client_id)
            .field("certificate", &self.certificate.is_some())
            .field("managed_identity", &self.managed_identity)
            .field("authority", &self.authority)
            .field("resource", &self.resource)
            .field("identity_endpoint", &self.identity_endpoint)
            .finish_non_exhaustive()
    }
}

/// A request to make: its method, URL, headers and body.
pub(crate) struct Req {
    pub(crate) method: Method,
    pub(crate) url: String,
    pub(crate) headers: Vec<(&'static str, String)>,
    pub(crate) body: Vec<u8>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl EntraClient {
    /// A client with nothing set, its requests sent on `net`'s engine, the environment the
    /// process's.
    #[must_use]
    pub fn new(net: &Net) -> EntraClient {
        EntraClient {
            tenant_id: String::new(),
            client_id: String::new(),
            client_secret: String::new(),
            certificate: None,
            managed_identity: false,
            authority: String::new(),
            resource: String::new(),
            identity_endpoint: String::new(),
            timeout: Duration::ZERO,
            net: net.clone(),
            env: process_env(),
            now: Arc::new(system_now),
            kept: Mutex::new(Kept::default()),
        }
    }

    /// The client, `IDENTITY_ENDPOINT` and `IDENTITY_HEADER` read through `env`.
    #[must_use]
    pub fn with_env(mut self, env: Env) -> EntraClient {
        self.env = env;
        self
    }

    /// The client on the clock `now`, in Unix seconds (the tests').
    #[must_use]
    pub fn with_clock(mut self, now: Clock) -> EntraClient {
        self.now = now;
        self
    }

    /// Forgets the token kept.
    pub fn forget(&self) {
        let mut k = lock(&self.kept);
        k.token.clear();
        k.expires = 0;
    }

    /// When the token kept expires, in Unix seconds; 0 with none.
    #[must_use]
    pub fn expires(&self) -> i64 {
        lock(&self.kept).expires
    }

    fn resource(&self) -> &str {
        if self.resource.is_empty() {
            DEFAULT_ENTRA_RESOURCE
        } else {
            &self.resource
        }
    }

    fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_ENTRA_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// An access token: the one kept while it has more than five minutes left, else a new one
    /// asked for on the caller's thread, which waits for it until the request's timeout or
    /// `ctx`'s end.
    ///
    /// # Errors
    ///
    /// What is missing to ask, the endpoint not answering, or answering without a token (its
    /// host, status and error).
    pub fn token(&self, ctx: &Ctx) -> Result<String, String> {
        let mut k = lock(&self.kept);
        let now = (self.now)();
        if !k.token.is_empty() && now.saturating_add(TOKEN_SLACK) < k.expires {
            return Ok(k.token.clone());
        }
        let req = if self.managed_identity {
            self.identity_request()?
        } else {
            self.credentials_request(now)?
        };
        let host = host_of(&req.url).to_owned();
        let client = self.client(&mut k)?;
        let (status, reason, body) = self.send(ctx, &client, req)?;
        let t = Answer::parse(&body);
        if status != 200 || t.access_token.is_empty() {
            let mut msg = format!("{}: {}{}", t.error, t.description, t.message)
                .trim()
                .to_owned();
            if !t.json || msg == ":" {
                let cut = body.get(..body.len().min(200)).unwrap_or_default();
                msg = String::from_utf8_lossy(cut).trim().to_owned();
            }
            return Err(format!(
                "entra: {host} answered {status} {}: {msg}",
                reason.trim()
            ));
        }
        k.expires = match (t.expires_in, t.expires_on) {
            (Some(n), _) => now.saturating_add(n),
            (None, Some(at)) => at,
            (None, None) => now.saturating_add(DEFAULT_LIFE),
        };
        k.token = t.access_token;
        Ok(k.token.clone())
    }

    fn client(&self, k: &mut Kept) -> Result<Client, String> {
        if let Some(c) = &k.client {
            return Ok(c.clone());
        }
        let mut opts = ClientOptions::default();
        opts.max_body_bytes = MAX_BODY;
        opts.response_header_timeout = Some(self.timeout());
        opts.happy_eyeballs.connect_timeout = self.timeout().min(Duration::from_secs(10));
        let c = Client::new(Arc::clone(self.net.engine()))
            .with_options(opts)
            .with_redirects(RedirectPolicy::none())
            .with_timeout(self.timeout());
        k.client = Some(c.clone());
        Ok(c)
    }

    /// Sends `req` and waits for its answer: its status, reason and body.
    fn send(&self, ctx: &Ctx, client: &Client, req: Req) -> Result<(u16, String, Vec<u8>), String> {
        if ctx.is_done() {
            return Err(Stopped.to_string());
        }
        let timeout = self.timeout();
        let token = CancelToken::new();
        let mut r = ClientRequest::new(req.method, &req.url)
            .timeout(timeout)
            .cancel_with(&token)
            .header("Accept", "application/json");
        for (k, v) in &req.headers {
            r = r.header(k, v);
        }
        if !req.body.is_empty() {
            r = r.body(req.body);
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
            return Err(Stopped.to_string());
        }
        match got {
            Ok(Some(Ok(resp))) => Ok((resp.status, resp.reason, resp.body)),
            Ok(Some(Err(e))) => Err(format!("entra: {e}")),
            Ok(None) => Err(Stopped.to_string()),
            Err(RecvTimeoutError::Disconnected) => {
                Err("entra: the HTTP client dropped the request".to_owned())
            }
            Err(RecvTimeoutError::Timeout) => {
                token.cancel();
                Err("entra: timeout".to_owned())
            }
        }
    }

    /// The client credentials flow's request.
    pub(crate) fn credentials_request(&self, now: i64) -> Result<Req, String> {
        if self.tenant_id.is_empty() || self.client_id.is_empty() {
            return Err("entra: a service principal needs a tenant ID and a client ID".to_owned());
        }
        let authority = if self.authority.is_empty() {
            DEFAULT_ENTRA_AUTHORITY
        } else {
            &self.authority
        };
        let authority = authority.strip_suffix('/').unwrap_or(authority);
        let endpoint = format!(
            "{authority}/{}/oauth2/v2.0/token",
            escape(&self.tenant_id, false)
        );
        let resource = self.resource();
        let scope = format!(
            "{}/.default",
            resource.strip_suffix('/').unwrap_or(resource)
        );
        // In the order of their names, as fit's form.
        let mut form: Vec<(&str, String)> = Vec::new();
        if let Some(c) = &self.certificate {
            form.push(("client_assertion", self.assertion(c, &endpoint, now)?));
            form.push((
                "client_assertion_type",
                "urn:ietf:params:oauth:client-assertion-type:jwt-bearer".to_owned(),
            ));
        }
        form.push(("client_id", self.client_id.clone()));
        if self.certificate.is_none() {
            if self.client_secret.is_empty() {
                return Err(
                    "entra: a service principal needs a client secret or a certificate".to_owned(),
                );
            }
            form.push(("client_secret", self.client_secret.clone()));
        }
        form.push(("grant_type", "client_credentials".to_owned()));
        form.push(("scope", scope));
        Ok(Req {
            method: Method::Post,
            url: endpoint,
            headers: vec![(
                "Content-Type",
                "application/x-www-form-urlencoded".to_owned(),
            )],
            body: encode_form(&form).into_bytes(),
        })
    }

    /// The client assertion of a certificate: a JWT signed with RS256, its header naming the
    /// certificate by its SHA-1 thumbprint (`x5t`), the token endpoint `aud` its audience.
    fn assertion(&self, c: &ClientCertificate, aud: &str, now: i64) -> Result<String, String> {
        let mut jti = [0u8; 16];
        akio_crypto::rand::fill_random(&mut jti)
            .map_err(|e| format!("entra: no random bytes: {e}"))?;
        let mut head = String::from("{\"alg\":\"RS256\",\"typ\":\"JWT\",\"x5t\":");
        append_string(&mut head, &c.x5t());
        head.push('}');
        let mut claims = String::from("{\"aud\":");
        append_string(&mut claims, aud);
        let exp = now.saturating_add(DEFAULT_LIFE);
        let _ = write!(claims, ",\"exp\":{exp},\"iat\":{now},\"iss\":");
        append_string(&mut claims, &self.client_id);
        claims.push_str(",\"jti\":\"");
        for b in jti {
            let _ = write!(claims, "{b:02x}");
        }
        let _ = write!(claims, "\",\"nbf\":{now},\"sub\":");
        append_string(&mut claims, &self.client_id);
        claims.push('}');
        let signed = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(head),
            URL_SAFE_NO_PAD.encode(claims)
        );
        let sig = c
            .key
            .sign_pkcs1v15(HashAlg::Sha256, signed.as_bytes())
            .map_err(|e| format!("entra: signing the client assertion: {e}"))?;
        Ok(format!("{signed}.{}", URL_SAFE_NO_PAD.encode(sig)))
    }

    /// The managed identity's request: App Service's identity endpoint when the environment
    /// names one, IMDS's otherwise.
    pub(crate) fn identity_request(&self) -> Result<Req, String> {
        let get = |n: &str| (self.env)(n).filter(|v| !v.is_empty());
        let (endpoint, header, version) = if !self.identity_endpoint.is_empty() {
            (self.identity_endpoint.clone(), None, "2018-02-01")
        } else if let (Some(ep), Some(h)) = (get("IDENTITY_ENDPOINT"), get("IDENTITY_HEADER")) {
            (ep, Some(h), "2019-08-01")
        } else {
            (DEFAULT_IMDS_ENDPOINT.to_owned(), None, "2018-02-01")
        };
        let rest = endpoint
            .strip_prefix("http://")
            .or_else(|| endpoint.strip_prefix("https://"));
        let host = rest.map_or("", |r| r.split(['/', '?']).next().unwrap_or_default());
        if host.is_empty() || host.contains(' ') || (host.starts_with('[') && !host.contains(']')) {
            return Err(format!(
                "entra: the identity endpoint {endpoint:?} is not a URL"
            ));
        }
        let mut q: Vec<(&str, String)> = vec![("api-version", version.to_owned())];
        if !self.client_id.is_empty() {
            q.push(("client_id", self.client_id.clone()));
        }
        q.push(("resource", self.resource().to_owned()));
        let sep = if endpoint.contains('?') { '&' } else { '?' };
        let url = format!("{endpoint}{sep}{}", encode_form(&q));
        let headers = match header {
            Some(h) => vec![("X-IDENTITY-HEADER", h)],
            None => vec![("Metadata", "true".to_owned())],
        };
        Ok(Req {
            method: Method::Get,
            url,
            headers,
            body: Vec::new(),
        })
    }
}

/// The host (and port) of `url`.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?']).next().unwrap_or_default()
}

/// `s` escaped for a URL: every byte but the unreserved ones as `%XX`, a space as `+` in a form
/// (`form`), as `%20` in a path.
pub(crate) fn escape(s: &str, form: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b));
            }
            b' ' if form => out.push('+'),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

fn encode_form(pairs: &[(&str, String)]) -> String {
    let mut out = String::new();
    for (k, v) in pairs {
        if !out.is_empty() {
            out.push('&');
        }
        out.push_str(&escape(k, true));
        out.push('=');
        out.push_str(&escape(v, true));
    }
    out
}

/// A token endpoint's answer, as far as it is read.
#[derive(Debug, Default)]
struct Answer {
    /// It was a JSON object.
    json: bool,
    access_token: String,
    expires_in: Option<i64>,
    expires_on: Option<i64>,
    error: String,
    description: String,
    message: String,
}

impl Answer {
    fn parse(body: &[u8]) -> Answer {
        let mut a = Answer::default();
        let Ok(text) = std::str::from_utf8(body) else {
            return a;
        };
        let Ok(Value::Map(fields)) = parse_plain(text) else {
            return a;
        };
        a.json = true;
        for f in fields {
            let text = || match &f.value {
                Value::String(s) => s.clone(),
                _ => String::new(),
            };
            match f.name.as_str() {
                "access_token" => a.access_token = text(),
                "expires_in" => a.expires_in = seconds(&f.value),
                "expires_on" => a.expires_on = seconds(&f.value),
                "error" => a.error = text(),
                "error_description" => a.description = text(),
                "message" => a.message = text(),
                _ => {}
            }
        }
        a
    }
}

/// A count of seconds sent as a number or a string.
pub(crate) fn seconds(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) => Some(*n),
        Value::Uint(n) => i64::try_from(*n).ok(),
        #[allow(clippy::cast_possible_truncation)]
        Value::Float(f) if f.is_finite() => Some(*f as i64),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}
