//! The Admin API's encrypted tunnel (I224, fit's I254 / decision 041): a TLS listener owned by
//! the Admin API that checks the API's bearer token (from `admin.token_file` or the store's
//! `api_tokens`) and serves the Admin API over TLS so `admin.address` can stay on loopback.
//!
//! ```text
//! GET    /admin-api          the API's listener and the tunnel's, and whether a store keeps them
//! PUT    /admin-api/tunnel   update the tunnel's settings, persist in store, apply immediately
//! DELETE /admin-api/tunnel   revert to bootstrap admin.tunnel, apply immediately
//! ```

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use akio::tls::{Certificate, PrivateKey, RootCerts, ServerConfig, Tls};
use akio::{Config as EngineConfig, Engine, Listener};
use akio_crypto::hash::Sha256;
use akio_http::{BodyMode, Context, HttpConfig, Method, Request, Response, Service};
use akit_config::value::{Value, write_string};
use akit_config::{
    ADMIN_TUNNEL_CERT_ADMIN, ADMIN_TUNNEL_CERT_OWN, ADMIN_TUNNEL_CERT_SELF, Admin, AdminTunnel,
};
use akit_roles::linktoken;

use crate::apitokens::SaveSection;
use crate::configs::Configs;
use crate::server::{Api, Shared, error, json, not_allowed};

/// The store's section keeping live `admin.tunnel` settings (fit's `SectionAdminTunnel`).
pub const SECTION_ADMIN_TUNNEL: &str = "admin_tunnel";

/// The store's section keeping the tunnel's self-signed certificate (fit's `SectionAdminTunnelCert`).
pub const SECTION_ADMIN_TUNNEL_CERT: &str = "admin_tunnel_cert";

const ADMIN_TUNNEL_VERSION: u32 = 1;

/// Why the tunnel cannot be enabled when no API token exists.
pub const ERR_NO_ADMIN_TOKEN: &str = "the Admin API has no token: issue one on the API tokens \
    page, or set admin.token_file, then enable the tunnel";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Store callbacks registered on [`Configs`] before [`crate::Server::start`].
#[derive(Default)]
pub(crate) struct TunnelStore {
    pub(crate) initial: Option<Vec<u8>>,
    pub(crate) initial_cert: Option<Vec<u8>>,
    pub(crate) save: Option<SaveSection>,
    pub(crate) save_cert: Option<SaveSection>,
}

impl std::fmt::Debug for TunnelStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TunnelStore")
            .field("has_save", &self.save.is_some())
            .finish_non_exhaustive()
    }
}

/// Error from applying or resetting tunnel settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelError {
    /// 409: no API token configured.
    Conflict(String),
    /// 400: invalid settings or bind failure.
    Bad(String),
    /// 500: store persistence failure.
    Store(String),
}

impl TunnelError {
    fn into_response(self) -> Response {
        match self {
            TunnelError::Conflict(m) => error(409, &m),
            TunnelError::Bad(m) => error(400, &m),
            TunnelError::Store(m) => error(500, &m),
        }
    }
}

#[derive(Clone)]
struct ApiMeta {
    address: String,
    bound: String,
    tls: bool,
    token_file: bool,
    unix: bool,
}

struct TunnelState {
    bootstrap: AdminTunnel,
    effective: AdminTunnel,
    source: &'static str,
    self_cert: String,
    self_key: String,
    running: bool,
    bound: String,
    fingerprint: String,
    err: String,
    engine: Option<Engine>,
}

/// Manages the Admin API's encrypted TLS tunnel listener.
pub(crate) struct TunnelManager {
    configs: Configs,
    admin: Admin,
    api: ApiMeta,
    token: Option<Vec<u8>>,
    service: Arc<Api>,
    http: HttpConfig,
    save: Option<SaveSection>,
    save_cert: Option<SaveSection>,
    st: Mutex<TunnelState>,
}

impl std::fmt::Debug for TunnelManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TunnelManager")
            .field("api", &self.api.address)
            .finish_non_exhaustive()
    }
}

/// Service running on the tunnel's TLS listener: checks API credentials before delegating to the
/// Admin API service.
struct TunnelService {
    configs: Configs,
    token: Option<Vec<u8>>,
    api: Arc<Api>,
}

impl Service for TunnelService {
    fn body_mode(&self, req: &Request) -> BodyMode {
        self.api.body_mode(req)
    }

    fn call(&self, ctx: &mut Context) {
        let has_creds = self.token.is_some() || !self.configs.api_tokens().is_empty();
        if !has_creds {
            ctx.respond(error(503, ERR_NO_ADMIN_TOKEN).header("Retry-After", "30"));
            return;
        }
        let valid = ctx
            .header("Authorization")
            .and_then(|a| a.strip_prefix("Bearer "))
            .filter(|t| !t.is_empty())
            .is_some_and(|got| {
                self.token
                    .as_deref()
                    .is_some_and(|t| constant_time_eq(got.as_bytes(), t))
                    || self
                        .configs
                        .api_tokens()
                        .verify(got, &ctx.peer().to_string())
            });
        if !valid {
            ctx.respond(
                error(401, "a valid bearer token is needed")
                    .header("WWW-Authenticate", "Bearer realm=\"akit admin\"")
                    .header("Connection", "close"),
            );
            return;
        }
        self.api.call(ctx);
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl TunnelManager {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        configs: Configs,
        admin: &Admin,
        token: Option<Vec<u8>>,
        bound: String,
        tls: bool,
        unix: bool,
        service: Arc<Api>,
        http: HttpConfig,
    ) -> Result<Arc<TunnelManager>, String> {
        let bootstrap = admin
            .tunnel
            .as_ref()
            .map_or_else(|| AdminTunnel::default().resolved(), AdminTunnel::resolved);
        let TunnelStore {
            initial,
            initial_cert,
            save,
            save_cert,
        } = configs.take_tunnel_store();

        let (self_cert, self_key) = parse_cert_section(initial_cert.as_deref())?;
        let (effective, source) = match parse_tunnel_section(initial.as_deref())? {
            Some(t) => (t, "store"),
            None => (bootstrap.clone(), "config"),
        };

        let tm = Arc::new(TunnelManager {
            configs,
            admin: admin.clone(),
            api: ApiMeta {
                address: admin.address.clone(),
                bound,
                tls,
                token_file: token.is_some(),
                unix,
            },
            token,
            service,
            http,
            save,
            save_cert,
            st: Mutex::new(TunnelState {
                bootstrap,
                effective,
                source,
                self_cert,
                self_key,
                running: false,
                bound: String::new(),
                fingerprint: String::new(),
                err: String::new(),
                engine: None,
            }),
        });
        Ok(tm)
    }

    fn has_credentials(&self) -> bool {
        self.token.is_some() || !self.configs.api_tokens().is_empty()
    }

    /// Starts the tunnel from its current effective settings (called once at `Server::start`).
    pub(crate) fn start(&self) -> Result<(), String> {
        let mut st = lock(&self.st);
        self.start_locked(&mut st)
    }

    /// Stops the tunnel listener if running.
    pub(crate) fn stop(&self) {
        let mut st = lock(&self.st);
        stop_locked(&mut st);
    }

    fn start_locked(&self, st: &mut TunnelState) -> Result<(), String> {
        stop_locked(st);
        st.err.clear();
        if !st.effective.enabled {
            return Ok(());
        }
        let max_conns = st.effective.conns();
        if !(1..=1024).contains(&max_conns) {
            st.err = "max_conns is 1 to 1024".to_owned();
            return Err(st.err.clone());
        }
        let (tls_cfg, fp) = match self.build_tls_locked(st) {
            Ok(v) => v,
            Err(e) => {
                st.err.clone_from(&e);
                return Err(e);
            }
        };
        self.start_with_locked(st, tls_cfg, fp)
    }

    fn start_with_locked(
        &self,
        st: &mut TunnelState,
        tls_cfg: ServerConfig,
        fp: String,
    ) -> Result<(), String> {
        let addr = resolve_addr(&st.effective.address).map_err(|e| {
            let msg = format!("listen on {}: {e}", st.effective.address);
            st.err.clone_from(&msg);
            msg
        })?;
        let mut cfg = EngineConfig::default();
        cfg.max_connections = st.effective.conns();
        cfg.shutdown_timeout = Duration::from_secs(1);

        let svc = TunnelService {
            configs: self.configs.clone(),
            token: self.token.clone(),
            api: Arc::clone(&self.service),
        };
        let http_acc = akio_http::serve_with(self.http.clone(), svc);
        let tls_acc = Tls::server(tls_cfg, http_acc);

        let engine = Engine::builder()
            .config(cfg)
            .listen(Listener::tcp(addr).threads(1).serve(tls_acc))
            .build()
            .map_err(|e| {
                let msg = format!("listen on {}: {e}", st.effective.address);
                st.err.clone_from(&msg);
                msg
            })?;
        engine.start().map_err(|e| {
            let msg = format!("listen on {}: {e}", st.effective.address);
            st.err.clone_from(&msg);
            msg
        })?;
        let bound = engine
            .local_addrs()
            .first()
            .map_or_else(|| addr.to_string(), ToString::to_string);
        st.engine = Some(engine);
        st.running = true;
        st.bound = bound;
        st.fingerprint = fp;
        st.err.clear();
        if !self.has_credentials() {
            st.err = ERR_NO_ADMIN_TOKEN.to_owned();
        }
        Ok(())
    }

    /// Validates, persists (if store is configured), and applies `t` immediately.
    pub(crate) fn apply(&self, t: AdminTunnel) -> Result<(), TunnelError> {
        let mut st = lock(&self.st);
        let t = t.resolved();
        self.check_locked(&t)?;
        let prev = st.effective.clone();
        let prev_cert = st.self_cert.clone();
        let prev_key = st.self_key.clone();
        let prev_source = st.source;
        st.effective = t.clone();

        // Load/generate certificate before persisting so a bad cert never reaches the store.
        let loaded_tls = if t.enabled {
            match self.build_tls_locked(&mut st) {
                Ok(pair) => Some(pair),
                Err(e) => {
                    st.effective = prev;
                    st.self_cert = prev_cert;
                    st.self_key = prev_key;
                    st.err.clone_from(&e);
                    return Err(TunnelError::Bad(e));
                }
            }
        } else {
            None
        };

        if let Some(save) = &self.save {
            let data = encode_tunnel_section(&st.effective);
            if let Err(e) = save(data.as_bytes()) {
                st.effective = prev;
                st.self_cert = prev_cert;
                st.self_key = prev_key;
                return Err(TunnelError::Store(format!(
                    "the tunnel's settings could not be kept: {e}"
                )));
            }
            st.source = "store";
        } else {
            st.source = "memory";
        }

        stop_locked(&mut st);
        if let Some((tls_cfg, fp)) = loaded_tls {
            if let Err(e) = self.start_with_locked(&mut st, tls_cfg, fp) {
                st.effective = prev;
                st.self_cert = prev_cert;
                st.self_key = prev_key;
                st.source = prev_source;
                if let Some(save) = &self.save {
                    let _ = save(encode_tunnel_section(&st.effective).as_bytes());
                }
                let _ = self.start_locked(&mut st);
                return Err(TunnelError::Bad(e));
            }
        }
        Ok(())
    }

    /// Reverts live settings to bootstrap `admin.tunnel`, removing the store section.
    pub(crate) fn reset(&self) -> Result<(), TunnelError> {
        let mut st = lock(&self.st);
        let Some(save) = &self.save else {
            return Err(TunnelError::Bad(
                "no admin.store: there is no stored tunnel to reset; set admin.tunnel and restart \
                 akit"
                    .to_owned(),
            ));
        };
        save(&[]).map_err(|e| TunnelError::Store(format!("the store: {e}")))?;
        st.effective = st.bootstrap.clone();
        st.source = "config";
        self.start_locked(&mut st).map_err(TunnelError::Bad)
    }

    fn check_locked(&self, t: &AdminTunnel) -> Result<(), TunnelError> {
        if t.enabled && t.address.is_empty() {
            return Err(TunnelError::Bad(
                "the tunnel's address is needed while it is enabled, as \":8443\"".to_owned(),
            ));
        }
        if !t.address.is_empty() {
            let Some((_, port)) = split_host_port(&t.address) else {
                return Err(TunnelError::Bad(format!(
                    "{:?} is not a host and port, as in \":8443\" or \"127.0.0.1:8443\"",
                    t.address
                )));
            };
            if port != "0" && (t.address == self.api.bound || t.address == self.api.address) {
                return Err(TunnelError::Bad(format!(
                    "the tunnel cannot listen on {:?}, where the Admin API listens: give it \
                     another port",
                    t.address
                )));
            }
        }
        match t.cert_mode() {
            ADMIN_TUNNEL_CERT_ADMIN | ADMIN_TUNNEL_CERT_SELF => {}
            ADMIN_TUNNEL_CERT_OWN => {
                if t.cert_file.is_empty() != t.key_file.is_empty() {
                    return Err(TunnelError::Bad(
                        "cert_file and key_file go together".to_owned(),
                    ));
                }
                if t.enabled && t.cert_file.is_empty() {
                    return Err(TunnelError::Bad(
                        "cert \"own\" needs cert_file and key_file".to_owned(),
                    ));
                }
            }
            other => {
                return Err(TunnelError::Bad(format!(
                    "{other:?} is not a certificate source: admin, own, self"
                )));
            }
        }
        let conns = t.conns();
        if !(1..=1024).contains(&conns) {
            return Err(TunnelError::Bad("max_conns is 1 to 1024".to_owned()));
        }
        if !self.api.unix && !is_loopback_addr(&self.api.address) {
            return Err(TunnelError::Bad(format!(
                "the tunnel forwards to the Admin API on this host: keep admin.address on a \
                 loopback address or a Unix socket, not {}",
                self.api.address
            )));
        }
        if t.enabled && !self.has_credentials() {
            return Err(TunnelError::Conflict(ERR_NO_ADMIN_TOKEN.to_owned()));
        }
        Ok(())
    }

    fn build_tls_locked(&self, st: &mut TunnelState) -> Result<(ServerConfig, String), String> {
        let t = &st.effective;
        let client_ca = if t.client_ca_file.is_empty() {
            None
        } else {
            Some(load_client_ca(&t.client_ca_file)?)
        };
        match t.cert_mode() {
            ADMIN_TUNNEL_CERT_OWN => {
                let cert_pem = std::fs::read_to_string(&t.cert_file)
                    .map_err(|e| format!("admin tunnel: {}: {e}", t.cert_file))?;
                let key_pem = std::fs::read_to_string(&t.key_file)
                    .map_err(|e| format!("admin tunnel: {}: {e}", t.key_file))?;
                let cfg = build_server_config(&cert_pem, &key_pem, client_ca)?;
                Ok((cfg, String::new()))
            }
            ADMIN_TUNNEL_CERT_SELF => {
                if st.self_cert.is_empty() || st.self_key.is_empty() {
                    let hosts = tunnel_hosts(&t.address);
                    let (cert_pem, key_pem) = generate_self_signed(&hosts)?;
                    st.self_cert = cert_pem;
                    st.self_key = key_pem;
                    if let Some(save_cert) = &self.save_cert {
                        let data = encode_cert_section(&st.self_cert, &st.self_key);
                        let _ = save_cert(data.as_bytes());
                    }
                }
                let cfg = build_server_config(&st.self_cert, &st.self_key, client_ca)?;
                let fp = cert_fingerprint(&st.self_cert);
                Ok((cfg, fp))
            }
            _ => {
                let (Some(cf), Some(kf)) = (&self.admin.cert_file, &self.admin.key_file) else {
                    return Err(
                        "cert \"admin\" serves admin.cert_file and key_file, which are not set: \
                         choose cert \"own\" or \"self\""
                            .to_owned(),
                    );
                };
                let cert_pem =
                    std::fs::read_to_string(cf).map_err(|e| format!("admin tunnel: {cf}: {e}"))?;
                let key_pem =
                    std::fs::read_to_string(kf).map_err(|e| format!("admin tunnel: {kf}: {e}"))?;
                let cfg = build_server_config(&cert_pem, &key_pem, client_ca)?;
                Ok((cfg, String::new()))
            }
        }
    }

    /// Serializes `AdminListeners` as JSON (`GET /admin-api` and `GET /status`'s `admin` field).
    #[must_use]
    pub(crate) fn listeners_json(&self) -> String {
        let st = lock(&self.st);
        let enforced = self.has_credentials();
        let err = if !enforced && st.running && st.err.is_empty() {
            ERR_NO_ADMIN_TOKEN
        } else if enforced && st.err == ERR_NO_ADMIN_TOKEN {
            ""
        } else {
            &st.err
        };

        let mut b = String::from("{\"api\":{\"address\":");
        write_string(&mut b, &self.api.address);
        if !self.api.bound.is_empty() {
            b.push_str(",\"bound\":");
            write_string(&mut b, &self.api.bound);
        }
        if self.api.tls {
            b.push_str(",\"tls\":true");
        }
        if self.api.token_file {
            b.push_str(",\"token_file\":true");
        }
        b.push_str(&format!(
            ",\"enforced\":{enforced}}},\"tunnel\":{{\"enabled\":{}",
            st.effective.enabled
        ));
        if !st.effective.address.is_empty() {
            b.push_str(",\"address\":");
            write_string(&mut b, &st.effective.address);
        }
        if !st.bound.is_empty() {
            b.push_str(",\"bound\":");
            write_string(&mut b, &st.bound);
        }
        let cert_mode = st.effective.cert_mode();
        if !cert_mode.is_empty() {
            b.push_str(",\"cert\":");
            write_string(&mut b, cert_mode);
        }
        if !st.effective.cert_file.is_empty() {
            b.push_str(",\"cert_file\":");
            write_string(&mut b, &st.effective.cert_file);
        }
        if !st.effective.key_file.is_empty() {
            b.push_str(",\"key_file\":");
            write_string(&mut b, &st.effective.key_file);
        }
        if !st.effective.client_ca_file.is_empty() {
            b.push_str(",\"client_ca_file\":");
            write_string(&mut b, &st.effective.client_ca_file);
        }
        b.push_str(&format!(",\"max_conns\":{}", st.effective.conns()));
        if !st.source.is_empty() {
            b.push_str(",\"source\":");
            write_string(&mut b, st.source);
        }
        b.push_str(&format!(",\"running\":{}", st.running));
        if !st.fingerprint.is_empty() {
            b.push_str(",\"fingerprint\":");
            write_string(&mut b, &st.fingerprint);
        }
        if !err.is_empty() {
            b.push_str(",\"error\":");
            write_string(&mut b, err);
        }
        b.push_str(&format!("}},\"store\":{}}}", self.save.is_some()));
        b
    }
}

fn stop_locked(st: &mut TunnelState) {
    if let Some(engine) = st.engine.take() {
        engine.shutdown();
        engine.wait();
    }
    st.running = false;
    st.bound.clear();
    st.fingerprint.clear();
}

fn build_server_config(
    cert_pem: &str,
    key_pem: &str,
    client_ca: Option<RootCerts>,
) -> Result<ServerConfig, String> {
    let certs = Certificate::from_pem(cert_pem.as_bytes()).map_err(|e| e.to_string())?;
    if certs.is_empty() {
        return Err("no PEM certificate found".to_owned());
    }
    let key = PrivateKey::from_pem(key_pem.as_bytes()).map_err(|e| e.to_string())?;
    let mut builder = ServerConfig::builder(certs, key).alpn([b"http/1.1".as_slice()]);
    if let Some(roots) = client_ca {
        builder = builder.client_auth_required(roots);
    }
    builder.build().map_err(|e| e.to_string())
}

fn load_client_ca(path: &str) -> Result<RootCerts, String> {
    let data = std::fs::read(path).map_err(|e| format!("admin: client_ca_file: {e}"))?;
    let certs =
        Certificate::from_pem(&data).map_err(|e| format!("admin: client_ca_file {path}: {e}"))?;
    if certs.is_empty() {
        return Err(format!(
            "admin: client_ca_file {path}: no PEM certificate found"
        ));
    }
    let mut roots = RootCerts::empty();
    for c in certs {
        roots
            .add(&c)
            .map_err(|e| format!("admin: client_ca_file {path}: {e}"))?;
    }
    Ok(roots)
}

fn generate_self_signed(hosts: &[String]) -> Result<(String, String), String> {
    let key = akio_crypto::p256::SecretKey::generate().map_err(|e| e.to_string())?;
    let key = akio_crypto::pkey::PrivateKey::P256(key);
    let names: Vec<&str> = if hosts.is_empty() {
        vec!["localhost"]
    } else {
        hosts
            .iter()
            .map(String::as_str)
            .filter(|h| !h.is_empty())
            .collect()
    };
    let mut params = akio_x509::CertificateParams::new(names);
    let now = linktoken::unix_now();
    params.not_before = now.saturating_sub(3600);
    params.not_after = now.saturating_add(10 * 365 * 86_400);
    let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
    Ok((
        cert.to_pem(),
        akio_crypto::pem::encode("PRIVATE KEY", &key.to_pkcs8_der()),
    ))
}

fn cert_fingerprint(cert_pem: &str) -> String {
    Certificate::from_pem(cert_pem.as_bytes())
        .ok()
        .and_then(|c| {
            c.first()
                .map(|leaf| linktoken::hex(&Sha256::digest(leaf.as_der())))
        })
        .unwrap_or_default()
}

fn tunnel_hosts(address: &str) -> Vec<String> {
    let mut hosts = vec!["localhost".to_owned()];
    if let Some((h, _)) = split_host_port(address) {
        let h = h.trim_matches(['[', ']']);
        if !h.is_empty() && h != "0.0.0.0" && h != "::" {
            hosts.push(h.to_owned());
        }
    }
    hosts
}

fn split_host_port(addr: &str) -> Option<(&str, &str)> {
    if let Some(rest) = addr.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        let p = after.strip_prefix(':')?;
        if p.is_empty() || p.parse::<u16>().is_err() {
            return None;
        }
        return Some((h, p));
    }
    let (h, p) = addr.rsplit_once(':')?;
    if h.contains(':') || p.is_empty() || p.parse::<u16>().is_err() {
        return None;
    }
    Some((h, p))
}

fn resolve_addr(addr: &str) -> std::io::Result<SocketAddr> {
    let (host, port) = split_host_port(addr).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{addr:?} is not a host and port"),
        )
    })?;
    let port: u16 = port.parse().map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("bad port in {addr:?}"),
        )
    })?;
    let host = if host.is_empty() { "0.0.0.0" } else { host };
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    use std::net::ToSocketAddrs;
    (host, port)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "no address"))
}

fn is_loopback_addr(addr: &str) -> bool {
    let Some((host, _)) = split_host_port(addr) else {
        return false;
    };
    let h = host.trim_matches(['[', ']']);
    h.eq_ignore_ascii_case("localhost")
        || h.parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.to_canonical().is_loopback())
}

fn encode_tunnel_section(t: &AdminTunnel) -> String {
    let mut b = format!(
        "{{\"version\":{ADMIN_TUNNEL_VERSION},\"enabled\":{}",
        t.enabled
    );
    if !t.address.is_empty() {
        b.push_str(",\"address\":");
        write_string(&mut b, &t.address);
    }
    b.push_str(",\"cert\":");
    write_string(&mut b, t.cert_mode());
    if !t.cert_file.is_empty() {
        b.push_str(",\"cert_file\":");
        write_string(&mut b, &t.cert_file);
    }
    if !t.key_file.is_empty() {
        b.push_str(",\"key_file\":");
        write_string(&mut b, &t.key_file);
    }
    if !t.client_ca_file.is_empty() {
        b.push_str(",\"client_ca_file\":");
        write_string(&mut b, &t.client_ca_file);
    }
    b.push_str(&format!(",\"max_conns\":{}}}", t.conns()));
    b
}

fn encode_cert_section(cert: &str, key: &str) -> String {
    let mut b = String::from("{\"cert\":");
    write_string(&mut b, cert);
    b.push_str(",\"key\":");
    write_string(&mut b, key);
    b.push('}');
    b
}

fn parse_tunnel_section(data: Option<&[u8]>) -> Result<Option<AdminTunnel>, String> {
    let Some(data) = data.filter(|d| !d.is_empty()) else {
        return Ok(None);
    };
    let text = std::str::from_utf8(data).map_err(|e| format!("not UTF-8: {e}"))?;
    let val = akit_config::value::parse(text)
        .map_err(|e| format!("the section is not a JSON object: {e}"))?;
    if !matches!(val, Value::Object(_)) {
        return Err("the section is not a JSON object".to_owned());
    }
    let version = get_i64(&val, "version")?;
    if version > i64::from(ADMIN_TUNNEL_VERSION) {
        return Err(format!(
            "the section is version {version}, written by a newer akit; this akit reads version \
             {ADMIN_TUNNEL_VERSION}"
        ));
    }
    Ok(Some(parse_tunnel_value(&val)?))
}

fn parse_cert_section(data: Option<&[u8]>) -> Result<(String, String), String> {
    let Some(data) = data.filter(|d| !d.is_empty()) else {
        return Ok((String::new(), String::new()));
    };
    let text = std::str::from_utf8(data).map_err(|e| format!("not UTF-8: {e}"))?;
    let val = akit_config::value::parse(text)
        .map_err(|e| format!("the certificate section is not a JSON object: {e}"))?;
    if !matches!(val, Value::Object(_)) {
        return Err("the certificate section is not a JSON object".to_owned());
    }
    Ok((get_str(&val, "cert")?, get_str(&val, "key")?))
}

fn parse_tunnel_value(val: &Value) -> Result<AdminTunnel, String> {
    let max_conns = get_i64(val, "max_conns")?;
    if max_conns < 0 {
        return Err("max_conns must not be negative".to_owned());
    }
    let t = AdminTunnel {
        enabled: get_bool(val, "enabled")?,
        address: get_str(val, "address")?,
        cert: get_str(val, "cert")?,
        cert_file: get_str(val, "cert_file")?,
        key_file: get_str(val, "key_file")?,
        client_ca_file: get_str(val, "client_ca_file")?,
        max_conns: usize::try_from(max_conns).unwrap_or(usize::MAX),
    };
    Ok(t.resolved())
}

fn get_str(v: &Value, key: &str) -> Result<String, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn get_bool(v: &Value, key: &str) -> Result<bool, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{key} must be a boolean")),
    }
}

fn get_i64(v: &Value, key: &str) -> Result<i64, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(s)) => s
            .parse::<i64>()
            .map_err(|_| format!("{key} must be an integer")),
        Some(_) => Err(format!("{key} must be an integer")),
    }
}

/// Serves `GET /admin-api`, `PUT /admin-api/tunnel`, and `DELETE /admin-api/tunnel`.
pub(crate) fn serve(shared: &Arc<Shared>, ctx: &mut Context, path: &str) {
    let Some(tm) = shared.configs.tunnel_manager() else {
        ctx.respond(error(404, "the Admin API is not served here"));
        return;
    };
    let method = ctx.method().clone();
    match path {
        "/admin-api" => match method {
            Method::Get | Method::Head => {
                ctx.respond(json(200, format!("{}\n", tm.listeners_json())));
            }
            _ => ctx.respond(not_allowed("GET, HEAD")),
        },
        "/admin-api/tunnel" => match method {
            Method::Put => {
                let text = match std::str::from_utf8(ctx.body()) {
                    Ok(s) => s,
                    Err(e) => {
                        return ctx.respond(error(400, &format!("the body is not UTF-8: {e}")));
                    }
                };
                let val = match akit_config::value::parse(text) {
                    Ok(v) if matches!(v, Value::Object(_)) => v,
                    Ok(_) => return ctx.respond(error(400, "the body must be a JSON object")),
                    Err(e) => {
                        return ctx.respond(error(400, &format!("the body is not JSON: {e}")));
                    }
                };
                let t = match parse_tunnel_value(&val) {
                    Ok(t) => t,
                    Err(e) => return ctx.respond(error(400, &e)),
                };
                ctx.detach_to_pool(move |d| {
                    let resp = match tm.apply(t) {
                        Ok(()) => json(200, format!("{}\n", tm.listeners_json())),
                        Err(e) => e.into_response(),
                    };
                    d.respond(resp);
                });
            }
            Method::Delete => {
                ctx.detach_to_pool(move |d| {
                    let resp = match tm.reset() {
                        Ok(()) => json(200, format!("{}\n", tm.listeners_json())),
                        Err(e) => e.into_response(),
                    };
                    d.respond(resp);
                });
            }
            _ => ctx.respond(not_allowed("PUT, DELETE")),
        },
        _ => ctx.respond(error(404, "there is no such endpoint")),
    }
}
