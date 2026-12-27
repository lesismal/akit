//! The config model, v0: the parts of fit's config akit reads so far, with fit's field names,
//! defaults and checks. Every other field fit reads is refused as "not supported yet" by the
//! object that holds it (decision 002), and shrinks from the lists below as iterations land.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::json::Node;

/// The config schema version akit reads, as fit's `schema_version`.
pub const SCHEMA_VERSION: i64 = 1;

/// A whole config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// `schema_version`: 1, the default.
    pub schema_version: i64,
    /// `listeners`: the addresses served, and their protocols.
    pub listeners: Vec<Listener>,
    /// `certificates` (I225, fit I257): certificates from files served by every TLS listener
    /// after its own, including generated auto-HTTPS listeners.
    pub certificates: Vec<Certificate>,
    /// `routes`: how requests are matched and what handles them.
    pub routes: Vec<Route>,
    /// `hosts` (I225, fit `3dca5f0a`): host names served beyond those routes match, certified by
    /// auto-HTTPS.
    pub hosts: Vec<Host>,
    /// `upstreams`: the servers requests can be proxied to, by name.
    pub upstreams: Vec<Upstream>,
    /// `limits`: what clients can make akit hold for them. Each listener carries the ones fixed
    /// in its binding ([`Listener::max_body_bytes`]).
    pub limits: Limits,
    /// `cache`: top-level defaults for every `cache` middleware zone (`max_size`, `default_ttl`,
    /// `lru`), as fit's `config.Cache`; a route's own `cache` params win.
    pub cache: Option<CacheDefaults>,
    /// `access_log`: where a line is written for each request; no access log when left out.
    pub access_log: Option<AccessLog>,
    /// `log` (I82): akit's own log, its loggers' levels, formats and outputs; fit's defaults
    /// when left out.
    pub log: Option<crate::log::Log>,
    /// `admin`: the Admin API (I26); off when left out.
    pub admin: Option<Admin>,
    /// `metrics`: count and time requests by listener and route, for the Admin API's
    /// `/metrics`, which serves the rest of the metrics without it; off when left out, since it
    /// costs every request a little. Needs `admin`, as in fit.
    pub metrics: Option<Metrics>,
    /// `acme`: how certificates for the names listeners list in `tls.acme` are obtained (I31);
    /// the defaults when left out. Read when akit starts: a change takes a restart, as in fit.
    pub acme: Option<Acme>,
    /// `auto_https`: HTTPS by default (I33), on when left out; what it made of the listeners is
    /// already in [`listeners`](Self::listeners).
    pub auto_https: Option<crate::AutoHttps>,
    /// `services`: layer 4 services (I51), which proxy the connections of `tcp` listeners and
    /// the sessions of `udp` listeners to an upstream.
    pub services: Vec<Service>,
    /// `telemetry`: OpenTelemetry (I64), traces of requests and metrics exported over OTLP/HTTP;
    /// neither when left out. Read when akit starts: a change takes a restart, as in fit.
    pub telemetry: Option<Telemetry>,
    /// `providers`: sources of config other than the files and the Admin API (I57, I58), merged
    /// into it. Read when akit starts: a change takes a restart, as in fit.
    pub providers: Vec<crate::providers::Provider>,
    /// `engine` (I79): how akio's engine that serves the listeners is set up; akio's defaults
    /// for what it leaves out. Read when akit starts: a change takes a restart, as in fit.
    pub engine: Engine,
    /// `access` (I85): the global allow and deny lists of client addresses, which every listener
    /// and route goes by when its own has no say; every address served when left out.
    pub access: Option<Access>,
    /// `tunnel` (I98): the tunnel's roles, a hub, a node and a proxy; none when left out.
    pub tunnel: Option<crate::roles::Tunnel>,
    /// `llm` (I98): the LLM feature's roles, a hub, a node and a proxy; none when left out.
    pub llm: Option<crate::roles::Llm>,
    /// `webrtc` (I110): the TURN server, the media server of `whip` and `whep`, and the relay of
    /// `webrtc_proxy`; none when left out.
    pub webrtc: Option<crate::webrtc::WebRtc>,
    /// `bittorrent` (I150): the BitTorrent client and tracker; neither when left out.
    pub bittorrent: Option<crate::bittorrent::BitTorrent>,
    /// `media_auth` (I120): the named policies of who may publish and play which streams, which
    /// the streaming role's listeners and the media handlers name with `auth`; none when left
    /// out.
    pub media_auth: Vec<crate::media::MediaAuth>,
    /// `streaming` (I120): the streaming role, its hub and its RTMP, RTSP, SRT and WebRTC
    /// listeners; none when left out.
    pub streaming: Option<crate::media::Streaming>,
    /// `media_library` (I140): the named media libraries, directories scanned into catalogs of
    /// items that the media handlers serve; none when left out.
    pub media_library: Vec<crate::medialib::MediaLibrary>,
    /// `sync` (I170): the sync role's pipelines, records read from a source and written to
    /// sinks with a checkpoint; none when left out.
    pub sync: Option<crate::sync::Sync>,
    /// `disabled` (I231): role IDs kept in this config but not run (e.g. `tunnel.hub`,
    /// `streaming`, `sync`, `bittorrent.client`).
    pub disabled: Vec<String>,
    /// What the config was read with that is said rather than refused (I79): the old names of
    /// fields renamed in schema version 1, each at its file, line, column and path. Not part of
    /// what the config means: configs equal but for these are equal.
    pub warnings: crate::error::Warnings,
}

impl Config {
    /// Whether the config has at least one enabled top-level shared certificate (I225).
    #[must_use]
    pub fn has_certificates(&self) -> bool {
        self.certificates.iter().any(|c| !c.disabled)
    }

    /// Whether role `id` is listed in `disabled` and therefore kept in config without running.
    #[must_use]
    pub fn role_disabled(&self, id: &str) -> bool {
        self.disabled.iter().any(|d| d == id)
    }
}

/// A host name served beyond those routes match (I225, fit's `config.Host`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    /// `name`: exact host name or wildcard (`*.` / `**.`).
    pub name: String,
    /// `listeners`: listener names this host belongs to; empty means every listener.
    pub listeners: Vec<String>,
    /// `note`: free-text note shown in the console.
    pub note: String,
}

/// Let's Encrypt's production ACME directory (I226, fit's default).
pub const ACME_DIRECTORY_LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";
/// Let's Encrypt's staging ACME directory for testing (I226).
pub const ACME_DIRECTORY_LETS_ENCRYPT_STAGING: &str =
    "https://acme-staging-v02.api.letsencrypt.org/directory";
/// ZeroSSL's ACME directory (I226); requires [`Acme::external_account_binding`].
pub const ACME_DIRECTORY_ZEROSSL: &str = "https://acme.zerossl.com/v2/DV90";
/// fit's default `acme.directory`: Let's Encrypt's.
pub const DEFAULT_ACME_DIRECTORY: &str = ACME_DIRECTORY_LETS_ENCRYPT;
/// fit's default `acme.max_concurrent`.
pub const DEFAULT_ACME_MAX_CONCURRENT: usize = 2;
/// fit's default `acme.timeout`: how long obtaining one certificate may take.
pub const DEFAULT_ACME_TIMEOUT: Duration = Duration::from_secs(600);
/// fit's default `acme.request_timeout`: how long each request to the CA may take.
pub const DEFAULT_ACME_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// An ACME challenge (`acme.challenges`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Challenge {
    /// `http-01`: the CA asks for the answer on port 80, which every listener in the clear gives.
    Http01,
    /// `tls-alpn-01`: the CA asks in a TLS handshake on port 443, which the TLS listener that
    /// lists the name answers (I32).
    TlsAlpn01,
}

/// `acme`, as fit's `config.ACME` (decision 007): where certificates are obtained and kept, and
/// how fast, how names are taken on during handshakes (`on_demand`, I34), and the store
/// instances on several hosts share them in (`shared_storage`, I62).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acme {
    /// `directory`: the URL of the CA's ACME directory; [`DEFAULT_ACME_DIRECTORY`] when left out.
    pub directory: String,
    /// `email`: the address the CA may write to about the account; none when empty.
    pub email: String,
    /// `ca_file`: a PEM file of the roots the directory's certificate is checked against, in
    /// place of the system's; none when empty.
    pub ca_file: String,
    /// `storage`: the directory accounts, keys and certificates are kept in;
    /// `$XDG_DATA_HOME/akit` or `~/.local/share/akit` when empty.
    pub storage: String,
    /// `max_concurrent`: how many certificates are obtained at once;
    /// [`DEFAULT_ACME_MAX_CONCURRENT`] when left out or 0.
    pub max_concurrent: usize,
    /// `timeout`: how long obtaining one certificate may take; [`DEFAULT_ACME_TIMEOUT`] when
    /// left out or 0.
    pub timeout: Duration,
    /// `request_timeout`: how long each request to the CA may take;
    /// [`DEFAULT_ACME_REQUEST_TIMEOUT`] when left out or 0.
    pub request_timeout: Duration,
    /// `challenges`: the challenges answered, in the order tried, a failed attempt tried again
    /// with the next; HTTP-01 then TLS-ALPN-01 when left out, as fit's.
    pub challenges: Vec<Challenge>,
    /// `on_demand`: how certificates are obtained during handshakes, for the listeners whose
    /// `tls.on_demand` is set (I34).
    pub on_demand: Option<OnDemand>,
    /// `shared_storage`: where instances on several hosts keep what ACME obtains, in place of
    /// `storage`, with the locks and challenge answers that let them share it (I62).
    pub shared_storage: Option<crate::SharedStorage>,
    /// `external_account_binding` (I226, RFC 8555 §7.3.4): credentials a CA such as ZeroSSL
    /// requires when registering a new ACME account.
    pub external_account_binding: Option<ExternalAccountBinding>,
}

/// `acme.external_account_binding` (I226, fit's `config.ExternalAccountBinding`, RFC 8555 §7.3.4):
/// the key identifier and HMAC key a CA such as ZeroSSL requires when registering an account.
#[derive(Clone, PartialEq, Eq)]
pub struct ExternalAccountBinding {
    /// `kid` (required): the key identifier the CA gives.
    pub kid: String,
    /// `hmac_key` (required): the base64url (or base64) HMAC key the CA gives.
    pub hmac_key: String,
}

impl std::fmt::Debug for ExternalAccountBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalAccountBinding")
            .field("kid", &self.kid)
            .field(
                "hmac_key",
                if self.hmac_key.is_empty() {
                    &""
                } else {
                    &"[redacted]"
                },
            )
            .finish()
    }
}

impl ExternalAccountBinding {
    /// Decodes `hmac_key`: base64url as CAs write it (unpadded or padded), or standard base64
    /// (unpadded or padded), ignoring ASCII whitespace (` `, `\n`, `\r`, `\t`).
    ///
    /// # Errors
    ///
    /// When `hmac_key` is empty or cannot be decoded as non-empty base64url/base64.
    pub fn key(&self) -> Result<Vec<u8>, String> {
        let s: String = self
            .hmac_key
            .chars()
            .filter(|c| !matches!(c, ' ' | '\n' | '\r' | '\t'))
            .collect();
        for enc in [
            akio_crypto::base64::URL_SAFE_NO_PAD,
            akio_crypto::base64::URL_SAFE,
            akio_crypto::base64::STANDARD_NO_PAD,
            akio_crypto::base64::STANDARD,
        ] {
            if let Ok(key) = enc.decode(&s) {
                if !key.is_empty() {
                    return Ok(key);
                }
            }
        }
        Err(format!("hmac_key is not base64url: {:?}", self.hmac_key))
    }
}

/// fit's default `acme.on_demand.rate`: certificates obtained on demand every `interval`.
pub const DEFAULT_ON_DEMAND_RATE: usize = 10;
/// fit's default `acme.on_demand.interval`.
pub const DEFAULT_ON_DEMAND_INTERVAL: Duration = Duration::from_secs(60);
/// fit's default `acme.on_demand.max_names`.
pub const DEFAULT_ON_DEMAND_MAX_NAMES: usize = 1000;
/// fit's default `acme.on_demand.timeout`: how long a handshake waits for its certificate.
pub const DEFAULT_ON_DEMAND_TIMEOUT: Duration = Duration::from_secs(10);
/// fit's default `acme.on_demand.idle_timeout`: a week.
pub const DEFAULT_ON_DEMAND_IDLE_TIMEOUT: Duration = Duration::from_secs(7 * 24 * 3600);

/// `acme.on_demand`, as fit's `config.OnDemand`: certificates obtained during handshakes, for
/// names no listener lists, only for names the `ask` URL allows, at most `rate` every
/// `interval` and `max_names` in all, each dropped once no handshake has asked for it for
/// `idle_timeout`. A handshake for such a name waits for its certificate for at most `timeout`,
/// without holding its I/O thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnDemand {
    /// `ask` (required): the http or https URL asked, with `domain=<name>` added to its query,
    /// whether a name may have a certificate: 2xx allows it, any other answer refuses it.
    pub ask: String,
    /// `rate`: certificates obtained every `interval`; [`DEFAULT_ON_DEMAND_RATE`] when left out
    /// or 0.
    pub rate: usize,
    /// `interval`: what `rate` counts over; [`DEFAULT_ON_DEMAND_INTERVAL`] when left out.
    pub interval: Duration,
    /// `max_names`: names with certificates obtained on demand, in all;
    /// [`DEFAULT_ON_DEMAND_MAX_NAMES`] when left out or 0.
    pub max_names: usize,
    /// `timeout`: how long a handshake waits for its name's certificate;
    /// [`DEFAULT_ON_DEMAND_TIMEOUT`] when left out.
    pub timeout: Duration,
    /// `idle_timeout`: how long a name taken on demand is kept with no handshake asking for it;
    /// [`DEFAULT_ON_DEMAND_IDLE_TIMEOUT`] when left out.
    pub idle_timeout: Duration,
}

impl OnDemand {
    /// `acme.on_demand` asking `ask`, its other settings their defaults.
    #[must_use]
    pub fn new(ask: impl Into<String>) -> OnDemand {
        OnDemand {
            ask: ask.into(),
            rate: DEFAULT_ON_DEMAND_RATE,
            interval: DEFAULT_ON_DEMAND_INTERVAL,
            max_names: DEFAULT_ON_DEMAND_MAX_NAMES,
            timeout: DEFAULT_ON_DEMAND_TIMEOUT,
            idle_timeout: DEFAULT_ON_DEMAND_IDLE_TIMEOUT,
        }
    }
}

impl Default for Acme {
    fn default() -> Acme {
        Acme {
            directory: DEFAULT_ACME_DIRECTORY.to_owned(),
            email: String::new(),
            ca_file: String::new(),
            storage: String::new(),
            max_concurrent: DEFAULT_ACME_MAX_CONCURRENT,
            timeout: DEFAULT_ACME_TIMEOUT,
            request_timeout: DEFAULT_ACME_REQUEST_TIMEOUT,
            challenges: vec![Challenge::Http01, Challenge::TlsAlpn01],
            on_demand: None,
            shared_storage: None,
            external_account_binding: None,
        }
    }
}

/// `metrics`, as fit's `config.Metrics`: it turns on the counting of requests, and has no
/// settings yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Metrics {}

/// fit's default `admin.address`.
pub const DEFAULT_ADMIN_ADDRESS: &str = "127.0.0.1:2019";
/// fit's default `admin.history`: the configs kept, the running one included.
pub const DEFAULT_ADMIN_HISTORY: usize = 10;
/// fit's default `admin.max_config_bytes`: 4 MiB.
pub const DEFAULT_ADMIN_MAX_CONFIG_BYTES: usize = 4 << 20;
/// fit's default `admin.max_conns`.
pub const DEFAULT_ADMIN_MAX_CONNS: usize = 16;

/// `admin`: the Admin API, as fit's `config.Admin` (decision 006): its address, history, limits
/// and token (I27), dashboard (I63), access lists (I87), console (I89), TLS (I92), store (I93)
/// cluster management (I130) and the assistant (I160); `mptcp` is refused as not supported yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admin {
    /// `address`: a host and port, or `unix/` and the path of a Unix socket, made 0600 (akio API
    /// request A23); [`DEFAULT_ADMIN_ADDRESS`] when left out. A host that is not loopback needs a
    /// token and TLS, as in fit (I92).
    pub address: String,
    /// `cert_file` (I92): the API's certificate, followed by any intermediates; with `key_file`,
    /// the API is served over TLS. Not with a Unix socket.
    pub cert_file: Option<String>,
    /// `key_file` (I92): the certificate's private key.
    pub key_file: Option<String>,
    /// `client_ca_file` (I92): the authorities a client's certificate must chain to; with it,
    /// every client must present one. Needs `cert_file`.
    pub client_ca_file: Option<String>,
    /// `token_file`: a file holding a token that every request must carry, as
    /// `Authorization: Bearer <token>`, read when akit starts; none asked for when left out.
    pub token_file: Option<String>,
    /// `history`: how many configs, the running one included, are kept to be read back;
    /// [`DEFAULT_ADMIN_HISTORY`] when left out or 0.
    pub history: usize,
    /// `max_config_bytes`: the largest config the API takes, larger ones getting 413;
    /// [`DEFAULT_ADMIN_MAX_CONFIG_BYTES`] when left out or 0.
    pub max_config_bytes: usize,
    /// `max_conns`: the most connections the API keeps open at once, one past it closed as it
    /// is accepted; [`DEFAULT_ADMIN_MAX_CONNS`] when left out or 0.
    pub max_conns: usize,
    /// `disable_dashboard`: the read-only dashboard at `/dashboard/` is not served (I63); it is
    /// when left out.
    pub disable_dashboard: bool,
    /// `access` (I87): the client addresses the API serves, deciding before the global access,
    /// which applies to the API too. Unlike the rest of `admin` it follows every config applied.
    /// Refused with an API on a Unix socket, whose peers have no address.
    pub access: Option<Access>,
    /// `console` (I89): the web console, a server of its own with logins, which calls the API in
    /// process. Read when akit starts, as the rest of `admin`, but for its `access`.
    pub console: Option<Console>,
    /// `store` (I93): the encrypted store the config is kept in, fit's `fitstore` file.
    pub store: Option<Store>,
    /// `node_id` (I130): the ID `GET /node` answers and a manager knows this akit by; made once
    /// and kept when left out (I131).
    pub node_id: Option<String>,
    /// `cluster` (I130): this akit manages others, its members (fit's I141).
    pub cluster: Option<crate::cluster::Cluster>,
    /// `cluster_member` (I130): this akit links out to a manager (fit's I149).
    pub cluster_member: Option<crate::cluster::ClusterMember>,
    /// `assistant` (I160): the console's assistant (fit's I124), which needs `console`.
    pub assistant: Option<crate::assistant::Assistant>,
    /// `tunnel` (I224, fit's I254): the Admin API's encrypted TLS listener.
    pub tunnel: Option<AdminTunnel>,
}

/// The default `admin.tunnel.cert` source: `admin.cert_file` and `admin.key_file`.
pub const ADMIN_TUNNEL_CERT_ADMIN: &str = "admin";
/// `admin.tunnel.cert` source using the tunnel's own `cert_file` and `key_file`.
pub const ADMIN_TUNNEL_CERT_OWN: &str = "own";
/// `admin.tunnel.cert` source using a self-signed certificate kept in the store.
pub const ADMIN_TUNNEL_CERT_SELF: &str = "self";
/// `admin.tunnel.max_conns` when left out or 0.
pub const DEFAULT_ADMIN_TUNNEL_MAX_CONNS: usize = 16;

/// `admin.tunnel` (I224, fit's `config.AdminTunnel`, decision 041): an encrypted TLS listener
/// owned by the Admin API that checks the API's bearer token and serves the Admin API over TLS
/// so `admin.address` can stay on loopback.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AdminTunnel {
    /// `enabled`: serve the encrypted tunnel. Off when left out.
    pub enabled: bool,
    /// `address`: where the tunnel listens (`host:port`, e.g. `:8443`).
    pub address: String,
    /// `cert`: `"admin"`, `"own"`, or `"self"`. `"admin"` when empty.
    pub cert: String,
    /// `cert_file`: PEM certificate when `cert == "own"`.
    pub cert_file: String,
    /// `key_file`: PEM private key when `cert == "own"`.
    pub key_file: String,
    /// `client_ca_file`: optional PEM client CA pool for mTLS.
    pub client_ca_file: String,
    /// `max_conns`: 0..=1024; 0 uses [`DEFAULT_ADMIN_TUNNEL_MAX_CONNS`].
    pub max_conns: usize,
}

impl AdminTunnel {
    /// Effective certificate source (`"admin"`, `"own"`, or `"self"`).
    #[must_use]
    pub fn cert_mode(&self) -> &str {
        if self.cert.is_empty() {
            ADMIN_TUNNEL_CERT_ADMIN
        } else {
            &self.cert
        }
    }

    /// Effective `max_conns` (default [`DEFAULT_ADMIN_TUNNEL_MAX_CONNS`] when 0).
    #[must_use]
    pub fn conns(&self) -> usize {
        if self.max_conns == 0 {
            DEFAULT_ADMIN_TUNNEL_MAX_CONNS
        } else {
            self.max_conns
        }
    }

    /// Returns a copy with defaults filled in (`cert` and `max_conns`).
    #[must_use]
    pub fn resolved(&self) -> AdminTunnel {
        let mut out = self.clone();
        if out.cert.is_empty() {
            out.cert = ADMIN_TUNNEL_CERT_ADMIN.to_owned();
        }
        if out.max_conns == 0 {
            out.max_conns = DEFAULT_ADMIN_TUNNEL_MAX_CONNS;
        }
        out
    }
}

/// `admin.store`, as fit's `config.Store` and its `checkStore` (I93): the store's file and where
/// its password is, exactly one of `password`, `password_file` and `password_env`.
#[derive(Clone, PartialEq, Eq)]
pub struct Store {
    /// `path`: the store's file, made 0600 when it is written.
    pub path: String,
    /// `password`: the password, written in the config.
    pub password: Option<String>,
    /// `password_file`: a file holding the password, its surrounding spaces trimmed.
    pub password_file: Option<String>,
    /// `password_env`: an environment variable holding the password.
    pub password_env: Option<String>,
}

impl std::fmt::Debug for Store {
    // The password is never shown.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("path", &self.path)
            .field("password", &self.password.as_ref().map(|_| "[redacted]"))
            .field("password_file", &self.password_file)
            .field("password_env", &self.password_env)
            .finish()
    }
}

impl Store {
    /// The store's password, from where it says: the trimmed contents of `password_file`, or
    /// `password_env`'s value. Reads a file: control plane only.
    ///
    /// # Errors
    ///
    /// fit's: a file that cannot be read or is empty, a variable that is empty or not set.
    pub fn password(&self) -> Result<String, String> {
        if let Some(p) = &self.password {
            return Ok(p.clone());
        }
        if let Some(f) = &self.password_file {
            let data = std::fs::read_to_string(f)
                .map_err(|e| format!("admin.store.password_file: {f}: {e}"))?;
            let p = data.trim();
            if p.is_empty() {
                return Err(format!("admin.store.password_file {f} is empty"));
            }
            return Ok(p.to_owned());
        }
        if let Some(v) = &self.password_env {
            return match std::env::var(v) {
                Ok(p) if !p.is_empty() => Ok(p),
                _ => Err(format!(
                    "admin.store.password_env: ${v} is empty or not set"
                )),
            };
        }
        Err("admin.store: set exactly one of password, password_file and password_env".into())
    }
}

/// fit's default `admin.console.address`.
pub const DEFAULT_CONSOLE_ADDRESS: &str = "127.0.0.1:2020";
/// fit's default `admin.console.session_timeout`: how long a login lasts without a request.
pub const DEFAULT_CONSOLE_SESSION_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// fit's default `admin.console.session_lifetime`: how long a login lasts at most.
pub const DEFAULT_CONSOLE_SESSION_LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);
/// fit's default `admin.console.max_sessions`.
pub const DEFAULT_CONSOLE_MAX_SESSIONS: usize = 64;
/// fit's default `admin.console.max_conns`.
pub const DEFAULT_CONSOLE_MAX_CONNS: usize = 32;

/// `admin.console`, as fit's `config.Console` and its `checkConsole` (I89): where the console
/// listens, its TLS, who may log in, and its limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Console {
    /// `address`: a host and port; [`DEFAULT_CONSOLE_ADDRESS`] when left out. A host that is not
    /// a loopback one needs `cert_file` and `key_file`, so that passwords never cross a network
    /// in the clear.
    pub address: String,
    /// `cert_file`: the console's certificate, followed by any intermediates; with `key_file`,
    /// the console is served over TLS.
    pub cert_file: Option<String>,
    /// `key_file`: the certificate's private key.
    pub key_file: Option<String>,
    /// `users`: who may log in, at least one.
    pub users: Vec<ConsoleUser>,
    /// `session_timeout`: how long a login lasts without a request;
    /// [`DEFAULT_CONSOLE_SESSION_TIMEOUT`] when left out or 0.
    pub session_timeout: Duration,
    /// `session_lifetime`: how long a login lasts at most; [`DEFAULT_CONSOLE_SESSION_LIFETIME`]
    /// when left out or 0.
    pub session_lifetime: Duration,
    /// `max_sessions`: the most logins kept, one more ending the oldest;
    /// [`DEFAULT_CONSOLE_MAX_SESSIONS`] when left out or 0.
    pub max_sessions: usize,
    /// `max_conns`: the most connections the console keeps open at once;
    /// [`DEFAULT_CONSOLE_MAX_CONNS`] when left out or 0.
    pub max_conns: usize,
    /// `access`: the client addresses the console serves, deciding before the global access,
    /// which applies to the console too. It follows every config applied.
    pub access: Option<Access>,
}

impl Default for Console {
    fn default() -> Console {
        Console {
            address: DEFAULT_CONSOLE_ADDRESS.to_owned(),
            cert_file: None,
            key_file: None,
            users: Vec::new(),
            session_timeout: DEFAULT_CONSOLE_SESSION_TIMEOUT,
            session_lifetime: DEFAULT_CONSOLE_SESSION_LIFETIME,
            max_sessions: DEFAULT_CONSOLE_MAX_SESSIONS,
            max_conns: DEFAULT_CONSOLE_MAX_CONNS,
            access: None,
        }
    }
}

/// A user of the console: a name and the bcrypt hash of its password, as `akit hash-password`
/// makes it.
#[derive(Clone, PartialEq, Eq)]
pub struct ConsoleUser {
    /// `username`.
    pub username: String,
    /// `password_hash`: a bcrypt hash.
    pub password_hash: String,
}

impl std::fmt::Debug for ConsoleUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConsoleUser")
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

impl Default for Admin {
    fn default() -> Admin {
        Admin {
            address: DEFAULT_ADMIN_ADDRESS.to_owned(),
            cert_file: None,
            key_file: None,
            client_ca_file: None,
            token_file: None,
            history: DEFAULT_ADMIN_HISTORY,
            max_config_bytes: DEFAULT_ADMIN_MAX_CONFIG_BYTES,
            max_conns: DEFAULT_ADMIN_MAX_CONNS,
            disable_dashboard: false,
            access: None,
            console: None,
            store: None,
            node_id: None,
            cluster: None,
            cluster_member: None,
            assistant: None,
            tunnel: None,
        }
    }
}

/// fit's default `limits.max_body_bytes`: 16 MiB.
pub const DEFAULT_MAX_BODY_BYTES: u64 = 16 << 20;

/// fit's default `limits.max_streamed_body_bytes`: 1 GiB.
pub const DEFAULT_MAX_STREAMED_BODY_BYTES: u64 = 1 << 30;

/// fit's default `limits.write_stall_timeout`: 30s.
pub const DEFAULT_WRITE_STALL_TIMEOUT: Duration = Duration::from_secs(30);

/// fit's default `limits.max_header_bytes`: 1 MiB.
pub const DEFAULT_MAX_HEADER_BYTES: u64 = 1 << 20;

/// fit's default `limits.max_conns`: the client connections open at once, across every listener.
pub const DEFAULT_LIMITS_MAX_CONNS: u64 = 100_000;

/// fit's default `limits.max_write_queue_bytes`: 32 MiB.
pub const DEFAULT_MAX_WRITE_QUEUE_BYTES: u64 = 32 << 20;

/// fit's `FallbackMaxPendingBytes`: `limits.max_pending_bytes` when it is a share of memory and
/// the memory cannot be read, 256 MiB.
pub const FALLBACK_MAX_PENDING_BYTES: u64 = 256 << 20;

/// A number of bytes, or a share of the memory akit may use: fit's `config.Memory`, which a
/// config writes as an integer or as a string such as `"25%"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Memory {
    /// This many bytes.
    Bytes(u64),
    /// This many hundredths of a percent of the memory, 1 to 10,000 (fit rounds a share to
    /// them: `"12.345%"` is 1,235).
    Share(u32),
}

impl Memory {
    /// The share `p` percent, more than 0 and at most 100 (`None` otherwise, or when it rounds
    /// to 0 hundredths of a percent, as fit refuses `"0.001%"`).
    pub fn percent(p: f64) -> Option<Memory> {
        if !(p > 0.0 && p <= 100.0) {
            return None;
        }
        let h = (p * 100.0).round();
        // In 0..=10_000 after the check above, a whole number: the cast is exact.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let h = h as u32;
        (h >= 1).then_some(Memory::Share(h))
    }

    /// In bytes: a share of `total` bytes of memory (the machine's, or the container's limit
    /// where lower), or `fallback` where the memory could not be read (`total` is `None`); a
    /// share is a byte at least. fit's `Memory.Bytes`.
    pub fn bytes(self, total: Option<u64>, fallback: u64) -> u64 {
        match self {
            Memory::Bytes(n) => n,
            Memory::Share(h) => match total.filter(|t| *t > 0) {
                None => fallback,
                Some(t) => {
                    // `total * h / 10_000` in integers (fit computes it in a float64, to the
                    // same bytes below 2^53); at most i64::MAX, as fit's int64.
                    let v = u128::from(t)
                        .saturating_mul(u128::from(h))
                        .checked_div(10_000)
                        .unwrap_or(0);
                    u64::try_from(v)
                        .unwrap_or(u64::MAX)
                        .min(i64::MAX.unsigned_abs())
                        .max(1)
                }
            },
        }
    }
}

impl std::fmt::Display for Memory {
    /// As a config writes it: its bytes, or its share with `%` (`"50%"`, `"12.5%"`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Memory::Bytes(n) => write!(f, "{n}"),
            Memory::Share(h) => write!(f, "{}%", f64::from(*h) / 100.0),
        }
    }
}

/// fit's default `limits.max_pending_bytes`: half the memory.
pub const DEFAULT_MAX_PENDING_BYTES: Memory = Memory::Share(5000);

/// `limits`, as fit's `config.Limits`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// `max_body_bytes`: the largest request body a listener holds whole before its handler runs;
    /// a larger one gets 413. [`DEFAULT_MAX_BODY_BYTES`] when left out or 0.
    pub max_body_bytes: u64,
    /// `max_streamed_body_bytes`: the largest request body a listener lets stream through to its
    /// handler (such as a proxied upload). When left out or 0: `max_body_bytes` if that was
    /// explicitly written, else [`DEFAULT_MAX_STREAMED_BODY_BYTES`] (1 GiB).
    pub max_streamed_body_bytes: u64,
    /// `max_chunks`: the most chunks an HTTP/1 chunked request body may carry; 0 (no limit) when
    /// left out.
    pub max_chunks: usize,
    /// `max_http2_streams`: the most HTTP/2 streams one connection may have open at once; 0 keeps
    /// akio's default.
    pub max_http2_streams: u32,
    /// `http2_stream_reset_burst`: how many HTTP/2 streams a client may reset (or make the server
    /// reset) in a burst before the connection closes with `GOAWAY ENHANCE_YOUR_CALM`; 0 keeps
    /// akio's default, a negative number disables the limit.
    pub http2_stream_reset_burst: i32,
    /// `http2_stream_reset_rate`: sustained HTTP/2 stream resets allowed per second; 0 keeps
    /// akio's default, a negative number disables the limit.
    pub http2_stream_reset_rate: i32,
    /// `write_stall_timeout` (I17b): how long a response may wait for its client to take what
    /// it was sent before the client loses it. [`DEFAULT_WRITE_STALL_TIMEOUT`] when left out or
    /// 0. A reload applies it to the connections already open too.
    pub write_stall_timeout: Duration,
    /// `max_header_bytes` (I79): the largest request header a listener takes; a larger one gets
    /// 431. [`DEFAULT_MAX_HEADER_BYTES`] when left out or 0. Fixed in each listener's binding,
    /// as `max_body_bytes` ([`Listener::max_header_bytes`]).
    pub max_header_bytes: u64,
    /// `max_conns` (I79): the most client connections the listeners keep open at once, across
    /// all of them; one past it is closed as soon as it is accepted.
    /// [`DEFAULT_LIMITS_MAX_CONNS`] when left out or 0. Takes effect at start, not on a reload.
    pub max_conns: u64,
    /// `max_write_queue_bytes` (I79): the bytes one connection may have queued for its client
    /// before akit refuses it more, the bound on a peer that stops reading.
    /// [`DEFAULT_MAX_WRITE_QUEUE_BYTES`] when left out or 0. Takes effect at start, not on a
    /// reload.
    pub max_write_queue_bytes: u64,
    /// `max_pending_bytes` (I79b): how many bytes of responses may wait, across every
    /// connection, for clients to take them; past it every connection stops reading until some
    /// go (akio's `Config::max_pending_bytes`, akio's ADR-172). A number of bytes or a share of
    /// memory; [`DEFAULT_MAX_PENDING_BYTES`] when left out or 0, and
    /// [`FALLBACK_MAX_PENDING_BYTES`] for a share where the memory cannot be read. Takes effect
    /// at start, not on a reload.
    pub max_pending_bytes: Memory,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            max_streamed_body_bytes: DEFAULT_MAX_STREAMED_BODY_BYTES,
            max_chunks: 0,
            max_http2_streams: 0,
            http2_stream_reset_burst: 0,
            http2_stream_reset_rate: 0,
            write_stall_timeout: DEFAULT_WRITE_STALL_TIMEOUT,
            max_header_bytes: DEFAULT_MAX_HEADER_BYTES,
            max_conns: DEFAULT_LIMITS_MAX_CONNS,
            max_write_queue_bytes: DEFAULT_MAX_WRITE_QUEUE_BYTES,
            max_pending_bytes: DEFAULT_MAX_PENDING_BYTES,
        }
    }
}

/// The most `engine.event_loops`, as fit's schema bounds it.
pub const MAX_EVENT_LOOPS: usize = 1024;

/// The most `engine.read_buffer_size`, as fit's schema bounds it: 64 MiB.
pub const MAX_READ_BUFFER_SIZE: usize = 64 << 20;

/// `engine`, as fit's `config.Engine` (I79, [decision 028]): how the engine that serves the
/// listeners is set up, read onto akio's. Every field is 0 when left out, which keeps akio's
/// default. `loop_wait` and `poll_batch` are refused as not supported yet. Read when akit starts:
/// a change takes a restart, as in fit.
///
/// [decision 028]: https://github.com/lesismal/akit/blob/main/docs/decisions/028-engine-on-akio.md
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Engine {
    /// `event_loops`: the I/O threads each listener's connections are served on (akio's
    /// `Listener::threads`); one a core when 0.
    pub event_loops: usize,
    /// `workers`: the most threads of akio's logical pool, which runs the work that may block
    /// (`PoolConfig::max_threads`); akio's default when 0.
    pub workers: usize,
    /// `min_workers`: the pool's threads kept when idle (`PoolConfig::min_threads`); none when 0.
    pub min_workers: usize,
    /// `task_queue`: the jobs the pool holds waiting for a thread (`PoolConfig::queue_capacity`);
    /// akio's default when 0.
    pub task_queue: usize,
    /// `read_buffer_size`: the bytes a connection reads at a time (akio's `Config::read_buffer`);
    /// 64 KiB when 0.
    pub read_buffer_size: usize,
    /// `write_watermark`: the bytes a connection may have waiting to be written before it stops
    /// reading until they drain (akio's `Config::write_high_watermark`); akio's 256 KiB when 0.
    pub write_watermark: usize,
    /// `backlog`: the length of each listening socket's queue of connections not yet accepted
    /// (akio's `Config::backlog`); akio's 1024 when 0.
    pub backlog: usize,
    /// `kernel_tls_offload`: hand TLS listener TX encryption to Linux kTLS right after the
    /// handshake (`akio::tls::Ktls::SoftwareTx`); off by default. Overridden per listener by
    /// `listeners[].tls.kernel_tls_offload`.
    pub kernel_tls_offload: bool,
    /// `scheduling`, akit's extension (decision 092): how the TCP and Unix-domain listeners'
    /// connections are scheduled on epoll/kqueue (akio's `Listener::scheduling`); `None` leaves
    /// it to akio, whose default is work stealing unless `AKIO_DEFAULT_SCHEDULING` says
    /// otherwise. io_uring listeners run on event loops whatever this says.
    pub scheduling: Option<Scheduling>,
}

/// `engine.scheduling` (decision 092): akio's two ways of running a listener's connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheduling {
    /// `work_stealing`: a pool of workers runs each round of a connection on whichever is free;
    /// the shorter tail (akio's default on epoll/kqueue, ADR-104).
    WorkStealing,
    /// `event_loops`: each connection stays on one I/O thread; more throughput, less CPU.
    EventLoops,
}

/// `access_log`: where and how a line is written for each request, as fit's `config.AccessLog`.
/// Lines are buffered and written by a thread of their own; lines past `buffer_bytes` are
/// dropped and counted. A file output is rotated and its rotated files removed as `rotate` says
/// (I81).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessLog {
    /// `output`: `"stdout"`, `"stderr"`, or the path of a file lines are appended to;
    /// `"stdout"` when left out (or empty).
    pub output: String,
    /// `flush_interval`: how long a line may wait in the buffer before it is written;
    /// [`DEFAULT_FLUSH_INTERVAL`] when left out or 0.
    pub flush_interval: Duration,
    /// `buffer_bytes`: how many bytes of lines may wait to be written; [`DEFAULT_BUFFER_BYTES`]
    /// when left out or 0.
    pub buffer_bytes: usize,
    /// `level`: the least level of the requests written, by their status.
    pub level: AccessLevel,
    /// `format`: how a line is written.
    pub format: LogFormat,
    /// `time_zone`, as written: `local` (or empty, the default), `utc`, or an IANA zone name.
    /// That it names a zone is checked when the log is opened (akit-observe's `Zone::load`).
    pub time_zone: String,
    /// `rotate` (I81): how a file output is rotated and its rotated files removed; none when
    /// left out, and the file grows without bound.
    pub rotate: Option<crate::log::Rotate>,
}

impl AccessLog {
    /// The least status of the responses whose requests are written, by `level`, as fit's
    /// `MinStatus`.
    #[must_use]
    pub fn min_status(&self) -> u16 {
        match self.level {
            AccessLevel::Info => 0,
            AccessLevel::Warn => 400,
            AccessLevel::Error => 500,
        }
    }
}

/// `telemetry`: where akit sends its traces and metrics, over OTLP/HTTP as JSON, and which
/// requests it traces, as fit's `config.Telemetry`, with its defaults filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Telemetry {
    /// `endpoint`: the OTLP/HTTP receiver, `http://` or `https://` and a host and port; traces go
    /// to its `/v1/traces` and metrics to its `/v1/metrics`. [`DEFAULT_TELEMETRY_ENDPOINT`] when
    /// left out; a trailing `/` taken off.
    pub endpoint: String,
    /// `headers_file`: a file of `Name: value` lines sent with each export; none when empty.
    pub headers_file: String,
    /// `ca_file`: the CAs the receiver's certificate is verified with over https; the system's
    /// when empty.
    pub ca_file: String,
    /// `cert_file`: the client certificate sent over https, with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s private key.
    pub key_file: String,
    /// `service_name`: the resource's `service.name`; [`DEFAULT_TELEMETRY_SERVICE_NAME`] when left
    /// out or empty.
    pub service_name: String,
    /// `timeout`: how long an export may take, connecting included;
    /// [`DEFAULT_TELEMETRY_TIMEOUT`] when left out or 0.
    pub timeout: Duration,
    /// `traces`: trace requests; no traces when left out.
    pub traces: Option<TracesExport>,
    /// `metrics`: export the metrics the Admin API's `/metrics` serves every interval; none when
    /// left out.
    pub metrics: Option<MetricsExport>,
}

/// `telemetry.traces`: which requests are traced, and how spans wait to be exported.
#[derive(Debug, Clone)]
pub struct TracesExport {
    /// `sample_ratio`: the share of requests traced among those whose caller did not decide,
    /// from 0 to 1; 0, only those a caller sampled, when left out.
    pub sample_ratio: f64,
    /// `max_queue_bytes`: the most bytes of spans waiting to be exported, besides the batch being
    /// sent; [`DEFAULT_TRACES_MAX_QUEUE_BYTES`] when left out or 0.
    pub max_queue_bytes: usize,
    /// `interval`: how often spans are exported (and sooner when 256 KiB wait);
    /// [`DEFAULT_TRACES_INTERVAL`] when left out or 0.
    pub interval: Duration,
}

impl PartialEq for TracesExport {
    fn eq(&self, other: &Self) -> bool {
        self.sample_ratio.to_bits() == other.sample_ratio.to_bits()
            && self.max_queue_bytes == other.max_queue_bytes
            && self.interval == other.interval
    }
}

impl Eq for TracesExport {}

/// `telemetry.metrics`: how often metrics are exported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricsExport {
    /// `interval`: [`DEFAULT_METRICS_INTERVAL`] when left out or 0.
    pub interval: Duration,
}

/// fit's default `telemetry.endpoint`.
pub const DEFAULT_TELEMETRY_ENDPOINT: &str = "http://127.0.0.1:4318";
/// The default `telemetry.service_name`: fit's `fit`, renamed (decision 037).
pub const DEFAULT_TELEMETRY_SERVICE_NAME: &str = "akit";
/// fit's default `telemetry.timeout`.
pub const DEFAULT_TELEMETRY_TIMEOUT: Duration = Duration::from_secs(10);
/// fit's default `telemetry.traces.max_queue_bytes`: 4 MiB.
pub const DEFAULT_TRACES_MAX_QUEUE_BYTES: usize = 4 << 20;
/// fit's default `telemetry.traces.interval`.
pub const DEFAULT_TRACES_INTERVAL: Duration = Duration::from_secs(5);
/// fit's default `telemetry.metrics.interval`.
pub const DEFAULT_METRICS_INTERVAL: Duration = Duration::from_secs(30);

/// Reads a `headers_file`'s contents, as fit's `config.ParseHeaders`: one `Name: value` a line,
/// blank lines and lines starting with `#` passed over, names and values trimmed.
///
/// # Errors
///
/// The number of the first line that is not a header field, from 1.
pub fn parse_headers(data: &str) -> Result<Vec<(String, String)>, usize> {
    let mut h = Vec::new();
    for (i, line) in data.split('\n').enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, value) = line.split_once(':').unwrap_or((line, ""));
        let name = name.trim();
        if !line.contains(':') || name.is_empty() || name.contains([' ', '\t']) {
            return Err(i.saturating_add(1));
        }
        h.push((name.to_owned(), value.trim().to_owned()));
    }
    Ok(h)
}

/// fit's default `flush_interval`.
pub const DEFAULT_FLUSH_INTERVAL: Duration = Duration::from_secs(1);
/// fit's default `buffer_bytes`: 4 MiB.
pub const DEFAULT_BUFFER_BYTES: usize = 4 << 20;

/// `access_log.level`: a response with a status below 400 is info, a 4xx warn, a 5xx error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccessLevel {
    /// `info`, the default: every request.
    #[default]
    Info,
    /// `warn`: the requests answered with 4xx and 5xx.
    Warn,
    /// `error`: the requests answered with 5xx.
    Error,
}

/// `access_log.format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogFormat {
    /// `json`, the default: a JSON object a line.
    #[default]
    Json,
    /// `text`: `time=… level=… msg=access` and the fields as `key=value` (logfmt).
    Text,
    /// `line`: the time and level, then `access` and the fields as `key=value`, as fit's own log
    /// writes lines.
    Line,
}

/// A set of servers requests can be proxied to, and how the connections to them are kept, as
/// fit's `config.Upstream`. The limits hold fit's defaults where the config leaves them out (or,
/// for `max_conns` and `max_pending`, sets 0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    /// `name`, unique among the upstreams, by which handlers refer to this one.
    pub name: String,
    /// `addresses`: each server's host and port, as `"10.0.0.1:8080"` or `"backend:80"`.
    pub addresses: Vec<String>,
    /// `max_conns`: the most connections open, or being opened, to one address; a request past
    /// it waits for one. [`DEFAULT_MAX_CONNS`] when left out or 0.
    pub max_conns: usize,
    /// `max_pending`: how many requests may wait for a connection to one address once its
    /// `max_conns` are busy; one more is refused at once. [`DEFAULT_MAX_PENDING`] when left out
    /// or 0.
    pub max_pending: usize,
    /// `max_idle_conns`: idle connections to one address kept for later requests; 0 keeps none.
    /// [`DEFAULT_MAX_IDLE_CONNS`] when left out.
    pub max_idle_conns: usize,
    /// `idle_timeout`: how long an idle connection is kept. [`DEFAULT_IDLE_TIMEOUT`] when left
    /// out or 0.
    pub idle_timeout: Duration,
    /// `connect_timeout`: how long opening a connection may take. [`DEFAULT_CONNECT_TIMEOUT`]
    /// when left out or 0.
    pub connect_timeout: Duration,
    /// `weights`: each address's weight, from 1 to 1000, in the order of `addresses`; empty when
    /// left out, which weighs each address 1.
    pub weights: Vec<u32>,
    /// `load_balancing`: how requests are spread over the addresses. When left out, fit's
    /// default: [`LoadBalancing::RoundRobin`], or [`LoadBalancing::WeightedRoundRobin`] when an
    /// address weighs other than 1.
    pub load_balancing: LoadBalancing,
    /// `hash_key`: with [`LoadBalancing::HeaderHash`], the header, and with
    /// [`LoadBalancing::CookieHash`], the cookie, whose value requests are hashed by; empty for
    /// the other policies.
    pub hash_key: String,
    /// `sticky_cookie`: the cookie that keeps each client on one address (I36); `None`, no
    /// cookie, when left out.
    pub sticky_cookie: Option<StickyCookie>,
    /// `max_fails`: how many failed requests to an address within `fail_timeout` take it out of
    /// rotation for `fail_timeout`, as nginx's `max_fails`; 0 keeps every address in rotation.
    /// [`DEFAULT_MAX_FAILS`] when left out.
    pub max_fails: usize,
    /// `fail_timeout`: the window `max_fails` are counted in, and how long an address that
    /// reached them stays out. [`DEFAULT_FAIL_TIMEOUT`] when left out or 0.
    pub fail_timeout: Duration,
    /// `health_check`: probes of each address on a schedule, which take one that fails them out
    /// of rotation until it passes them again (I35); `None`, no probes, when left out. Probes
    /// and `max_fails` take an address out each on their own account.
    pub health_check: Option<HealthCheck>,
    /// `response_timeout`: how long a whole exchange may take, from the request's start, waiting
    /// for a connection included, to the end of its response's body: one past it before its
    /// response began is answered 504, and one past it later is cut short.
    /// [`DEFAULT_RESPONSE_TIMEOUT`] when left out or 0.
    pub response_timeout: Duration,
    /// `response_header_timeout` (I17b): how long the upstream may take, once the request is
    /// sent whole, to begin its response; one past it is answered 504.
    /// [`DEFAULT_RESPONSE_HEADER_TIMEOUT`] when left out or 0.
    pub response_header_timeout: Duration,
    /// `response_idle_timeout` (I17b): how long the upstream may go silent in the middle of a
    /// response's body (the time the proxy holds its reads for a slow client aside); the
    /// response is then cut short. [`DEFAULT_RESPONSE_IDLE_TIMEOUT`] when left out or 0.
    pub response_idle_timeout: Duration,
    /// `protocol`: how requests reach the upstream (I18). [`UpstreamProtocol::Http11`] when
    /// left out.
    pub protocol: UpstreamProtocol,
    /// `tls_server_name` (I54): with [`UpstreamProtocol::H2`], the name the servers'
    /// certificates are checked against, and sent in SNI; empty when left out, which takes each
    /// address's host.
    pub tls_server_name: String,
    /// `tls_ca_file` (I54): with h2, a PEM file of the certificates the servers' are checked
    /// against, in place of the system's roots; empty when left out. Read, and watched, when the
    /// config is compiled.
    pub tls_ca_file: String,
    /// `tls_cert_file` (I54): with h2, a PEM file of the client certificate, and the chain after
    /// it, presented to servers that ask for one (mutual TLS); given with `tls_key_file`, or
    /// neither is. Empty when left out.
    pub tls_cert_file: String,
    /// `tls_key_file` (I54): the PEM file of `tls_cert_file`'s private key; empty when left out.
    pub tls_key_file: String,
    /// `deny_internal` (I233): refuse to connect to loopback, link-local (including cloud metadata
    /// addresses), unspecified, multicast, or the host's own address.
    pub deny_internal: bool,
}

/// An upstream's `protocol`: how requests reach its servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum UpstreamProtocol {
    /// `http/1.1`, in the clear.
    #[default]
    Http11,
    /// `h2c`: HTTP/2 in the clear, with prior knowledge, which the servers must expect.
    H2c,
    /// `h2`: HTTP/2 over TLS, offered through ALPN. fit falls back to HTTP/1.1 when a server
    /// does not choose h2; akit's h2 client cannot yet (akio API request A53).
    H2,
}

impl UpstreamProtocol {
    /// The protocol's name in the config.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            UpstreamProtocol::Http11 => "http/1.1",
            UpstreamProtocol::H2c => "h2c",
            UpstreamProtocol::H2 => "h2",
        }
    }

    /// Whether requests go over HTTP/2.
    #[must_use]
    pub fn is_h2(self) -> bool {
        matches!(self, UpstreamProtocol::H2c | UpstreamProtocol::H2)
    }
}

/// An upstream's active health check, as fit's `config.HealthCheck`: a probe sent to each of its
/// addresses every `interval`. Every duration and count holds its default where the config
/// leaves it out (or sets 0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthCheck {
    /// `type`: what a probe does. [`HealthCheckType::Http`] when left out.
    pub kind: HealthCheckType,
    /// `path`: with http, the path, and query, a probe asks for; `/` when left out.
    pub path: String,
    /// `host`: with http, the `Host` field a probe sends; the address's host when left out.
    pub host: Option<String>,
    /// `port`: the port probes go to, in place of each address's own.
    pub port: Option<u16>,
    /// `expect_status`: with http, the statuses that pass; any from 200 to 399 when empty.
    pub expect_status: Vec<u16>,
    /// `interval`: from the start of one probe of an address to the start of the next.
    /// [`DEFAULT_HEALTH_INTERVAL`] when left out or 0.
    pub interval: Duration,
    /// `timeout`: how long a probe may take, connecting included, before it fails; no longer
    /// than `interval`. [`DEFAULT_HEALTH_TIMEOUT`] when left out or 0.
    pub timeout: Duration,
    /// `jitter`: up to how much longer than `interval` each wait between probes may be, chosen
    /// at random each time; less than `interval`. A tenth of `interval` when left out or 0.
    pub jitter: Duration,
    /// `fails`: probes in a row that must fail to take an address out of rotation.
    /// [`DEFAULT_HEALTH_THRESHOLD`] when left out or 0.
    pub fails: usize,
    /// `passes`: probes in a row that must pass to put an address that was out back in.
    /// [`DEFAULT_HEALTH_THRESHOLD`] when left out or 0.
    pub passes: usize,
}

impl HealthCheck {
    /// Whether an http probe answered with `status` passes: one of `expect_status`, or any from
    /// 200 to 399 without it.
    #[must_use]
    pub fn expects(&self, status: u16) -> bool {
        if self.expect_status.is_empty() {
            (200..400).contains(&status)
        } else {
            self.expect_status.contains(&status)
        }
    }
}

/// A health check's `type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum HealthCheckType {
    /// `http`: a `GET` request, passing on an expected status.
    #[default]
    Http,
    /// `tcp`: passes once a connection opens.
    Tcp,
}

/// fit's default health check `interval`.
pub const DEFAULT_HEALTH_INTERVAL: Duration = Duration::from_secs(5);
/// fit's default health check `timeout`.
pub const DEFAULT_HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
/// fit's default health check `fails` and `passes`.
pub const DEFAULT_HEALTH_THRESHOLD: usize = 2;

impl Upstream {
    /// The weight of the address at `i`: its `weights` entry, or 1.
    #[must_use]
    pub fn weight(&self, i: usize) -> u32 {
        self.weights.get(i).copied().unwrap_or(1)
    }
}

/// An upstream's `sticky_cookie`, as fit's `config.StickyCookie`: a request whose cookie names an
/// address that is up goes there, and any other gets the cookie for the address it went to. The
/// cookie's value is a hash of the address, the same in every akit (and fit) with the same
/// addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickyCookie {
    /// `name`: the cookie's name; [`DEFAULT_STICKY_COOKIE_NAME`] when left out or empty.
    pub name: String,
    /// `path`: the cookie's `Path`; `/` when left out or empty.
    pub path: String,
    /// `max_age`: how long the client keeps the cookie, as its `Max-Age`; `None`, until the
    /// browser closes, when left out or 0.
    pub max_age: Option<Duration>,
    /// `secure`: mark the cookie `Secure`. It is always `HttpOnly` and `SameSite=Lax`.
    pub secure: bool,
}

/// The default sticky cookie name: fit's `akit_sticky`, renamed (decision 037).
pub const DEFAULT_STICKY_COOKIE_NAME: &str = "akit_sticky";

/// An upstream's `load_balancing` policy: each of fit's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum LoadBalancing {
    /// `round_robin`: the addresses in turn.
    #[default]
    RoundRobin,
    /// `weighted_round_robin`: in turn by weight, smoothly, as nginx does.
    WeightedRoundRobin,
    /// `least_conn`: to the address with the fewest requests under way for its weight.
    LeastConn,
    /// `random`: at random, by weight.
    Random,
    /// `p2c`: the less busy for its weight of two addresses drawn at random.
    P2c,
    /// `ip_hash`: a consistent hash of the client's IP address.
    IpHash,
    /// `uri_hash`: a consistent hash of the request's path and query.
    UriHash,
    /// `header_hash`: a consistent hash of the header `hash_key` names; a request without it goes
    /// in turn.
    HeaderHash,
    /// `cookie_hash`: a consistent hash of the cookie `hash_key` names; a request without it goes
    /// in turn.
    CookieHash,
}

impl LoadBalancing {
    /// The policy's name in the config.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            LoadBalancing::RoundRobin => "round_robin",
            LoadBalancing::WeightedRoundRobin => "weighted_round_robin",
            LoadBalancing::LeastConn => "least_conn",
            LoadBalancing::Random => "random",
            LoadBalancing::P2c => "p2c",
            LoadBalancing::IpHash => "ip_hash",
            LoadBalancing::UriHash => "uri_hash",
            LoadBalancing::HeaderHash => "header_hash",
            LoadBalancing::CookieHash => "cookie_hash",
        }
    }

    /// Whether it hashes a key of the request onto a ring of the addresses.
    #[must_use]
    pub fn is_hash(self) -> bool {
        matches!(
            self,
            LoadBalancing::IpHash
                | LoadBalancing::UriHash
                | LoadBalancing::HeaderHash
                | LoadBalancing::CookieHash
        )
    }
}

/// The most an address of an upstream may weigh (fit's `max` on `weights`).
pub const MAX_WEIGHT: u32 = 1000;

/// fit's default `max_conns`: large enough that high concurrency against a slow upstream does not
/// reach it, and still a bound.
pub const DEFAULT_MAX_CONNS: usize = 10_000;
/// fit's default `max_pending`.
pub const DEFAULT_MAX_PENDING: usize = 50_000;
/// fit's default `max_idle_conns`.
pub const DEFAULT_MAX_IDLE_CONNS: usize = 32;
/// fit's default `idle_timeout`.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's default `connect_timeout`.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// fit's default `max_fails`.
pub const DEFAULT_MAX_FAILS: usize = 1;
/// fit's default `fail_timeout`.
pub const DEFAULT_FAIL_TIMEOUT: Duration = Duration::from_secs(10);
/// fit's default `response_timeout`.
pub const DEFAULT_RESPONSE_TIMEOUT: Duration = Duration::from_secs(3600);
/// fit's default `response_header_timeout`.
pub const DEFAULT_RESPONSE_HEADER_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's default `response_idle_timeout`.
pub const DEFAULT_RESPONSE_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// One address akit listens on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listener {
    /// `name`, which routes refer to.
    pub name: String,
    /// `address`, a host and port as in `":8080"` or `"127.0.0.1:8080"`.
    pub address: String,
    /// `protocols`; fit's default when left out: HTTP/1.1 alone, or HTTP/1.1 and h2 with `tls`.
    pub protocols: Vec<Protocol>,
    /// `tls`: the listener serves HTTPS, with these certificates.
    pub tls: Option<Tls>,
    /// The config's `limits.max_body_bytes`, which fit fixes in each listener's binding: a
    /// reload that changes it changes every listener, as fit's `binding.same` compares it.
    pub max_body_bytes: u64,
    /// The config's `limits.max_streamed_body_bytes`, fixed in each listener's binding.
    pub max_streamed_body_bytes: u64,
    /// The config's `limits.max_chunks`, fixed in each listener's binding.
    pub max_chunks: usize,
    /// The config's `limits.max_http2_streams`, fixed in each listener's binding.
    pub max_http2_streams: u32,
    /// The config's `limits.http2_stream_reset_burst`, fixed in each listener's binding.
    pub http2_stream_reset_burst: i32,
    /// The config's `limits.http2_stream_reset_rate`, fixed in each listener's binding.
    pub http2_stream_reset_rate: i32,
    /// The config's `limits.max_header_bytes` (I79), fixed in each listener's binding as
    /// `max_body_bytes` is.
    pub max_header_bytes: u64,
    /// When not 0, the HTTPS port every request this listener in the clear takes is redirected
    /// to with a 308, but for ACME's HTTP-01 challenges; it serves no routes. Only the listener
    /// HTTPS by default makes (`auto_https`, I33) has one; 0 for every listener written.
    pub redirect_https: u16,
    /// `proxy_protocol` (I52): the proxies whose connections begin with a PROXY protocol header
    /// naming the client, for a listener of `tcp` or of HTTP over TCP.
    pub proxy_protocol: Option<ListenerProxyProtocol>,
    /// `socks` (I55): who may use the listener's `socks` protocol and where it connects them;
    /// set exactly when its protocols include `socks`.
    pub socks: Option<ForwardProxy>,
    /// `sockmap` (I51b), an akit extension fit does not have ([decision 010]): the `tcp`
    /// services' connections this listener accepts are spliced in the kernel (akio's eBPF
    /// sockmap relay) where the kernel and akit's privileges allow, and relayed in userspace
    /// otherwise. Only for a listener whose protocols include `tcp`; false when left out.
    ///
    /// [decision 010]: https://github.com/lesismal/akit/blob/main/docs/decisions/010-sockmap-relay.md
    pub sockmap: bool,
    /// `access` (I85): the client addresses the listener serves, deciding before the global
    /// access ([`Access`]).
    pub access: Option<Access>,
    /// `disabled` (I231): keep the listener, its routes and its services in the config without
    /// binding its address.
    pub disabled: bool,
    /// Whether automatic HTTPS generated this listener (never true for listeners written in config).
    pub auto_generated: bool,
}

/// Who may use a forward proxy, SOCKS (a listener's `socks`) or HTTP CONNECT (the
/// `forward_proxy` handler), and where it may connect them to: fit's `config.ForwardProxy`
/// (I55).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardProxy {
    /// `clients`: the addresses and networks of the clients that may use the proxy.
    pub clients: Vec<Network>,
    /// `allow`: the destinations the proxy connects to. Left out, every destination `deny` does
    /// not hold, but for loopback, link-local, unspecified and multicast addresses and the
    /// host's own, which a network here must name.
    pub allow: Vec<Destination>,
    /// `deny`: destinations refused, whatever `allow` holds.
    pub deny: Vec<Destination>,
    /// `ports`: the destination ports allowed; any when empty.
    pub ports: Vec<u16>,
    /// `connect_timeout`: how long resolving and connecting to a destination may take;
    /// [`DEFAULT_FORWARD_CONNECT_TIMEOUT`] when left out.
    pub connect_timeout: Duration,
    /// `idle_timeout`: how long a proxied connection may carry nothing either way;
    /// [`DEFAULT_FORWARD_IDLE_TIMEOUT`] when left out.
    pub idle_timeout: Duration,
}

/// fit's `DefaultForwardConnectTimeout`.
pub const DEFAULT_FORWARD_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// fit's `DefaultForwardIdleTimeout`.
pub const DEFAULT_FORWARD_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// A forward proxy's destination in `allow` or `deny`, as fit's `dests.add` reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// An IP address or CIDR range, which also holds the address a host name resolves to.
    Network(Network),
    /// A host name, in lower case and without a trailing dot.
    Name(String),
    /// `*.example.com`: every name below `example.com`, kept as the suffix `.example.com`, in
    /// lower case.
    Suffix(String),
}

/// A listener's `proxy_protocol`, as fit's `config.ProxyProtocol`: a connection from one of
/// `trusted` must begin with a PROXY protocol header, of version 1 or 2, within 10s, and is
/// served as from the client it names; one from elsewhere is served as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenerProxyProtocol {
    /// `trusted`: the addresses and networks of the proxies that send the header.
    pub trusted: Vec<Network>,
}

impl ListenerProxyProtocol {
    /// Whether a connection from `ip` is one of a trusted proxy's (an IPv4-mapped address taken
    /// as the IPv4 address it maps).
    #[must_use]
    pub fn trusts(&self, ip: IpAddr) -> bool {
        let ip = unmap(ip);
        self.trusted.iter().any(|n| n.contains(ip))
    }
}

/// A listener's TLS: its certificates from files, chosen by the name a client asks for (SNI),
/// and how it authenticates clients. As fit's, it allows TLS 1.2 and 1.3, with only AEAD cipher
/// suites with forward secrecy for 1.2 (ECDHE with AES-GCM or ChaCha20-Poly1305).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tls {
    /// `certificates`: a client is given the first whose names match the one it asks for, or the
    /// first of all when none does or it asks for none.
    pub certificates: Vec<Certificate>,
    /// `client_auth`: ask clients for certificates and verify them (mutual TLS).
    pub client_auth: Option<ClientAuth>,
    /// `max_version`: the newest TLS version allowed; 1.3 when left out.
    pub max_version: TlsVersion,
    /// `acme`: host names whose certificates are obtained with ACME (I31), as the top-level
    /// `acme` says. A client asking for one is given its certificate once there is one; until
    /// then, and for other names, the certificates from files.
    pub acme: Vec<String>,
    /// `on_demand`: a certificate is obtained during the handshake for a name a client asks for
    /// that neither the files nor `acme` have, as the top-level `acme.on_demand` allows (I34).
    pub on_demand: bool,
    /// `kernel_tls_offload`: per-listener override of `engine.kernel_tls_offload` (`None` inherits
    /// `engine.kernel_tls_offload`).
    pub kernel_tls_offload: Option<bool>,
}

impl Tls {
    /// Whether `self` has at least one enabled certificate (I225).
    #[must_use]
    pub fn has_certificates(&self) -> bool {
        self.certificates.iter().any(|c| !c.disabled)
    }
}

/// A certificate and its key, from PEM files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Certificate {
    /// `cert_file`: the certificate, followed by any intermediates.
    pub cert_file: String,
    /// `key_file`: its private key.
    pub key_file: String,
    /// `disabled` (I225): kept in the config but neither loaded nor watched.
    pub disabled: bool,
}

/// How a TLS listener authenticates its clients by their certificates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientAuth {
    /// `ca_files`: PEM files of the authorities a client's certificate must chain to.
    pub ca_files: Vec<String>,
    /// `mode`: `require` when left out.
    pub mode: ClientAuthMode,
}

/// `client_auth.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientAuthMode {
    /// `require`: a client without a valid certificate is refused in the handshake.
    Require,
    /// `verify_if_given`: a client may send none, but one it sends must be valid.
    VerifyIfGiven,
}

/// A TLS version, as `max_version` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsVersion {
    /// `1.2`.
    Tls12,
    /// `1.3`.
    Tls13,
}

/// A protocol a listener serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// `http/1.1`.
    Http11,
    /// `h2c`, HTTP/2 in the clear.
    H2c,
    /// `h2`, HTTP/2 over TLS, chosen through ALPN; needs `tls`.
    H2,
    /// `h3`, HTTP/3 over QUIC, on the listener's port in UDP and announced to its HTTP/1 and
    /// HTTP/2 clients with `Alt-Svc`; needs `tls`.
    H3,
    /// `tcp`, raw TCP, whose connections the service that lists the listener proxies (I51);
    /// beside HTTP, told apart from it by what a client sends first (I53).
    Tcp,
    /// `udp`, alone: each client address a session, whose datagrams the service that lists the
    /// listener proxies (I51).
    Udp,
    /// `socks`: a SOCKS5, SOCKS4 and SOCKS4a forward proxy, as the listener's `socks` allows
    /// (I55); beside HTTP and `tcp`, told apart from them by what a client sends first.
    Socks,
}

impl Protocol {
    /// The name the config writes.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::Http11 => "http/1.1",
            Protocol::H2c => "h2c",
            Protocol::H2 => "h2",
            Protocol::H3 => "h3",
            Protocol::Tcp => "tcp",
            Protocol::Udp => "udp",
            Protocol::Socks => "socks",
        }
    }

    /// Whether it is one of HTTP's: HTTP/1.1, h2c, h2 or h3.
    #[must_use]
    pub fn is_http(self) -> bool {
        !matches!(self, Protocol::Tcp | Protocol::Udp | Protocol::Socks)
    }
}

/// A layer 4 service (I51): it proxies the connections of its `tcp` listeners, and the sessions
/// of its `udp` listeners, to an address of its upstream, as fit's `config.Service`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// `name`, unique among the services.
    pub name: String,
    /// `listeners`: the names of the `tcp` and `udp` listeners whose connections it takes; a
    /// listener is one service's.
    pub listeners: Vec<String>,
    /// `upstream`: the name of the upstream connections go to.
    pub upstream: String,
    /// `idle_timeout`, when given: how long a connection or session may carry nothing either
    /// way before both sides are closed ([`Service::idle`], [`Service::udp_idle`]).
    pub idle_timeout: Option<Duration>,
    /// `max_conns`: the most connections and sessions it proxies at once;
    /// [`DEFAULT_SERVICE_MAX_CONNS`] when left out or 0.
    pub max_conns: usize,
    /// `server_names` (I52): the server names of the TLS connections it takes from its `tcp`
    /// listeners, by their ClientHello, without terminating them; `*.example.com` takes the
    /// names one label below `example.com`. In lower case, without a trailing dot. Empty: the
    /// connections no other service's names take.
    pub server_names: Vec<String>,
    /// `proxy_protocol` (I52): the PROXY protocol header sent first on each upstream
    /// connection, naming the client and the address it connected to.
    pub proxy_protocol: Option<ProxyVersion>,
    /// `access` (I86): the client addresses the service takes, deciding before its listener's
    /// access and the global one ([`Access`]).
    pub access: Option<Access>,
}

/// A version of the PROXY protocol: a service's `proxy_protocol`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyVersion {
    /// `v1`, a line of text.
    V1,
    /// `v2`, binary.
    V2,
}

/// fit's default `idle_timeout` of a service's TCP connections.
pub const DEFAULT_SERVICE_IDLE_TIMEOUT: Duration = Duration::from_secs(600);
/// fit's default `idle_timeout` of a service's UDP sessions.
pub const DEFAULT_SERVICE_UDP_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's default `max_conns` of a service.
pub const DEFAULT_SERVICE_MAX_CONNS: usize = 10_000;

impl Service {
    /// The idle timeout of a TCP connection: `idle_timeout`, or 10 minutes.
    #[must_use]
    pub fn idle(&self) -> Duration {
        self.idle_timeout.unwrap_or(DEFAULT_SERVICE_IDLE_TIMEOUT)
    }

    /// The idle timeout of a UDP session: `idle_timeout`, or 1 minute.
    #[must_use]
    pub fn udp_idle(&self) -> Duration {
        self.idle_timeout
            .unwrap_or(DEFAULT_SERVICE_UDP_IDLE_TIMEOUT)
    }
}

/// fit's default protocols for a listener without TLS: HTTP/1.1 alone (fit's
/// `config.DefaultProtocols`).
pub const DEFAULT_PROTOCOLS: [Protocol; 1] = [Protocol::Http11];

/// fit's default protocols for a listener with TLS: HTTP/1.1 and h2 (fit's
/// `config.DefaultTLSProtocols`).
pub const DEFAULT_TLS_PROTOCOLS: [Protocol; 2] = [Protocol::Http11, Protocol::H2];

/// One route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// `name`, optional.
    pub name: Option<String>,
    /// `listeners` the route serves on; every HTTP listener when empty.
    pub listeners: Vec<String>,
    /// `priority`: higher first; routes of equal priority, most specific first.
    pub priority: i64,
    /// `match`; every request when left out.
    pub matcher: Option<Match>,
    /// `middleware`, in the order written: the first is the outermost, the first a request goes
    /// through (I40). Each is one of [`Handler`]'s middleware variants ([`Handler::is_middleware`]).
    pub middleware: Vec<Handler>,
    /// `handler`.
    pub handler: Handler,
    /// `access` (I85): the client addresses the route serves, deciding before its listener's
    /// access and the global one; a request it refuses is answered 403.
    pub access: Option<Access>,
}

/// What a route matches.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Match {
    /// `host`: exact names, or `*.` / `**.` wildcards.
    pub host: Vec<String>,
    /// `path`: exact paths, or prefixes ending in `*`.
    pub path: Vec<String>,
    /// `path_regexp`: regular expressions matched against the path, anywhere in it unless
    /// anchored.
    pub path_regexp: Vec<String>,
    /// `method`: methods, compared as written.
    pub method: Vec<String>,
    /// `header`: header names (ignoring case), each with the values one of its fields must have
    /// (any value when none are listed), in the order written.
    pub header: Vec<(String, Vec<String>)>,
    /// `query`: query parameters, alike, compared once unescaped.
    pub query: Vec<(String, Vec<String>)>,
    /// `remote_ip`: IP addresses and CIDR prefixes the connection's peer must be in.
    pub remote_ip: Vec<String>,
    /// `expr`: an expression the request must match (`akit_router::Expr`); empty when not set.
    pub expr: String,
}

/// A module of a route and its params: its handler (`respond`, `static`, `proxy`) or, from I40,
/// one of its middleware (`rewrite`, `redirect`, `headers`). One type for both, as akit-runtime's
/// registry provisions every module from the same params type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handler {
    /// `respond`: a fixed status, header fields and body.
    Respond(Respond),
    /// `static`: the files under a root directory.
    Static(Static),
    /// `proxy`: requests forwarded to an upstream (I15).
    Proxy(Proxy),
    /// `fastcgi`: requests answered by a FastCGI application, as PHP-FPM is (I75).
    FastCgi(crate::fastcgi::FastCgi),
    /// `webdav`: a directory served over WebDAV (I216).
    WebDav(crate::webdav::WebDav),
    /// `forward_proxy`: HTTP CONNECT tunnels to where its rules allow (I55).
    ForwardProxy(ForwardProxy),
    /// `websockify`: bridges a WebSocket to a TCP service.
    Websockify(crate::websockify::Websockify),
    /// `whip`: WebRTC streams published with WHIP (RFC 9725) into `webrtc.media` (I110).
    Whip(crate::webrtc::WhipWhep),
    /// `whep`: the streams of `webrtc.media` played with WHEP (I110).
    Whep(crate::webrtc::WhipWhep),
    /// `webrtc_proxy`: WHIP and WHEP passed to the media servers of an upstream, their peers'
    /// media through `webrtc.proxy` (I110).
    WebRtcProxy(crate::webrtc::WebRtcProxyHandler),
    /// The `rewrite` middleware: the request's path changed before the handler sees it (I40).
    Rewrite(Rewrite),
    /// The `redirect` middleware: requests answered with a redirect (I40).
    Redirect(Redirect),
    /// The `headers` middleware: request and response header fields changed (I40).
    Headers(Headers),
    /// The `rate_limit` middleware: requests a second by key, by token bucket (I41).
    RateLimit(RateLimit),
    /// The `concurrency_limit` middleware: requests under way at once (I41).
    ConcurrencyLimit(ConcurrencyLimit),
    /// The `body_limit` middleware: the size of a request's body (I41).
    BodyLimit(BodyLimit),
    /// The `basic_auth` middleware: a user name and password, checked against bcrypt hashes
    /// (I42).
    BasicAuth(BasicAuth),
    /// The `client_cert` middleware: a client certificate the listener verified (I42).
    ClientCert(ClientCert),
    /// The `forward_auth` middleware: an auth service asked whether a request may go on (I43).
    ForwardAuth(ForwardAuth),
    /// The `circuit_breaker` middleware: requests stopped while too many fail (I45).
    CircuitBreaker(CircuitBreaker),
    /// The `compress` middleware: responses compressed as they are written (I47).
    Compress(Compress),
    /// The `jwt` middleware: a JSON Web Token checked with keys from files or a JWK set (I44).
    Jwt(Jwt),
    /// The `cache` middleware: responses kept and answered from by RFC 9111's rules (I67).
    Cache(Cache),
    /// The `wasm` middleware: a WebAssembly plugin of akit's ABI run for each request, on a pool
    /// of its own (I71).
    Wasm(crate::wasm::Wasm),
    /// The `httpflv` handler: the streaming role's streams as HTTP-FLV and WebSocket-FLV (I123).
    HttpFlv(crate::media::HttpFlv),
    /// The `hls` handler: the streaming role's streams over HLS (I123).
    Hls(crate::media::Hls),
    /// The `stream_whip` handler: WHIP publishes into the streaming role's hub (I124).
    StreamWhip(crate::media::StreamRtc),
    /// The `stream_whep` handler: WHEP plays the streaming role's streams (I124).
    StreamWhep(crate::media::StreamRtc),
    /// The `media_pages` handler: akit's media pages, their login and room API (I125).
    MediaPages(crate::media::MediaPages),
    /// The `vod` handler: a media library's items as video on demand over HLS (I142).
    Vod(crate::medialib::Vod),
    /// The `media_tokens` handler: tokens signed in batches, a key revoked (I143).
    MediaTokens(crate::media::MediaTokens),
    /// The `bt_stream` handler: a torrent's file served with Range while it downloads (I155).
    BtStream(crate::bittorrent::BtStream),
    /// The `sync_ingest` handler: bodies handed to a sync pipeline's `http` source, answered
    /// once its sinks have their records (I178).
    SyncIngest(crate::sync::SyncIngest),
    /// A module akit's config model does not know: one built in with `akit build` (I70), its
    /// params kept as written for the module to decode. Whether the binary has it is the
    /// registry's to say, when the config is compiled, as fit's `module.Load` says.
    Module(ModuleRef),
}

/// A module the config model does not know ([`Handler::Module`]): its name and its params, as
/// written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleRef {
    /// `module`: the name, which the registry looks up in its kind's namespace.
    pub name: String,
    /// Whether it is one of a route's `middleware` rather than its handler.
    pub middleware: bool,
    /// `params`, as written; `None` when left out.
    pub params: Option<crate::value::Value>,
}

impl Handler {
    /// The module's name, as the config writes it in `module`.
    #[must_use]
    pub fn module(&self) -> &str {
        match self {
            Handler::Module(m) => &m.name,
            Handler::Respond(_) => "respond",
            Handler::Static(_) => "static",
            Handler::Proxy(_) => "proxy",
            Handler::FastCgi(_) => "fastcgi",
            Handler::WebDav(_) => "webdav",
            Handler::HttpFlv(_) => "httpflv",
            Handler::Hls(_) => "hls",
            Handler::StreamWhip(_) => "stream_whip",
            Handler::StreamWhep(_) => "stream_whep",
            Handler::MediaPages(_) => "media_pages",
            Handler::Vod(_) => "vod",
            Handler::MediaTokens(_) => "media_tokens",
            Handler::BtStream(_) => "bt_stream",
            Handler::SyncIngest(_) => "sync_ingest",
            Handler::ForwardProxy(_) => "forward_proxy",
            Handler::Websockify(_) => "websockify",
            Handler::Whip(_) => "whip",
            Handler::Whep(_) => "whep",
            Handler::WebRtcProxy(_) => "webrtc_proxy",
            Handler::Rewrite(_) => "rewrite",
            Handler::Redirect(_) => "redirect",
            Handler::Headers(_) => "headers",
            Handler::RateLimit(_) => "rate_limit",
            Handler::ConcurrencyLimit(_) => "concurrency_limit",
            Handler::BodyLimit(_) => "body_limit",
            Handler::BasicAuth(_) => "basic_auth",
            Handler::ClientCert(_) => "client_cert",
            Handler::ForwardAuth(_) => "forward_auth",
            Handler::CircuitBreaker(_) => "circuit_breaker",
            Handler::Compress(_) => "compress",
            Handler::Jwt(_) => "jwt",
            Handler::Cache(_) => "cache",
            Handler::Wasm(_) => "wasm",
        }
    }

    /// Whether the module is a middleware (in a route's `middleware`) rather than a handler.
    #[must_use]
    pub fn is_middleware(&self) -> bool {
        matches!(
            self,
            Handler::Rewrite(_)
                | Handler::Redirect(_)
                | Handler::Headers(_)
                | Handler::RateLimit(_)
                | Handler::ConcurrencyLimit(_)
                | Handler::BodyLimit(_)
                | Handler::BasicAuth(_)
                | Handler::ClientCert(_)
                | Handler::ForwardAuth(_)
                | Handler::CircuitBreaker(_)
                | Handler::Compress(_)
                | Handler::Jwt(_)
                | Handler::Cache(_)
                | Handler::Wasm(_)
                | Handler::Module(ModuleRef {
                    middleware: true,
                    ..
                })
        )
    }
}

/// The `rewrite` middleware's params, as fit's `middleware/rewrite`: a prefix stripped, each
/// match of `regexp` replaced, a prefix added, in that order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rewrite {
    /// `strip_prefix`: prefixes, each starting with `/`; the first the path starts with, at a
    /// segment boundary, is removed. None when left out.
    pub strip_prefix: Vec<String>,
    /// `regexp`: a regular expression (checked when the config is read); each match in the
    /// decoded path is replaced with `replacement`. Empty when left out.
    pub regexp: String,
    /// `replacement`: what replaces each match, with `$1`, `${name}` for the regexp's groups and
    /// `$$` for `$` (Go's `Regexp.Expand`). Needs a `regexp`.
    pub replacement: String,
    /// `add_prefix`: a prefix put before the path, starting with `/` and not ending with one;
    /// empty when left out.
    pub add_prefix: String,
}

/// The `redirect` middleware's params, as fit's `middleware/redirect`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirect {
    /// `to`: where to, with `{scheme}`, `{host}`, `{path}`, `{query}` and `{uri}` standing for
    /// the request's and, with a `regexp`, `$1` or `${name}` for its groups (`$$` for `$`, Go's
    /// `Regexp.Expand`).
    pub to: String,
    /// `status`: 301, 302, 303, 307 or 308; 302 when left out.
    pub status: u16,
    /// `regexp`: what the escaped path must match for the request to be redirected; every
    /// request is when empty.
    pub regexp: String,
}

/// The `headers` middleware's params, as fit's `middleware/headers`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Headers {
    /// `request`: changes to the request's fields, made before the handler sees them.
    pub request: HeaderOps,
    /// `response`: changes to the response's fields, made just before it is sent.
    pub response: HeaderOps,
}

/// Changes to a header, as fit's `headers.Ops`: deletions first, then fields set, then fields
/// added. Names are as written, checked to be HTTP tokens; values are checked to hold no line
/// break or NUL.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HeaderOps {
    /// `set`: fields each replacing any of the same name, sorted by name.
    pub set: Vec<(String, String)>,
    /// `add`: values added to fields after any already there, sorted by name.
    pub add: Vec<(String, Vec<String>)>,
    /// `delete`: names, or prefixes ending in `*` (`"X-Debug-*"`; `"*"` is every field).
    pub delete: Vec<String>,
}

impl HeaderOps {
    /// Whether there is nothing to change.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.set.is_empty() && self.add.is_empty() && self.delete.is_empty()
    }
}

/// What the `rate_limit` middleware counts requests by: its `key`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RateKey {
    /// `ip`: the client's address (the default).
    #[default]
    Ip,
    /// `route`: every request of the route together.
    Route,
    /// `header:Name`: a header field's first value, or the client's address without one. The
    /// name as written; compared ignoring case.
    Header(String),
}

/// The `rate_limit` middleware's params, as fit's `middleware/limit` `Rate`: a token bucket for
/// each key, holding up to `burst` tokens, refilled at `rate` a second; a request takes one or is
/// refused with `status` and `Retry-After`.
#[derive(Debug, Clone)]
pub struct RateLimit {
    /// `rate`: requests a second each key may make, on average; at least 0.001.
    pub rate: f64,
    /// `burst`: the bucket's size; the rate rounded up when left out or 0.
    pub burst: u64,
    /// `key`: what requests are counted by.
    pub key: RateKey,
    /// `trusted_proxies`: proxies whose `X-Forwarded-For` names the client.
    pub trusted_proxies: Vec<Network>,
    /// `ipv6_prefix`: the leading bits of an IPv6 address that name a client; 64 when left out
    /// or 0.
    pub ipv6_prefix: u8,
    /// `max_keys`: the most keys kept at once; 100000 when left out or 0.
    pub max_keys: u64,
    /// `status`: the status of a request refused; 429 when left out or 0.
    pub status: u16,
}

// The rate is a finite number (the decoder refuses others), so comparing its bits is an
// equivalence.
impl PartialEq for RateLimit {
    fn eq(&self, o: &RateLimit) -> bool {
        self.rate.to_bits() == o.rate.to_bits()
            && self.burst == o.burst
            && self.key == o.key
            && self.trusted_proxies == o.trusted_proxies
            && self.ipv6_prefix == o.ipv6_prefix
            && self.max_keys == o.max_keys
            && self.status == o.status
    }
}

impl Eq for RateLimit {}

/// fit's `max_keys` when left out or 0.
pub const DEFAULT_RATE_MAX_KEYS: u64 = 100_000;

/// The `concurrency_limit` middleware's params, as fit's `middleware/limit` `Concurrency`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConcurrencyLimit {
    /// `max`: the most requests under way at once; at least 1.
    pub max: u64,
    /// `status`: the status of a request refused; 429 when left out or 0.
    pub status: u16,
}

/// The `compress` middleware's params, as fit's `middleware/compress`, its levels worked out as
/// its `Provision` works them out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compress {
    /// `encodings`: those offered, in order of preference among encodings the client prefers as
    /// much; zstd, gzip and br when left out.
    pub encodings: Vec<Encoding>,
    /// gzip's level, 1 to 9: `gzip_level`, else the one `level` names.
    pub gzip_level: u32,
    /// brotli's quality, 1 to 11: `brotli_level`, else the one `level` names.
    pub brotli_level: u32,
    /// zstd's level, 1 to 22: `zstd_level`, else the one `level` names.
    pub zstd_level: u32,
    /// `min_bytes` (once `min_length`): the shortest declared body compressed,
    /// [`DEFAULT_COMPRESS_MIN_BYTES`] when left out or 0.
    pub min_bytes: u64,
    /// `max_in_flight`: how many responses are compressed at once, past which they go
    /// uncompressed; [`DEFAULT_COMPRESS_MAX_IN_FLIGHT`] when left out or 0.
    pub max_in_flight: u64,
}

/// fit's default `compress` `min_bytes`: a body below it goes in one packet either way.
pub const DEFAULT_COMPRESS_MIN_BYTES: u64 = 1400;
/// fit's default `compress` `max_in_flight`.
pub const DEFAULT_COMPRESS_MAX_IN_FLIGHT: u64 = 1024;

/// Top-level `cache` defaults for every `cache` middleware zone, as fit's `config.Cache`: what a
/// zone keeps in memory, how long a response that gives no lifetime of its own stays fresh, and
/// whether the least recently used responses go when a zone is full. A route's own `cache` params
/// win over these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheDefaults {
    /// `max_size`: the most bytes a zone keeps in memory when its middleware names no `max_bytes`
    /// or `max_size`; `None` uses [`DEFAULT_CACHE_MAX_BYTES`] (128 MiB).
    pub max_size: Option<u64>,
    /// `default_ttl`: how long a response without a lifetime stays fresh when its middleware
    /// names no `default_ttl`.
    pub default_ttl: Option<Duration>,
    /// `lru`: when a zone is full, evict least recently used responses (`true` by default); when
    /// `false`, a full zone keeps what it holds and does not store new responses until existing
    /// ones expire or are purged.
    pub lru: bool,
}

impl Default for CacheDefaults {
    fn default() -> CacheDefaults {
        CacheDefaults {
            max_size: None,
            default_ttl: None,
            lru: true,
        }
    }
}

/// The `cache` middleware's params, as fit's `middleware/cache`, worked out as its `Provision`
/// works them out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cache {
    /// `zone`: the store responses are kept in, shared by every cache of the same zone and kept
    /// across reloads; [`DEFAULT_CACHE_ZONE`] when left out or empty.
    pub zone: String,
    /// `max_bytes` (once `max_size`): the most bytes the zone keeps, bodies, fields and keys
    /// counted; [`DEFAULT_CACHE_MAX_BYTES`] when left out or 0.
    pub max_bytes: u64,
    /// `max_entry_bytes` (once `max_entry_size`): the largest body kept, at most a sixteenth of
    /// `max_bytes`; [`DEFAULT_CACHE_MAX_ENTRY_BYTES`], or a sixteenth of `max_bytes` if less,
    /// when left out or 0.
    pub max_entry_bytes: u64,
    /// `default_ttl`: how long a response that gives no lifetime of its own is fresh for, when
    /// its status allows one to be assumed; a tenth of the time since its `Last-Modified`, at
    /// most a day, when left out.
    pub default_ttl: Option<Duration>,
    /// `disable_lock`: every miss fetches for itself, with no cache lock.
    pub disable_lock: bool,
    /// `lock_timeout`: how long a miss waits for another's fetch of its response;
    /// [`DEFAULT_CACHE_LOCK_TIMEOUT`] when left out or 0.
    pub lock_timeout: Duration,
    /// `stale_while_revalidate`: how long past its lifetime a response that says nothing of it
    /// may be answered while it is fetched again in the background (RFC 5861); `None` when left
    /// out or 0.
    pub stale_while_revalidate: Option<Duration>,
    /// `stale_if_error`: how long past its lifetime a response that says nothing of it may be
    /// answered when fetching it again fails (RFC 5861); `None` when left out or 0.
    pub stale_if_error: Option<Duration>,
    /// `disk`: the zone's disk tier, or `None`.
    pub disk: Option<CacheDisk>,
    /// Whether the zone evicts least recently used responses when full, from the config's
    /// top-level `cache.lru` (`true` by default).
    pub lru: bool,
    /// Not a param: the route has an auth middleware (`basic_auth`, `client_cert`,
    /// `forward_auth`, `jwt`), so every request the cache keeps a response for was let in on
    /// credentials, which fit's auth middlewares record per request and RFC 9111 section 3.5
    /// treats as `Authorization`.
    pub authenticated: bool,
}

/// The `cache` middleware's `disk` param, as fit's `middleware/cache` `Disk`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheDisk {
    /// `path` (required): the directory the zone's responses are kept in, the zone's alone.
    pub path: String,
    /// `max_bytes` (once `max_size`): the most bytes the zone keeps on disk;
    /// [`DEFAULT_CACHE_DISK_MAX_BYTES`] when left out or 0.
    pub max_bytes: u64,
    /// `max_entries`: the most responses the zone keeps on disk;
    /// [`DEFAULT_CACHE_DISK_MAX_ENTRIES`] when left out or 0.
    pub max_entries: u64,
}

/// fit's default `cache` `disk` `max_bytes`: 1 GiB.
pub const DEFAULT_CACHE_DISK_MAX_BYTES: u64 = 1 << 30;
/// fit's default `cache` `disk` `max_entries`.
pub const DEFAULT_CACHE_DISK_MAX_ENTRIES: u64 = 100_000;

/// fit's default `cache` `zone`.
pub const DEFAULT_CACHE_ZONE: &str = "default";
/// fit's default `cache` `max_bytes`: 128 MiB.
pub const DEFAULT_CACHE_MAX_BYTES: u64 = 128 << 20;
/// fit's default `cache` `max_entry_bytes`: 1 MiB.
pub const DEFAULT_CACHE_MAX_ENTRY_BYTES: u64 = 1 << 20;
/// fit's default `cache` `lock_timeout`.
pub const DEFAULT_CACHE_LOCK_TIMEOUT: Duration = Duration::from_secs(5);
/// How many parts a zone's store is split into; `max_entry_bytes` is at most a part's share.
pub const CACHE_SHARDS: u64 = 16;

/// The `body_limit` middleware's params, as fit's `middleware/limit` `Body`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyLimit {
    /// `max_bytes`: the most bytes a request's body may have.
    pub max_bytes: u64,
}

/// The `basic_auth` middleware's params, as fit's `middleware/auth` `Basic`, checked as its
/// `Provision` checks them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasicAuth {
    /// `realm`: what the browser shows when it asks for a user and password; `akit` when left
    /// out. It holds no quote, backslash or control character.
    pub realm: String,
    /// `users`: at least one, each name once.
    pub users: Vec<BasicUser>,
    /// `user_header`: a request field set to the user's name for the handler; empty when left
    /// out. An HTTP token.
    pub user_header: String,
    /// `forward_authorization`: leave the `Authorization` field on the request the handler
    /// sees; it is removed when false.
    pub forward_authorization: bool,
}

/// One user `basic_auth` lets in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasicUser {
    /// `username`: not empty, without a colon, NUL, CR or LF.
    pub username: String,
    /// `password_hash`: a bcrypt hash (`$2a$`, `$2b$` or `$2y$`, cost 4 to 31), as
    /// `htpasswd -B` or fit's `hash-password` makes it; checked with `akio_crypto::bcrypt`.
    pub password_hash: String,
}

/// The `realm` when left out: fit's `fit`, renamed (decision 037).
pub const DEFAULT_REALM: &str = "akit";

/// The `client_cert` middleware's params, as fit's `middleware/auth` `ClientCert`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClientCert {
    /// `optional`: let a request without a certificate through as well; refused 403 when false.
    pub optional: bool,
    /// `subject_header`: a request field set to the certificate's subject, as Go writes a
    /// distinguished name (`CN=alice,O=Example`); empty when left out. An HTTP token.
    pub subject_header: String,
}

/// The `forward_auth` middleware's params, as fit's `middleware/auth` `ForwardAuth`, checked as
/// its `Provision` checks them, but for the upstream's name, which the middleware looks up when
/// it is provisioned (as the `proxy` handler's).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardAuth {
    /// `upstream`: the name of the upstream the auth service is.
    pub upstream: String,
    /// `uri`: the path, and query, of the request sent to the auth service; `/` when left out.
    /// It starts with `/`, holds no control character, and its path's `%` escapes are valid.
    pub uri: String,
    /// `request_headers`: the request's fields sent to the auth service; all but the hop-by-hop
    /// ones and those of the body when empty (left out). Each an HTTP token.
    pub request_headers: Vec<String>,
    /// `copy_headers`: fields copied from a 2xx answer onto the request. Each an HTTP token.
    pub copy_headers: Vec<String>,
    /// `timeout`: how long to wait for the auth service's answer;
    /// [`DEFAULT_FORWARD_AUTH_TIMEOUT`] when left out or 0.
    pub timeout: Duration,
}

/// fit's `forward_auth` `timeout` when left out (`DefaultForwardAuthTimeout`).
pub const DEFAULT_FORWARD_AUTH_TIMEOUT: Duration = Duration::from_secs(10);

/// The `circuit_breaker` middleware's params, as fit's `middleware/breaker` `Breaker`, with its
/// defaults filled in: while it is closed it counts, over the last `window`, the route's
/// responses that were failures and those slower than `slow_threshold` to begin; once at least
/// `min_requests` were counted and the failures reach `error_ratio`, or the slow ones
/// `slow_ratio`, it opens, answering 503 for `open_duration`, then lets `half_open_requests`
/// through to try.
#[derive(Debug, Clone)]
pub struct CircuitBreaker {
    /// `window`: how far back requests are counted, in ten steps; 10s when left out or 0.
    pub window: Duration,
    /// `min_requests`: how many requests the window must have counted before it can open; at
    /// least 1, 20 when left out.
    pub min_requests: u64,
    /// `error_ratio`: the share of failures in the window that opens it, from 0 to 1; 0.5 when
    /// left out or 0.
    pub error_ratio: f64,
    /// `statuses`: the statuses that count as failures, each from 100 to 599; 500 to 599 when
    /// empty (left out).
    pub statuses: Vec<u16>,
    /// `slow_threshold`: a response that takes longer than this to begin counts as slow; none
    /// does when left out or 0.
    pub slow_threshold: Option<Duration>,
    /// `slow_ratio`: with `slow_threshold`, the share of slow responses that opens it, from 0 to
    /// 1; 0.5 when left out or 0.
    pub slow_ratio: f64,
    /// `open_duration`: how long it stays open; 30s when left out or 0.
    pub open_duration: Duration,
    /// `half_open_requests`: how many requests it lets through half-open, which must all fare
    /// well for it to close; at least 1, 5 when left out.
    pub half_open_requests: u32,
}

impl Default for CircuitBreaker {
    fn default() -> CircuitBreaker {
        CircuitBreaker {
            window: Duration::from_secs(10),
            min_requests: 20,
            error_ratio: 0.5,
            statuses: Vec::new(),
            slow_threshold: None,
            slow_ratio: 0.5,
            open_duration: Duration::from_secs(30),
            half_open_requests: 5,
        }
    }
}

// The ratios are finite numbers (the decoder refuses others), so comparing their bits is an
// equivalence.
impl PartialEq for CircuitBreaker {
    fn eq(&self, o: &CircuitBreaker) -> bool {
        self.window == o.window
            && self.min_requests == o.min_requests
            && self.error_ratio.to_bits() == o.error_ratio.to_bits()
            && self.statuses == o.statuses
            && self.slow_threshold == o.slow_threshold
            && self.slow_ratio.to_bits() == o.slow_ratio.to_bits()
            && self.open_duration == o.open_duration
            && self.half_open_requests == o.half_open_requests
    }
}

impl Eq for CircuitBreaker {}

/// The `jwt` middleware's params, as fit's `middleware/auth` `JWT`, checked as its `Provision`
/// checks them, but for the key files, which the middleware reads when it is provisioned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jwt {
    /// `jwks_url`: an `http` or `https` URL of a JWK set (RFC 7517); empty when left out.
    pub jwks_url: String,
    /// `jwks_refresh_interval` (or its old name, `jwks_refresh`): how often the JWK set is
    /// fetched again; [`DEFAULT_JWKS_REFRESH_INTERVAL`] when left out or 0.
    pub jwks_refresh_interval: Duration,
    /// `public_key_files`: PEM files of public keys or certificates.
    pub public_key_files: Vec<String>,
    /// `hmac_secret_file`: a file holding the HMAC secret; empty when left out.
    pub hmac_secret_file: String,
    /// `algorithms`: those tokens may be signed with, each one of [`JWT_ALGORITHMS`]; any that
    /// fits the keys when empty.
    pub algorithms: Vec<String>,
    /// `issuer`: the `iss` a token must have; any when empty.
    pub issuer: String,
    /// `audience`: audiences of which a token's `aud` must name one; any when empty.
    pub audience: Vec<String>,
    /// `leeway`: how far `exp` and `nbf` may be off; none when left out.
    pub leeway: Duration,
    /// `token_from`: where the token is.
    pub token_from: TokenFrom,
    /// `claims_headers`: request fields set to claims, as (field, claim), in the order written.
    /// Each field an HTTP token, each claim not empty.
    pub claims_headers: Vec<(String, String)>,
}

/// Where the `jwt` middleware finds a request's token: its `token_from`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TokenFrom {
    /// `header` (the default): after `Bearer ` in the `Authorization` field.
    #[default]
    Authorization,
    /// `header:Name`: the whole of that field. The name as written, an HTTP token.
    Header(String),
    /// `cookie:name`: the cookie of that name. An HTTP token.
    Cookie(String),
    /// `query:name`: the query parameter of that name; not empty.
    Query(String),
}

/// fit's `jwks_refresh_interval` when left out (`defaultRefresh`).
pub const DEFAULT_JWKS_REFRESH_INTERVAL: Duration = Duration::from_secs(3600);

/// The algorithms the `jwt` middleware verifies, as fit's `algorithms` enum lists them.
pub const JWT_ALGORITHMS: [&str; 13] = [
    "RS256", "RS384", "RS512", "PS256", "PS384", "PS512", "ES256", "ES384", "ES512", "EdDSA",
    "HS256", "HS384", "HS512",
];

/// The `respond` handler's params.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Respond {
    /// `status`, 200 when left out.
    pub status: u16,
    /// `headers`, in the order written.
    pub headers: Vec<(String, String)>,
    /// `body`.
    pub body: String,
}

/// The `static` handler's params, as fit's `handler/static`; `disk_io` `auto` is refused as not
/// supported yet (akit looks at the disk on akio's file pool only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Static {
    /// `root`: the directory files are served from. Required; that it is a directory is checked
    /// when the handler is provisioned, as fit's.
    pub root: String,
    /// `index`: the files that stand for a directory, tried in order; `["index.html"]` when left
    /// out, and none for `[]`.
    pub index: Vec<String>,
    /// `max_file_bytes`: the largest file kept in memory, [`DEFAULT_MAX_FILE_BYTES`] when left
    /// out or 0. Larger ones are sent from disk.
    pub max_file_bytes: u64,
    /// `max_cache_bytes`: how many bytes of files are kept in memory at most,
    /// [`DEFAULT_MAX_CACHE_BYTES`] when left out or 0.
    pub max_cache_bytes: u64,
    /// `max_ranges`: the most byte ranges one `Range` request may ask for; a request with more
    /// gets 416. 0 (no extra limit) when left out.
    pub max_ranges: usize,
    /// `default_type`: the `Content-Type` of a file whose extension gives none; when left out,
    /// such a file's type is sniffed from its first 512 bytes.
    pub default_type: Option<String>,
    /// `dotfiles`: whether paths with a segment starting with a dot are served.
    pub dotfiles: Dotfiles,
    /// `check_interval`: how long what was learned of a file is trusted before the disk is
    /// looked at again, where no watch reports its changes; 0 looks at the disk for every
    /// request. [`DEFAULT_CHECK_INTERVAL`] when left out.
    pub check_interval: Duration,
    /// `precompressed`: the encodings whose compressed twins (`name.br`, `name.zst`,
    /// `name.gz`) are served in place of a file to a client that accepts one, in the order
    /// written. None when left out.
    pub precompressed: Vec<Encoding>,
    /// `compress`: the encodings a file kept in memory is also kept compressed with, made once
    /// and served to the clients that prefer one, in the order written. None when left out.
    pub compress: Vec<Encoding>,
    /// `strip_prefix`: a prefix removed from the request path before it is looked up under the
    /// root; a request whose path lacks it is answered 404. Empty when left out.
    pub strip_prefix: String,
    /// `try_files`: paths tried in turn for a request, as nginx's `try_files`; `{path}` stands
    /// for the request's path, and one ending in `/` names a directory. None when left out: the
    /// request's path alone is served; an empty list, as fit's, finds nothing (every request is
    /// answered 404).
    pub try_files: Option<Vec<String>>,
    /// `browse`: a directory without an index file is listed rather than answered 404.
    pub browse: bool,
    /// `browse_max_entries`: the most entries a listing reads and shows,
    /// [`DEFAULT_BROWSE_MAX_ENTRIES`] when left out or 0.
    pub browse_max_entries: usize,
}

/// A content coding: of a file's compressed twin (`precompressed`), a compressed copy
/// (`static`'s `compress`) or a response (the `compress` middleware's `encodings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// `br`: the twin `name.br`.
    Br,
    /// `zstd`: the twin `name.zst`.
    Zstd,
    /// `gzip`: the twin `name.gz`.
    Gzip,
}

impl Encoding {
    /// The name `Accept-Encoding` and `Content-Encoding` give it, as fit's config does.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Br => "br",
            Encoding::Zstd => "zstd",
            Encoding::Gzip => "gzip",
        }
    }

    /// The extension of its twin, after the file's name and a dot.
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            Encoding::Br => "br",
            Encoding::Zstd => "zst",
            Encoding::Gzip => "gz",
        }
    }
}

/// Whether `path` has a segment `dotfiles` `deny` hides: one starting with a dot, but `.` and
/// `..` and `.well-known` as the first segment (fit's `dotfile.Scan`, on a path as written in
/// the config). A path with a `..` segment is refused 400 at request time rather than hidden,
/// as fit's `check` answers it, so it is not.
fn hides_dotfile(path: &str) -> bool {
    if path.split('/').any(|s| s == "..") {
        return false;
    }
    path.split('/')
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .enumerate()
        .any(|(i, s)| s.starts_with('.') && !(i == 0 && s == ".well-known"))
}

/// fit's default `max_file_bytes`: 1 MiB.
pub const DEFAULT_MAX_FILE_BYTES: u64 = 1 << 20;

/// fit's default `max_cache_bytes`: 64 MiB.
pub const DEFAULT_MAX_CACHE_BYTES: u64 = 64 << 20;
/// fit's default `browse_max_entries`.
pub const DEFAULT_BROWSE_MAX_ENTRIES: usize = 10_000;
/// fit's default `check_interval`.
pub const DEFAULT_CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// The `static` handler's `dotfiles`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dotfiles {
    /// `deny`, the default: a path with a segment starting with a dot (but `/.well-known/` at
    /// the root) is answered 404, as a file not there.
    #[default]
    Deny,
    /// `allow`: dotfiles are served as other files.
    Allow,
}

/// The `proxy` handler's params: what I15 reads of fit's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proxy {
    /// `upstream`: the name of the upstream requests go to; empty with `upstreams`. That it
    /// names one of the config's upstreams is checked when the handler is provisioned, once
    /// every file's are joined.
    pub upstream: String,
    /// `upstreams` (I46): the upstreams requests are spread over at random by weight, in place
    /// of `upstream`; empty when left out.
    pub upstreams: Vec<Split>,
    /// `failover` (I46): the upstream that takes the requests when none of the chosen
    /// upstream's addresses is in rotation and one of its own is; none when left out or empty.
    pub failover: Option<String>,
    /// `mirror` (I46): where copies of a share of the requests go; none when left out.
    pub mirror: Option<Mirror>,
    /// `trusted_proxies`: the proxies in front of this one, whose `X-Forwarded-*` and
    /// `Forwarded` fields are believed. None when left out.
    pub trusted_proxies: Vec<Network>,
    /// `host_header`: the `Host` sent upstream; the client's when empty.
    pub host_header: String,
    /// `timeout`: the most a request may take, from when the proxy takes it to the end of its
    /// response: one past it before its response began is answered 504, and one whose response
    /// is under way is cut short. None when left out or 0. With `retry`, it bounds the attempts
    /// together.
    pub timeout: Option<Duration>,
    /// `retry` (I45): when a request is sent again, to the address picked next; none when left
    /// out.
    pub retry: Option<Retry>,
    /// `tunnel_idle_timeout`: how long a tunnel (a WebSocket joined to its upstream, I49) may
    /// carry nothing either way before it is closed. [`DEFAULT_TUNNEL_IDLE_TIMEOUT`] when left
    /// out or 0.
    pub tunnel_idle_timeout: Duration,
}

/// The `proxy` handler's `retry`, as fit's `proxy.Retry`, with its defaults filled in: a request
/// whose connection could not be made (or whose address had `max_pending` requests waiting) is
/// sent again whatever its method; one of an idempotent method (GET, HEAD, OPTIONS, TRACE, PUT,
/// DELETE) also when it failed before its response began or was answered with one of
/// `statuses`. A request whose body streams is never sent again. Retries are held to a budget.
#[derive(Debug, Clone)]
pub struct Retry {
    /// `attempts`: how many times a request may be sent again after the first, from 1 to 10;
    /// 2 when left out.
    pub attempts: u32,
    /// `statuses`: the upstream's statuses, each 5xx, that have an idempotent request sent
    /// again; none when left out.
    pub statuses: Vec<u16>,
    /// `budget_ratio`: the share of the requests the proxy takes that retries may add, from 0 to
    /// 1; 0.2 when left out.
    pub budget_ratio: f64,
    /// `budget_min_per_second`: the retries allowed each second beyond `budget_ratio`, at least
    /// 0; 10 when left out.
    pub budget_min_per_second: f64,
}

impl Default for Retry {
    fn default() -> Retry {
        Retry {
            attempts: 2,
            statuses: Vec::new(),
            budget_ratio: 0.2,
            budget_min_per_second: 10.0,
        }
    }
}

// The budget's numbers are finite (the decoder refuses others), so comparing their bits is an
// equivalence.
impl PartialEq for Retry {
    fn eq(&self, o: &Retry) -> bool {
        self.attempts == o.attempts
            && self.statuses == o.statuses
            && self.budget_ratio.to_bits() == o.budget_ratio.to_bits()
            && self.budget_min_per_second.to_bits() == o.budget_min_per_second.to_bits()
    }
}

impl Eq for Retry {}

/// One of the `proxy` handler's `upstreams` (I46), as fit's `proxy.Split`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    /// `upstream`: the name of the upstream, checked when the handler is provisioned.
    pub upstream: String,
    /// `weight`: its share of the requests against the others' weights, from 1 to 1000.
    pub weight: u32,
}

/// The `proxy` handler's `mirror` (I46), as fit's `proxy.Mirror`: a copy of a share of the
/// requests whose bodies arrive whole goes to another upstream, its answer dropped. At most
/// [`MAX_MIRRORED`] copies are under way at once for a proxy; past that, requests are not
/// copied. The requests never wait for their copies.
#[derive(Debug, Clone)]
pub struct Mirror {
    /// `upstream`: the name of the upstream the copies go to, checked when the handler is
    /// provisioned.
    pub upstream: String,
    /// `percent`: the share of the requests copied, chosen at random, from 0 to 100; 100 when
    /// left out.
    pub percent: f64,
}

// The percent is finite (the decoder refuses others), so comparing its bits is an equivalence.
impl PartialEq for Mirror {
    fn eq(&self, o: &Mirror) -> bool {
        self.upstream == o.upstream && self.percent.to_bits() == o.percent.to_bits()
    }
}

impl Eq for Mirror {}

/// fit's `maxMirrored`: the most copies of a proxy's requests under way to its mirror at once.
pub const MAX_MIRRORED: usize = 256;

/// fit's `DefaultTunnelIdleTimeout`: a tunnel's silence, when `tunnel_idle_timeout` says none.
pub const DEFAULT_TUNNEL_IDLE_TIMEOUT: Duration = Duration::from_secs(600);

/// An IP network, as fit's `netip.Prefix`: an address alone is a network of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    /// The network's address, its host bits cleared.
    pub addr: IpAddr,
    /// The prefix length: up to 32 for IPv4, 128 for IPv6.
    pub bits: u8,
}

impl Network {
    /// Parses `"10.0.0.1"` or `"10.0.0.0/8"` as fit's `parsePrefix` does: an IPv4 address
    /// written as IPv6 (`::ffff:10.0.0.1`) is taken as IPv4 when it stands alone, and a network's
    /// host bits are cleared.
    #[must_use]
    pub fn parse(s: &str) -> Option<Network> {
        let Some((addr, bits)) = s.split_once('/') else {
            let addr = unmap(s.parse::<IpAddr>().ok()?);
            let bits = if addr.is_ipv4() { 32 } else { 128 };
            return Some(Network { addr, bits });
        };
        let addr = addr.parse::<IpAddr>().ok()?;
        // Go's prefix lengths are decimal digits, no sign, no leading zero but "0" itself.
        if bits.is_empty()
            || !bits.bytes().all(|b| b.is_ascii_digit())
            || (bits.len() > 1 && bits.starts_with('0'))
        {
            return None;
        }
        let bits = bits.parse::<u8>().ok()?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        if bits > max {
            return None;
        }
        Some(Network {
            addr: mask(addr, bits),
            bits,
        })
    }

    /// Whether `ip` is in the network. An IPv4 address is never in an IPv6 network, nor the
    /// other way round, as in Go: unmap an IPv4-mapped address first.
    #[must_use]
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (ip, self.addr) {
            (IpAddr::V4(_), IpAddr::V4(_)) | (IpAddr::V6(_), IpAddr::V6(_)) => {
                mask(ip, self.bits) == self.addr
            }
            _ => false,
        }
    }
}

impl std::fmt::Display for Network {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.addr, self.bits)
    }
}

/// An allow list (whitelist) and a deny list (blacklist) of client addresses, as fit's
/// `config.Access` (I85): the global `access`, or a listener's or a route's. Of the lists that
/// apply, the most specific decides: an address its `deny` holds is refused, one its `allow` holds
/// served, and, when its `allow` has entries, any other address refused; otherwise it has no say
/// and the next one, out to the global access, decides. An address none has a say on is served.
/// The entries are kept as written; akit-access compiles them, and reads the files, when the
/// config is compiled.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Access {
    /// `allow`: IP addresses and CIDR prefixes served, each one fit's router parses
    /// ([`akit_router::parse_prefix`], spaces around it left out).
    pub allow: Vec<String>,
    /// `deny`: IP addresses and CIDR prefixes refused, whatever `allow` holds.
    pub deny: Vec<String>,
    /// `allow_files`: files of more `allow` entries, one on each line (akit-access reads them).
    pub allow_files: Vec<String>,
    /// `deny_files`: files of more `deny` entries.
    pub deny_files: Vec<String>,
}

impl Access {
    /// Its list files, `allow_files` then `deny_files`.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.allow_files
            .iter()
            .chain(&self.deny_files)
            .map(String::as_str)
    }
}

/// `ip`, an IPv4-mapped IPv6 address taken as the IPv4 address it maps.
#[must_use]
pub(crate) fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        IpAddr::V4(_) => ip,
    }
}

/// `ip` with all but its first `bits` bits cleared.
fn mask(ip: IpAddr, bits: u8) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => {
            let m = u32::MAX
                .checked_shl(32u32.saturating_sub(u32::from(bits)))
                .unwrap_or(0);
            IpAddr::V4(Ipv4Addr::from(u32::from(v4) & m))
        }
        IpAddr::V6(v6) => {
            let m = u128::MAX
                .checked_shl(128u32.saturating_sub(u32::from(bits)))
                .unwrap_or(0);
            IpAddr::V6(Ipv6Addr::from(u128::from(v6) & m))
        }
    }
}

// What akit reads, and what fit reads that akit does not yet, object by object.

const CONFIG_FIELDS: &[&str] = &[
    "schema_version",
    "listeners",
    "routes",
    "upstreams",
    "limits",
    "access_log",
    // I82: akit's own log, as fit's.
    "log",
    "admin",
    "metrics",
    "acme",
    "auto_https",
    "services",
    "telemetry",
    "providers",
    "engine",
    "access",
    // I98: fit's roles of the tunnel and the LLM feature (crate::roles).
    "tunnel",
    "llm",
    // I110: fit's WebRTC roles (crate::webrtc).
    "webrtc",
    // I150: fit's BitTorrent roles (crate::bittorrent).
    "bittorrent",
    // I120: fit's media auth and streaming role (crate::media).
    "media_auth",
    "streaming",
    // I140: fit's media libraries (crate::medialib).
    "media_library",
    // I170: fit's sync role (crate::sync).
    "sync",
    // I222/I225/I231: top-level cache defaults, host registry, shared certificates, and disabled roles.
    "cache",
    "hosts",
    "certificates",
    "disabled",
];
const CONFIG_FIT_ONLY: &[&str] = &["pprof"];
const HOST_FIELDS: &[&str] = &["name", "listeners", "note"];
const CACHE_DEFAULTS_FIELDS: &[&str] = &["max_size", "default_ttl", "lru"];
// I26: the Admin API's address, history and limits; I27: its token; I63: its dashboard; I87: its
// access lists; I89: its console; I92: its TLS.
const ADMIN_FIELDS: &[&str] = &[
    "address",
    "token_file",
    "history",
    "max_config_bytes",
    "max_conns",
    "disable_dashboard",
    "access",
    "console",
    "cert_file",
    "key_file",
    "client_ca_file",
    "store",
    "node_id",
    "cluster",
    "cluster_member",
    // I160: the console's assistant (fit's I124).
    "assistant",
    // I224: encrypted Admin API TLS tunnel (fit's I254).
    "tunnel",
];
const STORE_FIELDS: &[&str] = &["path", "password", "password_file", "password_env"];
// I89: the console. Multipath TCP is not offered by akio's listeners.
const CONSOLE_FIELDS: &[&str] = &[
    "address",
    "cert_file",
    "key_file",
    "users",
    "session_timeout",
    "session_lifetime",
    "max_sessions",
    "max_conns",
    "access",
];
const CONSOLE_FIT_ONLY: &[&str] = &["mptcp"];
const CONSOLE_USER_FIELDS: &[&str] = &["username", "password_hash"];
const ADMIN_FIT_ONLY: &[&str] = &["mptcp"];
const ADMIN_TUNNEL_FIELDS: &[&str] = &[
    "enabled",
    "address",
    "cert",
    "cert_file",
    "key_file",
    "client_ca_file",
    "max_conns",
];
// I79, I79b's max_pending_bytes, and I222's streaming/HTTP2 limits.
const LIMITS_FIELDS: &[&str] = &[
    "max_body_bytes",
    "max_streamed_body_bytes",
    "max_chunks",
    "max_http2_streams",
    "http2_stream_reset_burst",
    "http2_stream_reset_rate",
    "write_stall_timeout",
    "max_header_bytes",
    "max_conns",
    "max_write_queue_bytes",
    "max_pending_bytes",
];
const LIMITS_FIT_ONLY: &[&str] = &[];
// I79: engine, read onto akio's engine (decision 028). How fib's event loops wait and how many
// events a wait collects have no akio setting; kernel TLS offload waits for akio's kTLS.
const ENGINE_FIELDS: &[&str] = &[
    "event_loops",
    "workers",
    "min_workers",
    "task_queue",
    "read_buffer_size",
    "write_watermark",
    "backlog",
    "kernel_tls_offload",
];
const ENGINE_FIT_ONLY: &[&str] = &["poll_batch", "loop_wait"];
// Decision 092: akit's own, akio's scheduling of the listeners.
const ENGINE_AKIT_ONLY: &[&str] = &["scheduling"];
const ACCESS_LOG_FIELDS: &[&str] = &[
    "output",
    "flush_interval",
    "buffer_bytes",
    "level",
    "format",
    "time_zone",
    // I81: the file sink's rotation and retention (decision 033).
    "rotate",
];
const ACCESS_LOG_FIT_ONLY: &[&str] = &[];
// I64: OpenTelemetry, every field.
const TELEMETRY_FIELDS: &[&str] = &[
    "endpoint",
    "headers_file",
    "ca_file",
    "cert_file",
    "key_file",
    "service_name",
    "timeout",
    "traces",
    "metrics",
];
const TRACES_EXPORT_FIELDS: &[&str] = &["sample_ratio", "max_queue_bytes", "interval"];
const METRICS_EXPORT_FIELDS: &[&str] = &["interval"];
const LISTENER_FIELDS: &[&str] = &[
    "name",
    "address",
    "disabled",
    "protocols",
    "tls",
    "proxy_protocol",
    "socks",
    "access",
];
const LISTENER_FIT_ONLY: &[&str] = &["mptcp"];
// I51b: akit's extensions, fields fit does not have (decision 010).
const LISTENER_AKIT_ONLY: &[&str] = &["sockmap"];
const FORWARD_PROXY_FIELDS: &[&str] = &[
    "clients",
    "allow",
    "deny",
    "ports",
    "connect_timeout",
    "idle_timeout",
];
const LISTENER_PROXY_PROTOCOL_FIELDS: &[&str] = &["trusted"];
// I51, I52; access comes with fit's access lists.
const SERVICE_FIELDS: &[&str] = &[
    "name",
    "listeners",
    "upstream",
    "idle_timeout",
    "max_conns",
    "server_names",
    "proxy_protocol",
    "access",
];
const SERVICE_FIT_ONLY: &[&str] = &[];
const TLS_FIELDS: &[&str] = &[
    "certificates",
    "client_auth",
    "max_version",
    "acme",
    "on_demand",
    "kernel_tls_offload",
];
const TLS_FIT_ONLY: &[&str] = &[];
// I62: shared_storage, in shared_storage.rs.
const ACME_FIELDS: &[&str] = &[
    "directory",
    "email",
    "ca_file",
    "storage",
    "max_concurrent",
    "timeout",
    "request_timeout",
    "challenges",
    "on_demand",
    "shared_storage",
    "external_account_binding",
];
const EAB_FIELDS: &[&str] = &["kid", "hmac_key"];
const ON_DEMAND_FIELDS: &[&str] = &[
    "ask",
    "rate",
    "interval",
    "max_names",
    "timeout",
    "idle_timeout",
];
// I33: HTTPS by default (crate::auto_https).
const AUTO_HTTPS_FIELDS: &[&str] = &["disable", "disable_redirects", "http_port", "https_port"];
const ACME_FIT_ONLY: &[&str] = &[];
const CERTIFICATE_FIELDS: &[&str] = &["cert_file", "key_file", "disabled"];
const CLIENT_AUTH_FIELDS: &[&str] = &["ca_files", "mode"];
const ROUTE_FIELDS: &[&str] = &[
    "name",
    "listeners",
    "priority",
    "match",
    "middleware",
    "handler",
    "access",
];
const ROUTE_FIT_ONLY: &[&str] = &[];
// I85: fit's `config.Access`, at the top level, on listeners and on routes; I86, on services;
// I87, on the Admin API.
const ACCESS_FIELDS: &[&str] = &["allow", "deny", "allow_files", "deny_files"];
const MATCH_FIELDS: &[&str] = &[
    "host",
    "path",
    "path_regexp",
    "method",
    "header",
    "query",
    "remote_ip",
    "expr",
];
const MATCH_FIT_ONLY: &[&str] = &[];
const MODULE_FIELDS: &[&str] = &["module", "params"];
/// fit's handler modules (its `http.handlers` namespace) that akit does not have yet.
const FIT_HANDLERS: &[&str] = &[];
/// fit's middleware modules (its `http.middleware` namespace) that akit does not have yet.
const FIT_MIDDLEWARE: &[&str] = &[];
/// The fields of a `wasm` middleware's params (I71), read in `wasm.rs`.
pub(crate) const WASM_FIELDS: &[&str] = &[
    "path",
    "config",
    "instances",
    "queue",
    "timeout",
    "wait_timeout",
    "max_memory_bytes",
    "max_memory",
    "on_error",
    "vm_config",
    "properties",
    "response",
    "max_streams",
    "max_body_bytes",
];
/// The fields of one of the `wasm` middleware's `properties`.
pub(crate) const WASM_PROPERTY_FIELDS: &[&str] = &["path", "value"];
const CACHE_FIELDS: &[&str] = &[
    "zone",
    "max_bytes",
    "max_size",
    "max_entry_bytes",
    "max_entry_size",
    "default_ttl",
    "disable_lock",
    "lock_timeout",
    "stale_while_revalidate",
    "stale_if_error",
    "disk",
];
const CACHE_DISK_FIELDS: &[&str] = &["path", "max_bytes", "max_size", "max_entries"];
const REWRITE_FIELDS: &[&str] = &["strip_prefix", "regexp", "replacement", "add_prefix"];
const REDIRECT_FIELDS: &[&str] = &["to", "status", "regexp"];
const HEADERS_FIELDS: &[&str] = &["request", "response"];
const HEADER_OPS_FIELDS: &[&str] = &["set", "add", "delete"];
const RATE_LIMIT_FIELDS: &[&str] = &[
    "rate",
    "burst",
    "key",
    "trusted_proxies",
    "ipv6_prefix",
    "max_keys",
    "status",
];
const CONCURRENCY_LIMIT_FIELDS: &[&str] = &["max", "status"];
const BODY_LIMIT_FIELDS: &[&str] = &["max_bytes"];
const COMPRESS_FIELDS: &[&str] = &[
    "encodings",
    "level",
    "gzip_level",
    "brotli_level",
    "zstd_level",
    "min_bytes",
    "min_length",
    "max_in_flight",
];
const BASIC_AUTH_FIELDS: &[&str] = &["realm", "users", "user_header", "forward_authorization"];
const BASIC_USER_FIELDS: &[&str] = &["username", "password_hash"];
const CLIENT_CERT_FIELDS: &[&str] = &["optional", "subject_header"];
const FORWARD_AUTH_FIELDS: &[&str] = &[
    "upstream",
    "uri",
    "request_headers",
    "copy_headers",
    "timeout",
];
const CIRCUIT_BREAKER_FIELDS: &[&str] = &[
    "window",
    "min_requests",
    "error_ratio",
    "statuses",
    "slow_threshold",
    "slow_ratio",
    "open_duration",
    "half_open_requests",
];
const JWT_FIELDS: &[&str] = &[
    "jwks_url",
    "jwks_refresh_interval",
    "jwks_refresh",
    "public_key_files",
    "hmac_secret_file",
    "algorithms",
    "issuer",
    "audience",
    "leeway",
    "token_from",
    "claims_headers",
];
const RESPOND_FIELDS: &[&str] = &["status", "headers", "body"];
const STATIC_FIELDS: &[&str] = &[
    "root",
    "index",
    "max_file_bytes",
    "max_cache_bytes",
    "default_type",
    "dotfiles",
    "disk_io",
    "check_interval",
    "precompressed",
    "compress",
    "browse",
    "browse_max_entries",
    "strip_prefix",
    "try_files",
    "max_ranges",
];
const STATIC_FIT_ONLY: &[&str] = &[];
/// The fields of a `fastcgi` handler's params (I75), read in `fastcgi.rs`.
pub(crate) const FASTCGI_FIELDS: &[&str] = &[
    "address",
    "root",
    "split_path",
    "index",
    "try_files",
    "dotfiles",
    "env",
    "max_conns",
    "max_idle_conns",
    "max_pending",
    "connect_timeout",
    "response_header_timeout",
    "response_idle_timeout",
    "timeout",
    "idle_timeout",
    "max_header_bytes",
];
const PROXY_FIELDS: &[&str] = &[
    "upstream",
    "trusted_proxies",
    "host_header",
    "timeout",
    "retry",
    "tunnel_idle_timeout",
    "upstreams",
    "failover",
    "mirror",
];
const SPLIT_FIELDS: &[&str] = &["upstream", "weight"];
const MIRROR_FIELDS: &[&str] = &["upstream", "percent"];
const RETRY_FIELDS: &[&str] = &[
    "attempts",
    "statuses",
    "budget_ratio",
    "budget_min_per_second",
];
// splice_uploads (splice(2), which needs unsafe or an akio API) is not planned yet.
const PROXY_FIT_ONLY: &[&str] = &["splice_uploads"];
const UPSTREAM_FIELDS: &[&str] = &[
    "name",
    "addresses",
    "protocol",
    "max_conns",
    "max_pending",
    "max_idle_conns",
    "idle_timeout",
    "connect_timeout",
    "weights",
    "load_balancing",
    "hash_key",
    "sticky_cookie",
    "max_fails",
    "fail_timeout",
    "health_check",
    "response_timeout",
    "response_header_timeout",
    "response_idle_timeout",
    "tls_server_name",
    "tls_ca_file",
    "tls_cert_file",
    "tls_key_file",
    "deny_internal",
];
const HEALTH_CHECK_FIELDS: &[&str] = &[
    "type",
    "path",
    "host",
    "port",
    "expect_status",
    "interval",
    "timeout",
    "jitter",
    "fails",
    "passes",
];
const STICKY_COOKIE_FIELDS: &[&str] = &["name", "path", "max_age", "secure"];
const UPSTREAM_FIT_ONLY: &[&str] = &[];

/// One file's part of a config, before the parts are merged.
pub(crate) struct Part {
    /// `schema_version`, with its position, when the file gives it.
    schema_version: Option<(i64, usize)>,
    listeners: Vec<At<Listener>>,
    routes: Vec<At<Route>>,
    upstreams: Vec<At<Upstream>>,
    services: Vec<At<Service>>,
    /// `limits`, with its position, when the file gives it.
    limits: Option<(Limits, usize)>,
    /// `cache` defaults, with its position, when the file gives it.
    cache: Option<(CacheDefaults, usize)>,
    /// `access_log`, with the position of its key, when the file gives it.
    access_log: Option<(AccessLog, usize)>,
    /// `log`, with the position of its key, when the file gives it.
    log: Option<(crate::log::Log, usize)>,
    /// `admin`, with the position of its key, when the file gives it.
    admin: Option<(Admin, usize)>,
    /// `metrics`, with the position of its key, when the file gives it.
    metrics: Option<(Metrics, usize)>,
    /// `acme`, with the position of its key, when the file gives it.
    acme: Option<(Acme, usize)>,
    /// `auto_https`, with where a problem with its ports is reported, and the position of its
    /// key, when the file gives it.
    auto_https: Option<((crate::AutoHttps, usize), usize)>,
    /// `telemetry`, with the position of its key, when the file gives it.
    telemetry: Option<(Telemetry, usize)>,
    /// `engine`, with the position of its key, when the file gives it.
    engine: Option<(Engine, usize)>,
    /// `access` (I85), with the position of its key, when the file gives it.
    access: Option<(Access, usize)>,
    /// `tunnel` and `llm` (I98), with the positions of their keys, when the file gives them.
    tunnel: Option<(crate::roles::Tunnel, usize)>,
    llm: Option<(crate::roles::Llm, usize)>,
    /// `webrtc` (I110), with the position of its key, when the file gives it.
    webrtc: Option<(crate::webrtc::WebRtc, usize)>,
    /// `bittorrent` (I150), with the position of its key, when the file gives it.
    #[allow(clippy::type_complexity)]
    bittorrent: Option<(
        (crate::bittorrent::BitTorrent, Vec<crate::media::AuthRef>),
        usize,
    )>,
    /// `media_auth` and `streaming` (I120), with the positions of their keys, when the file
    /// gives them; `streaming` with the policies its listeners name.
    media_auth: Option<(Vec<crate::media::MediaAuth>, usize)>,
    streaming: Option<((crate::media::Streaming, Vec<crate::media::AuthRef>), usize)>,
    /// `media_library` (I140), with the position of its key, when the file gives it.
    media_library: Option<(Vec<crate::medialib::MediaLibrary>, usize)>,
    /// `sync` (I170), with the position of its key, when the file gives it.
    sync: Option<(crate::sync::Sync, usize)>,
    providers: Vec<At<crate::providers::Provider>>,
    hosts: Vec<At<Host>>,
    certificates: Vec<At<Certificate>>,
    disabled: Vec<String>,
    /// The position of the file's top object.
    doc_off: usize,
}

/// Decodes one file's config; `file` is its index among the files merged.
pub(crate) fn part(d: &mut Decoder<'_>, n: &Node, file: usize) -> Option<Part> {
    let mut o = d.object(n, "")?;
    let schema_version = o.take("schema_version").and_then(|v| {
        d.int(v, "schema_version", SCHEMA_VERSION, SCHEMA_VERSION)
            .map(|s| (s, v.off))
    });
    // Each element keeps its file, path and position for the checks across elements.
    let listeners = o
        .take("listeners")
        .map(|v| {
            d.array(v, "listeners", |d, n, p| {
                let empty_tls = crate::auto_https::empty_tls(n);
                let mut l = At::new(file, p, n, listener(d, n, p)?);
                l.empty_tls = empty_tls;
                Some(l)
            })
        })
        .unwrap_or_default();
    let certificates = o
        .take("certificates")
        .map(|v| {
            d.array(v, "certificates", |d, n, p| {
                Some(At::new(file, p, n, certificate(d, n, p)?))
            })
        })
        .unwrap_or_default();
    let routes = o
        .take("routes")
        .map(|v| {
            d.array(v, "routes", |d, n, p| {
                let mut r = At::new(file, p, n, route(d, n, p)?);
                r.node = Some(n.clone());
                Some(r)
            })
        })
        .unwrap_or_default();
    let hosts = o
        .take("hosts")
        .map(|v| {
            d.array(v, "hosts", |d, n, p| {
                let mut h = At::new(file, p, n, host_entry(d, n, p)?);
                h.node = Some(n.clone());
                Some(h)
            })
        })
        .unwrap_or_default();
    let upstreams = o
        .take("upstreams")
        .map(|v| {
            d.array(v, "upstreams", |d, n, p| {
                Some(At::new(file, p, n, upstream(d, n, p)?))
            })
        })
        .unwrap_or_default();
    let services = o
        .take("services")
        .map(|v| {
            d.array(v, "services", |d, n, p| {
                Some(At::new(file, p, n, service(d, n, p)?))
            })
        })
        .unwrap_or_default();
    let limits = o
        .take("limits")
        .and_then(|v| Some((limits(d, v, "limits")?, v.off)));
    let cache = o
        .take("cache")
        .and_then(|v| cache_defaults(d, v, "cache").map(|c| (c, v.off)));
    let access_log = o
        .take("access_log")
        .and_then(|v| access_log(d, v, "access_log").map(|a| (a, v.off)));
    let log = o
        .take("log")
        .and_then(|v| crate::log::log(d, v, "log").map(|l| (l, v.off)));
    let admin = o
        .take("admin")
        .and_then(|v| admin(d, v, "admin").map(|a| (a, v.off)));
    let metrics = o.take("metrics").and_then(|v| {
        let m = d.object(v, "metrics")?;
        // No settings yet: any field is unknown, as in fit.
        m.finish(d, &[], &[]);
        Some((Metrics {}, v.off))
    });
    let acme = o
        .take("acme")
        .and_then(|v| acme(d, v, "acme").map(|a| (a, v.off)));
    let auto_https = o.take("auto_https").and_then(|v| {
        crate::auto_https::decode(d, v, "auto_https", AUTO_HTTPS_FIELDS).map(|a| (a, v.off))
    });
    let telemetry = o
        .take("telemetry")
        .and_then(|v| telemetry(d, v, "telemetry").map(|t| (t, v.off)));
    let engine = o
        .take("engine")
        .and_then(|v| engine(d, v, "engine").map(|e| (e, v.off)));
    let access = o
        .take("access")
        .and_then(|v| access(d, v, "access").map(|a| (a, v.off)));
    let tunnel = o
        .take("tunnel")
        .and_then(|v| crate::roles::tunnel(d, v, "tunnel").map(|t| (t, v.off)));
    let llm = o
        .take("llm")
        .and_then(|v| crate::roles::llm(d, v, "llm").map(|l| (l, v.off)));
    let webrtc = o
        .take("webrtc")
        .and_then(|v| crate::webrtc::webrtc(d, v, "webrtc").map(|w| (w, v.off)));
    let bittorrent = o
        .take("bittorrent")
        .and_then(|v| crate::bittorrent::bittorrent(d, v, "bittorrent").map(|b| (b, v.off)));
    let media_auth = o
        .take("media_auth")
        .map(|v| (crate::media::media_auth(d, v, "media_auth"), v.off));
    let streaming = o
        .take("streaming")
        .and_then(|v| crate::media::streaming(d, v, "streaming").map(|s| (s, v.off)));
    let media_library = o
        .take("media_library")
        .map(|v| (crate::medialib::media_library(d, v, "media_library"), v.off));
    let sync = o
        .take("sync")
        .and_then(|v| crate::sync::sync(d, v, "sync").map(|s| (s, v.off)));
    let providers = o
        .take("providers")
        .map(|v| {
            d.array(v, "providers", |d, n, p| {
                Some(At::new(file, p, n, crate::providers::decode(d, n, p)?))
            })
        })
        .unwrap_or_default();
    let disabled = o
        .take("disabled")
        .map(|v| {
            d.strings(v, "disabled")
                .into_iter()
                .map(|(_, s)| s)
                .collect()
        })
        .unwrap_or_default();
    let doc_off = o.off;
    o.finish(d, CONFIG_FIELDS, CONFIG_FIT_ONLY);
    Some(Part {
        schema_version,
        listeners,
        routes,
        upstreams,
        services,
        limits,
        cache,
        access_log,
        log,
        admin,
        metrics,
        acme,
        auto_https,
        telemetry,
        engine,
        access,
        tunnel,
        llm,
        webrtc,
        bittorrent,
        media_auth,
        streaming,
        media_library,
        sync,
        providers,
        hosts,
        certificates,
        disabled,
        doc_off,
    })
}

/// Merges the files' parts, `ds` their decoders in the same order, as fit merges a config's
/// files: the lists at the top (`listeners`, `routes`, `upstreams`) are joined in the files' order, and
/// `schema_version` may be given by each file if they agree; any other field (`limits`) by one file
/// only. The checks across elements (names
/// unique, routes naming listeners that exist) run on the merged lists; each problem is reported
/// in the file and at the position of the element it is about, with the element's path in that
/// file.
pub(crate) fn merge(ds: &mut [Decoder<'_>], parts: Vec<Part>) -> Config {
    let mut schema: Option<(i64, usize)> = None;
    let mut listeners = Vec::new();
    let mut certificates = Vec::new();
    let mut routes = Vec::new();
    let mut hosts = Vec::new();
    let mut upstreams = Vec::new();
    let mut services = Vec::new();
    let mut limits: Option<(Limits, usize)> = None;
    let mut cache: Option<(CacheDefaults, usize)> = None;
    let mut first_doc: Option<(usize, usize)> = None;
    let mut access_log: Option<(AccessLog, usize)> = None;
    // The access log's key, where a file shared with `log` is reported.
    let mut access_at: Option<(usize, usize)> = None;
    let mut log: Option<(crate::log::Log, usize)> = None;
    let mut admin: Option<(Admin, usize)> = None;
    let mut metrics: Option<(Metrics, usize, usize)> = None;
    let mut acme: Option<(Acme, usize)> = None;
    let mut auto_https: Option<((crate::AutoHttps, usize), usize)> = None;
    let mut telemetry: Option<(Telemetry, usize)> = None;
    let mut engine: Option<(Engine, usize)> = None;
    let mut access: Option<(Access, usize)> = None;
    let mut tunnel: Option<(crate::roles::Tunnel, usize)> = None;
    let mut llm: Option<(crate::roles::Llm, usize)> = None;
    let mut webrtc: Option<(crate::webrtc::WebRtc, usize)> = None;
    #[allow(clippy::type_complexity)]
    let mut bittorrent: Option<(
        (crate::bittorrent::BitTorrent, Vec<crate::media::AuthRef>),
        usize,
    )> = None;
    let mut media_auth: Option<(Vec<crate::media::MediaAuth>, usize)> = None;
    #[allow(clippy::type_complexity)]
    let mut streaming: Option<((crate::media::Streaming, Vec<crate::media::AuthRef>), usize)> =
        None;
    let mut media_library: Option<(Vec<crate::medialib::MediaLibrary>, usize)> = None;
    let mut sync: Option<(crate::sync::Sync, usize)> = None;
    let mut providers = Vec::new();
    let mut disabled = Vec::new();
    for (file, p) in parts.into_iter().enumerate() {
        first_doc.get_or_insert((file, p.doc_off));
        if let Some((v, off)) = p.schema_version {
            match schema {
                Some((first, first_file)) if first != v => {
                    let name = ds
                        .get(first_file)
                        .and_then(Decoder::file)
                        .unwrap_or_default()
                        .to_owned();
                    if let Some(d) = ds.get_mut(file) {
                        d.error(
                            off,
                            "schema_version",
                            format!("differs from the one in {name}"),
                        );
                    }
                }
                Some(_) => {}
                None => schema = Some((v, file)),
            }
        }
        if let Some((l, off)) = p.limits {
            match limits {
                Some((_, first_file)) => {
                    let name = ds
                        .get(first_file)
                        .and_then(Decoder::file)
                        .unwrap_or_default()
                        .to_owned();
                    if let Some(d) = ds.get_mut(file) {
                        // fit's message (adapter.Set.conflict).
                        d.error(
                            off,
                            "limits",
                            format!(
                                "also given in {name}: only the lists at the top of a config \
                                 (listeners, routes, upstreams, services, providers) may be split \
                                 across files"
                            ),
                        );
                    }
                }
                None => limits = Some((l, file)),
            }
        }
        if let Some((a, off)) = p.access_log {
            match &access_log {
                // As fit's adapter merges files: only the lists at the top may be split.
                Some((_, first_file)) => {
                    let name = ds
                        .get(*first_file)
                        .and_then(Decoder::file)
                        .unwrap_or_default()
                        .to_owned();
                    if let Some(d) = ds.get_mut(file) {
                        d.error(
                            off,
                            "access_log",
                            format!(
                                "also given in {name}: only the lists at the top of a config (listeners, routes, upstreams, services, providers) may be split across files"
                            ),
                        );
                    }
                }
                None => {
                    access_at = Some((file, off));
                    access_log = Some((a, file));
                }
            }
        }
        if let Some((l, off)) = p.log {
            once(ds, &mut log, l, file, off, "log");
        }
        if let Some((c, off)) = p.cache {
            once(ds, &mut cache, c, file, off, "cache");
        }
        if let Some((a, off)) = p.admin {
            match &admin {
                Some((_, first_file)) => {
                    let name = ds
                        .get(*first_file)
                        .and_then(Decoder::file)
                        .unwrap_or_default()
                        .to_owned();
                    if let Some(d) = ds.get_mut(file) {
                        d.error(
                            off,
                            "admin",
                            format!(
                                "also given in {name}: only the lists at the top of a config (listeners, routes, upstreams, services, providers) may be split across files"
                            ),
                        );
                    }
                }
                None => admin = Some((a, file)),
            }
        }
        if let Some((m, off)) = p.metrics {
            match &metrics {
                Some((_, first_file, _)) => {
                    let name = ds
                        .get(*first_file)
                        .and_then(Decoder::file)
                        .unwrap_or_default()
                        .to_owned();
                    if let Some(d) = ds.get_mut(file) {
                        d.error(
                            off,
                            "metrics",
                            format!(
                                "also given in {name}: only the lists at the top of a config (listeners, routes, upstreams, services, providers) may be split across files"
                            ),
                        );
                    }
                }
                None => metrics = Some((m, file, off)),
            }
        }
        if let Some((a, off)) = p.acme {
            once(ds, &mut acme, a, file, off, "acme");
        }
        if let Some((a, off)) = p.auto_https {
            once(ds, &mut auto_https, a, file, off, "auto_https");
        }
        if let Some((t, off)) = p.telemetry {
            once(ds, &mut telemetry, t, file, off, "telemetry");
        }
        if let Some((e, off)) = p.engine {
            once(ds, &mut engine, e, file, off, "engine");
        }
        if let Some((a, off)) = p.access {
            once(ds, &mut access, a, file, off, "access");
        }
        if let Some((t, off)) = p.tunnel {
            once(ds, &mut tunnel, t, file, off, "tunnel");
        }
        if let Some((l, off)) = p.llm {
            once(ds, &mut llm, l, file, off, "llm");
        }
        if let Some((w, off)) = p.webrtc {
            once(ds, &mut webrtc, w, file, off, "webrtc");
        }
        if let Some((b, off)) = p.bittorrent {
            once(ds, &mut bittorrent, b, file, off, "bittorrent");
        }
        if let Some((m, off)) = p.media_auth {
            once(ds, &mut media_auth, m, file, off, "media_auth");
        }
        if let Some((s, off)) = p.streaming {
            once(ds, &mut streaming, s, file, off, "streaming");
        }
        if let Some((m, off)) = p.media_library {
            once(ds, &mut media_library, m, file, off, "media_library");
        }
        if let Some((s, off)) = p.sync {
            once(ds, &mut sync, s, file, off, "sync");
        }
        listeners.extend(p.listeners);
        certificates.extend(p.certificates);
        routes.extend(p.routes);
        hosts.extend(p.hosts);
        upstreams.extend(p.upstreams);
        services.extend(p.services);
        providers.extend(p.providers);
        disabled.extend(p.disabled);
    }
    crate::providers::check(
        ds,
        providers
            .iter()
            .map(|a: &At<_>| (a.file, a.off, a.path.as_str(), &a.v)),
    );
    check_listeners(ds, &listeners);
    let has_shared_certs = certificates.iter().any(|c| !c.v.disabled);
    let host_vals: Vec<Host> = hosts.iter().map(|h| h.v.clone()).collect();
    let served = served_listeners(
        ds,
        &listeners,
        &routes,
        &host_vals,
        has_shared_certs,
        auto_https,
        first_doc,
    );
    let names: Vec<&str> = if listeners.is_empty() {
        served.iter().map(|l| l.name.as_str()).collect()
    } else {
        listeners.iter().map(|l| l.v.name.as_str()).collect()
    };
    check_routes(ds, &routes, &names, &listeners);
    check_hosts(ds, &hosts, &names);
    check_upstreams(ds, &upstreams);
    check_services(ds, &services, &listeners, &upstreams);
    check_acme_names(ds, &listeners, acme.as_ref().map(|(a, _)| a));
    if let Some((_, file, off)) = metrics {
        if admin.is_none() {
            if let Some(d) = ds.get_mut(file) {
                // fit's message (config/validate.go).
                d.error(
                    off,
                    "metrics",
                    "the Admin API serves metrics: set admin too",
                );
            }
        }
    }
    // A file the access log and `log` both write turns at one boundary and has one rotate
    // (fit's checkLogFileSharing).
    if let (Some((a, _)), Some((file, off))) = (&access_log, access_at) {
        for (field, msg) in crate::log::sharing_problems(log.as_ref().map(|(l, _)| l), a) {
            if let Some(d) = ds.get_mut(file) {
                d.error(off, &format!("access_log.{field}"), msg);
            }
        }
    }
    // One address, one server (I100, fit's I162): every address the config listens on.
    let paths: Vec<(Listener, String)> = served
        .iter()
        .map(|l| {
            let path = listeners.iter().find(|w| w.v.name == l.name).map_or_else(
                || "listeners".to_owned(),
                |w| crate::error::join_field(&w.path, "address"),
            );
            (l.clone(), path)
        })
        .collect();
    let clashes = crate::binds::clashes(
        &paths,
        admin.as_ref().map(|(a, _)| a),
        tunnel.as_ref().map(|(t, _)| t),
        llm.as_ref().map(|(l, _)| l),
        webrtc.as_ref().map(|(w, _)| w),
        bittorrent.as_ref().map(|((b, _), _)| b),
        streaming.as_ref().map(|((s, _), _)| s),
        &disabled,
    );
    crate::binds::report(ds, clashes);
    let media_auth = media_auth.map(|(m, _)| m).unwrap_or_default();
    // The policies the media handlers name (I123), each handed the policy's config.
    for r in &mut routes {
        let auth = match &mut r.v.handler {
            Handler::HttpFlv(h) => Some((&h.auth, &mut h.policy)),
            Handler::Hls(h) => Some((&h.auth, &mut h.policy)),
            Handler::StreamWhip(h) | Handler::StreamWhep(h) => Some((&h.auth, &mut h.policy)),
            // I126: the WebRTC track's whip and whep.
            Handler::Whip(h) | Handler::Whep(h) => Some((&h.auth, &mut h.policy)),
            Handler::WebRtcProxy(h) => Some((&h.auth, &mut h.policy)),
            Handler::MediaPages(h) => Some((&h.auth, &mut h.policy)),
            // I142: vod.
            Handler::Vod(h) => Some((&h.auth, &mut h.policy)),
            Handler::MediaTokens(h) => Some((&h.auth, &mut h.policy)),
            // I155: bt_stream.
            Handler::BtStream(h) => Some((&h.auth, &mut h.policy)),
            _ => None,
        };
        let Some((name, policy)) = auth.filter(|(n, _)| !n.is_empty()) else {
            continue;
        };
        match media_auth.iter().find(|p| p.name == *name) {
            Some(p) => *policy = Some(p.clone()),
            None => {
                let msg = format!("there is no media_auth policy named {name:?}");
                if let Some(d) = ds.get_mut(r.file) {
                    d.error(
                        r.anchor(&format!("{}.handler.params.auth", r.path)),
                        &format!("{}.handler.params.auth", r.path),
                        msg,
                    );
                }
            }
        }
    }
    // webdav (I217): a share anyone may change, or one that serves users, on a route that
    // authenticates no one is warned of, as fit's graph warns (`AuthenticationAdvised`).
    for r in &routes {
        let Handler::WebDav(w) = &r.v.handler else {
            continue;
        };
        let authenticates = r.v.middleware.iter().any(|m| match m {
            Handler::Jwt(_) | Handler::BasicAuth(_) | Handler::ForwardAuth(_) => true,
            Handler::ClientCert(c) => !c.optional,
            _ => false,
        });
        if let (false, Some(why)) = (authenticates, w.authentication_advised()) {
            if let Some(d) = ds.get_mut(r.file) {
                d.warn(
                    r.anchor(&format!("{}.handler.module", r.path)),
                    &format!("{}.handler.module", r.path),
                    format!(
                        "warning: http.handlers.webdav {why}, and no middleware of its route authenticates: put jwt, basic_auth, forward_auth or client_cert before it"
                    ),
                );
            }
        }
    }
    // media_tokens (I143): a policy with files to rotate, and a route that authenticates its
    // callers, as fit's graph refuses one that does not.
    for r in &routes {
        let Handler::MediaTokens(t) = &r.v.handler else {
            continue;
        };
        let mut problems = Vec::new();
        if let Some(msg) = t
            .policy
            .as_ref()
            .and_then(crate::media::tokens_policy_problem)
        {
            problems.push((format!("{}.handler.params.auth", r.path), msg));
        }
        let authenticates = r.v.middleware.iter().any(|m| match m {
            Handler::Jwt(_) | Handler::BasicAuth(_) | Handler::ForwardAuth(_) => true,
            Handler::ClientCert(c) => !c.optional,
            _ => false,
        });
        if !authenticates {
            problems.push((
                format!("{}.handler.module", r.path),
                "http.handlers.media_tokens serves only callers its route authenticates: the route needs a middleware that does, jwt, basic_auth, forward_auth, or client_cert without optional".to_owned(),
            ));
        }
        if let Some(d) = ds.get_mut(r.file) {
            for (p, msg) in problems {
                d.error(r.anchor(&p), &p, msg);
            }
        }
    }
    // The library each vod handler names (I142), once every file is read.
    let media_library = media_library.map(|(m, _)| m).unwrap_or_default();
    // The library a webdav handler serves (I221).
    for r in &routes {
        if let Handler::WebDav(w) = &r.v.handler {
            if let Some(name) = &w.library {
                if !media_library.iter().any(|l| l.name == *name) {
                    let msg = format!("there is no media_library named {name:?}");
                    if let Some(d) = ds.get_mut(r.file) {
                        let p = format!("{}.handler.params.library", r.path);
                        d.error(r.anchor(&p), &p, msg);
                    }
                }
            }
        }
    }
    for r in &routes {
        if let Handler::Vod(v) = &r.v.handler {
            let lib = media_library.iter().find(|l| l.name == v.library);
            if !v.library.is_empty() && lib.is_none() {
                let msg = format!("there is no media_library named {:?}", v.library);
                if let Some(d) = ds.get_mut(r.file) {
                    let p = format!("{}.handler.params.library", r.path);
                    d.error(r.anchor(&p), &p, msg);
                }
            }
            // I147: the keys come from the library's secret.
            if v.encrypt && lib.is_some_and(|l| !l.encryptable()) {
                let msg = format!(
                    "encrypt needs a key: set media_library {:?}'s secret or secret_file",
                    v.library
                );
                if let Some(d) = ds.get_mut(r.file) {
                    let p = format!("{}.handler.params.encrypt", r.path);
                    d.error(r.anchor(&p), &p, msg);
                }
            }
        }
    }
    // The libraries media_pages lists (I148), once every file is read.
    for r in &routes {
        if let Handler::MediaPages(h) = &r.v.handler {
            // fit's provisionLibrary: the count, then each name, its library and that it is
            // listed once.
            let mut problems = Vec::new();
            let max = crate::media::MAX_PAGES_LIBRARIES;
            if h.libraries.len() > max {
                problems.push((
                    format!("{}.handler.params.libraries", r.path),
                    format!("{} libraries: at most {max}", h.libraries.len()),
                ));
            } else {
                for (i, name) in h.libraries.iter().enumerate() {
                    let at = format!("{}.handler.params.libraries[{i}]", r.path);
                    if !media_library.iter().any(|l| &l.name == name) {
                        problems.push((at, format!("there is no media_library named {name:?}")));
                    } else if h.libraries.get(..i).is_some_and(|b| b.contains(name)) {
                        problems.push((at, format!("{name:?} is listed twice")));
                    }
                }
            }
            if let Some(d) = ds.get_mut(r.file) {
                for (p, msg) in problems {
                    d.error(r.anchor(&p), &p, msg);
                }
            }
        }
    }
    // The policy the tracker names (I159) and the media libraries client categories name, once
    // every file is read.
    let bittorrent = bittorrent.map(|((b, refs), file)| {
        if let Some(d) = ds.get_mut(file) {
            crate::media::check_refs(d, &refs, &media_auth);
            let names: Vec<&str> = media_library.iter().map(|l| l.name.as_str()).collect();
            for r in refs.iter().filter(|r| r.library) {
                if !names.contains(&r.name.as_str()) {
                    d.error(
                        r.off,
                        &r.path,
                        format!("no media_library is named {:?}", r.name),
                    );
                }
            }
        }
        b
    });
    // The policies the role's listeners name, once every file is read (fit's checkStreaming).
    let streaming = streaming.map(|((s, refs), file)| {
        if let Some(d) = ds.get_mut(file) {
            crate::media::check_refs(d, &refs, &media_auth);
            // The libraries the channels play (I145).
            let names: Vec<&str> = media_library.iter().map(|l| l.name.as_str()).collect();
            for r in refs.iter().filter(|r| r.library) {
                if r.needs_key {
                    // I147: a channel's encrypt, its library's secret.
                    if media_library
                        .iter()
                        .any(|l| l.name == r.name && !l.encryptable())
                    {
                        d.error(
                            r.off,
                            &r.path,
                            format!(
                                "encrypt needs a key: set media_library {:?}'s secret or secret_file",
                                r.name
                            ),
                        );
                    }
                } else if !names.contains(&r.name.as_str()) {
                    d.error(
                        r.off,
                        &r.path,
                        format!("there is no media_library named {:?}", r.name),
                    );
                }
            }
        }
        s
    });
    // The embed transforms given no url call this config's llm.proxy (fit's I221), once every
    // file is read.
    if let Some((s, file)) = &mut sync {
        let api = llm
            .as_ref()
            .and_then(|(l, _)| l.proxy.as_ref())
            .and_then(|p| p.api.as_ref());
        crate::sync::link_embed(ds.get_mut(*file), &mut s.pipelines, api);
    }
    // Top-level `cache` defaults fill in what each route's `cache` middleware leaves out, and
    // set `lru` for every zone (fit's `config.Cache`).
    let cache_defaults = cache.map(|(c, _)| c);
    for r in &mut routes {
        let route_file = r.file;
        let route_off = r.off;
        let route_path = &r.path;
        let route_node = r.node.as_ref();
        let anchor_of = |path: &str| match (route_node, path.strip_prefix(route_path.as_str())) {
            (Some(n), Some(rel)) => n.anchor(rel),
            _ => route_off,
        };
        for (j, m) in r.v.middleware.iter_mut().enumerate() {
            let Handler::Cache(c) = m else { continue };
            if c.max_bytes == 0 {
                c.max_bytes = cache_defaults
                    .and_then(|d| d.max_size)
                    .unwrap_or(DEFAULT_CACHE_MAX_BYTES);
            }
            if c.default_ttl.is_none() {
                c.default_ttl = cache_defaults.and_then(|d| d.default_ttl);
            }
            c.lru = cache_defaults.is_none_or(|d| d.lru);
            let share = c.max_bytes / CACHE_SHARDS;
            if c.max_entry_bytes == 0 {
                c.max_entry_bytes = DEFAULT_CACHE_MAX_ENTRY_BYTES.min(share);
            } else if c.max_entry_bytes > share {
                let p_bytes = format!("{route_path}.middleware[{j}].params.max_entry_bytes");
                let p_size = format!("{route_path}.middleware[{j}].params.max_entry_size");
                let off_bytes = anchor_of(&p_bytes);
                let (off, at) = if off_bytes != route_off {
                    (off_bytes, p_bytes)
                } else {
                    let off_size = anchor_of(&p_size);
                    if off_size != route_off {
                        (off_size, p_size)
                    } else {
                        (off_bytes, p_bytes)
                    }
                };
                if let Some(d) = ds.get_mut(route_file) {
                    d.error(
                        off,
                        &at,
                        format!("is more than a sixteenth of max_bytes ({share})"),
                    );
                }
            }
        }
    }
    let limits = limits.map(|(l, _)| l).unwrap_or_default();
    Config {
        schema_version: schema.map_or(SCHEMA_VERSION, |(v, _)| v),
        listeners: served
            .into_iter()
            .map(|l| Listener {
                max_body_bytes: limits.max_body_bytes,
                max_streamed_body_bytes: limits.max_streamed_body_bytes,
                max_chunks: limits.max_chunks,
                max_http2_streams: limits.max_http2_streams,
                http2_stream_reset_burst: limits.http2_stream_reset_burst,
                http2_stream_reset_rate: limits.http2_stream_reset_rate,
                max_header_bytes: limits.max_header_bytes,
                ..l
            })
            .collect(),
        certificates: certificates.into_iter().map(|a| a.v).collect(),
        routes: routes.into_iter().map(|a| a.v).collect(),
        hosts: hosts.into_iter().map(|a| a.v).collect(),
        upstreams: upstreams.into_iter().map(|a| a.v).collect(),
        limits,
        cache: cache_defaults,
        access_log: access_log.map(|(a, _)| a),
        log: log.map(|(l, _)| l),
        admin: admin.map(|(a, _)| a),
        metrics: metrics.map(|(m, _, _)| m),
        acme: acme.map(|(a, _)| a),
        auto_https: auto_https.map(|((a, _), _)| a),
        services: services.into_iter().map(|a| a.v).collect(),
        telemetry: telemetry.map(|(t, _)| t),
        providers: providers.into_iter().map(|a| a.v).collect(),
        engine: engine.map(|(e, _)| e).unwrap_or_default(),
        access: access.map(|(a, _)| a),
        tunnel: tunnel.map(|(t, _)| t),
        llm: llm.map(|(l, _)| l),
        webrtc: webrtc.map(|(w, _)| w),
        bittorrent,
        media_auth,
        streaming,
        media_library,
        sync: sync.map(|(s, _)| s),
        disabled,
        warnings: crate::error::Warnings::default(),
    }
}

/// The listeners the config is served on: those written, or those HTTPS by default makes
/// ([`crate::auto_https`]), with fit's checks of them (config/validate.go). A config with no
/// listeners and no routes is let through, as akit's start with only the Admin API (fit's with
/// only its console or its roles).
fn served_listeners(
    ds: &mut [Decoder<'_>],
    listeners: &[At<Listener>],
    routes: &[At<Route>],
    hosts: &[Host],
    has_shared_certs: bool,
    auto_https: Option<((crate::AutoHttps, usize), usize)>,
    first_doc: Option<(usize, usize)>,
) -> Vec<Listener> {
    use crate::auto_https::{Effective, effective};
    let (auto, auto_at) = match auto_https {
        Some(((a, off), file)) => (a, Some((file, off))),
        None => (crate::AutoHttps::default(), None),
    };
    if listeners.is_empty() && routes.is_empty() && hosts.is_empty() {
        return Vec::new();
    }
    let written: Vec<(Listener, bool)> = listeners
        .iter()
        .map(|l| (l.v.clone(), l.empty_tls.is_some()))
        .collect();
    let routes: Vec<&Route> = routes.iter().map(|r| &r.v).collect();
    match effective(&auto, written, &routes, hosts, has_shared_certs) {
        Effective::Written(served, problems) => {
            for (i, msg) in problems {
                if let Some(l) = listeners.get(i) {
                    if let (Some(off), Some(d)) = (l.empty_tls, ds.get_mut(l.file)) {
                        d.error(off, &crate::error::join_field(&l.path, "tls"), msg);
                    }
                }
            }
            served
        }
        Effective::Made(served) => served,
        Effective::None(msg) => {
            // fit's, with no position: about the config as a whole.
            if let Some(d) = first_doc.and_then(|(f, _)| ds.get_mut(f)) {
                d.errors.push(crate::error::Error {
                    file: d.file().map(str::to_owned),
                    path: "listeners".to_owned(),
                    line: 0,
                    col: 0,
                    msg: msg.to_owned(),
                });
            }
            Vec::new()
        }
        Effective::OnePort(port) => {
            if let Some((file, off)) = auto_at {
                if let Some(d) = ds.get_mut(file) {
                    d.error(
                        off,
                        "auto_https.http_port",
                        format!("the HTTP port is the HTTPS port, {port}"),
                    );
                }
            }
            Vec::new()
        }
    }
}

/// Keeps `v`, a field at the top given by `file` at `off`, in `slot`, or reports it as given by
/// two files, as fit's adapter does: only the lists at the top may be split across files.
fn once<T>(
    ds: &mut [Decoder<'_>],
    slot: &mut Option<(T, usize)>,
    v: T,
    file: usize,
    off: usize,
    key: &str,
) {
    match slot {
        Some((_, first_file)) => {
            let name = ds
                .get(*first_file)
                .and_then(Decoder::file)
                .unwrap_or_default()
                .to_owned();
            if let Some(d) = ds.get_mut(file) {
                d.error(
                    off,
                    key,
                    format!(
                        "also given in {name}: only the lists at the top of a config (listeners, routes, upstreams, services, providers) may be split across files"
                    ),
                );
            }
        }
        None => *slot = Some((v, file)),
    }
}

/// `acme`, as fit's `config.ACME` and its checks (config/validate.go).
fn acme(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Acme> {
    let mut o = d.object(n, path)?;
    let mut a = Acme::default();
    let string = |o: &mut Obj<'_>, d: &mut Decoder<'_>, key: &str| {
        o.take(key)
            .and_then(|v| d.string(v, &o.at(key)).map(|s| (v.off, s)))
    };
    if let Some((off, s)) = string(&mut o, d, "directory").filter(|(_, s)| !s.is_empty()) {
        if !http_url(&s) {
            d.error(
                off,
                &o.at("directory"),
                format!("{s:?} is not an http or https URL"),
            );
        }
        a.directory = s;
    }
    if let Some((_, s)) = string(&mut o, d, "email") {
        a.email = s;
    }
    if let Some((_, s)) = string(&mut o, d, "ca_file") {
        a.ca_file = s;
    }
    let storage_off = string(&mut o, d, "storage").map(|(off, s)| {
        a.storage = s;
        off
    });
    if let Some(v) = o.take("max_concurrent") {
        // fit's int, at least 0; 0 is the default.
        if let Some(n) = d
            .int(v, &o.at("max_concurrent"), 0, i64::from(u16::MAX))
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n != 0)
        {
            a.max_concurrent = n;
        }
    }
    for (key, slot) in [
        ("timeout", &mut a.timeout),
        ("request_timeout", &mut a.request_timeout),
    ] {
        if let Some(t) = o
            .take(key)
            .and_then(|v| d.duration(v, &o.at(key)))
            .filter(|t| !t.is_zero())
        {
            *slot = t;
        }
    }
    if let Some(v) = o.take("challenges") {
        let p = o.at("challenges");
        let mut list = Vec::new();
        for (i, (off, s)) in d.strings(v, &p).into_iter().enumerate() {
            let at = crate::error::join_index(&p, i);
            let c = match s.as_str() {
                "http-01" => Challenge::Http01,
                "tls-alpn-01" => Challenge::TlsAlpn01,
                _ => {
                    d.error(
                        off,
                        &at,
                        format!("{s:?} is not one of \"http-01\", \"tls-alpn-01\""),
                    );
                    continue;
                }
            };
            if list.contains(&c) {
                d.error(off, &at, format!("{s:?} is listed twice"));
            }
            list.push(c);
        }
        if !list.is_empty() {
            a.challenges = list;
        }
    }
    if let Some(v) = o.take("on_demand") {
        a.on_demand = on_demand(d, v, &o.at("on_demand"));
    }
    if let Some(v) = o.take("shared_storage") {
        if let Some(off) = storage_off.filter(|_| !a.storage.is_empty()) {
            d.error(
                off,
                &o.at("storage"),
                "storage and shared_storage are two places to keep certificates: set one",
            );
        }
        a.shared_storage = crate::shared_storage::shared_storage(d, v, &o.at("shared_storage"));
    }
    if let Some(v) = o.take("external_account_binding") {
        a.external_account_binding =
            external_account_binding(d, v, &o.at("external_account_binding"));
    }
    o.finish(d, ACME_FIELDS, ACME_FIT_ONLY);
    Some(a)
}

/// `acme.external_account_binding` (I226, fit's `config.ExternalAccountBinding`).
fn external_account_binding(
    d: &mut Decoder<'_>,
    n: &Node,
    path: &str,
) -> Option<ExternalAccountBinding> {
    let mut o = d.object(n, path)?;
    let mut b = ExternalAccountBinding {
        kid: String::new(),
        hmac_key: String::new(),
    };
    let kid_off = match o.take("kid") {
        None => {
            d.error(
                n.off,
                &o.at("kid"),
                "external_account_binding needs kid, the key identifier the CA gives",
            );
            None
        }
        Some(v) => {
            if let Some(s) = d.string(v, &o.at("kid")) {
                if s.trim().is_empty() {
                    d.error(
                        v.off,
                        &o.at("kid"),
                        "external_account_binding needs kid, the key identifier the CA gives",
                    );
                }
                b.kid = s;
            }
            Some(v.off)
        }
    };
    let _ = kid_off;
    match o.take("hmac_key") {
        None => {
            d.error(
                n.off,
                &o.at("hmac_key"),
                "external_account_binding needs hmac_key, the HMAC key the CA gives",
            );
        }
        Some(v) => {
            if let Some(s) = d.string(v, &o.at("hmac_key")) {
                if s.trim().is_empty() {
                    d.error(
                        v.off,
                        &o.at("hmac_key"),
                        "external_account_binding needs hmac_key, the HMAC key the CA gives",
                    );
                } else {
                    b.hmac_key = s;
                    if let Err(msg) = b.key() {
                        d.error(v.off, &o.at("hmac_key"), msg);
                    }
                }
            }
        }
    }
    o.finish(d, EAB_FIELDS, &[]);
    Some(b)
}

/// `acme.on_demand`, as fit's `config.OnDemand` and its checks.
fn on_demand(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<OnDemand> {
    let mut o = d.object(n, path)?;
    let mut od = OnDemand::new("");
    match o.take("ask") {
        None => d.error(n.off, &o.at("ask"), "missing required field"),
        Some(v) => {
            if let Some(s) = d.string(v, &o.at("ask")) {
                if !http_url(&s) {
                    d.error(
                        v.off,
                        &o.at("ask"),
                        format!("{s:?} is not an http or https URL"),
                    );
                }
                od.ask = s;
            }
        }
    }
    for (key, slot) in [("rate", &mut od.rate), ("max_names", &mut od.max_names)] {
        if let Some(v) = o.take(key) {
            // fit's int, at least 0; 0 is the default.
            if let Some(n) = d
                .int(v, &o.at(key), 0, i64::from(u32::MAX))
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n != 0)
            {
                *slot = n;
            }
        }
    }
    for (key, slot) in [
        ("interval", &mut od.interval),
        ("timeout", &mut od.timeout),
        ("idle_timeout", &mut od.idle_timeout),
    ] {
        if let Some(t) = o
            .take(key)
            .and_then(|v| d.duration(v, &o.at(key)))
            .filter(|t| !t.is_zero())
        {
            *slot = t;
        }
    }
    o.finish(d, ON_DEMAND_FIELDS, &[]);
    Some(od)
}

/// Whether `s` is an `http` or `https` URL with a host, as fit checks `acme.directory`.
fn http_url(s: &str) -> bool {
    let rest = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"));
    rest.is_some_and(|r| !r.split(['/', '?', '#']).next().unwrap_or("").is_empty())
}

/// fit's checks of the names listeners list in `tls.acme` (config/validate.go): host names, no
/// wildcards (HTTP-01 cannot obtain them), no IP addresses, none twice in a listener; and a
/// listener requiring client certificates needs HTTP-01 answered; `on_demand` needs
/// `acme.on_demand`.
fn check_acme_names(ds: &mut [Decoder<'_>], listeners: &[At<Listener>], acme: Option<&Acme>) {
    let http01 = acme.is_none_or(|a| a.challenges.contains(&Challenge::Http01));
    for l in listeners {
        let Some(t) = &l.v.tls else { continue };
        let tls_path = crate::error::join_field(&l.path, "tls");
        if t.on_demand && acme.is_none_or(|a| a.on_demand.is_none()) {
            l.error(
                ds,
                &crate::error::join_field(&tls_path, "on_demand"),
                "on_demand needs acme.on_demand, which says whom to ask whether a name may have a certificate".to_owned(),
            );
        }
        let path = crate::error::join_field(&tls_path, "acme");
        let mut seen: Vec<String> = Vec::new();
        for (i, name) in t.acme.iter().enumerate() {
            let at = crate::error::join_index(&path, i);
            let lower = name.to_ascii_lowercase();
            let msg = match check_host(name) {
                Err(msg) => Some(msg),
                Ok(()) if name.starts_with("*.") || name.starts_with("**.") => Some(format!(
                    "{name:?} is a wildcard, which the HTTP-01 challenge cannot obtain"
                )),
                Ok(()) if name.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() => {
                    Some(format!("{name:?} is an IP address; acme takes host names"))
                }
                Ok(()) if seen.contains(&lower) => Some(format!("{name:?} is listed twice")),
                Ok(()) => None,
            };
            if let Some(msg) = msg {
                l.error(ds, &at, msg);
            }
            seen.push(lower);
        }
        if let Some(ca) = &t.client_auth {
            if ca.mode == ClientAuthMode::Require && (!t.acme.is_empty() || t.on_demand) && !http01
            {
                l.error(
                    ds,
                    &crate::error::join_field(&tls_path, "client_auth"),
                    "a listener that requires client certificates cannot answer TLS-ALPN-01, the only challenge acme.challenges allows; set mode verify_if_given or allow http-01".to_owned(),
                );
            }
        }
    }
}

/// A decoded element with its file, path and the position of its node.
struct At<T> {
    file: usize,
    path: String,
    off: usize,
    v: T,
    /// For a listener whose `tls` asks for nothing, the position of its `tls`
    /// ([`crate::auto_https::empty_tls`]).
    empty_tls: Option<usize>,
    /// For a route, its node: the checks across routes report a problem at the field it is
    /// about ([`At::anchor`]), as fit does.
    node: Option<Node>,
}

impl<T> At<T> {
    fn new(file: usize, path: &str, n: &Node, v: T) -> At<T> {
        At {
            file,
            path: path.to_owned(),
            off: n.off,
            v,
            empty_tls: None,
            node: None,
        }
    }

    /// Where a problem at `path`, this element's path or one below it, is reported: at the field
    /// it names, or the last one on the way that is there ([`Node::anchor`]); the element itself
    /// when its node was not kept.
    fn anchor(&self, path: &str) -> usize {
        match (&self.node, path.strip_prefix(self.path.as_str())) {
            (Some(n), Some(rel)) => n.anchor(rel),
            _ => self.off,
        }
    }

    /// Records a problem about this element, in its file.
    fn error(&self, ds: &mut [Decoder<'_>], path: &str, msg: String) {
        if let Some(d) = ds.get_mut(self.file) {
            d.error(self.off, path, msg);
        }
    }
}

fn access_log(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<AccessLog> {
    let mut o = d.object(n, path)?;
    let output = o
        .take("output")
        .and_then(|v| d.string(v, &o.at("output")))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "stdout".to_owned());
    let flush_interval = o
        .take("flush_interval")
        .and_then(|v| d.duration(v, &o.at("flush_interval")))
        .filter(|t| !t.is_zero())
        .unwrap_or(DEFAULT_FLUSH_INTERVAL);
    let buffer_bytes = o
        .take("buffer_bytes")
        .and_then(|v| d.int(v, &o.at("buffer_bytes"), 0, i64::MAX))
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n != 0)
        .unwrap_or(DEFAULT_BUFFER_BYTES);
    let level = match o.take("level") {
        None => AccessLevel::Info,
        Some(v) => {
            let p = o.at("level");
            match d.string(v, &p).as_deref() {
                Some("info") | None => AccessLevel::Info,
                Some("warn") => AccessLevel::Warn,
                Some("error") => AccessLevel::Error,
                Some(other) => {
                    d.error(
                        v.off,
                        &p,
                        format!("{other:?} is not one of \"info\", \"warn\", \"error\""),
                    );
                    AccessLevel::Info
                }
            }
        }
    };
    let format = match o.take("format") {
        None => LogFormat::Json,
        Some(v) => {
            let p = o.at("format");
            match d.string(v, &p).as_deref() {
                Some("json") | None => LogFormat::Json,
                Some("text") => LogFormat::Text,
                Some("line") => LogFormat::Line,
                Some(other) => {
                    d.error(
                        v.off,
                        &p,
                        format!("{other:?} is not one of \"json\", \"text\", \"line\""),
                    );
                    LogFormat::Json
                }
            }
        }
    };
    let time_zone = o
        .take("time_zone")
        .and_then(|v| d.string(v, &o.at("time_zone")))
        .unwrap_or_default();
    let rotate = o
        .take("rotate")
        .and_then(|v| crate::log::rotate(d, v, &o.at("rotate")));
    o.finish(d, ACCESS_LOG_FIELDS, ACCESS_LOG_FIT_ONLY);
    Some(AccessLog {
        output,
        flush_interval,
        buffer_bytes,
        level,
        format,
        time_zone,
        rotate,
    })
}

/// `telemetry`, as fit's `config.Telemetry` and its checks (`checkTelemetry`).
fn telemetry(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Telemetry> {
    let mut o = d.object(n, path)?;
    let string = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str| {
        o.take(key)
            .and_then(|v| Some((d.string(v, &o.at(key))?, v.off)))
    };
    let endpoint = string(d, &mut o, "endpoint");
    if let Some((ep, off)) = &endpoint {
        if let Err(msg) = check_endpoint(ep) {
            d.error(*off, &o.at("endpoint"), msg);
        }
    }
    let headers_file = string(d, &mut o, "headers_file").map(|s| s.0);
    let ca_file = string(d, &mut o, "ca_file").map(|s| s.0);
    let cert_file = string(d, &mut o, "cert_file");
    let key_file = string(d, &mut o, "key_file");
    let service_name = string(d, &mut o, "service_name").map(|s| s.0);
    let timeout = o
        .take("timeout")
        .and_then(|v| d.duration(v, &o.at("timeout")))
        .filter(|t| !t.is_zero())
        .unwrap_or(DEFAULT_TELEMETRY_TIMEOUT);
    let traces = o.take("traces").and_then(|v| {
        let at = o.at("traces");
        let mut t = d.object(v, &at)?;
        let sample_ratio = t
            .take("sample_ratio")
            .and_then(|v| ratio(d, v, &t.at("sample_ratio")))
            .unwrap_or(0.0);
        let max_queue_bytes = t
            .take("max_queue_bytes")
            .and_then(|v| d.int(v, &t.at("max_queue_bytes"), 0, i64::MAX))
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n != 0)
            .unwrap_or(DEFAULT_TRACES_MAX_QUEUE_BYTES);
        let interval = t
            .take("interval")
            .and_then(|v| d.duration(v, &t.at("interval")))
            .filter(|i| !i.is_zero())
            .unwrap_or(DEFAULT_TRACES_INTERVAL);
        t.finish(d, TRACES_EXPORT_FIELDS, &[]);
        Some(TracesExport {
            sample_ratio,
            max_queue_bytes,
            interval,
        })
    });
    let metrics = o.take("metrics").and_then(|v| {
        let at = o.at("metrics");
        let mut m = d.object(v, &at)?;
        let interval = m
            .take("interval")
            .and_then(|v| d.duration(v, &m.at("interval")))
            .filter(|i| !i.is_zero())
            .unwrap_or(DEFAULT_METRICS_INTERVAL);
        m.finish(d, METRICS_EXPORT_FIELDS, &[]);
        Some(MetricsExport { interval })
    });
    // fit's checkTLSFiles.
    match (&cert_file, &key_file) {
        (Some((c, off)), k) if !c.is_empty() && k.as_ref().is_none_or(|k| k.0.is_empty()) => {
            d.error(*off, &o.at("cert_file"), "cert_file needs key_file");
        }
        (c, Some((k, off))) if !k.is_empty() && c.as_ref().is_none_or(|c| c.0.is_empty()) => {
            d.error(*off, &o.at("key_file"), "key_file needs cert_file");
        }
        _ => {}
    }
    if traces.is_none() && metrics.is_none() {
        d.error(
            o.off,
            path,
            "set traces, metrics or both: telemetry exports nothing without them",
        );
    }
    o.finish(d, TELEMETRY_FIELDS, &[]);
    Some(Telemetry {
        endpoint: endpoint.map(|e| e.0).filter(|e| !e.is_empty()).map_or_else(
            || DEFAULT_TELEMETRY_ENDPOINT.to_owned(),
            |e| e.strip_suffix('/').unwrap_or(&e).to_owned(),
        ),
        headers_file: headers_file.unwrap_or_default(),
        ca_file: ca_file.unwrap_or_default(),
        cert_file: cert_file.map(|c| c.0).unwrap_or_default(),
        key_file: key_file.map(|k| k.0).unwrap_or_default(),
        service_name: service_name
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_TELEMETRY_SERVICE_NAME.to_owned()),
        timeout,
        traces,
        metrics,
    })
}

/// fit's `checkEndpoint`: `http://` or `https://` and a host and port alone. An empty one is
/// the default.
pub(crate) fn check_endpoint(ep: &str) -> Result<(), String> {
    if ep.is_empty() {
        return Ok(());
    }
    let Some(rest) = ep
        .strip_prefix("http://")
        .or_else(|| ep.strip_prefix("https://"))
    else {
        return Err(format!(
            "{ep:?} is neither http://<host>:<port> nor https://<host>:<port>"
        ));
    };
    // As Go's net.SplitHostPort: a bracketed IPv6 host, or a host without a colon.
    let port = match rest.strip_prefix('[') {
        Some(r) => r.split_once(']').and_then(|(_, p)| p.strip_prefix(':')),
        None => rest
            .rsplit_once(':')
            .filter(|(h, _)| !h.contains(':'))
            .map(|(_, p)| p),
    };
    let ok = port
        .and_then(|p| {
            p.parse::<u32>()
                .ok()
                .filter(|_| p.bytes().all(|b| b.is_ascii_digit()))
        })
        .is_some_and(|n| (1..=65535).contains(&n))
        && !rest.contains(['/', '?', '#']);
    if ok {
        Ok(())
    } else {
        Err(format!("{ep:?} is not a host and port alone"))
    }
}

fn listener(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Listener> {
    let mut o = d.object(n, path)?;
    let name = o
        .require(d, "name")
        .and_then(|v| d.string(v, &o.at("name")));
    let address = o.require(d, "address").and_then(|v| {
        let p = o.at("address");
        d.address_at(&p, v.off);
        let a = d.string(v, &p)?;
        if let Err(msg) = check_address(&a) {
            d.error(v.off, &p, msg);
        }
        Some(a)
    });
    // Each protocol with its position and path, checked against tls once it is read.
    let mut protocols: Vec<(usize, String, Protocol)> = Vec::new();
    if let Some(v) = o.take("protocols") {
        let p = o.at("protocols");
        for (i, (off, s)) in d.strings(v, &p).into_iter().enumerate() {
            let at = crate::error::join_index(&p, i);
            let proto = match s.as_str() {
                "http/1.1" => Protocol::Http11,
                "h2c" => Protocol::H2c,
                "h2" => Protocol::H2,
                "h3" => Protocol::H3,
                "tcp" => Protocol::Tcp,
                "udp" => Protocol::Udp,
                "socks" => Protocol::Socks,
                other => {
                    d.error(
                        off,
                        &at,
                        format!(
                            "{other:?} is not one of \"http/1.1\", \"h2c\", \"h2\", \"h3\", \"tcp\", \"udp\", \"socks\""
                        ),
                    );
                    continue;
                }
            };
            if protocols.iter().any(|(_, _, q)| *q == proto) {
                d.error(off, &at, format!("{s:?} is listed twice"));
                continue;
            }
            protocols.push((off, at, proto));
        }
    }
    let tls_at = o.take("tls").map(|v| (v, o.at("tls")));
    let tls = tls_at.as_ref().and_then(|(v, p)| tls(d, v, p));
    let pp_at = o
        .take("proxy_protocol")
        .map(|v| (v, o.at("proxy_protocol")));
    let proxy_protocol = pp_at
        .as_ref()
        .and_then(|(v, p)| listener_proxy_protocol(d, v, p));
    let socks_at = o.take("socks").map(|v| (v.off, o.at("socks"), v));
    // The defaults never hold socks: only the protocols written may.
    if let Some((off, p, _)) = &socks_at {
        if !protocols.iter().any(|(_, _, p)| *p == Protocol::Socks) {
            d.error(
                *off,
                p,
                "socks is for a listener whose protocols include socks",
            );
        }
    }
    let socks = socks_at
        .as_ref()
        .and_then(|(_, p, v)| forward_proxy(d, v, p));
    // I51b: akit's own field (decision 010), checked against the protocols below.
    let sockmap_at = o.take("sockmap").map(|v| (v.off, o.at("sockmap"), &v.kind));
    let sockmap = match &sockmap_at {
        None => false,
        Some((_, _, crate::json::Kind::Bool(b))) => *b,
        Some((off, p, other)) => {
            d.error(*off, p, format!("expected a boolean, got {}", other.name()));
            false
        }
    };
    let access = o.take("access").and_then(|v| access(d, v, &o.at("access")));
    let disabled = match o.take("disabled") {
        None => false,
        Some(v) => match &v.kind {
            crate::json::Kind::Bool(b) => *b,
            crate::json::Kind::Null => false,
            other => {
                d.error(
                    v.off,
                    &o.at("disabled"),
                    format!("expected a boolean, got {}", other.name()),
                );
                false
            }
        },
    };
    let known: Vec<&str> = LISTENER_FIELDS
        .iter()
        .chain(LISTENER_AKIT_ONLY)
        .copied()
        .collect();
    o.finish(d, &known, LISTENER_FIT_ONLY);
    for (off, at, proto) in &protocols {
        match proto {
            Protocol::H2 if tls.is_none() => {
                d.error(*off, at, "h2 needs tls; h2c is HTTP/2 in the clear");
            }
            Protocol::H3 if tls.is_none() => d.error(*off, at, "h3 needs tls"),
            Protocol::H2c if tls.is_some() => d.error(
                *off,
                at,
                "h2c is HTTP/2 in the clear, which a listener with tls does not serve; use h2",
            ),
            Protocol::Udp if protocols.len() > 1 => d.error(
                *off,
                at,
                "a udp listener serves UDP alone: list udp without other protocols",
            ),
            Protocol::Socks if socks_at.is_none() => d.error(
                *off,
                at,
                "socks needs the listener's socks, which says who may use it",
            ),
            // tcp beside HTTP: told apart by what a client sends first (I53, akit-listener).
            _ => {}
        }
    }
    if let Some((v, p)) = tls_at.filter(|_| {
        tls.is_some() && !protocols.is_empty() && protocols.iter().all(|(_, _, p)| !p.is_http())
    }) {
        d.error(
            v.off,
            &p,
            "tls serves the listener's HTTP, and this one serves none: tcp and udp are proxied as they are, TLS and all",
        );
    }
    let mut protocols: Vec<Protocol> = protocols.into_iter().map(|(_, _, p)| p).collect();
    if protocols.is_empty() {
        protocols = if tls.is_some() {
            DEFAULT_TLS_PROTOCOLS.to_vec()
        } else {
            DEFAULT_PROTOCOLS.to_vec()
        };
    }
    // The header comes at the start of a TCP connection: neither udp nor HTTP/3 takes one.
    if let Some((v, p)) = &pp_at {
        if protocols
            .iter()
            .all(|p| matches!(p, Protocol::Udp | Protocol::H3))
        {
            d.error(
                v.off,
                p,
                "a PROXY protocol header comes at the start of a TCP connection; this listener \
                 takes UDP alone",
            );
        }
    }
    // The relay splices a tcp service's connections; written true on a listener without one, it
    // would be a promise kept for nothing.
    if let Some((off, p, _)) = sockmap_at.filter(|_| sockmap) {
        if !protocols.contains(&Protocol::Tcp) {
            d.error(
                off,
                &p,
                "sockmap splices the connections of tcp services; this listener serves no tcp",
            );
        }
    }
    Some(Listener {
        name: name?,
        address: address?,
        protocols,
        tls,
        // Set from the config's limits once the files are merged.
        max_body_bytes: DEFAULT_MAX_BODY_BYTES,
        max_streamed_body_bytes: DEFAULT_MAX_STREAMED_BODY_BYTES,
        max_chunks: 0,
        max_http2_streams: 0,
        http2_stream_reset_burst: 0,
        http2_stream_reset_rate: 0,
        max_header_bytes: DEFAULT_MAX_HEADER_BYTES,
        redirect_https: 0,
        proxy_protocol,
        socks,
        sockmap,
        access,
        disabled,
        auto_generated: false,
    })
}

/// Decodes one `hosts[]` entry (I225, fit `3dca5f0a`).
fn host_entry(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Host> {
    let mut o = d.object(n, path)?;
    let name = o
        .require(d, "name")
        .and_then(|v| d.string(v, &o.at("name")));
    let listeners = o
        .take("listeners")
        .map(|v| {
            d.strings(v, &o.at("listeners"))
                .into_iter()
                .map(|(_, s)| s)
                .collect()
        })
        .unwrap_or_default();
    let note = o
        .take("note")
        .and_then(|v| d.string(v, &o.at("note")))
        .unwrap_or_default();
    o.finish(d, HOST_FIELDS, &[]);
    Some(Host {
        name: name?,
        listeners,
        note,
    })
}

/// Validates top-level `hosts` entries: valid host pattern, case-insensitive uniqueness, and
/// existing listener names (I225, fit `3dca5f0a`).
fn check_hosts(ds: &mut [Decoder<'_>], hosts: &[At<Host>], listeners: &[&str]) {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for h in hosts {
        let name =
            h.v.name
                .strip_prefix("**.")
                .map_or(h.v.name.as_str(), |rest| rest);
        let check_target = if h.v.name.starts_with("**.") {
            format!("*.{name}")
        } else {
            h.v.name.clone()
        };
        let key = h.v.name.to_ascii_lowercase();
        let name_path = crate::error::join_field(&h.path, "name");
        if let Err(msg) = check_host(&check_target) {
            if let Some(d) = ds.get_mut(h.file) {
                d.error(h.anchor(&name_path), &name_path, msg);
            }
        } else if !seen.insert(key) {
            if let Some(d) = ds.get_mut(h.file) {
                d.error(
                    h.anchor(&name_path),
                    &name_path,
                    format!("another host is already named {:?}", h.v.name),
                );
            }
        }
        for (i, l) in h.v.listeners.iter().enumerate() {
            if !listeners.contains(&l.as_str()) {
                let p = format!("{}.listeners[{i}]", h.path);
                if let Some(d) = ds.get_mut(h.file) {
                    d.error(
                        h.anchor(&p),
                        &p,
                        format!("there is no listener named {l:?}"),
                    );
                }
            }
        }
    }
}

/// A forward proxy's rules, a listener's `socks` or the `forward_proxy` handler's params, as
/// fit's `config.ForwardProxy` and its `checkForwardProxy` (I55).
fn forward_proxy(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<ForwardProxy> {
    let mut o = d.object(n, path)?;
    let clients = o.require(d, "clients").map(|v| {
        let p = o.at("clients");
        let given = d.strings(v, &p);
        if given.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &p, "at least one address is needed");
        }
        let mut nets = Vec::new();
        for (i, (off, s)) in given.into_iter().enumerate() {
            match Network::parse(&s) {
                Some(net) => nets.push(net),
                None => d.error(
                    off,
                    &crate::error::join_index(&p, i),
                    format!("{s:?} is not an IP address or CIDR range"),
                ),
            }
        }
        nets
    });
    let dests = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str| {
        let mut out = Vec::new();
        let Some(v) = o.take(key) else {
            return out;
        };
        let p = o.at(key);
        for (i, (off, s)) in d.strings(v, &p).into_iter().enumerate() {
            match destination(&s) {
                Some(dest) => out.push(dest),
                None => d.error(
                    off,
                    &crate::error::join_index(&p, i),
                    format!("{s:?} is not a host name, an IP address or a CIDR range"),
                ),
            }
        }
        out
    };
    let allow = dests(d, &mut o, "allow");
    let deny = dests(d, &mut o, "deny");
    let ports = o.take("ports").map_or_else(Vec::new, |v| {
        d.array(v, &o.at("ports"), |d, item, at| {
            let n = d.int(item, at, i64::MIN, i64::MAX)?;
            match u16::try_from(n) {
                Ok(port) if port > 0 => Some(port),
                _ => {
                    d.error(item.off, at, format!("{n} is not a port"));
                    None
                }
            }
        })
    });
    let timeout = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, default: Duration| {
        o.take(key)
            .and_then(|v| d.duration(v, &o.at(key)))
            .filter(|t| !t.is_zero())
            .unwrap_or(default)
    };
    let connect_timeout = timeout(
        d,
        &mut o,
        "connect_timeout",
        DEFAULT_FORWARD_CONNECT_TIMEOUT,
    );
    let idle_timeout = timeout(d, &mut o, "idle_timeout", DEFAULT_FORWARD_IDLE_TIMEOUT);
    o.finish(d, FORWARD_PROXY_FIELDS, &[]);
    Some(ForwardProxy {
        clients: clients?,
        allow,
        deny,
        ports,
        connect_timeout,
        idle_timeout,
    })
}

/// A destination of `allow` or `deny`, as fit's `checkForwardProxy` takes it and `dests.add`
/// reads it: an IP address or CIDR range, a host name, or a name under `*.`.
fn destination(s: &str) -> Option<Destination> {
    if let Some(net) = Network::parse(s) {
        return Some(Destination::Network(net));
    }
    // A host as fit's checkHost takes it, but no IP address (a bracketed one) and no `**.`.
    if s.starts_with("**.")
        || s.trim_matches(['[', ']']).parse::<IpAddr>().is_ok()
        || check_host(s).is_err()
    {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    Some(match lower.strip_prefix('*') {
        Some(rest) => Destination::Suffix(rest.to_owned()),
        None => Destination::Name(lower),
    })
}

/// A listener's `proxy_protocol`, as fit's `config.ProxyProtocol` and its checks.
fn listener_proxy_protocol(
    d: &mut Decoder<'_>,
    n: &Node,
    path: &str,
) -> Option<ListenerProxyProtocol> {
    let mut o = d.object(n, path)?;
    let trusted = o.require(d, "trusted").map(|v| {
        let p = o.at("trusted");
        let mut nets = Vec::new();
        let given = d.strings(v, &p);
        if given.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &p, "at least one address is needed");
        }
        for (i, (off, s)) in given.into_iter().enumerate() {
            match Network::parse(&s) {
                Some(net) => nets.push(net),
                None => d.error(
                    off,
                    &crate::error::join_index(&p, i),
                    format!("{s:?} is not an IP address or CIDR range"),
                ),
            }
        }
        nets
    });
    o.finish(d, LISTENER_PROXY_PROTOCOL_FIELDS, &[]);
    Some(ListenerProxyProtocol { trusted: trusted? })
}

/// `admin`, as fit's `config.Admin` and its `checkAdminAddress`.
fn admin(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Admin> {
    let mut o = d.object(n, path)?;
    let mut a = Admin::default();
    let mut address_off = None;
    if let Some(v) = o.take("address") {
        let p = o.at("address");
        d.address_at(&p, v.off);
        if let Some(s) = d.string(v, &p).filter(|s| !s.is_empty()) {
            if let Some(path) = s.strip_prefix("unix/") {
                if path.is_empty() {
                    d.error(v.off, &p, format!("{s:?} has no path after \"unix/\""));
                }
            } else if let Err(msg) = check_address(&s) {
                d.error(v.off, &p, msg);
            } else {
                address_off = Some(v.off);
            }
            a.address = s;
        }
    }
    for (key, slot) in [
        ("cert_file", &mut a.cert_file),
        ("key_file", &mut a.key_file),
        ("client_ca_file", &mut a.client_ca_file),
    ] {
        if let Some(v) = o.take(key) {
            *slot = d.string(v, &o.at(key)).filter(|s| !s.is_empty());
        }
    }
    if let Some(v) = o.take("token_file") {
        a.token_file = d.string(v, &o.at("token_file")).filter(|s| !s.is_empty());
    }
    // fit's ints, at least 0; 0 is the default.
    fn count(o: &mut Obj<'_>, d: &mut Decoder<'_>, key: &str, slot: &mut usize) {
        if let Some(v) = o.take(key) {
            if let Some(n) = d
                .int(v, &o.at(key), 0, i64::MAX)
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n != 0)
            {
                *slot = n;
            }
        }
    }
    count(&mut o, d, "history", &mut a.history);
    count(&mut o, d, "max_config_bytes", &mut a.max_config_bytes);
    count(&mut o, d, "max_conns", &mut a.max_conns);
    let mut ok = true;
    a.disable_dashboard = flag(d, &mut o, "disable_dashboard", &mut ok);
    if let Some(v) = o.take("access") {
        let p = o.at("access");
        a.access = access(d, v, &p);
        // fit's message (config/validate.go).
        if a.access.is_some() && a.address.starts_with("unix/") {
            d.error(
                v.off,
                &p,
                "the Admin API listens on a Unix socket, whose peers have no address to check: \
                 leave access out",
            );
        }
    }
    if let Some(v) = o.take("console") {
        a.console = console(d, v, &o.at("console"));
    }
    if let Some(v) = o.take("store") {
        a.store = store(d, v, &o.at("store"));
    }
    // I130: fit's node ID, admin.cluster and admin.cluster_member (config/cluster.go).
    if let Some(v) = o.take("node_id") {
        let p = o.at("node_id");
        if let Some(s) = d.string(v, &p).filter(|s| !s.is_empty()) {
            if !crate::cluster::valid_node_id(&s) {
                d.error(
                    v.off,
                    &p,
                    format!(
                        "{s:?} is not a node ID: 1 to 64 letters, digits, '.', '_' and '-', \
                         starting with a letter or digit"
                    ),
                );
            }
            a.node_id = Some(s);
        }
    }
    if let Some(v) = o.take("cluster") {
        let p = o.at("cluster");
        if let Some((c, offs)) = crate::cluster::cluster(d, v, &p) {
            crate::cluster::check_cluster(d, &c, a.console.as_ref(), v.off, &offs, &p);
            a.cluster = Some(c);
        }
    }
    if let Some(v) = o.take("cluster_member") {
        a.cluster_member = crate::cluster::cluster_member(d, v, &o.at("cluster_member"));
    }
    // I160: fit's admin.assistant (config/assistant.go), beside the console it lives in.
    if let Some(v) = o.take("assistant") {
        a.assistant = crate::assistant::assistant(d, v, &o.at("assistant"), a.console.as_ref());
    }
    // I224: fit's admin.tunnel (config/admin_tunnel.go, I254).
    if let Some(v) = o.take("tunnel") {
        let p = o.at("tunnel");
        a.tunnel = admin_tunnel(d, v, &p, &a);
    }
    // fit's checkAdminAddress (I92): off loopback, a token and TLS, so that the token, which is
    // all it takes to change what akit serves, never crosses a network in the clear.
    let tls_files = a.cert_file.is_some() || a.key_file.is_some() || a.client_ca_file.is_some();
    if a.address.starts_with("unix/") {
        if tls_files {
            d.error(
                n.off,
                path,
                "a Unix socket is not served over TLS: leave cert_file, key_file and \
                 client_ca_file out",
            );
        }
    } else if let Some(off) = address_off.filter(|_| !loopback_host(&a.address)) {
        let missing: Vec<&str> = [
            ("token_file", a.token_file.is_some()),
            ("cert_file", a.cert_file.is_some()),
            ("key_file", a.key_file.is_some()),
        ]
        .into_iter()
        .filter(|(_, set)| !set)
        .map(|(name, _)| name)
        .collect();
        if !missing.is_empty() {
            d.error(
                off,
                &crate::error::join_field(path, "address"),
                format!(
                    "{:?} is not a loopback address: the Admin API can change everything akit \
                     serves, so listen on localhost, 127.0.0.1, [::1] or a Unix socket, or set \
                     {}: off loopback it needs a token (token_file) and TLS (cert_file and \
                     key_file), so that the token is not sent in the clear",
                    a.address,
                    list_of(&missing)
                ),
            );
        }
    }
    if a.cert_file.is_some() != a.key_file.is_some() {
        d.error(n.off, path, "cert_file and key_file go together");
    }
    if a.client_ca_file.is_some() && a.cert_file.is_none() {
        d.error(
            n.off,
            &crate::error::join_field(path, "client_ca_file"),
            "client certificates are asked for over TLS: set cert_file and key_file too",
        );
    }
    o.finish(d, ADMIN_FIELDS, ADMIN_FIT_ONLY);
    Some(a)
}

/// `admin.tunnel`, as fit's `checkAdminTunnel` (I224, fit I254).
fn admin_tunnel(d: &mut Decoder<'_>, n: &Node, path: &str, a: &Admin) -> Option<AdminTunnel> {
    let mut o = d.object(n, path)?;
    let mut t = AdminTunnel::default();
    let mut ok = true;
    t.enabled = flag(d, &mut o, "enabled", &mut ok);
    if let Some(v) = o.take("address") {
        let p = o.at("address");
        d.address_at(&p, v.off);
        if let Some(s) = d.string(v, &p) {
            if !s.is_empty() {
                if let Err(msg) = check_address(&s) {
                    d.error(v.off, &p, msg);
                }
            }
            t.address = s;
        }
    }
    if t.enabled && t.address.is_empty() {
        d.error(
            n.off,
            &o.at("address"),
            "the tunnel's address is needed while it is enabled, as \":8443\"",
        );
    }
    for (key, slot) in [
        ("cert", &mut t.cert),
        ("cert_file", &mut t.cert_file),
        ("key_file", &mut t.key_file),
        ("client_ca_file", &mut t.client_ca_file),
    ] {
        if let Some(v) = o.take(key) {
            if let Some(s) = d.string(v, &o.at(key)) {
                *slot = s;
            }
        }
    }
    if let Some(v) = o.take("max_conns") {
        if let Some(m) = d.int(v, &o.at("max_conns"), 0, 1024) {
            t.max_conns = usize::try_from(m).unwrap_or(0);
        }
    }
    match t.cert_mode() {
        ADMIN_TUNNEL_CERT_ADMIN => {
            if t.enabled && (a.cert_file.is_none() || a.key_file.is_none()) {
                d.error(
                    n.off,
                    &o.at("cert"),
                    "cert \"admin\" serves admin.cert_file and key_file, which are not set: set \
                     them, or choose cert \"own\" or \"self\"",
                );
            }
        }
        ADMIN_TUNNEL_CERT_OWN => {
            if t.cert_file.is_empty() != t.key_file.is_empty() {
                d.error(n.off, path, "cert_file and key_file go together");
            } else if t.enabled && t.cert_file.is_empty() {
                d.error(
                    n.off,
                    &o.at("cert_file"),
                    "cert \"own\" needs cert_file and key_file",
                );
            }
        }
        ADMIN_TUNNEL_CERT_SELF => {}
        other => {
            d.error(
                n.off,
                &o.at("cert"),
                format!("{other:?} is not a certificate source: admin, own and self"),
            );
        }
    }
    if t.enabled && !a.address.starts_with("unix/") && !loopback_host(&a.address) {
        d.error(
            n.off,
            &o.at("enabled"),
            format!(
                "the tunnel forwards to the Admin API on this host: keep admin.address on a \
                 loopback address or a Unix socket, not {:?}",
                a.address
            ),
        );
    }
    o.finish(d, ADMIN_TUNNEL_FIELDS, &[]);
    Some(t)
}

/// `admin.store`, as fit's `config.Store` and its `checkStore` (I93): a path, and one way to the
/// password, only one.
fn store(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Store> {
    let mut o = d.object(n, path)?;
    let path_value = o.require(d, "path").and_then(|v| {
        let p = o.at("path");
        let s = d.string(v, &p)?;
        if s.is_empty() {
            d.error(v.off, &p, "the path is empty");
        }
        Some(s)
    });
    let mut take = |key: &str| {
        o.take(key)
            .and_then(|v| d.string(v, &o.at(key)))
            .filter(|s| !s.is_empty())
    };
    let st = Store {
        path: path_value.unwrap_or_default(),
        password: take("password"),
        password_file: take("password_file"),
        password_env: take("password_env"),
    };
    let ways = [&st.password, &st.password_file, &st.password_env]
        .iter()
        .filter(|w| w.is_some())
        .count();
    if ways != 1 {
        d.error(
            n.off,
            path,
            "set exactly one of password, password_file and password_env",
        );
    }
    o.finish(d, STORE_FIELDS, &[]);
    Some(st)
}

/// `names` as English lists them: "a", "a and b", "a, b and c" (fit's `listOf`).
fn list_of(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `admin.console`, as fit's `config.Console` and its `checkConsole` (I89).
pub(crate) fn console(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Console> {
    let mut o = d.object(n, path)?;
    let mut c = Console::default();
    let mut address_off = None;
    if let Some(v) = o.take("address") {
        let p = o.at("address");
        d.address_at(&p, v.off);
        if let Some(s) = d.string(v, &p).filter(|s| !s.is_empty()) {
            match check_address(&s) {
                Err(msg) => d.error(v.off, &p, msg),
                Ok(()) => address_off = Some(v.off),
            }
            c.address = s;
        }
    }
    for (key, slot) in [
        ("cert_file", &mut c.cert_file),
        ("key_file", &mut c.key_file),
    ] {
        if let Some(v) = o.take(key) {
            *slot = d.string(v, &o.at(key)).filter(|s| !s.is_empty());
        }
    }
    if c.cert_file.is_some() != c.key_file.is_some() {
        d.error(n.off, path, "cert_file and key_file go together");
    }
    if c.cert_file.is_none() || c.key_file.is_none() {
        // The default address is a loopback one; one written is checked here.
        if let Some(off) = address_off.filter(|_| !loopback_host(&c.address)) {
            d.error(
                off,
                &crate::error::join_field(path, "address"),
                format!(
                    "{:?} is not a loopback address: set cert_file and key_file, so that \
                     passwords are not sent in the clear",
                    c.address
                ),
            );
        }
    }
    if let Some(v) = o.require(d, "users") {
        let p = o.at("users");
        if let crate::json::Kind::Array(items) = &v.kind {
            if items.is_empty() {
                d.error(v.off, &p, "list at least one user");
            }
            for (i, item) in items.iter().enumerate() {
                let at = crate::error::join_index(&p, i);
                let Some(u) = console_user(d, item, &at) else {
                    continue;
                };
                if !u.username.is_empty() && c.users.iter().any(|o| o.username == u.username) {
                    d.error(
                        item.off,
                        &crate::error::join_field(&at, "username"),
                        format!("{:?} is listed twice", u.username),
                    );
                }
                c.users.push(u);
            }
        } else {
            d.error(
                v.off,
                &p,
                format!("expected an array, got {}", v.kind.name()),
            );
        }
    }
    for (key, slot) in [
        ("session_timeout", &mut c.session_timeout),
        ("session_lifetime", &mut c.session_lifetime),
    ] {
        if let Some(v) = o.take(key) {
            if let Some(t) = d.duration(v, &o.at(key)).filter(|t| !t.is_zero()) {
                *slot = t;
            }
        }
    }
    // fit's ints, at least 0; 0 is the default.
    for (key, slot) in [
        ("max_sessions", &mut c.max_sessions),
        ("max_conns", &mut c.max_conns),
    ] {
        if let Some(v) = o.take(key) {
            if let Some(n) = d
                .int(v, &o.at(key), 0, i64::MAX)
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n != 0)
            {
                *slot = n;
            }
        }
    }
    if let Some(v) = o.take("access") {
        c.access = access(d, v, &o.at("access"));
    }
    o.finish(d, CONSOLE_FIELDS, CONSOLE_FIT_ONLY);
    Some(c)
}

/// A user of `admin.console.users`, with fit's checks: a name, and a bcrypt hash.
fn console_user(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<ConsoleUser> {
    let mut o = d.object(n, path)?;
    let username = o.require(d, "username").and_then(|v| {
        let p = o.at("username");
        let s = d.string(v, &p)?;
        if s.is_empty() {
            d.error(v.off, &p, "the user name is empty");
        }
        Some(s)
    });
    let password_hash = o.require(d, "password_hash").and_then(|v| {
        let p = o.at("password_hash");
        let s = d.string(v, &p)?;
        if !s.starts_with("$2") {
            d.error(
                v.off,
                &p,
                "not a bcrypt hash: make one with akit hash-password",
            );
        }
        Some(s)
    });
    o.finish(d, CONSOLE_USER_FIELDS, &[]);
    Some(ConsoleUser {
        username: username?,
        password_hash: password_hash?,
    })
}

/// Whether `address`'s host (it is a host and port, [`check_address`]) is `localhost` or a
/// loopback address, as fit's `isLoopback`.
fn loopback_host(address: &str) -> bool {
    let host = address
        .rsplit_once(':')
        .map_or(address, |(h, _)| h)
        .trim_start_matches('[')
        .trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|ip| unmap(ip).is_loopback())
}

fn limits(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Limits> {
    let mut o = d.object(n, path)?;
    let mut l = Limits::default();
    let mut body_set = false;
    let mut streamed_set = false;
    if let Some(v) = o.take("max_body_bytes") {
        // fit's int64, at least 0; 0 is the default.
        match d.int(v, &o.at("max_body_bytes"), 0, i64::MAX) {
            Some(0) | None => {}
            Some(b) => {
                l.max_body_bytes = u64::try_from(b).unwrap_or(DEFAULT_MAX_BODY_BYTES);
                body_set = true;
            }
        }
    }
    if let Some(v) = o.take("max_streamed_body_bytes") {
        match d.int(v, &o.at("max_streamed_body_bytes"), 0, i64::MAX) {
            Some(0) | None => {}
            Some(b) => {
                l.max_streamed_body_bytes =
                    u64::try_from(b).unwrap_or(DEFAULT_MAX_STREAMED_BODY_BYTES);
                streamed_set = true;
            }
        }
    }
    // fit's backward-compatibility rule: a config that wrote max_body_bytes alone keeps it for
    // streamed bodies too, so one that lowered it to bound uploads still does.
    if !streamed_set && body_set {
        l.max_streamed_body_bytes = l.max_body_bytes;
    }
    if let Some(v) = o.take("max_chunks") {
        if let Some(n) = d
            .int(v, &o.at("max_chunks"), 0, i64::MAX)
            .and_then(|n| usize::try_from(n).ok())
        {
            l.max_chunks = n;
        }
    }
    if let Some(v) = o.take("max_http2_streams") {
        if let Some(n) = d
            .int(v, &o.at("max_http2_streams"), 0, i64::from(u32::MAX))
            .and_then(|n| u32::try_from(n).ok())
        {
            l.max_http2_streams = n;
        }
    }
    for (key, slot) in [
        ("http2_stream_reset_burst", &mut l.http2_stream_reset_burst),
        ("http2_stream_reset_rate", &mut l.http2_stream_reset_rate),
    ] {
        if let Some(v) = o.take(key) {
            if let Some(n) = d
                .int(v, &o.at(key), i64::from(i32::MIN), i64::from(i32::MAX))
                .and_then(|n| i32::try_from(n).ok())
            {
                *slot = n;
            }
        }
    }
    if let Some(v) = o.take("write_stall_timeout") {
        let p = o.at("write_stall_timeout");
        if let Some(t) = d.duration(v, &p).filter(|t| !t.is_zero()) {
            l.write_stall_timeout = t;
        }
    }
    // fit's ints, at least 0; 0 is the default.
    for (key, slot) in [
        ("max_header_bytes", &mut l.max_header_bytes),
        ("max_conns", &mut l.max_conns),
        ("max_write_queue_bytes", &mut l.max_write_queue_bytes),
    ] {
        if let Some(v) = o.take(key) {
            if let Some(n) = d
                .int(v, &o.at(key), 0, i64::MAX)
                .and_then(|n| u64::try_from(n).ok())
                .filter(|n| *n != 0)
            {
                *slot = n;
            }
        }
    }
    if let Some(v) = o.take("max_pending_bytes") {
        // 0 is the default, as fit's.
        match d.memory(v, &o.at("max_pending_bytes")) {
            Some(Memory::Bytes(0)) | None => {}
            Some(m) => l.max_pending_bytes = m,
        }
    }
    o.finish(d, LIMITS_FIELDS, LIMITS_FIT_ONLY);
    Some(l)
}

/// Top-level `cache` defaults, as fit's `config.Cache`.
fn cache_defaults(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<CacheDefaults> {
    let mut o = d.object(n, path)?;
    let mut c = CacheDefaults::default();
    let mut ok = true;
    if let Some(v) = o.take("max_size") {
        match d.int(v, &o.at("max_size"), 0, i64::MAX) {
            Some(0) => {}
            Some(n) => c.max_size = u64::try_from(n).ok(),
            None => ok = false,
        }
    }
    if let Some(v) = o.take("default_ttl") {
        match d.duration(v, &o.at("default_ttl")) {
            Some(t) => c.default_ttl = Some(t).filter(|t| !t.is_zero()),
            None => ok = false,
        }
    }
    if let Some(v) = o.take("lru") {
        match &v.kind {
            crate::json::Kind::Bool(b) => c.lru = *b,
            other => {
                d.error(
                    v.off,
                    &o.at("lru"),
                    format!("expected a boolean, got {}", other.name()),
                );
                ok = false;
            }
        }
    }
    o.finish(d, CACHE_DEFAULTS_FIELDS, &[]);
    ok.then_some(c)
}

/// `engine`, as fit's `config.Engine`: each field at least 0, `event_loops` at most
/// [`MAX_EVENT_LOOPS`] and `read_buffer_size` at most [`MAX_READ_BUFFER_SIZE`], as fit's schema
/// bounds them; 0 keeps the default.
fn engine(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Engine> {
    let mut o = d.object(n, path)?;
    let mut e = Engine::default();
    let mut ok = true;
    for (key, max, slot) in [
        ("event_loops", MAX_EVENT_LOOPS, &mut e.event_loops),
        ("workers", usize::MAX, &mut e.workers),
        ("min_workers", usize::MAX, &mut e.min_workers),
        ("task_queue", usize::MAX, &mut e.task_queue),
        (
            "read_buffer_size",
            MAX_READ_BUFFER_SIZE,
            &mut e.read_buffer_size,
        ),
        ("write_watermark", usize::MAX, &mut e.write_watermark),
        ("backlog", usize::MAX, &mut e.backlog),
    ] {
        let Some(v) = o.take(key) else { continue };
        let max = i64::try_from(max).unwrap_or(i64::MAX);
        match d
            .int(v, &o.at(key), 0, max)
            .and_then(|n| usize::try_from(n).ok())
        {
            Some(n) => *slot = n,
            None => ok = false,
        }
    }
    e.kernel_tls_offload = flag(d, &mut o, "kernel_tls_offload", &mut ok);
    // Decision 092: akit's own field.
    if let Some(v) = o.take("scheduling") {
        let at = o.at("scheduling");
        match d.string(v, &at).as_deref() {
            Some("work_stealing") => e.scheduling = Some(Scheduling::WorkStealing),
            Some("event_loops") => e.scheduling = Some(Scheduling::EventLoops),
            Some(other) => {
                d.error(
                    v.off,
                    &at,
                    format!("{other:?} is not work_stealing or event_loops"),
                );
                ok = false;
            }
            None => ok = false,
        }
    }
    let known: Vec<&str> = ENGINE_FIELDS
        .iter()
        .chain(ENGINE_AKIT_ONLY)
        .copied()
        .collect();
    o.finish(d, &known, ENGINE_FIT_ONLY);
    ok.then_some(e)
}

fn tls(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Tls> {
    let mut o = d.object(n, path)?;
    let certificates = o
        .take("certificates")
        .map(|v| d.array(v, &o.at("certificates"), certificate))
        .unwrap_or_default();
    let client_auth = o
        .take("client_auth")
        .and_then(|v| client_auth(d, v, &o.at("client_auth")));
    let max_version = match o.take("max_version") {
        Some(v) => tls_version(d, v, &o.at("max_version")),
        None => TlsVersion::Tls13,
    };
    let acme = o
        .take("acme")
        .map(|v| {
            d.strings(v, &o.at("acme"))
                .into_iter()
                .map(|(_, s)| s)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut ok = true;
    let on_demand = flag(d, &mut o, "on_demand", &mut ok);
    let kernel_tls_offload = match o.take("kernel_tls_offload").map(|v| (v.off, &v.kind)) {
        None => None,
        Some((_, crate::json::Kind::Bool(b))) => Some(*b),
        Some((off, other)) => {
            d.error(
                off,
                &o.at("kernel_tls_offload"),
                format!("expected a boolean, got {}", other.name()),
            );
            None
        }
    };
    // One with no certificates, no names and no on_demand gets its routes' host names
    // (auto_https), or is refused once the routes are read (`served_listeners`).
    o.finish(d, TLS_FIELDS, TLS_FIT_ONLY);
    Some(Tls {
        certificates,
        client_auth,
        max_version,
        acme,
        on_demand,
        kernel_tls_offload,
    })
}

pub(crate) fn certificate(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Certificate> {
    let mut o = d.object(n, path)?;
    let cert_file = o
        .require(d, "cert_file")
        .and_then(|v| d.string(v, &o.at("cert_file")));
    let key_file = o
        .require(d, "key_file")
        .and_then(|v| d.string(v, &o.at("key_file")));
    let mut ok = true;
    let disabled = flag(d, &mut o, "disabled", &mut ok);
    o.finish(d, CERTIFICATE_FIELDS, &[]);
    Some(Certificate {
        cert_file: cert_file?,
        key_file: key_file?,
        disabled,
    })
}

fn client_auth(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<ClientAuth> {
    let mut o = d.object(n, path)?;
    let ca_files = o.require(d, "ca_files").map(|v| {
        let p = o.at("ca_files");
        let files: Vec<String> = d.strings(v, &p).into_iter().map(|(_, s)| s).collect();
        if files.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &p, "at least one file is needed");
        }
        files
    });
    let mode = match o.take("mode") {
        Some(v) => match d.string(v, &o.at("mode")).as_deref() {
            Some("require") | None => ClientAuthMode::Require,
            Some("verify_if_given") => ClientAuthMode::VerifyIfGiven,
            Some(other) => {
                d.error(
                    v.off,
                    &o.at("mode"),
                    format!("{other:?} is not one of \"require\", \"verify_if_given\""),
                );
                ClientAuthMode::Require
            }
        },
        None => ClientAuthMode::Require,
    };
    o.finish(d, CLIENT_AUTH_FIELDS, &[]);
    Some(ClientAuth {
        ca_files: ca_files?,
        mode,
    })
}

/// `max_version`: "1.2" or "1.3", quoted or bare, as fit takes it.
fn tls_version(d: &mut Decoder<'_>, n: &Node, path: &str) -> TlsVersion {
    use crate::json::Kind;
    let raw = match &n.kind {
        Kind::Str(s) | Kind::Number(s) => s.as_str(),
        _ => {
            d.error(
                n.off,
                path,
                format!("expected a string, got {}", n.kind.name()),
            );
            return TlsVersion::Tls13;
        }
    };
    match raw {
        "1.3" => TlsVersion::Tls13,
        // TLS 1.2 alone over TCP (akio's `tls12_only`, ADR-121); QUIC stays TLS 1.3.
        "1.2" => TlsVersion::Tls12,
        other => {
            d.error(
                n.off,
                path,
                format!("{other:?} is not one of \"1.2\", \"1.3\""),
            );
            TlsVersion::Tls13
        }
    }
}

fn route(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Route> {
    let mut o = d.object(n, path)?;
    let name = o.take("name").and_then(|v| d.string(v, &o.at("name")));
    let listeners = o
        .take("listeners")
        .map(|v| {
            d.strings(v, &o.at("listeners"))
                .into_iter()
                .map(|(_, s)| s)
                .collect()
        })
        .unwrap_or_default();
    let priority = match o.take("priority") {
        Some(v) => d.int(v, &o.at("priority"), i64::MIN, i64::MAX).unwrap_or(0),
        None => 0,
    };
    let matcher = o
        .take("match")
        .and_then(|v| route_match(d, v, &o.at("match")));
    let mut middleware: Vec<Handler> = o
        .take("middleware")
        .map(|v| d.array(v, &o.at("middleware"), middleware))
        .unwrap_or_default();
    // A route that lets requests in on credentials has its cache treat every one as authorized.
    let authenticated = middleware.iter().any(|m| {
        matches!(
            m,
            Handler::BasicAuth(_)
                | Handler::ClientCert(_)
                | Handler::ForwardAuth(_)
                | Handler::Jwt(_)
        )
    });
    for m in &mut middleware {
        if let Handler::Cache(c) = m {
            c.authenticated = authenticated;
        }
    }
    let mut handler = o
        .require(d, "handler")
        .and_then(|v| handler(d, v, &o.at("handler")));
    // A webdav handler serves under its route's prefix when it names none (fit's
    // `module.Context.RoutePaths`).
    if let (Some(Handler::WebDav(w)), Some(m)) = (&mut handler, &matcher) {
        w.route_paths.clone_from(&m.path);
    }
    let access = o.take("access").and_then(|v| access(d, v, &o.at("access")));
    o.finish(d, ROUTE_FIELDS, ROUTE_FIT_ONLY);
    Some(Route {
        name,
        listeners,
        priority,
        matcher,
        middleware,
        handler: handler?,
        access,
    })
}

/// An `access` (I85), as fit's `config.Access` and its `check`: each entry of `allow` and `deny`
/// an address or prefix fit's router parses, spaces around it left out; each file's path not
/// empty. The files are read, and their lines checked, when the config is compiled.
pub(crate) fn access(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Access> {
    let mut o = d.object(n, path)?;
    let mut a = Access::default();
    for (key, into) in [("allow", &mut a.allow), ("deny", &mut a.deny)] {
        if let Some(v) = o.take(key) {
            let p = o.at(key);
            for (i, (off, s)) in d.strings(v, &p).into_iter().enumerate() {
                if let Err(e) = akit_router::parse_prefix(s.trim()) {
                    d.error(off, &crate::error::join_index(&p, i), e.to_string());
                }
                into.push(s);
            }
        }
    }
    for (key, into) in [
        ("allow_files", &mut a.allow_files),
        ("deny_files", &mut a.deny_files),
    ] {
        if let Some(v) = o.take(key) {
            let p = o.at(key);
            for (i, (off, s)) in d.strings(v, &p).into_iter().enumerate() {
                if s.trim().is_empty() {
                    d.error(off, &crate::error::join_index(&p, i), "the path is empty");
                }
                into.push(s);
            }
        }
    }
    o.finish(d, ACCESS_FIELDS, &[]);
    Some(a)
}

fn route_match(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Match> {
    let mut o = d.object(n, path)?;
    let mut m = Match::default();
    if let Some(v) = o.take("host") {
        let p = o.at("host");
        for (i, (off, h)) in d.strings(v, &p).into_iter().enumerate() {
            if let Err(msg) = check_host(&h) {
                d.error(off, &crate::error::join_index(&p, i), msg);
            }
            m.host.push(h);
        }
    }
    if let Some(v) = o.take("path") {
        let p = o.at("path");
        for (i, (off, s)) in d.strings(v, &p).into_iter().enumerate() {
            let at = crate::error::join_index(&p, i);
            if !s.starts_with('/') {
                d.error(off, &at, format!("{s:?} does not start with '/'"));
            } else if s.strip_suffix('*').unwrap_or(&s).contains('*') {
                d.error(off, &at, format!("{s:?} has a '*' other than at its end"));
            }
            m.path.push(s);
        }
    }
    // fit's checks are the router's own builders (`config/validate.go`).
    if let Some(v) = o.take("path_regexp") {
        let p = o.at("path_regexp");
        for (i, (off, s)) in d.strings(v, &p).into_iter().enumerate() {
            if let Err(e) = akit_router::Matcher::path_regexp(&[&s]) {
                d.error(off, &crate::error::join_index(&p, i), e.to_string());
            }
            m.path_regexp.push(s);
        }
    }
    if let Some(v) = o.take("method") {
        let p = o.at("method");
        for (i, (off, s)) in d.strings(v, &p).into_iter().enumerate() {
            if !is_token(&s) {
                d.error(
                    off,
                    &crate::error::join_index(&p, i),
                    format!("{s:?} is not a valid method"),
                );
            }
            m.method.push(s);
        }
    }
    if let Some(v) = o.take("header") {
        m.header = string_lists(d, v, &o.at("header"), |name| {
            (!is_token(name)).then(|| format!("{name:?} is not a valid header name"))
        });
    }
    if let Some(v) = o.take("query") {
        m.query = string_lists(d, v, &o.at("query"), |key| {
            key.is_empty()
                .then(|| "the query parameter's name is empty".to_owned())
        });
    }
    if let Some(v) = o.take("remote_ip") {
        let p = o.at("remote_ip");
        for (i, (off, s)) in d.strings(v, &p).into_iter().enumerate() {
            if let Err(e) = akit_router::parse_prefix(&s) {
                d.error(off, &crate::error::join_index(&p, i), e.to_string());
            }
            m.remote_ip.push(s);
        }
    }
    if let Some(v) = o.take("expr") {
        let p = o.at("expr");
        if let Some(s) = d.string(v, &p) {
            if !s.is_empty() {
                if let Err(e) = akit_router::Expr::parse(&s) {
                    d.error(v.off, &p, e.to_string());
                }
            }
            m.expr = s;
        }
    }
    o.finish(d, MATCH_FIELDS, MATCH_FIT_ONLY);
    Some(m)
}

/// An object of string arrays (`map<array<string>>`), in the order written; `check` names what
/// is wrong with a key, reported where its value starts, in the keys' sorted order, as fit
/// reports them.
fn string_lists(
    d: &mut Decoder<'_>,
    n: &Node,
    path: &str,
    check: impl Fn(&str) -> Option<String>,
) -> Vec<(String, Vec<String>)> {
    let crate::json::Kind::Object(members) = &n.kind else {
        // Reports the error.
        let _ = d.object(n, path);
        return Vec::new();
    };
    let mut bad: Vec<(&str, usize, String)> = members
        .iter()
        .filter_map(|m| check(&m.key).map(|msg| (m.key.as_str(), m.value.off, msg)))
        .collect();
    bad.sort_by(|a, b| a.0.cmp(b.0));
    for (key, off, msg) in bad {
        d.error(off, &crate::error::join_key(path, key), msg);
    }
    members
        .iter()
        .map(|m| {
            let values = d
                .strings(&m.value, &crate::error::join_key(path, &m.key))
                .into_iter()
                .map(|(_, s)| s)
                .collect();
            (m.key.clone(), values)
        })
        .collect()
}

fn handler(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Handler> {
    let mut o = d.object(n, path)?;
    let module = o
        .require(d, "module")
        .and_then(|v| d.string(v, &o.at("module")).map(|s| (v.off, s)));
    let params = o.take("params");
    let params_path = o.at("params");
    let module_path = o.at("module");
    o.finish(d, MODULE_FIELDS, &[]);
    let (off, module) = module?;
    match module.as_str() {
        "" => {
            d.error(off, &module_path, "the module name is empty");
            None
        }
        "respond" => respond(d, params, &params_path).map(Handler::Respond),
        "static" => static_files(d, params, off, &params_path).map(Handler::Static),
        "proxy" => proxy(d, params, &params_path, off).map(Handler::Proxy),
        "fastcgi" => crate::fastcgi::fastcgi(d, params, off, &params_path).map(Handler::FastCgi),
        // I216: a directory served over WebDAV.
        "webdav" => crate::webdav::webdav(d, params, off, &params_path).map(Handler::WebDav),
        // I123: the streaming role's HTTP egress.
        "httpflv" => crate::media::httpflv(d, params, &params_path).map(Handler::HttpFlv),
        "hls" => crate::media::hls(d, params, &params_path).map(Handler::Hls),
        // I124: WHIP and WHEP on the streaming role's WebRTC port.
        "stream_whip" => {
            crate::media::stream_rtc(d, params, &params_path, "/whip/").map(Handler::StreamWhip)
        }
        "stream_whep" => {
            crate::media::stream_rtc(d, params, &params_path, "/whep/").map(Handler::StreamWhep)
        }
        // I155: a torrent's file streamed while it downloads.
        "bt_stream" => crate::bittorrent::bt_stream(d, params, &params_path).map(Handler::BtStream),
        // I178: records posted to a sync pipeline's http source.
        "sync_ingest" => {
            crate::sync::sync_ingest(d, params, off, &params_path).map(Handler::SyncIngest)
        }
        // I142: video on demand from a media library.
        "vod" => crate::medialib::vod(d, params, off, &params_path).map(Handler::Vod),
        // I143: tokens signed in batches.
        "media_tokens" => {
            crate::media::media_tokens(d, params, off, &params_path).map(Handler::MediaTokens)
        }
        // I125: the media pages.
        "media_pages" => {
            crate::media::media_pages(d, params, &params_path).map(Handler::MediaPages)
        }
        "forward_proxy" => {
            let Some(n) = params else {
                d.error(
                    off,
                    &crate::error::join_field(&params_path, "clients"),
                    "missing required field",
                );
                return None;
            };
            forward_proxy(d, n, &params_path).map(Handler::ForwardProxy)
        }
        "websockify" => {
            crate::websockify::websockify(d, params, off, &params_path).map(Handler::Websockify)
        }
        "whip" => crate::webrtc::whip_whep(d, params, &params_path).map(Handler::Whip),
        "whep" => crate::webrtc::whip_whep(d, params, &params_path).map(Handler::Whep),
        "webrtc_proxy" => {
            crate::webrtc::webrtc_proxy(d, params, &params_path, off).map(Handler::WebRtcProxy)
        }
        m if FIT_HANDLERS.contains(&m) => {
            d.not_yet(off, &module_path, &format!("the {m:?} handler"));
            None
        }
        // One the model does not know is the registry's to find (I70: `akit build`).
        m => Some(Handler::Module(ModuleRef {
            name: m.to_owned(),
            middleware: false,
            params: params.cloned().map(crate::value::Value::from_node),
        })),
    }
}

/// One of a route's `middleware`: a module reference, as a handler's, naming a middleware module.
fn middleware(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Handler> {
    let mut o = d.object(n, path)?;
    let module = o
        .require(d, "module")
        .and_then(|v| d.string(v, &o.at("module")).map(|s| (v.off, s)));
    let params = o.take("params");
    let params_path = o.at("params");
    let module_path = o.at("module");
    o.finish(d, MODULE_FIELDS, &[]);
    let (off, module) = module?;
    match module.as_str() {
        "" => {
            d.error(off, &module_path, "the module name is empty");
            None
        }
        "rewrite" => rewrite(d, params, off, &params_path).map(Handler::Rewrite),
        "redirect" => redirect(d, params, off, &params_path).map(Handler::Redirect),
        "headers" => headers(d, params, off, &params_path).map(Handler::Headers),
        "rate_limit" => rate_limit(d, params, off, &params_path).map(Handler::RateLimit),
        "concurrency_limit" => {
            concurrency_limit(d, params, off, &params_path).map(Handler::ConcurrencyLimit)
        }
        "body_limit" => body_limit(d, params, off, &params_path).map(Handler::BodyLimit),
        "basic_auth" => basic_auth(d, params, off, &params_path).map(Handler::BasicAuth),
        "client_cert" => client_cert(d, params, &params_path).map(Handler::ClientCert),
        "forward_auth" => forward_auth(d, params, off, &params_path).map(Handler::ForwardAuth),
        "circuit_breaker" => circuit_breaker(d, params, &params_path).map(Handler::CircuitBreaker),
        "compress" => compress(d, params, &params_path).map(Handler::Compress),
        "jwt" => jwt(d, params, off, &params_path).map(Handler::Jwt),
        "cache" => cache(d, params, &params_path).map(Handler::Cache),
        "wasm" => crate::wasm::wasm(d, params, off, &params_path).map(Handler::Wasm),
        m if FIT_MIDDLEWARE.contains(&m) => {
            d.not_yet(off, &module_path, &format!("the {m:?} middleware"));
            None
        }
        // One the model does not know is the registry's to find (I70: `akit build`).
        m => Some(Handler::Module(ModuleRef {
            name: m.to_owned(),
            middleware: true,
            params: params.cloned().map(crate::value::Value::from_node),
        })),
    }
}

/// The `rewrite` middleware's params, checked as fit's `Rewrite.Provision` checks them.
fn rewrite(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, path: &str) -> Option<Rewrite> {
    let mut r = Rewrite::default();
    let mut ok = true;
    let mut at = off;
    if let Some(n) = params {
        let mut o: Obj<'_> = d.object(n, path)?;
        at = o.off;
        if let Some(v) = o.take("strip_prefix") {
            let p = o.at("strip_prefix");
            for (off, s) in d.strings(v, &p) {
                if !s.starts_with('/') {
                    d.error(off, &p, format!("{s:?} does not start with '/'"));
                    ok = false;
                }
                r.strip_prefix.push(s);
            }
        }
        if let Some(v) = o.take("add_prefix") {
            let p = o.at("add_prefix");
            r.add_prefix = d.string(v, &p).unwrap_or_default();
            let a = &r.add_prefix;
            if !a.is_empty() && (!a.starts_with('/') || a.ends_with('/')) {
                d.error(
                    v.off,
                    &p,
                    format!("{a:?} does not start with '/', or ends with one"),
                );
                ok = false;
            }
        }
        let replacement = o.take("replacement");
        if let Some(v) = replacement {
            r.replacement = d.string(v, &o.at("replacement")).unwrap_or_default();
        }
        if let Some(v) = o.take("regexp") {
            let p = o.at("regexp");
            r.regexp = d.string(v, &p).unwrap_or_default();
            if !r.regexp.is_empty() {
                if let Err(e) = akit_router::regexp(r.regexp.as_bytes()) {
                    d.error(v.off, &p, e.to_string());
                    ok = false;
                }
            }
        }
        if r.regexp.is_empty() && !r.replacement.is_empty() {
            let off = replacement.map_or(at, |v| v.off);
            d.error(off, &o.at("replacement"), "a replacement needs a regexp");
            ok = false;
        }
        o.finish(d, REWRITE_FIELDS, &[]);
    }
    if ok && r.strip_prefix.is_empty() && r.regexp.is_empty() && r.add_prefix.is_empty() {
        d.error(at, path, "strip_prefix, regexp or add_prefix is needed");
        ok = false;
    }
    ok.then_some(r)
}

/// The `redirect` middleware's params, checked as fit's `Redirect.Provision` checks them.
fn redirect(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    path: &str,
) -> Option<Redirect> {
    let Some(n) = params else {
        d.error(
            off,
            &crate::error::join_field(path, "to"),
            "missing required field",
        );
        return None;
    };
    let mut o: Obj<'_> = d.object(n, path)?;
    let mut ok = true;
    let to = o
        .require(d, "to")
        .and_then(|v| d.string(v, &o.at("to")).map(|s| (v.off, s)));
    let mut status = 302;
    if let Some(v) = o.take("status") {
        let p = o.at("status");
        match d.int(v, &p, i64::MIN, i64::MAX) {
            Some(0) => {}
            Some(s @ (301 | 302 | 303 | 307 | 308)) => status = u16::try_from(s).unwrap_or(302),
            Some(s) => {
                d.error(
                    v.off,
                    &p,
                    format!("{s} is not a redirect status: use 301, 302, 303, 307 or 308"),
                );
                ok = false;
            }
            None => ok = false,
        }
    }
    let mut regexp = String::new();
    if let Some(v) = o.take("regexp") {
        let p = o.at("regexp");
        regexp = d.string(v, &p).unwrap_or_default();
        if !regexp.is_empty() {
            if let Err(e) = akit_router::regexp(regexp.as_bytes()) {
                d.error(v.off, &p, e.to_string());
                ok = false;
            }
        }
    }
    let to_path = o.at("to");
    o.finish(d, REDIRECT_FIELDS, &[]);
    let (to_off, to) = to?;
    if to.contains(['\r', '\n', '\0']) {
        d.error(to_off, &to_path, "the URL holds a line break or NUL");
        ok = false;
    }
    ok.then_some(Redirect { to, status, regexp })
}

/// The `headers` middleware's params, checked as fit's `Headers.Provision` checks them.
fn headers(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, path: &str) -> Option<Headers> {
    let mut h = Headers::default();
    let mut ok = true;
    let mut at = off;
    if let Some(n) = params {
        let mut o: Obj<'_> = d.object(n, path)?;
        at = o.off;
        if let Some(v) = o.take("request") {
            h.request = header_ops(d, v, &o.at("request"), &mut ok);
        }
        if let Some(v) = o.take("response") {
            h.response = header_ops(d, v, &o.at("response"), &mut ok);
        }
        o.finish(d, HEADERS_FIELDS, &[]);
    }
    if ok && h.request.is_empty() && h.response.is_empty() {
        d.error(at, path, "request or response changes are needed");
        ok = false;
    }
    ok.then_some(h)
}

/// One side's changes of the `headers` middleware; problems are reported at `path`, as fit
/// reports them at `request` or `response`, and clear `ok`.
fn header_ops(d: &mut Decoder<'_>, n: &Node, path: &str, ok: &mut bool) -> HeaderOps {
    let mut ops = HeaderOps::default();
    let Some(mut o) = d.object(n, path) else {
        *ok = false;
        return ops;
    };
    if let Some(v) = o.take("delete") {
        for (off, name) in d.strings(v, &o.at("delete")) {
            let bad = match name.strip_suffix('*') {
                Some(prefix) => (!prefix.is_empty() && !is_token(prefix))
                    .then(|| format!("{name:?} is not a valid header name or prefix")),
                None => (!is_token(&name)).then(|| format!("{name:?} is not a valid header name")),
            };
            if let Some(msg) = bad {
                d.error(off, path, msg);
                *ok = false;
            }
            ops.delete.push(name);
        }
    }
    let check = |d: &mut Decoder<'_>, off: usize, name: &str, value: &str| {
        if !is_token(name) {
            d.error(off, path, format!("{name:?} is not a valid header name"));
            false
        } else if value.contains(['\r', '\n', '\0']) {
            d.error(
                off,
                path,
                format!("the value of {name} holds a line break or NUL"),
            );
            false
        } else {
            true
        }
    };
    if let Some(v) = o.take("set") {
        let mut set = d.string_map(v, &o.at("set"));
        set.sort_by(|a, b| a.1.cmp(&b.1));
        for (off, name, value) in set {
            *ok &= check(d, off, &name, &value);
            ops.set.push((name, value));
        }
    }
    if let Some(v) = o.take("add") {
        let at = o.at("add");
        let mut add = string_lists(d, v, &at, |_| None);
        add.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, values) in add {
            for value in &values {
                // The position of the object: string_lists keeps no positions of its keys.
                *ok &= check(d, v.off, &name, value);
            }
            ops.add.push((name, values));
        }
    }
    o.finish(d, HEADER_OPS_FIELDS, &[]);
    ops
}

/// A limit middleware's params object, or the "missing required field" problem of `required`
/// when there is none.
pub(crate) fn limit_params<'n>(
    d: &mut Decoder<'_>,
    params: Option<&'n Node>,
    off: usize,
    path: &str,
    required: &str,
) -> Option<Obj<'n>> {
    let Some(n) = params else {
        d.error(
            off,
            &crate::error::join_field(path, required),
            "missing required field",
        );
        return None;
    };
    d.object(n, path)
}

/// A refusal's `status`: 0 for `default`, else an error status (400 to 599), as fit's limits
/// check it.
fn error_status(d: &mut Decoder<'_>, o: &mut Obj<'_>, default: u16, ok: &mut bool) -> u16 {
    let Some(v) = o.take("status") else {
        return default;
    };
    match d.int(v, &o.at("status"), i64::MIN, i64::MAX) {
        Some(0) => default,
        Some(s @ 400..=599) => u16::try_from(s).unwrap_or(default),
        Some(s) => {
            d.error(
                v.off,
                &o.at("status"),
                format!("{s} is not an error status"),
            );
            *ok = false;
            default
        }
        None => {
            *ok = false;
            default
        }
    }
}

/// The `rate_limit` middleware's params, checked as fit's `Rate.Provision` checks them.
fn rate_limit(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    path: &str,
) -> Option<RateLimit> {
    let mut o = limit_params(d, params, off, path, "rate")?;
    let mut ok = true;
    let rate = o.require(d, "rate").and_then(|v| {
        let p = o.at("rate");
        let r = d.number(v, &p)?;
        if r < 0.001 {
            d.error(v.off, &p, format!("{r} is below 0.001"));
            return None;
        }
        Some(r)
    });
    let mut burst = 0;
    if let Some(v) = o.take("burst") {
        match d.int(v, &o.at("burst"), 0, i64::MAX) {
            Some(b) => burst = u64::try_from(b).unwrap_or(0),
            None => ok = false,
        }
    }
    let mut key = RateKey::Ip;
    if let Some(v) = o.take("key") {
        let p = o.at("key");
        match d.string(v, &p) {
            Some(k) => match k.as_str() {
                "" | "ip" => {}
                "route" => key = RateKey::Route,
                _ => match k.strip_prefix("header:").filter(|n| is_token(n)) {
                    Some(name) => key = RateKey::Header(name.to_owned()),
                    None => {
                        d.error(v.off, &p, format!("{k:?} is not ip, route or header:Name"));
                        ok = false;
                    }
                },
            },
            None => ok = false,
        }
    }
    let mut trusted_proxies = Vec::new();
    if let Some(v) = o.take("trusted_proxies") {
        let at = o.at("trusted_proxies");
        for (i, (off, s)) in d.strings(v, &at).into_iter().enumerate() {
            match Network::parse(&s) {
                Some(net) => trusted_proxies.push(net),
                None => {
                    ok = false;
                    d.error(
                        off,
                        &crate::error::join_index(&at, i),
                        format!("{s:?} is not an IP address or a CIDR prefix"),
                    );
                }
            }
        }
    }
    let mut ipv6_prefix = 64;
    if let Some(v) = o.take("ipv6_prefix") {
        match d.int(v, &o.at("ipv6_prefix"), 0, 128) {
            Some(0) => {}
            Some(b) => ipv6_prefix = u8::try_from(b).unwrap_or(64),
            None => ok = false,
        }
    }
    let mut max_keys = DEFAULT_RATE_MAX_KEYS;
    if let Some(v) = o.take("max_keys") {
        match d.int(v, &o.at("max_keys"), 0, i64::MAX) {
            Some(0) => {}
            Some(n) => max_keys = u64::try_from(n).unwrap_or(DEFAULT_RATE_MAX_KEYS),
            None => ok = false,
        }
    }
    let status = error_status(d, &mut o, 429, &mut ok);
    o.finish(d, RATE_LIMIT_FIELDS, &[]);
    let rate = rate?;
    if burst == 0 {
        // The rate rounded up, as fit's int(rate + 0.999); a float's cast saturates.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let b = (rate + 0.999) as u64;
        burst = b.max(1);
    }
    ok.then_some(RateLimit {
        rate,
        burst,
        key,
        trusted_proxies,
        ipv6_prefix,
        max_keys,
        status,
    })
}

/// The `concurrency_limit` middleware's params, checked as fit's `Concurrency.Provision` checks
/// them.
fn concurrency_limit(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    path: &str,
) -> Option<ConcurrencyLimit> {
    let mut o = limit_params(d, params, off, path, "max")?;
    let mut ok = true;
    let max = o
        .require(d, "max")
        .and_then(|v| d.int(v, &o.at("max"), 1, i64::MAX))
        .and_then(|m| u64::try_from(m).ok());
    let status = error_status(d, &mut o, 429, &mut ok);
    o.finish(d, CONCURRENCY_LIMIT_FIELDS, &[]);
    let max = max?;
    ok.then_some(ConcurrencyLimit { max, status })
}

/// A list of encodings at `p`, each one of `br`, `zstd` and `gzip`; `once` refuses one listed
/// twice, as fit's `compress` does.
fn encodings(d: &mut Decoder<'_>, v: &Node, p: &str, once: bool) -> Vec<Encoding> {
    let mut list: Vec<Encoding> = Vec::new();
    for (i, (off, name)) in d.strings(v, p).into_iter().enumerate() {
        let at = crate::error::join_index(p, i);
        let e = match name.as_str() {
            "br" => Encoding::Br,
            "zstd" => Encoding::Zstd,
            "gzip" => Encoding::Gzip,
            _ => {
                d.error(
                    off,
                    &at,
                    format!("{name:?} is not one of \"br\", \"zstd\", \"gzip\""),
                );
                continue;
            }
        };
        if once && list.contains(&e) {
            d.error(off, &at, format!("{name:?} is listed twice"));
            continue;
        }
        list.push(e);
    }
    list
}

/// The `cache` middleware's params, checked and worked out as fit's `Cache.Provision` does.
fn cache(d: &mut Decoder<'_>, params: Option<&Node>, path: &str) -> Option<Cache> {
    let mut c = Cache {
        zone: DEFAULT_CACHE_ZONE.to_owned(),
        // Left 0 until `merge` applies top-level `cache` defaults (or `DEFAULT_CACHE_MAX_BYTES`).
        max_bytes: 0,
        max_entry_bytes: 0,
        default_ttl: None,
        disable_lock: false,
        lock_timeout: DEFAULT_CACHE_LOCK_TIMEOUT,
        stale_while_revalidate: None,
        stale_if_error: None,
        disk: None,
        lru: true,
        authenticated: false,
    };
    let mut ok = true;
    if let Some(n) = params {
        let mut o = d.object(n, path)?;
        if let Some(v) = o.take("zone") {
            match d.string(v, &o.at("zone")) {
                Some(z) if !z.is_empty() => c.zone = z,
                Some(_) => {}
                None => ok = false,
            }
        }
        if let Some(m) = size_field(d, &mut o, "max_bytes", "max_size", &mut ok) {
            c.max_bytes = m;
        }
        if let Some((m, _, _)) =
            size_field_at(d, &mut o, "max_entry_bytes", "max_entry_size", &mut ok)
        {
            c.max_entry_bytes = m;
        }
        if let Some(v) = o.take("default_ttl") {
            match d.duration(v, &o.at("default_ttl")) {
                Some(t) => c.default_ttl = Some(t).filter(|t| !t.is_zero()),
                None => ok = false,
            }
        }
        if let Some(v) = o.take("disable_lock") {
            match &v.kind {
                crate::json::Kind::Bool(b) => c.disable_lock = *b,
                other => {
                    d.error(
                        v.off,
                        &o.at("disable_lock"),
                        format!("expected a boolean, got {}", other.name()),
                    );
                    ok = false;
                }
            }
        }
        if let Some(v) = o.take("lock_timeout") {
            match d.duration(v, &o.at("lock_timeout")) {
                Some(t) if !t.is_zero() => c.lock_timeout = t,
                Some(_) => {}
                None => ok = false,
            }
        }
        for (key, slot) in [
            ("stale_while_revalidate", &mut c.stale_while_revalidate),
            ("stale_if_error", &mut c.stale_if_error),
        ] {
            if let Some(v) = o.take(key) {
                match d.duration(v, &o.at(key)) {
                    Some(t) => *slot = Some(t).filter(|t| !t.is_zero()),
                    None => ok = false,
                }
            }
        }
        if let Some(v) = o.take("disk") {
            c.disk = cache_disk(d, v, &o.at("disk"));
            ok &= c.disk.is_some();
        }
        o.finish(d, CACHE_FIELDS, &[]);
    }
    ok.then_some(c)
}

/// The `cache` middleware's `disk` param.
fn cache_disk(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<CacheDisk> {
    let mut o = d.object(n, path)?;
    let mut ok = true;
    let mut c = CacheDisk {
        path: String::new(),
        max_bytes: DEFAULT_CACHE_DISK_MAX_BYTES,
        max_entries: DEFAULT_CACHE_DISK_MAX_ENTRIES,
    };
    match o.require(d, "path") {
        Some(v) => match d.string(v, &o.at("path")) {
            Some(p) if !p.is_empty() => c.path = p,
            Some(_) => {
                d.error(v.off, &o.at("path"), "must not be empty");
                ok = false;
            }
            None => ok = false,
        },
        None => ok = false,
    }
    if let Some(m) = size_field(d, &mut o, "max_bytes", "max_size", &mut ok) {
        c.max_bytes = m;
    }
    if let Some(v) = o.take("max_entries") {
        match d
            .int(v, &o.at("max_entries"), 0, i64::MAX)
            .and_then(|n| u64::try_from(n).ok())
        {
            Some(0) => {}
            Some(n) => c.max_entries = n,
            None => ok = false,
        }
    }
    o.finish(d, CACHE_DISK_FIELDS, &[]);
    ok.then_some(c)
}

/// A size given as `key` or by its old name `old` (not both), at least 0; `None` when left out
/// or 0. Its offset and path, for an error about it, come along.
pub(crate) fn size_field_at(
    d: &mut Decoder<'_>,
    o: &mut Obj<'_>,
    key: &str,
    old: &str,
    ok: &mut bool,
) -> Option<(u64, usize, String)> {
    let old_off = o.key_off(old).unwrap_or(o.off);
    let new = o.take(key).map(|v| (v, o.at(key)));
    let was = o.take(old).map(|v| (v, o.at(old)));
    // At the old name's key, as fit's decoder reports both (config/decode.go).
    if let (Some(_), Some((_, at))) = (&new, &was) {
        d.error(
            old_off,
            at,
            format!("{old:?} is the old name of {key:?}; give only {key:?}"),
        );
        *ok = false;
        return None;
    }
    if let (None, Some((_, at))) = (&new, &was) {
        d.renamed(old_off, at, key);
    }
    let (v, at) = new.or(was)?;
    match d
        .int(v, &at, 0, i64::MAX)
        .and_then(|n| u64::try_from(n).ok())
    {
        Some(0) => None,
        Some(n) => Some((n, v.off, at)),
        None => {
            *ok = false;
            None
        }
    }
}

/// [`size_field_at`] without where.
fn size_field(
    d: &mut Decoder<'_>,
    o: &mut Obj<'_>,
    key: &str,
    old: &str,
    ok: &mut bool,
) -> Option<u64> {
    size_field_at(d, o, key, old, ok).map(|(n, _, _)| n)
}

/// The `compress` middleware's params, checked and its levels worked out as fit's
/// `Compress.Provision` does.
fn compress(d: &mut Decoder<'_>, params: Option<&Node>, path: &str) -> Option<Compress> {
    let mut c = Compress {
        encodings: vec![Encoding::Zstd, Encoding::Gzip, Encoding::Br],
        gzip_level: 1,
        brotli_level: 1,
        zstd_level: 1,
        min_bytes: DEFAULT_COMPRESS_MIN_BYTES,
        max_in_flight: DEFAULT_COMPRESS_MAX_IN_FLIGHT,
    };
    let Some(n) = params else {
        return Some(c);
    };
    let mut o = d.object(n, path)?;
    let mut ok = true;
    if let Some(v) = o.take("encodings") {
        let list = encodings(d, v, &o.at("encodings"), true);
        if !list.is_empty() {
            c.encodings = list;
        }
    }
    // fastest, default and better, as gzip's, brotli's and zstd's levels.
    let mut named = [1, 1, 1];
    if let Some(v) = o.take("level") {
        match d.string(v, &o.at("level")).as_deref() {
            None => ok = false,
            Some("fastest") => {}
            Some("default") => named = [5, 4, 3],
            Some("better") => named = [7, 6, 6],
            Some(other) => {
                d.error(
                    v.off,
                    &o.at("level"),
                    format!("{other:?} is not one of \"fastest\", \"default\", \"better\""),
                );
                ok = false;
            }
        }
    }
    c.gzip_level = compress_level(d, &mut o, "gzip_level", 9, named[0], &mut ok);
    c.brotli_level = compress_level(d, &mut o, "brotli_level", 11, named[1], &mut ok);
    c.zstd_level = compress_level(d, &mut o, "zstd_level", 22, named[2], &mut ok);
    let new_name = o.has("min_bytes");
    if let Some(off) = o.key_off("min_length") {
        if new_name {
            // fit's message, at the old name's key (config/decode.go).
            d.error(
                off,
                &o.at("min_length"),
                "\"min_length\" is the old name of \"min_bytes\"; give only \"min_bytes\"",
            );
            ok = false;
        } else {
            d.renamed(off, &o.at("min_length"), "min_bytes");
        }
    }
    let min_bytes = positive(d, &mut o, "min_bytes", 0, &mut ok);
    let min_length = positive(d, &mut o, "min_length", 0, &mut ok);
    if let Some(m) = min_bytes.or(min_length) {
        c.min_bytes = m;
    }
    if let Some(m) = positive(d, &mut o, "max_in_flight", 0, &mut ok) {
        c.max_in_flight = m;
    }
    o.finish(d, COMPRESS_FIELDS, &[]);
    ok.then_some(c)
}

/// One of the `compress` middleware's levels by number, 1 to `max`: `named` (the one `level`
/// gives it) when left out or 0.
fn compress_level(
    d: &mut Decoder<'_>,
    o: &mut Obj<'_>,
    key: &str,
    max: i64,
    named: u32,
    ok: &mut bool,
) -> u32 {
    let Some(v) = o.take(key) else {
        return named;
    };
    match d
        .int(v, &o.at(key), 0, max)
        .and_then(|n| u32::try_from(n).ok())
    {
        Some(0) => named,
        Some(n) => n,
        None => {
            *ok = false;
            named
        }
    }
}

/// A count of at least `min`; `None` when left out or 0, for the default.
fn positive(
    d: &mut Decoder<'_>,
    o: &mut Obj<'_>,
    key: &str,
    min: i64,
    ok: &mut bool,
) -> Option<u64> {
    let v = o.take(key)?;
    let n = d
        .int(v, &o.at(key), min, i64::MAX)
        .and_then(|n| u64::try_from(n).ok());
    if n.is_none() {
        *ok = false;
    }
    n.filter(|n| *n != 0)
}

/// The `body_limit` middleware's params.
fn body_limit(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    path: &str,
) -> Option<BodyLimit> {
    let mut o = limit_params(d, params, off, path, "max_bytes")?;
    let max_bytes = o
        .require(d, "max_bytes")
        .and_then(|v| d.int(v, &o.at("max_bytes"), 0, i64::MAX))
        .and_then(|m| u64::try_from(m).ok());
    o.finish(d, BODY_LIMIT_FIELDS, &[]);
    Some(BodyLimit {
        max_bytes: max_bytes?,
    })
}

/// A boolean member of `o`, false when left out.
fn flag(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, ok: &mut bool) -> bool {
    match o.take(key).map(|v| (v.off, &v.kind)) {
        None => false,
        Some((_, crate::json::Kind::Bool(b))) => *b,
        Some((off, other)) => {
            d.error(
                off,
                &o.at(key),
                format!("expected a boolean, got {}", other.name()),
            );
            *ok = false;
            false
        }
    }
}

/// The `basic_auth` middleware's params, checked as fit's `Basic.Provision` checks them.
fn basic_auth(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    path: &str,
) -> Option<BasicAuth> {
    let mut o = limit_params(d, params, off, path, "users")?;
    let mut ok = true;
    let mut realm = DEFAULT_REALM.to_owned();
    if let Some(v) = o.take("realm") {
        let p = o.at("realm");
        match d.string(v, &p) {
            Some(r)
                if r.bytes()
                    .any(|c| c < 0x20 || c == 0x7f || c == b'"' || c == b'\\') =>
            {
                d.error(
                    v.off,
                    &p,
                    format!("{r:?} has a quote, a backslash or a control character"),
                );
                ok = false;
            }
            Some(r) if !r.is_empty() => realm = r,
            Some(_) => {}
            None => ok = false,
        }
    }
    let mut users: Vec<BasicUser> = Vec::new();
    if let Some(v) = o.require(d, "users") {
        let at = o.at("users");
        let list = d.array(v, &at, |d, n, p| basic_user(d, n, p).map(|u| (n.off, u)));
        if list.is_empty() && ok {
            d.error(v.off, &at, "at least one user is needed");
        }
        for (i, (uoff, u)) in list.into_iter().enumerate() {
            if users.iter().any(|x| x.username == u.username) {
                d.error(
                    uoff,
                    &at,
                    format!("user {i}: {:?} is listed twice", u.username),
                );
                ok = false;
            }
            users.push(u);
        }
    } else {
        ok = false;
    }
    let mut user_header = String::new();
    if let Some(v) = o.take("user_header") {
        let p = o.at("user_header");
        match d.string(v, &p) {
            Some(h) if !h.is_empty() && !is_token(&h) => {
                d.error(v.off, &p, format!("{h:?} is not a field name"));
                ok = false;
            }
            Some(h) => user_header = h,
            None => ok = false,
        }
    }
    let forward_authorization = flag(d, &mut o, "forward_authorization", &mut ok);
    o.finish(d, BASIC_AUTH_FIELDS, &[]);
    (ok && !users.is_empty()).then_some(BasicAuth {
        realm,
        users,
        user_header,
        forward_authorization,
    })
}

/// One of `basic_auth`'s `users`.
fn basic_user(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<BasicUser> {
    let mut o = d.object(n, path)?;
    let mut ok = true;
    let username = o.require(d, "username").and_then(|v| {
        let p = o.at("username");
        let u = d.string(v, &p)?;
        if u.is_empty() || u.contains([':', '\0', '\r', '\n']) {
            d.error(
                v.off,
                &p,
                format!(
                    "{u:?} is not a user name: it is empty, or has a colon or a control character"
                ),
            );
            return None;
        }
        Some(u)
    });
    let password_hash = o.require(d, "password_hash").and_then(|v| {
        let p = o.at("password_hash");
        let h = d.string(v, &p)?;
        if let Err(why) = akio_crypto::bcrypt::Hash::parse(&h) {
            d.error(
                v.off,
                &p,
                format!("password_hash is not a bcrypt hash: {why}"),
            );
            return None;
        }
        Some(h)
    });
    o.finish(d, BASIC_USER_FIELDS, &[]);
    ok &= username.is_some() && password_hash.is_some();
    ok.then(|| BasicUser {
        username: username.unwrap_or_default(),
        password_hash: password_hash.unwrap_or_default(),
    })
}

/// The `client_cert` middleware's params.
fn client_cert(d: &mut Decoder<'_>, params: Option<&Node>, path: &str) -> Option<ClientCert> {
    let mut c = ClientCert::default();
    let Some(n) = params else {
        return Some(c);
    };
    let mut o = d.object(n, path)?;
    let mut ok = true;
    c.optional = flag(d, &mut o, "optional", &mut ok);
    if let Some(v) = o.take("subject_header") {
        let p = o.at("subject_header");
        match d.string(v, &p) {
            Some(h) if !h.is_empty() && !is_token(&h) => {
                d.error(v.off, &p, format!("{h:?} is not a field name"));
                ok = false;
            }
            Some(h) => c.subject_header = h,
            None => ok = false,
        }
    }
    o.finish(d, CLIENT_CERT_FIELDS, &[]);
    ok.then_some(c)
}

/// The `forward_auth` middleware's params, checked as fit's `ForwardAuth.Provision` checks them.
fn forward_auth(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    path: &str,
) -> Option<ForwardAuth> {
    let mut o = limit_params(d, params, off, path, "upstream")?;
    let mut ok = true;
    let upstream = match o.require(d, "upstream") {
        Some(v) => {
            let p = o.at("upstream");
            match d.string(v, &p) {
                Some(u) if u.is_empty() => {
                    d.error(v.off, &p, "the upstream's name is empty");
                    None
                }
                u => u,
            }
        }
        None => None,
    };
    ok &= upstream.is_some();
    let mut uri = "/".to_owned();
    if let Some(v) = o.take("uri") {
        let p = o.at("uri");
        match d.string(v, &p) {
            Some(u) if u.is_empty() => {}
            Some(u) if !is_request_path(&u) => {
                d.error(
                    v.off,
                    &p,
                    format!("{u:?} is not a path, with a query or not"),
                );
                ok = false;
            }
            Some(u) => uri = u,
            None => ok = false,
        }
    }
    let names = |d: &mut Decoder<'_>, o: &mut Obj<'_>, field: &str, ok: &mut bool| {
        let mut out = Vec::new();
        if let Some(v) = o.take(field) {
            let at = o.at(field);
            for (i, (off, h)) in d.strings(v, &at).into_iter().enumerate() {
                if is_token(&h) {
                    out.push(h);
                } else {
                    d.error(
                        off,
                        &crate::error::join_index(&at, i),
                        format!("{h:?} is not a field name"),
                    );
                    *ok = false;
                }
            }
        }
        out
    };
    let request_headers = names(d, &mut o, "request_headers", &mut ok);
    let copy_headers = names(d, &mut o, "copy_headers", &mut ok);
    let mut timeout = DEFAULT_FORWARD_AUTH_TIMEOUT;
    if let Some(v) = o.take("timeout") {
        match d.duration(v, &o.at("timeout")) {
            Some(t) if !t.is_zero() => timeout = t,
            Some(_) => {}
            None => ok = false,
        }
    }
    o.finish(d, FORWARD_AUTH_FIELDS, &[]);
    ok.then(|| ForwardAuth {
        upstream: upstream.unwrap_or_default(),
        uri,
        request_headers,
        copy_headers,
        timeout,
    })
}

/// The `jwt` middleware's params, checked as fit's `JWT.Provision` checks them, but for the key
/// files, which the middleware reads.
fn jwt(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, path: &str) -> Option<Jwt> {
    let Some(n) = params else {
        d.error(
            off,
            path,
            "a key is needed: jwks_url, public_key_files or hmac_secret_file",
        );
        return None;
    };
    let mut o = d.object(n, path)?;
    let mut ok = true;
    let string = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, ok: &mut bool| {
        o.take(key).map_or_else(String::new, |v| {
            d.string(v, &o.at(key)).unwrap_or_else(|| {
                *ok = false;
                String::new()
            })
        })
    };
    let url_off = o.take("jwks_url").map_or(n.off, |v| v.off);
    let jwks_url = string(d, &mut o, "jwks_url", &mut ok);
    if !jwks_url.is_empty() && !is_http_url(&jwks_url) {
        d.error(
            url_off,
            &o.at("jwks_url"),
            format!("{jwks_url:?} is not an http or https URL"),
        );
        ok = false;
    }
    let mut jwks_refresh_interval = DEFAULT_JWKS_REFRESH_INTERVAL;
    let new_name = o.has("jwks_refresh_interval");
    let old_off = o.key_off("jwks_refresh").unwrap_or(o.off);
    for key in ["jwks_refresh_interval", "jwks_refresh"] {
        let Some(v) = o.take(key) else { continue };
        if key == "jwks_refresh" && new_name {
            d.error(
                old_off,
                &o.at(key),
                "\"jwks_refresh\" is the old name of \"jwks_refresh_interval\"; give only \"jwks_refresh_interval\"",
            );
            ok = false;
            continue;
        }
        if key == "jwks_refresh" {
            d.renamed(old_off, &o.at(key), "jwks_refresh_interval");
        }
        match d.duration(v, &o.at(key)) {
            Some(t) if !t.is_zero() => jwks_refresh_interval = t,
            Some(_) => {}
            None => ok = false,
        }
    }
    let strings = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str| -> Vec<(usize, String)> {
        o.take(key)
            .map_or_else(Vec::new, |v| d.strings(v, &o.at(key)))
    };
    let public_key_files: Vec<String> = strings(d, &mut o, "public_key_files")
        .into_iter()
        .map(|(_, s)| s)
        .collect();
    let hmac_secret_file = string(d, &mut o, "hmac_secret_file", &mut ok);
    let mut algorithms = Vec::new();
    let at = o.at("algorithms");
    for (i, (aoff, a)) in strings(d, &mut o, "algorithms").into_iter().enumerate() {
        if JWT_ALGORITHMS.contains(&a.as_str()) {
            algorithms.push(a);
        } else {
            let list = JWT_ALGORITHMS
                .iter()
                .map(|a| format!("{a:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            d.error(
                aoff,
                &crate::error::join_index(&at, i),
                format!("{a:?} is not one of {list}"),
            );
            ok = false;
        }
    }
    let issuer = string(d, &mut o, "issuer", &mut ok);
    let audience = strings(d, &mut o, "audience")
        .into_iter()
        .map(|(_, s)| s)
        .collect();
    let mut leeway = Duration::ZERO;
    if let Some(v) = o.take("leeway") {
        match d.duration(v, &o.at("leeway")) {
            Some(t) => leeway = t,
            None => ok = false,
        }
    }
    let mut token_from = TokenFrom::Authorization;
    if let Some(v) = o.take("token_from") {
        let p = o.at("token_from");
        match d.string(v, &p) {
            Some(f) => match parse_token_from(&f) {
                Some(t) => token_from = t,
                None => {
                    d.error(
                        v.off,
                        &p,
                        format!("{f:?} is not header, header:Name, cookie:name or query:name"),
                    );
                    ok = false;
                }
            },
            None => ok = false,
        }
    }
    let mut claims_headers = Vec::new();
    if let Some(v) = o.take("claims_headers") {
        let p = o.at("claims_headers");
        for (koff, field, claim) in d.string_map(v, &p) {
            if !is_token(&field) {
                d.error(koff, &p, format!("{field:?} is not a field name"));
                ok = false;
            } else if claim.is_empty() {
                d.error(koff, &p, format!("{field:?} names no claim"));
                ok = false;
            } else {
                claims_headers.push((field, claim));
            }
        }
    }
    o.finish(d, JWT_FIELDS, &[]);
    if ok && jwks_url.is_empty() && public_key_files.is_empty() && hmac_secret_file.is_empty() {
        d.error(
            n.off,
            path,
            "a key is needed: jwks_url, public_key_files or hmac_secret_file",
        );
        ok = false;
    }
    ok.then_some(Jwt {
        jwks_url,
        jwks_refresh_interval,
        public_key_files,
        hmac_secret_file,
        algorithms,
        issuer,
        audience,
        leeway,
        token_from,
        claims_headers,
    })
}

/// `jwt`'s `token_from`, as fit's `Provision` reads it.
fn parse_token_from(f: &str) -> Option<TokenFrom> {
    if f.is_empty() || f == "header" {
        return Some(TokenFrom::Authorization);
    }
    if let Some(n) = f.strip_prefix("header:") {
        return is_token(n).then(|| TokenFrom::Header(n.to_owned()));
    }
    if let Some(n) = f.strip_prefix("cookie:") {
        return is_token(n).then(|| TokenFrom::Cookie(n.to_owned()));
    }
    if let Some(n) = f.strip_prefix("query:") {
        return (!n.is_empty()).then(|| TokenFrom::Query(n.to_owned()));
    }
    None
}

/// Whether `u` is an absolute `http` or `https` URL with a host, as fit's `jwt` checks its
/// `jwks_url` (Go's `url.Parse`, its scheme in any case).
fn is_http_url(u: &str) -> bool {
    if u.bytes().any(|c| c < 0x20 || c == 0x7f || c == b' ') {
        return false;
    }
    let Some((scheme, rest)) = u.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    !host.is_empty() && !host.starts_with(':')
}

/// Whether `u` is a path, with a query or not, as fit's `forward_auth` takes its `uri` (Go's
/// `url.ParseRequestURI`, without a scheme or host): it starts with `/`, holds no control
/// character, and the `%` escapes of its path are valid.
fn is_request_path(u: &str) -> bool {
    if !u.starts_with('/') || u.bytes().any(|c| c < 0x20 || c == 0x7f) {
        return false;
    }
    let path = u.split_once('?').map_or(u, |(p, _)| p).as_bytes();
    let mut i = 0;
    while let Some(&c) = path.get(i) {
        if c == b'%' {
            let hex = |j: usize| path.get(j).is_some_and(u8::is_ascii_hexdigit);
            if !(hex(i.saturating_add(1)) && hex(i.saturating_add(2))) {
                return false;
            }
            i = i.saturating_add(3);
        } else {
            i = i.saturating_add(1);
        }
    }
    true
}

fn respond(d: &mut Decoder<'_>, params: Option<&Node>, path: &str) -> Option<Respond> {
    let mut r = Respond {
        status: 200,
        headers: Vec::new(),
        body: String::new(),
    };
    let Some(n) = params else {
        return Some(r);
    };
    let mut o: Obj<'_> = d.object(n, path)?;
    let mut status_off = o.off;
    if let Some(v) = o.take("status") {
        status_off = v.off;
        let s = d.int(v, &o.at("status"), 100, 599);
        r.status = s.and_then(|s| u16::try_from(s).ok()).unwrap_or(200);
        if s.is_some() && r.status < 200 {
            d.error(
                v.off,
                &o.at("status"),
                format!(
                    "{} is an informational status, which cannot be a final response",
                    r.status
                ),
            );
        }
    }
    if let Some(v) = o.take("headers") {
        let p = o.at("headers");
        for (off, name, value) in d.string_map(v, &p) {
            if !is_token(&name) {
                d.error(off, &p, format!("{name:?} is not a valid header name"));
            } else if value.contains(['\r', '\n', '\0']) {
                d.error(
                    off,
                    &p,
                    format!("the value of {name} holds a line break or NUL"),
                );
            }
            r.headers.push((name, value));
        }
    }
    if let Some(v) = o.take("body") {
        r.body = d.string(v, &o.at("body")).unwrap_or_default();
        if !r.body.is_empty() && matches!(r.status, 204 | 304) {
            d.error(
                status_off,
                &o.at("body"),
                format!("a {} response cannot have a body", r.status),
            );
        }
    }
    o.finish(d, RESPOND_FIELDS, &[]);
    Some(r)
}

fn static_files(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    module_off: usize,
    path: &str,
) -> Option<Static> {
    let Some(n) = params else {
        d.error(
            module_off,
            &crate::error::join_field(path, "root"),
            "missing required field",
        );
        return None;
    };
    let mut o: Obj<'_> = d.object(n, path)?;
    let root = o.require(d, "root").and_then(|v| {
        let p = o.at("root");
        let s = d.string(v, &p)?;
        if s.is_empty() {
            d.error(v.off, &p, "the root is empty");
        }
        Some(s)
    });
    let dotfiles = match o.take("dotfiles") {
        None => Dotfiles::Deny,
        Some(v) => {
            let p = o.at("dotfiles");
            match d.string(v, &p).as_deref() {
                Some("deny") | None => Dotfiles::Deny,
                Some("allow") => Dotfiles::Allow,
                Some(other) => {
                    d.error(
                        v.off,
                        &p,
                        format!("{other:?} is not one of \"deny\", \"allow\""),
                    );
                    Dotfiles::Deny
                }
            }
        }
    };
    let mut index = vec![String::from("index.html")];
    if let Some(v) = o.take("index") {
        let p = o.at("index");
        let names = d.strings(v, &p);
        for (i, (off, name)) in names.iter().enumerate() {
            let at = crate::error::join_index(&p, i);
            if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
                d.error(*off, &at, format!("{name:?} is not a file name"));
            } else if dotfiles == Dotfiles::Deny && name.starts_with('.') {
                d.error(
                    *off,
                    &at,
                    format!(
                        "{name:?} starts with a dot, which dotfiles deny hides; set dotfiles to allow to serve it"
                    ),
                );
            }
        }
        // An array of strings with a problem was reported already.
        if matches!(&v.kind, crate::json::Kind::Array(_)) {
            index = names.into_iter().map(|(_, n)| n).collect();
        }
    }
    let max_file_bytes = o
        .take("max_file_bytes")
        .and_then(|v| d.int(v, &o.at("max_file_bytes"), 0, i64::MAX))
        .and_then(|n| u64::try_from(n).ok())
        .filter(|n| *n != 0)
        .unwrap_or(DEFAULT_MAX_FILE_BYTES);
    let max_cache_bytes = o
        .take("max_cache_bytes")
        .and_then(|v| d.int(v, &o.at("max_cache_bytes"), 0, i64::MAX))
        .and_then(|n| u64::try_from(n).ok())
        .filter(|n| *n != 0)
        .unwrap_or(DEFAULT_MAX_CACHE_BYTES);
    let max_ranges = o
        .take("max_ranges")
        .and_then(|v| d.int(v, &o.at("max_ranges"), 0, i64::MAX))
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0);
    let mut default_type = None;
    if let Some(v) = o.take("default_type") {
        let p = o.at("default_type");
        if let Some(t) = d.string(v, &p).filter(|t| !t.is_empty()) {
            match media_type_problem(&t) {
                Some(why) => d.error(v.off, &p, format!("{t:?} is not a media type: {why}")),
                None => default_type = Some(t),
            }
        }
    }
    if let Some(v) = o.take("disk_io") {
        // akit looks at the disk on akio's file pool only (rules.md rule 4): "pool", fit's
        // default. fit's "auto" looks at it on the worker serving the request.
        let p = o.at("disk_io");
        match d.string(v, &p).as_deref() {
            Some("pool") | None => {}
            Some("auto") => d.not_yet(
                v.off,
                &p,
                "\"auto\", which looks at the disk on the thread serving the request",
            ),
            Some(other) => d.error(
                v.off,
                &p,
                format!("{other:?} is not one of \"pool\", \"auto\""),
            ),
        }
    }
    let check_interval = match o.take("check_interval") {
        None => DEFAULT_CHECK_INTERVAL,
        Some(v) => d
            .duration(v, &o.at("check_interval"))
            .unwrap_or(DEFAULT_CHECK_INTERVAL),
    };
    let precompressed = o
        .take("precompressed")
        .map(|v| encodings(d, v, &o.at("precompressed"), false))
        .unwrap_or_default();
    let compress = o
        .take("compress")
        .map(|v| encodings(d, v, &o.at("compress"), true))
        .unwrap_or_default();
    let mut try_files = None;
    if let Some(v) = o.take("try_files") {
        let list: &mut Vec<String> = try_files.get_or_insert_default();
        let p = o.at("try_files");
        for (i, (off, t)) in d.strings(v, &p).into_iter().enumerate() {
            let at = crate::error::join_index(&p, i);
            if !t.starts_with('/') && !t.starts_with("{path}") {
                d.error(
                    off,
                    &at,
                    format!("{t:?} starts with neither / nor {{path}}"),
                );
            } else if dotfiles == Dotfiles::Deny && hides_dotfile(&t.replace("{path}", "/x")) {
                d.error(
                    off,
                    &at,
                    format!(
                        "{t:?} names a path with a segment starting with a dot, which dotfiles deny hides; set dotfiles to allow to serve it"
                    ),
                );
            } else {
                list.push(t);
            }
        }
    }
    let mut strip_prefix = String::new();
    if let Some(v) = o.take("strip_prefix") {
        let p = o.at("strip_prefix");
        if let Some(s) = d.string(v, &p) {
            if !s.is_empty() && !s.starts_with('/') {
                d.error(v.off, &p, format!("{s:?} does not start with /"));
            }
            strip_prefix = s;
        }
    }
    let browse = match o.take("browse") {
        None => false,
        Some(v) => match &v.kind {
            crate::json::Kind::Bool(b) => *b,
            other => {
                d.error(
                    v.off,
                    &o.at("browse"),
                    format!("expected a boolean, got {}", other.name()),
                );
                false
            }
        },
    };
    let browse_max_entries = o
        .take("browse_max_entries")
        .and_then(|v| d.int(v, &o.at("browse_max_entries"), 0, i64::MAX))
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n != 0)
        .unwrap_or(DEFAULT_BROWSE_MAX_ENTRIES);
    o.finish(d, STATIC_FIELDS, STATIC_FIT_ONLY);
    Some(Static {
        root: root?,
        index,
        max_file_bytes,
        max_cache_bytes,
        max_ranges,
        default_type,
        dotfiles,
        check_interval,
        precompressed,
        compress,
        strip_prefix,
        try_files,
        browse,
        browse_max_entries,
    })
}

/// Why `t` is not a media type as Go's `mime.ParseMediaType` reads one (`type/subtype`, then
/// `; name=value` parameters), in its words; `None` when it is one.
fn media_type_problem(t: &str) -> Option<&'static str> {
    let token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
    };
    let mut parts = t.split(';');
    let base = parts.next().unwrap_or("").trim();
    match base.split_once('/') {
        Some((a, b)) if token(a) && token(b) => {}
        Some(_) => return Some("expected token after slash"),
        None if token(base) => return Some("expected slash after first token"),
        None => return Some("no media type"),
    }
    for param in parts {
        let param = param.trim();
        if param.is_empty() {
            continue;
        }
        match param.split_once('=') {
            Some((k, v)) if token(k.trim()) && !v.trim().is_empty() => {}
            _ => return Some("invalid media parameter"),
        }
    }
    None
}

/// The `proxy` handler's params, with fit's checks and messages (its `Provision`), but for the
/// upstream's name, which akit-runtime's `compile` looks up. `off` is where
/// the handler's module is named, for a handler with no params.
fn proxy(d: &mut Decoder<'_>, params: Option<&Node>, path: &str, off: usize) -> Option<Proxy> {
    let mut p = Proxy {
        upstream: String::new(),
        upstreams: Vec::new(),
        failover: None,
        mirror: None,
        trusted_proxies: Vec::new(),
        host_header: String::new(),
        timeout: None,
        retry: None,
        tunnel_idle_timeout: DEFAULT_TUNNEL_IDLE_TIMEOUT,
    };
    let upstream_path = crate::error::join_field(path, "upstream");
    let Some(n) = params else {
        d.error(off, &upstream_path, "upstream or upstreams is needed");
        return None;
    };
    let mut o: Obj<'_> = d.object(n, path)?;
    let mut ok = true;
    let mut upstream_off = o.off;
    if let Some(v) = o.take("upstream") {
        upstream_off = v.off;
        p.upstream = d.string(v, &o.at("upstream")).unwrap_or_default();
    }
    if let Some(v) = o.take("trusted_proxies") {
        let at = o.at("trusted_proxies");
        for (i, (off, s)) in d.strings(v, &at).into_iter().enumerate() {
            if let Some(net) = Network::parse(&s) {
                p.trusted_proxies.push(net);
            } else {
                ok = false;
                d.error(
                    off,
                    &crate::error::join_index(&at, i),
                    format!(
                        "{s:?} is not an IP address or a network, as in \"10.0.0.1\" or \"10.0.0.0/8\""
                    ),
                );
            }
        }
    }
    if let Some(v) = o.take("host_header") {
        let at = o.at("host_header");
        p.host_header = d.string(v, &at).unwrap_or_default();
        if p.host_header.contains([' ', '\t', '\r', '\n', '\0', '/']) {
            ok = false;
            d.error(v.off, &at, format!("{:?} is not a host", p.host_header));
        }
    }
    if let Some(v) = o.take("timeout") {
        // 0, as leaving it out, is no timeout.
        p.timeout = d.duration(v, &o.at("timeout")).filter(|t| !t.is_zero());
    }
    if let Some(v) = o.take("retry") {
        match retry(d, v, &o.at("retry")) {
            Some(r) => p.retry = Some(r),
            None => ok = false,
        }
    }
    if let Some(v) = o.take("tunnel_idle_timeout") {
        // 0, as leaving it out, is fit's default.
        if let Some(t) = d
            .duration(v, &o.at("tunnel_idle_timeout"))
            .filter(|t| !t.is_zero())
        {
            p.tunnel_idle_timeout = t;
        }
    }
    let mut upstreams_off = None;
    if let Some(v) = o.take("upstreams") {
        upstreams_off = Some(v.off);
        let at = o.at("upstreams");
        let given = match &v.kind {
            crate::json::Kind::Array(items) => items.len(),
            _ => usize::MAX,
        };
        p.upstreams = d.array(v, &at, split);
        ok &= p.upstreams.len() == given;
    }
    if let Some(v) = o.take("failover") {
        p.failover = d.string(v, &o.at("failover")).filter(|s| !s.is_empty());
    }
    if let Some(v) = o.take("mirror") {
        match mirror(d, v, &o.at("mirror")) {
            Some(m) => p.mirror = Some(m),
            None => ok = false,
        }
    }
    o.finish(d, PROXY_FIELDS, PROXY_FIT_ONLY);
    // fit's checks of upstream and upstreams, which are each other's alternatives.
    match (p.upstream.is_empty(), p.upstreams.is_empty(), upstreams_off) {
        (false, false, Some(off)) => {
            d.error(
                off,
                &crate::error::join_field(path, "upstreams"),
                "upstream and upstreams are each other's alternatives: set one",
            );
            ok = false;
        }
        // An upstreams some of whose items were refused is reported already.
        (true, true, _) if ok => {
            d.error(
                upstream_off,
                &upstream_path,
                "upstream or upstreams is needed",
            );
            ok = false;
        }
        _ => {}
    }
    ok.then_some(p)
}

/// One of the `proxy` handler's `upstreams` (I46), checked as fit's tags check a `proxy.Split`.
fn split(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Split> {
    let mut o = d.object(n, path)?;
    let upstream = o
        .require(d, "upstream")
        .and_then(|v| d.string(v, &o.at("upstream")));
    let weight = o
        .require(d, "weight")
        .and_then(|v| d.int(v, &o.at("weight"), 1, 1000));
    o.finish(d, SPLIT_FIELDS, &[]);
    Some(Split {
        upstream: upstream?,
        weight: u32::try_from(weight?).ok()?,
    })
}

/// The `proxy` handler's `mirror` (I46), checked as fit's tags check a `proxy.Mirror`.
fn mirror(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Mirror> {
    let mut o = d.object(n, path)?;
    let upstream = o
        .require(d, "upstream")
        .and_then(|v| d.string(v, &o.at("upstream")));
    let mut percent = Some(100.0);
    if let Some(v) = o.take("percent") {
        let at = o.at("percent");
        percent = match d.number(v, &at) {
            Some(x) if x < 0.0 => {
                d.error(v.off, &at, format!("{x} is less than the minimum 0"));
                None
            }
            Some(x) if x > 100.0 => {
                d.error(v.off, &at, format!("{x} is greater than the maximum 100"));
                None
            }
            x => x,
        };
    }
    o.finish(d, MIRROR_FIELDS, &[]);
    Some(Mirror {
        upstream: upstream?,
        percent: percent?,
    })
}

/// A ratio from 0 to 1, as fit's `min:"0" max:"1"` bound a float.
fn ratio(d: &mut Decoder<'_>, v: &Node, at: &str) -> Option<f64> {
    let r = d.number(v, at)?;
    if r < 0.0 {
        d.error(v.off, at, format!("{r} is less than the minimum 0"));
        return None;
    }
    if r > 1.0 {
        d.error(v.off, at, format!("{r} is greater than the maximum 1"));
        return None;
    }
    Some(r)
}

/// A list of statuses each within `min..=max`, or `None` (an error given) when one is not:
/// `what` names what each must be, as fit's messages do ("a 5xx status").
fn statuses(
    d: &mut Decoder<'_>,
    v: &Node,
    at: &str,
    range: std::ops::RangeInclusive<i64>,
    what: &str,
) -> Option<Vec<u16>> {
    let given = match &v.kind {
        crate::json::Kind::Array(items) => items.len(),
        _ => usize::MAX,
    };
    let list = d.array(v, at, |d, item, p| {
        let s = d.int(item, p, i64::MIN, i64::MAX)?;
        if !range.contains(&s) {
            d.error(item.off, p, format!("{s} is not {what}"));
            return None;
        }
        u16::try_from(s).ok()
    });
    (list.len() == given).then_some(list)
}

/// The `proxy` handler's `retry`, checked as fit's `Proxy.Provision` and its tags check it.
fn retry(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Retry> {
    let mut o = d.object(n, path)?;
    let mut r = Retry::default();
    let mut ok = true;
    if let Some(v) = o.take("attempts") {
        match d.int(v, &o.at("attempts"), 1, 10) {
            Some(a) => r.attempts = u32::try_from(a).unwrap_or(2),
            None => ok = false,
        }
    }
    if let Some(v) = o.take("statuses") {
        match statuses(d, v, &o.at("statuses"), 500..=599, "a 5xx status") {
            Some(l) => r.statuses = l,
            None => ok = false,
        }
    }
    if let Some(v) = o.take("budget_ratio") {
        match ratio(d, v, &o.at("budget_ratio")) {
            Some(x) => r.budget_ratio = x,
            None => ok = false,
        }
    }
    if let Some(v) = o.take("budget_min_per_second") {
        let at = o.at("budget_min_per_second");
        match d.number(v, &at) {
            Some(x) if x < 0.0 => {
                d.error(v.off, &at, format!("{x} is less than the minimum 0"));
                ok = false;
            }
            Some(x) => r.budget_min_per_second = x,
            None => ok = false,
        }
    }
    o.finish(d, RETRY_FIELDS, &[]);
    ok.then_some(r)
}

/// The `circuit_breaker` middleware's params, checked as fit's `Breaker.Provision` and its tags
/// check them; every one has a default, so it may have none.
fn circuit_breaker(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    path: &str,
) -> Option<CircuitBreaker> {
    let mut b = CircuitBreaker::default();
    let Some(n) = params else {
        return Some(b);
    };
    let mut o = d.object(n, path)?;
    let mut ok = true;
    // A duration, 0 (as leaving it out) keeping the default.
    let mut duration = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str| {
        let v = o.take(key)?;
        let t = d.duration(v, &o.at(key));
        ok &= t.is_some();
        t.filter(|t| !t.is_zero())
    };
    if let Some(t) = duration(d, &mut o, "window") {
        b.window = t;
    }
    b.slow_threshold = duration(d, &mut o, "slow_threshold");
    if let Some(t) = duration(d, &mut o, "open_duration") {
        b.open_duration = t;
    }
    if let Some(v) = o.take("min_requests") {
        match d.int(v, &o.at("min_requests"), 1, i64::MAX) {
            Some(m) => b.min_requests = u64::try_from(m).unwrap_or(20),
            None => ok = false,
        }
    }
    if let Some(v) = o.take("half_open_requests") {
        match d.int(v, &o.at("half_open_requests"), 1, i64::from(u32::MAX)) {
            Some(m) => b.half_open_requests = u32::try_from(m).unwrap_or(5),
            None => ok = false,
        }
    }
    for (key, slot) in [
        ("error_ratio", &mut b.error_ratio),
        ("slow_ratio", &mut b.slow_ratio),
    ] {
        if let Some(v) = o.take(key) {
            match ratio(d, v, &o.at(key)) {
                // 0, as leaving it out, keeps the default.
                Some(r) if r > 0.0 => *slot = r,
                Some(_) => {}
                None => ok = false,
            }
        }
    }
    if let Some(v) = o.take("statuses") {
        match statuses(d, v, &o.at("statuses"), 100..=599, "a status") {
            Some(l) => b.statuses = l,
            None => ok = false,
        }
    }
    o.finish(d, CIRCUIT_BREAKER_FIELDS, &[]);
    ok.then_some(b)
}

fn upstream(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Upstream> {
    let mut o = d.object(n, path)?;
    let name = o
        .require(d, "name")
        .and_then(|v| d.string(v, &o.at("name")));
    let addresses = o.require(d, "addresses").map(|v| {
        let p = o.at("addresses");
        let list = d.strings(v, &p);
        if list.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &p, "an upstream needs at least one address");
        }
        let mut seen: Vec<&str> = Vec::new();
        for (i, (off, a)) in list.iter().enumerate() {
            let at = crate::error::join_index(&p, i);
            if let Err(msg) = check_upstream_address(a) {
                d.error(*off, &at, msg);
            } else if seen.contains(&a.as_str()) {
                d.error(*off, &at, format!("{a:?} is listed twice"));
            }
            seen.push(a);
        }
        list.into_iter().map(|(_, a)| a).collect::<Vec<_>>()
    });
    let mut protocol = UpstreamProtocol::Http11;
    if let Some(v) = o.take("protocol") {
        let p = o.at("protocol");
        match d.string(v, &p).as_deref() {
            Some("http/1.1") | None => {}
            Some("h2c") => protocol = UpstreamProtocol::H2c,
            Some("h2") => protocol = UpstreamProtocol::H2,
            Some(other) => d.error(
                v.off,
                &p,
                format!("{other:?} is not one of \"http/1.1\", \"h2c\", \"h2\""),
            ),
        }
    }
    let count = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, zero: usize| {
        let v = o.take(key)?;
        let n = d.int(v, &o.at(key), 0, i64::MAX)?;
        Some(match usize::try_from(n) {
            Ok(0) => zero,
            Ok(n) => n,
            Err(_) => usize::MAX,
        })
    };
    let max_conns = count(d, &mut o, "max_conns", DEFAULT_MAX_CONNS).unwrap_or(DEFAULT_MAX_CONNS);
    let max_pending =
        count(d, &mut o, "max_pending", DEFAULT_MAX_PENDING).unwrap_or(DEFAULT_MAX_PENDING);
    // 0 keeps no idle connection: only leaving it out means the default.
    let max_idle_conns = count(d, &mut o, "max_idle_conns", 0).unwrap_or(DEFAULT_MAX_IDLE_CONNS);
    let mut duration = |d: &mut Decoder<'_>, key: &str, default: Duration| {
        let v = o.take(key);
        let p = o.at(key);
        v.and_then(|v| d.duration(v, &p))
            .filter(|t| !t.is_zero())
            .unwrap_or(default)
    };
    let idle_timeout = duration(d, "idle_timeout", DEFAULT_IDLE_TIMEOUT);
    let connect_timeout = duration(d, "connect_timeout", DEFAULT_CONNECT_TIMEOUT);
    let fail_timeout = duration(d, "fail_timeout", DEFAULT_FAIL_TIMEOUT);
    let response_timeout = duration(d, "response_timeout", DEFAULT_RESPONSE_TIMEOUT);
    let response_header_timeout = duration(
        d,
        "response_header_timeout",
        DEFAULT_RESPONSE_HEADER_TIMEOUT,
    );
    let response_idle_timeout = duration(d, "response_idle_timeout", DEFAULT_RESPONSE_IDLE_TIMEOUT);
    // 0 keeps every address in rotation: only leaving it out means the default.
    let max_fails = count(d, &mut o, "max_fails", 0).unwrap_or(DEFAULT_MAX_FAILS);
    let weights_at = o.take("weights").map(|v| {
        let p = o.at("weights");
        let w = d.array(v, &p, |d, item, at| {
            d.int(item, at, 1, i64::from(MAX_WEIGHT))
                .and_then(|w| u32::try_from(w).ok())
        });
        let given = match &v.kind {
            crate::json::Kind::Array(items) => items.len(),
            _ => 0,
        };
        (v.off, p, given, w)
    });
    // fit's policies, as its `load_balancing` enum lists them.
    let policy = o.take("load_balancing").map(|v| {
        let p = o.at("load_balancing");
        let lb = match d.string(v, &p).as_deref() {
            Some("round_robin") => Some(LoadBalancing::RoundRobin),
            Some("weighted_round_robin") => Some(LoadBalancing::WeightedRoundRobin),
            Some("least_conn") => Some(LoadBalancing::LeastConn),
            Some("random") => Some(LoadBalancing::Random),
            Some("p2c") => Some(LoadBalancing::P2c),
            Some("ip_hash") => Some(LoadBalancing::IpHash),
            Some("uri_hash") => Some(LoadBalancing::UriHash),
            Some("header_hash") => Some(LoadBalancing::HeaderHash),
            Some("cookie_hash") => Some(LoadBalancing::CookieHash),
            Some(other) => {
                d.error(
                    v.off,
                    &p,
                    format!(
                        "{other:?} is not one of \"round_robin\", \"weighted_round_robin\", \"least_conn\", \"random\", \"p2c\", \"ip_hash\", \"uri_hash\", \"header_hash\", \"cookie_hash\""
                    ),
                );
                None
            }
            None => None,
        };
        (v.off, p, lb)
    });
    let hash_key_at = o.take("hash_key").map(|v| {
        let p = o.at("hash_key");
        (v.off, p.clone(), d.string(v, &p).unwrap_or_default())
    });
    let sticky_cookie = o
        .take("sticky_cookie")
        .and_then(|v| sticky_cookie(d, v, &o.at("sticky_cookie")));
    let health_check = o
        .take("health_check")
        .and_then(|v| health_check(d, v, &o.at("health_check")));
    // TLS to an h2 upstream (I54): each with the position of its value, where fit reports it.
    let mut tls_field = |d: &mut Decoder<'_>, key: &str| {
        let v = o.take(key)?;
        let p = o.at(key);
        let s = d.string(v, &p)?;
        (!s.is_empty()).then_some((v.off, p, s))
    };
    let tls_server_name = tls_field(d, "tls_server_name");
    let tls_ca_file = tls_field(d, "tls_ca_file");
    let tls_cert_file = tls_field(d, "tls_cert_file");
    let tls_key_file = tls_field(d, "tls_key_file");
    let deny_internal = match o.take("deny_internal") {
        None => false,
        Some(v) => match &v.kind {
            crate::json::Kind::Bool(b) => *b,
            crate::json::Kind::Null => false,
            other => {
                d.error(
                    v.off,
                    &o.at("deny_internal"),
                    format!("expected a boolean, got {}", other.name()),
                );
                false
            }
        },
    };
    let obj_off = o.off;
    let hash_key_path = o.at("hash_key");
    o.finish(d, UPSTREAM_FIELDS, UPSTREAM_FIT_ONLY);
    // fit's checks of the TLS fields (config.validate): with h2 only, and a certificate with its
    // key.
    if protocol != UpstreamProtocol::H2 {
        for (f, key) in [
            (&tls_server_name, "tls_server_name"),
            (&tls_ca_file, "tls_ca_file"),
            (&tls_cert_file, "tls_cert_file"),
        ] {
            if let Some((off, p, _)) = f {
                d.error(*off, p, format!("{key} needs protocol h2"));
            }
        }
    }
    match (&tls_cert_file, &tls_key_file) {
        (Some((off, p, _)), None) => d.error(*off, p, "tls_cert_file needs tls_key_file"),
        (None, Some((off, p, _))) => d.error(*off, p, "tls_key_file needs tls_cert_file"),
        _ => {}
    }
    let value = |f: Option<(usize, String, String)>| f.map(|(_, _, s)| s).unwrap_or_default();
    // fit's checks of the two together (config.validate).
    let mut weights = Vec::new();
    let mut given = 0;
    if let Some((off, p, n, w)) = weights_at {
        given = n;
        if let Some(a) = &addresses {
            if given > 0 && given != a.len() {
                d.error(
                    off,
                    &p,
                    format!(
                        "{given} weights for {} addresses; give one weight for each address",
                        a.len()
                    ),
                );
            }
        }
        weights = w;
    }
    let load_balancing = match policy {
        Some((off, p, Some(LoadBalancing::RoundRobin))) if given > 0 => {
            d.error(
                off,
                &p,
                "round_robin takes no weights; use weighted_round_robin or least_conn",
            );
            LoadBalancing::RoundRobin
        }
        Some((_, _, Some(lb))) => lb,
        _ if weights.iter().any(|&w| w != 1) => LoadBalancing::WeightedRoundRobin,
        _ => LoadBalancing::RoundRobin,
    };
    // fit's checks of hash_key against the policy; one left out is reported where the upstream
    // starts, as fit reports it.
    let keyed = matches!(
        load_balancing,
        LoadBalancing::HeaderHash | LoadBalancing::CookieHash
    );
    let what = if load_balancing == LoadBalancing::HeaderHash {
        "header"
    } else {
        "cookie"
    };
    let mut hash_key = String::new();
    match hash_key_at {
        Some((off, p, k)) if !k.is_empty() => {
            if !keyed {
                d.error(off, &p, "hash_key is for header_hash and cookie_hash");
            } else if !is_token(&k) {
                d.error(off, &p, format!("{k:?} is not a valid {what} name"));
            } else {
                hash_key = k;
            }
        }
        at if keyed => d.error(
            at.map_or(obj_off, |(off, _, _)| off),
            &hash_key_path,
            format!(
                "{} needs hash_key, the name of the {what} to hash",
                load_balancing.name()
            ),
        ),
        _ => {}
    }
    Some(Upstream {
        name: name?,
        addresses: addresses?,
        max_conns,
        max_pending,
        max_idle_conns,
        idle_timeout,
        connect_timeout,
        weights,
        load_balancing,
        hash_key,
        sticky_cookie,
        max_fails,
        fail_timeout,
        health_check,
        response_timeout,
        response_header_timeout,
        response_idle_timeout,
        protocol,
        tls_server_name: value(tls_server_name),
        tls_ca_file: value(tls_ca_file),
        tls_cert_file: value(tls_cert_file),
        tls_key_file: value(tls_key_file),
        deny_internal,
    })
}

/// An upstream's `sticky_cookie`, with fit's checks (config.validate): a name that is a token and
/// a path that starts with `/` and holds no `;`.
fn sticky_cookie(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<StickyCookie> {
    let mut o = d.object(n, path)?;
    let mut ok = true;
    let mut name = DEFAULT_STICKY_COOKIE_NAME.to_owned();
    if let Some(v) = o.take("name") {
        let p = o.at("name");
        match d.string(v, &p) {
            Some(s) if s.is_empty() => {}
            Some(s) if is_token(&s) => name = s,
            Some(s) => {
                d.error(v.off, &p, format!("{s:?} is not a valid cookie name"));
                ok = false;
            }
            None => ok = false,
        }
    }
    let mut cookie_path = "/".to_owned();
    if let Some(v) = o.take("path") {
        let p = o.at("path");
        match d.string(v, &p) {
            Some(s) if s.is_empty() => {}
            Some(s) if s.starts_with('/') && !s.contains([';', '\0', '\r', '\n']) => {
                cookie_path = s;
            }
            Some(s) => {
                d.error(
                    v.off,
                    &p,
                    format!("{s:?} is not a cookie path: it must start with '/' and hold no ';'"),
                );
                ok = false;
            }
            None => ok = false,
        }
    }
    let max_age = match o.take("max_age") {
        Some(v) => match d.duration(v, &o.at("max_age")) {
            Some(t) => Some(t).filter(|t| !t.is_zero()),
            None => {
                ok = false;
                None
            }
        },
        None => None,
    };
    let secure = match o.take("secure") {
        None => false,
        Some(v) => match &v.kind {
            crate::json::Kind::Bool(b) => *b,
            other => {
                d.error(
                    v.off,
                    &o.at("secure"),
                    format!("expected a boolean, got {}", other.name()),
                );
                ok = false;
                false
            }
        },
    };
    o.finish(d, STICKY_COOKIE_FIELDS, &[]);
    ok.then_some(StickyCookie {
        name,
        path: cookie_path,
        max_age,
        secure,
    })
}

/// An upstream's `health_check`, with fit's checks (config.validate): the http fields refused on
/// a tcp check, a path starting with `/`, a host name or IP address, a timeout no longer than the
/// interval and a jitter less than it. A problem with a field left out is reported where the
/// check's object starts, as fit reports it.
fn health_check(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<HealthCheck> {
    let mut o = d.object(n, path)?;
    let mut ok = true;
    let kind = match o.take("type") {
        Some(v) => match d.string(v, &o.at("type")).as_deref() {
            Some("http") => HealthCheckType::Http,
            Some("tcp") => HealthCheckType::Tcp,
            Some(other) => {
                d.error(
                    v.off,
                    &o.at("type"),
                    format!("{other:?} is not one of \"http\", \"tcp\""),
                );
                ok = false;
                HealthCheckType::Http
            }
            None => {
                ok = false;
                HealthCheckType::Http
            }
        },
        None => HealthCheckType::Http,
    };
    let mut string = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str| {
        let v = o.take(key)?;
        let s = d.string(v, &o.at(key));
        ok &= s.is_some();
        Some((v.off, s.unwrap_or_default()))
    };
    let path_at = string(d, &mut o, "path");
    let host_at = string(d, &mut o, "host");
    let port = o.take("port").and_then(|v| {
        let n = d.int(v, &o.at("port"), 1, 65_535);
        ok &= n.is_some();
        n.and_then(|n| u16::try_from(n).ok())
    });
    let status_at = o.take("expect_status").map(|v| {
        let p = o.at("expect_status");
        let given = match &v.kind {
            crate::json::Kind::Array(items) => items.len(),
            _ => usize::MAX,
        };
        let list = d.array(v, &p, |d, item, at| {
            d.int(item, at, 100, 599)
                .and_then(|s| u16::try_from(s).ok())
        });
        ok &= list.len() == given;
        (v.off, list)
    });
    let mut duration = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str| {
        let v = o.take(key)?;
        let t = d.duration(v, &o.at(key));
        ok &= t.is_some();
        Some((v.off, t.unwrap_or_default()))
    };
    let interval_at = duration(d, &mut o, "interval");
    let timeout_at = duration(d, &mut o, "timeout");
    let jitter_at = duration(d, &mut o, "jitter");
    let mut count = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str| {
        let v = o.take(key)?;
        let n = d.int(v, &o.at(key), 0, i64::MAX);
        ok &= n.is_some();
        n.map(|n| usize::try_from(n).unwrap_or(usize::MAX))
    };
    let fails = count(d, &mut o, "fails").filter(|&n| n != 0);
    let passes = count(d, &mut o, "passes").filter(|&n| n != 0);
    let obj_off = o.off;
    let at = |key: &str| crate::error::join_field(path, key);
    o.finish(d, HEALTH_CHECK_FIELDS, &[]);
    if kind == HealthCheckType::Tcp {
        let http_only = [
            ("path", path_at.as_ref().map(|(off, _)| *off)),
            ("host", host_at.as_ref().map(|(off, _)| *off)),
            ("expect_status", status_at.as_ref().map(|(off, _)| *off)),
        ];
        for (name, off) in http_only {
            if let Some(off) = off {
                d.error(
                    off,
                    &at(name),
                    format!("{name} is for http health checks; a tcp one only opens a connection"),
                );
                ok = false;
            }
        }
    }
    if let Some((off, p)) = &path_at {
        if !p.is_empty() && !p.starts_with('/') {
            d.error(*off, &at("path"), format!("{p:?} does not start with '/'"));
            ok = false;
        }
    }
    if let Some((off, h)) = &host_at {
        if !h.is_empty() && (h.starts_with('*') || check_host(h).is_err()) {
            d.error(
                *off,
                &at("host"),
                format!("{h:?} is not a host name or IP address"),
            );
            ok = false;
        }
    }
    let given = |v: &Option<(usize, Duration)>| v.map(|(_, t)| t).filter(|t| !t.is_zero());
    let interval = given(&interval_at).unwrap_or(DEFAULT_HEALTH_INTERVAL);
    let timeout = given(&timeout_at).unwrap_or(DEFAULT_HEALTH_TIMEOUT);
    let jitter = given(&jitter_at).unwrap_or(interval.checked_div(10).unwrap_or_default());
    let show = crate::duration::format;
    if timeout > interval {
        d.error(
            timeout_at.map_or(obj_off, |(off, _)| off),
            &at("timeout"),
            format!(
                "the timeout, {}, is longer than the interval, {}",
                show(timeout),
                show(interval)
            ),
        );
        ok = false;
    }
    if jitter >= interval {
        d.error(
            jitter_at.map_or(obj_off, |(off, _)| off),
            &at("jitter"),
            format!(
                "the jitter, {}, is not less than the interval, {}",
                show(jitter),
                show(interval)
            ),
        );
        ok = false;
    }
    let path = path_at
        .map(|(_, p)| p)
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "/".to_owned());
    ok.then(|| HealthCheck {
        kind,
        path,
        host: host_at.map(|(_, h)| h).filter(|h| !h.is_empty()),
        port,
        expect_status: status_at.map(|(_, l)| l).unwrap_or_default(),
        interval,
        timeout,
        jitter,
        fails: fails.unwrap_or(DEFAULT_HEALTH_THRESHOLD),
        passes: passes.unwrap_or(DEFAULT_HEALTH_THRESHOLD),
    })
}

/// What is wrong with `addr` as an upstream's address, as fit's `checkUpstreamAddress` says it:
/// a host and a port from 1 to 65535.
/// `services[]`, as fit's `config.Service`; checked across the config by [`check_services`].
fn service(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Service> {
    let mut o = d.object(n, path)?;
    let name = o
        .require(d, "name")
        .and_then(|v| d.string(v, &o.at("name")));
    let listeners = o
        .require(d, "listeners")
        .map(|v| {
            d.strings(v, &o.at("listeners"))
                .into_iter()
                .map(|(_, s)| s)
                .collect()
        })
        .unwrap_or_default();
    let upstream = o
        .require(d, "upstream")
        .and_then(|v| d.string(v, &o.at("upstream")));
    // 0 means the defaults, as fit's `Idle` and `UDPIdle` read it.
    let idle_timeout = o
        .take("idle_timeout")
        .and_then(|v| d.duration(v, &o.at("idle_timeout")))
        .filter(|t| !t.is_zero());
    let max_conns = o
        .take("max_conns")
        .and_then(|v| d.int(v, &o.at("max_conns"), 0, i64::MAX))
        .map_or(DEFAULT_SERVICE_MAX_CONNS, |n| match usize::try_from(n) {
            Ok(0) => DEFAULT_SERVICE_MAX_CONNS,
            Ok(n) => n,
            Err(_) => usize::MAX,
        });
    let mut server_names: Vec<String> = Vec::new();
    if let Some(v) = o.take("server_names") {
        let p = o.at("server_names");
        for (i, (off, sn)) in d.strings(v, &p).into_iter().enumerate() {
            let at = crate::error::join_index(&p, i);
            let lower = sn.to_ascii_lowercase();
            if server_names.contains(&lower) {
                d.error(off, &at, format!("{sn:?} is listed twice"));
                continue;
            }
            if let Err(msg) = check_server_name(&sn) {
                d.error(off, &at, msg);
            }
            // Kept when refused too: the service still shares its listener by name.
            server_names.push(lower);
        }
    }
    let proxy_protocol = o.take("proxy_protocol").and_then(|v| {
        let p = o.at("proxy_protocol");
        match d.string(v, &p).as_deref() {
            Some("v1") => Some(ProxyVersion::V1),
            Some("v2") => Some(ProxyVersion::V2),
            // fit's enum takes "" as left out.
            Some("") | None => None,
            Some(other) => {
                d.error(v.off, &p, format!("{other:?} is not one of \"v1\", \"v2\""));
                None
            }
        }
    });
    let access = o.take("access").and_then(|v| access(d, v, &o.at("access")));
    o.finish(d, SERVICE_FIELDS, SERVICE_FIT_ONLY);
    Some(Service {
        name: name?,
        listeners,
        upstream: upstream?,
        idle_timeout,
        max_conns,
        server_names,
        proxy_protocol,
        access,
    })
}

/// What is wrong with `name` as one of a service's `server_names`, as fit checks it: a host name,
/// or one under a `*.` wildcard, and not an IP address, which a ClientHello does not name.
fn check_server_name(name: &str) -> Result<(), String> {
    if name.starts_with("**.") {
        return Err(format!(
            "{name:?}: a server name's wildcard is \"*.\", one label, as in certificates"
        ));
    }
    check_host(name)?;
    if name.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
        return Err(format!(
            "{name:?} is an IP address; a ClientHello names host names"
        ));
    }
    Ok(())
}

/// The layer 4 protocol a listener serves, `tcp` or `udp`, if any.
fn l4_protocol(l: &Listener) -> Option<Protocol> {
    l.protocols
        .iter()
        .copied()
        .find(|p| matches!(p, Protocol::Tcp | Protocol::Udp))
}

/// The checks of fit's `config.Validate` across services, listeners and upstreams: names
/// unique, each service's listeners `tcp` or `udp` ones, each listener one service's, and every
/// `tcp` or `udp` listener taken by one.
fn check_services(
    ds: &mut [Decoder<'_>],
    services: &[At<Service>],
    listeners: &[At<Listener>],
    upstreams: &[At<Upstream>],
) {
    let mut seen: Vec<&str> = Vec::new();
    // Each listener a service took, that service's name, and whether it took it without
    // server_names.
    let mut served_by: Vec<(&str, &str, bool)> = Vec::new();
    // Each tcp listener's server names, with the service that takes each.
    let mut by_name: Vec<(&str, &str, &str)> = Vec::new();
    for svc in services {
        let s = &svc.v;
        let named = !s.server_names.is_empty();
        let name = &s.name;
        let s_path = &svc.path;
        let path = crate::error::join_field(s_path, "name");
        if !valid_name(name) {
            svc.error(ds, &path, bad_name(name));
        } else if seen.contains(&name.as_str()) {
            svc.error(
                ds,
                &path,
                format!("another service is already named {name:?}"),
            );
        }
        seen.push(name);
        let lpath = crate::error::join_field(s_path, "listeners");
        if s.listeners.is_empty() {
            svc.error(
                ds,
                &lpath,
                "a service needs at least one tcp or udp listener".to_owned(),
            );
        }
        for (i, l) in s.listeners.iter().enumerate() {
            let at = crate::error::join_index(&lpath, i);
            let Some(listener) = listeners.iter().find(|x| &x.v.name == l) else {
                svc.error(ds, &at, format!("there is no listener named {l:?}"));
                continue;
            };
            let proto = l4_protocol(&listener.v);
            // A tcp listener's services with server_names share it (I52): one may have none.
            let taken = served_by.iter().find(|(x, _, fallback)| {
                x == l && (proto == Some(Protocol::Udp) || (*fallback && !named))
            });
            match taken {
                _ if proto.is_none() => svc.error(
                    ds,
                    &at,
                    format!(
                        "{l:?} is not a tcp or udp listener: a service takes the connections of \
                         listeners whose protocols include tcp, or are [\"udp\"]"
                    ),
                ),
                // Services that share a tcp listener pick by SNI, I52: one without
                // server_names takes them all.
                Some((_, other, _)) if proto == Some(Protocol::Udp) => svc.error(
                    ds,
                    &at,
                    format!("listener {l:?} is already service {other:?}'s"),
                ),
                Some((_, other, _)) => svc.error(
                    ds,
                    &at,
                    format!(
                        "listener {l:?} is already service {other:?}'s: services that share a \
                         tcp listener take the connections of their server_names, and only one \
                         of them may have none"
                    ),
                ),
                None => {
                    if proto == Some(Protocol::Tcp) {
                        // Two services of one listener take no name both.
                        for (j, sn) in s.server_names.iter().enumerate() {
                            match by_name
                                .iter()
                                .find(|(x, n, other)| x == l && n == sn && other != name)
                            {
                                Some((_, _, other)) => svc.error(
                                    ds,
                                    &crate::error::join_index(
                                        &crate::error::join_field(s_path, "server_names"),
                                        j,
                                    ),
                                    format!(
                                        "{sn:?} is already service {other:?}'s on listener {l:?}"
                                    ),
                                ),
                                None => by_name.push((l, sn, name)),
                            }
                        }
                    }
                    served_by.push((l, name, !named));
                }
            }
        }
        let udp = s.listeners.iter().any(|l| {
            listeners
                .iter()
                .any(|x| &x.v.name == l && l4_protocol(&x.v) == Some(Protocol::Udp))
        });
        if udp && named {
            svc.error(
                ds,
                &crate::error::join_field(s_path, "server_names"),
                "server_names pick a service by the TLS ClientHello of a tcp connection; a \
                 service with a udp listener takes none"
                    .to_owned(),
            );
        }
        if udp && s.proxy_protocol.is_some() {
            svc.error(
                ds,
                &crate::error::join_field(s_path, "proxy_protocol"),
                "the PROXY protocol is sent on tcp connections; a service with a udp listener \
                 sends none"
                    .to_owned(),
            );
        }
        if !upstreams.iter().any(|u| u.v.name == s.upstream) {
            svc.error(
                ds,
                &crate::error::join_field(s_path, "upstream"),
                format!("there is no upstream named {:?}", s.upstream),
            );
        }
    }
    for l in listeners {
        if let Some(p) = l4_protocol(&l.v) {
            if !served_by.iter().any(|(x, _, _)| *x == l.v.name) {
                l.error(
                    ds,
                    &crate::error::join_field(&l.path, "protocols"),
                    format!(
                        "no service takes this {} listener's connections: list it in a \
                         service's listeners",
                        p.as_str()
                    ),
                );
            }
        }
    }
}

fn check_upstream_address(addr: &str) -> Result<(), String> {
    if addr.contains("://") {
        return Err(format!(
            "{addr} is a URL; write the host and port alone, as in \"10.0.0.1:8080\""
        ));
    }
    let (host, port) = split_host_port(addr)
        .ok_or_else(|| format!("{addr:?} is not a host and port, as in \"10.0.0.1:8080\""))?;
    if host.is_empty() {
        return Err(format!("{addr:?} has no host"));
    }
    let digits = port.strip_prefix('+').unwrap_or(port);
    match digits.parse::<u32>() {
        Ok(1..=65535) if digits.bytes().all(|b| b.is_ascii_digit()) => Ok(()),
        _ => Err(format!("{addr:?} has no valid port")),
    }
}

/// Go's `net.SplitHostPort`: `host:port` or `[host]:port`, the host holding no `:` unless
/// bracketed.
fn split_host_port(a: &str) -> Option<(&str, &str)> {
    if let Some(rest) = a.strip_prefix('[') {
        let (h, p) = rest.split_once(']')?;
        let p = p.strip_prefix(':')?;
        if h.contains(['[', ']']) || p.contains(['[', ']']) {
            return None;
        }
        return Some((h, p));
    }
    let (h, p) = a.rsplit_once(':')?;
    if h.contains([':', '[', ']']) || p.contains(['[', ']']) {
        return None;
    }
    Some((h, p))
}

fn check_upstreams(ds: &mut [Decoder<'_>], upstreams: &[At<Upstream>]) {
    let mut seen: Vec<&str> = Vec::new();
    for u in upstreams {
        let path = crate::error::join_field(&u.path, "name");
        if !valid_name(&u.v.name) {
            u.error(ds, &path, bad_name(&u.v.name));
        } else if seen.contains(&u.v.name.as_str()) {
            u.error(
                ds,
                &path,
                format!("another upstream is already named {:?}", u.v.name),
            );
        }
        seen.push(&u.v.name);
    }
}

fn check_listeners(ds: &mut [Decoder<'_>], listeners: &[At<Listener>]) {
    let mut seen: Vec<&str> = Vec::new();
    for l in listeners {
        let path = crate::error::join_field(&l.path, "name");
        if !valid_name(&l.v.name) {
            l.error(ds, &path, bad_name(&l.v.name));
        } else if seen.contains(&l.v.name.as_str()) {
            l.error(
                ds,
                &path,
                format!("another listener is already named {:?}", l.v.name),
            );
        }
        seen.push(&l.v.name);
    }
}

fn check_routes(
    ds: &mut [Decoder<'_>],
    routes: &[At<Route>],
    listeners: &[&str],
    written: &[At<Listener>],
) {
    let mut seen: Vec<&str> = Vec::new();
    for r in routes {
        if let Some(name) = r.v.name.as_deref().filter(|s| !s.is_empty()) {
            let path = crate::error::join_field(&r.path, "name");
            if !valid_name(name) {
                r.error(ds, &path, bad_name(name));
            } else if seen.contains(&name) {
                r.error(
                    ds,
                    &path,
                    format!("another route is already named {name:?}"),
                );
            }
            seen.push(name);
        }
        for (j, l) in r.v.listeners.iter().enumerate() {
            let path = crate::error::join_index(&crate::error::join_field(&r.path, "listeners"), j);
            if !listeners.contains(&l.as_str()) {
                r.error(ds, &path, format!("there is no listener named {l:?}"));
            } else if let Some(x) = written.iter().find(|x| &x.v.name == l) {
                // fit's message: such a listener is a service's.
                if !x.v.protocols.iter().any(|p| p.is_http()) {
                    if let Some(p) = l4_protocol(&x.v) {
                        r.error(
                            ds,
                            &path,
                            format!(
                                "{l:?} is a {} listener, which a service serves, not routes: it \
                                 serves no HTTP",
                                p.as_str()
                            ),
                        );
                    } else if x.v.protocols.contains(&Protocol::Socks) {
                        r.error(
                            ds,
                            &path,
                            format!("{l:?} is a socks listener, not routes: it serves no HTTP"),
                        );
                    }
                }
            }
        }
    }
}

/// fit's names: letters, digits, '_', '.' and '-', starting with a letter or digit.
pub(crate) fn valid_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && b.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

pub(crate) fn bad_name(s: &str) -> String {
    format!(
        "{s:?} is not a valid name: use letters, digits, '_', '.' and '-', starting with a letter or digit"
    )
}

/// A host and port, as Go's `net.SplitHostPort` and fit's `checkAddress` take them.
pub(crate) fn check_address(a: &str) -> Result<(), String> {
    let bad = || format!("{a:?} is not a host and port, as in \":8080\" or \"127.0.0.1:8080\"");
    let (host, port) = if let Some(rest) = a.strip_prefix('[') {
        let (h, p) = rest.split_once(']').ok_or_else(bad)?;
        (h, p.strip_prefix(':').ok_or_else(bad)?)
    } else {
        let (h, p) = a.rsplit_once(':').ok_or_else(bad)?;
        if h.contains(':') {
            return Err(bad());
        }
        (h, p)
    };
    if host.contains(['[', ']']) {
        return Err(bad());
    }
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().is_err()
    {
        return Err(format!("{port:?} is not a port between 0 and 65535"));
    }
    Ok(())
}

/// A route's host: a name, an IP address, or a name under a `*.` (one label) or `**.` (one or
/// more labels) wildcard, as fit's `checkHost` takes it.
pub(crate) fn check_host(host: &str) -> Result<(), String> {
    let h = host
        .strip_prefix("**.")
        .map_or(host.to_owned(), |rest| format!("*.{rest}"));
    let wild = h.starts_with("*.");
    let name = h.strip_prefix("*.").unwrap_or(&h);
    if name.is_empty() {
        return Err("the host is empty".into());
    }
    if name.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
        return if wild {
            // fit writes the host between quotes as it is, not escaped.
            Err(format!("\"{host}\" puts a wildcard on an IP address"))
        } else {
            Ok(())
        };
    }
    let label_ok = |l: &str| {
        let b = l.as_bytes();
        !b.is_empty()
            && b.first().is_some_and(u8::is_ascii_alphanumeric)
            && b.last().is_some_and(u8::is_ascii_alphanumeric)
            && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
    };
    if name.split('.').all(label_ok) {
        Ok(())
    } else {
        Err(format!("\"{host}\" is not a valid host name"))
    }
}

/// An HTTP token (RFC 9110 §5.6.2), what a header name must be.
pub(crate) fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The checks across routes place each problem at the field it is about, as fit does: the
    /// lines and columns are those fit's `validate` prints for this document (fit stops at the
    /// first problem of a handler, so it prints neither `libraries[1]` nor media_tokens' module).
    #[test]
    fn route_problems_at_their_fields() {
        let src = r#"{
 "listeners": [{"name": "web", "address": ":18080"}],
 "routes": [
  {"match": {"path": ["/w/*"]},
   "handler": {"module": "webdav", "params": {"library": "nope"}}},
  {"match": {"path": ["/v/*"]},
   "handler": {
     "module": "vod",
     "params": {"library": "nolib"}}},
  {"match": {"path": ["/p/*"]},
   "handler": {"module": "media_pages",
     "params": {"libraries": ["a",
                              "b"]}}},
  {"match": {"path": ["/t/*"]},
   "handler": {"module": "media_tokens",
     "params": {"auth": "nopolicy"}}}
 ]
}"#;
        let errs = crate::from_json(src, None).unwrap_err();
        let mut at: Vec<String> = errs
            .0
            .iter()
            .map(|e| format!("{}:{} {}", e.line, e.col, e.path))
            .collect();
        at.sort();
        assert_eq!(
            at,
            [
                "12:31 routes[2].handler.params.libraries[0]",
                "13:31 routes[2].handler.params.libraries[1]",
                "15:26 routes[3].handler.module",
                "16:25 routes[3].handler.params.auth",
                "5:58 routes[0].handler.params.library",
                "9:28 routes[1].handler.params.library",
            ]
        );
    }

    #[test]
    fn addresses() {
        for ok in [
            ":8080",
            "127.0.0.1:80",
            "[::1]:443",
            "localhost:0",
            "example.com:65535",
        ] {
            assert_eq!(check_address(ok), Ok(()), "{ok}");
        }
        for bad in ["8080", "::1:80", "a:b:c", "[::1]80", "[::1"] {
            assert!(
                check_address(bad).unwrap_err().contains("host and port"),
                "{bad}"
            );
        }
        assert!(
            check_address(":65536")
                .unwrap_err()
                .contains("port between")
        );
        assert!(check_address(":http").unwrap_err().contains("port between"));
        assert!(check_address(":").unwrap_err().contains("port between"));
    }

    #[test]
    fn hosts() {
        for ok in [
            "a.example",
            "*.example.com",
            "**.example.com",
            "192.0.2.1",
            "[::1]",
            "x-1.y",
        ] {
            assert_eq!(check_host(ok), Ok(()), "{ok}");
        }
        assert_eq!(check_host("*."), Err("the host is empty".into()));
        assert!(
            check_host("*.192.0.2.1")
                .unwrap_err()
                .contains("wildcard on an IP")
        );
        for bad in ["-a.example", "a..b", "a_b.c", "a*.b"] {
            assert!(
                check_host(bad).unwrap_err().contains("not a valid host"),
                "{bad}"
            );
        }
    }

    #[test]
    fn names_and_tokens() {
        assert!(valid_name("web-1.a_b"));
        assert!(!valid_name("-web"));
        assert!(!valid_name(""));
        assert!(is_token("X-Custom"));
        assert!(!is_token("X Custom"));
        assert!(!is_token(""));
    }

    #[test]
    fn admin_tunnel_validation() {
        // Valid self-signed tunnel on loopback admin.
        let ok = crate::from_json(
            r#"{"admin":{"address":"127.0.0.1:2019","tunnel":{"enabled":true,"address":":8443","cert":"self","max_conns":32}}}"#,
            None,
        )
        .unwrap();
        let tun = ok.admin.unwrap().tunnel.unwrap();
        assert!(tun.enabled);
        assert_eq!(tun.address, ":8443");
        assert_eq!(tun.cert_mode(), ADMIN_TUNNEL_CERT_SELF);
        assert_eq!(tun.conns(), 32);

        // Missing address when enabled.
        let err = crate::from_json(
            r#"{"admin":{"tunnel":{"enabled":true,"cert":"self"}}}"#,
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("tunnel's address is needed"), "{err}");

        // cert "admin" without admin.cert_file/key_file.
        let err = crate::from_json(
            r#"{"admin":{"tunnel":{"enabled":true,"address":":8443"}}}"#,
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("admin.cert_file and key_file"), "{err}");

        // cert "own" without cert_file/key_file.
        let err = crate::from_json(
            r#"{"admin":{"tunnel":{"enabled":true,"address":":8443","cert":"own"}}}"#,
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("cert \"own\" needs"), "{err}");

        // Bind clash with admin.address.
        let err = crate::from_json(
            r#"{"admin":{"address":"127.0.0.1:2019","tunnel":{"enabled":true,"address":"127.0.0.1:2019","cert":"self"}}}"#,
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("admin.tunnel"), "{err}");
    }

    #[test]
    fn hosts_shared_certificates_and_disabled_certs() {
        // Hosts alone with auto_https on generates https + http listeners tagged auto_generated.
        let c = crate::from_json(
            r#"{"hosts":[{"name":"app.example.com","note":"main app"},{"name":"*.wild.example.com"}]}"#,
            None,
        )
        .unwrap();
        assert_eq!(c.hosts.len(), 2);
        assert_eq!(c.listeners.len(), 2);
        assert!(c.listeners[0].auto_generated);
        assert!(c.listeners[1].auto_generated);
        assert_eq!(
            c.listeners[0].tls.as_ref().unwrap().acme,
            vec!["app.example.com"]
        );

        // Duplicate host (case-insensitive) and unknown listener are refused.
        let err = crate::from_json(
            r#"{"listeners":[{"name":"web","address":":80"}],"hosts":[{"name":"A.Example"},{"name":"a.example"}]}"#,
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("another host is already named"), "{err}");

        let err = crate::from_json(
            r#"{"listeners":[{"name":"web","address":":80"}],"hosts":[{"name":"a.example","listeners":["missing"]}]}"#,
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("no listener named \"missing\""), "{err}");

        // Top-level shared certificates satisfy an empty listener tls even with auto_https off.
        let c = crate::from_json(
            r#"{"auto_https":{"disable":true},"certificates":[{"cert_file":"a.pem","key_file":"a.key"}],"listeners":[{"name":"tls","address":":443","tls":{}}]}"#,
            None,
        )
        .unwrap();
        assert!(c.has_certificates());
        assert!(!c.listeners[0].auto_generated);

        // All certificates disabled -> listener tls is empty and refused when auto_https is off.
        let err = crate::from_json(
            r#"{"auto_https":{"disable":true},"certificates":[{"cert_file":"a.pem","key_file":"a.key","disabled":true}],"listeners":[{"name":"tls","address":":443","tls":{"certificates":[{"cert_file":"b.pem","key_file":"b.key","disabled":true}]}}]}"#,
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("a certificate, a name for acme or on_demand is needed"),
            "{err}"
        );
    }

    #[test]
    fn disabled_listeners_roles_and_assistant_enabled() {
        // A disabled listener is omitted from Config.listeners and bind clash checks, while
        // routes and hosts referencing it still validate.
        let c = crate::from_json(
            r#"{
                "listeners": [
                    {"name": "old", "address": ":8080", "disabled": true},
                    {"name": "live", "address": ":8080"}
                ],
                "hosts": [{"name": "a.example", "listeners": ["old"]}],
                "routes": [{"listeners": ["old"], "handler": {"module": "respond", "params": {"status": 200}}}]
            }"#,
            None,
        )
        .unwrap();
        assert_eq!(c.listeners.len(), 1);
        assert_eq!(c.listeners[0].name, "live");
        assert!(!c.listeners[0].disabled);

        // Top-level `disabled` keeps a role's config without bind clashes.
        let c = crate::from_json(
            r#"{
                "disabled": ["tunnel.hub"],
                "listeners": [{"name": "web", "address": "127.0.0.1:7000"}],
                "tunnel": {
                    "hub": {
                        "password": "secret",
                        "listeners": [{"address": "127.0.0.1:7000", "protocol": "tcp"}]
                    }
                }
            }"#,
            None,
        )
        .unwrap();
        assert!(c.role_disabled("tunnel.hub"));
        assert!(!c.role_disabled("tunnel.node"));

        // `admin.assistant.enabled` parses explicit false/true and omitted (None).
        let c = crate::from_json(
            r#"{
                "admin": {
                    "console": {"address": "127.0.0.1:0", "users": [{"username": "ada", "password_hash": "$2a$10$abcdefghijklmnopqrstuvABCDEFGHIJKLMNOPQRSTUVWXYZ01234"}]},
                    "assistant": {"enabled": false}
                }
            }"#,
            None,
        )
        .unwrap();
        assert_eq!(c.admin.unwrap().assistant.unwrap().enabled, Some(false));
    }
}
