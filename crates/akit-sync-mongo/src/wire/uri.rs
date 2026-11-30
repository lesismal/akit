//! Connection strings (fit's `uri.go`) and the client's options: `mongodb://` with fit's options
//! only, any other refused so that nothing is silently left out.

use std::fmt;
use std::time::Duration;

use super::bson::hex_byte;
use super::errors::{Error, other};
use super::msg::MAX_MESSAGE_BYTES;

/// What a client connects with.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Options {
    /// The servers to find the primary from, `host:port` (27017 when the port is left out);
    /// the members the servers name are tried too.
    pub hosts: Vec<String>,
    /// The replica set's name, when set; a server of another set is not taken for the primary.
    pub replica_set: String,
    /// The user SCRAM-SHA-256 authenticates; none, no authentication.
    pub username: String,
    /// The user's password.
    pub password: String,
    /// The database the user is authenticated against: `admin` by default.
    pub auth_source: String,
    /// TLS for every connection, when set, at least TLS 1.2.
    pub tls: Option<Tls>,
    /// What bounds a connection's dial, TLS, hello and authentication: 10 s by default.
    pub connect_timeout: Duration,
    /// What bounds a command with no deadline of its own: 60 s by default.
    pub timeout: Duration,
    /// What bounds finding a primary: 30 s by default.
    pub server_selection_timeout: Duration,
    /// The most connections open to the primary, the open cursors' among them: 4 by default.
    pub max_conns: usize,
    /// The largest message sent or read, below the server's own `maxMessageSizeBytes`:
    /// 48,000,000 by default and at most.
    pub max_message_bytes: usize,
    /// The name sent in `hello` and shown in the server's logs.
    pub app_name: String,
}

impl fmt::Debug for Options {
    /// The options, the password left out.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("hosts", &self.hosts)
            .field("replica_set", &self.replica_set)
            .field("username", &self.username)
            .field(
                "password",
                &(if self.password.is_empty() { "" } else { "***" }),
            )
            .field("auth_source", &self.auth_source)
            .field("tls", &self.tls)
            .field("connect_timeout", &self.connect_timeout)
            .field("timeout", &self.timeout)
            .field("server_selection_timeout", &self.server_selection_timeout)
            .field("max_conns", &self.max_conns)
            .field("max_message_bytes", &self.max_message_bytes)
            .field("app_name", &self.app_name)
            .finish()
    }
}

/// The TLS of a connection string: the files it names, read when the connection's TLS is set
/// up.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tls {
    /// The PEM file of the certificate authorities trusted, `tlsCAFile`; empty, the system's.
    pub ca_file: String,
    /// The PEM file of the client's certificate and its key, `tlsCertificateKeyFile`; empty,
    /// none.
    pub cert_key_file: String,
    /// The PEM file of `cert_key_file`'s key, when that file does not hold it.
    pub key_file: String,
    /// The name the servers' certificates must have, and the server name sent; each server's
    /// host when empty.
    pub server_name: String,
}

impl Options {
    /// The options with their defaults where they are unset, and the message size at most
    /// [`MAX_MESSAGE_BYTES`].
    #[must_use]
    pub fn with_defaults(mut self) -> Options {
        if self.auth_source.is_empty() {
            "admin".clone_into(&mut self.auth_source);
        }
        if self.connect_timeout.is_zero() {
            self.connect_timeout = Duration::from_secs(10);
        }
        if self.timeout.is_zero() {
            self.timeout = Duration::from_secs(60);
        }
        if self.server_selection_timeout.is_zero() {
            self.server_selection_timeout = Duration::from_secs(30);
        }
        if self.max_conns == 0 {
            self.max_conns = 4;
        }
        if self.max_message_bytes == 0 || self.max_message_bytes > MAX_MESSAGE_BYTES {
            self.max_message_bytes = MAX_MESSAGE_BYTES;
        }
        self
    }
}

/// Adds MongoDB's port, 27017, to a host without one; an IPv6 address gets its brackets.
#[must_use]
pub fn with_port(h: &str) -> String {
    if has_port(h) {
        return h.to_owned();
    }
    if h.matches(':').count() > 1 && !h.starts_with('[') {
        return format!("[{h}]:27017");
    }
    format!("{h}:27017")
}

/// Whether `h` is `host:port` or `[host]:port`, as Go's `net.SplitHostPort` reads it.
fn has_port(h: &str) -> bool {
    if let Some(rest) = h.strip_prefix('[') {
        let Some((host, after)) = rest.split_once(']') else {
            return false;
        };
        let Some(port) = after.strip_prefix(':') else {
            return false;
        };
        return !host.contains('[') && !port.contains([':', '[', ']']);
    }
    match h.rsplit_once(':') {
        Some((host, port)) => !host.contains([':', '[', ']']) && !port.contains(['[', ']']),
        None => false,
    }
}

/// Decodes `%XX` escapes; with `plus`, `+` is a space, as a query's values have it.
fn unescape(s: &str, plus: bool) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        match c {
            b'%' => {
                let x = b
                    .get(i.saturating_add(1)..i.saturating_add(3))
                    .and_then(hex_byte)
                    .ok_or_else(|| {
                        let end = s.len().min(i.saturating_add(3));
                        format!("invalid URL escape {:?}", s.get(i..end).unwrap_or("%"))
                    })?;
                out.push(x);
                i = i.saturating_add(3);
            }
            b'+' if plus => {
                out.push(b' ');
                i = i.saturating_add(1);
            }
            _ => {
                out.push(c);
                i = i.saturating_add(1);
            }
        }
    }
    String::from_utf8(out).map_err(|_| format!("{s:?} is not UTF-8 once unescaped"))
}

/// A query's options in order, each key once with its last value, as Go's `url.ParseQuery`
/// reads them.
fn parse_query(q: &str) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    for part in q.split('&') {
        if part.is_empty() {
            continue;
        }
        if part.contains(';') {
            return Err("invalid semicolon separator in query".to_owned());
        }
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let k = unescape(k, true)?;
        let v = unescape(v, true)?;
        match out.iter_mut().find(|(x, _)| *x == k) {
            Some(e) => e.1 = v,
            None => out.push((k, v)),
        }
    }
    Ok(out)
}

/// Milliseconds of an option.
fn ms(v: &str) -> Result<Duration, Error> {
    v.parse::<u64>()
        .map(Duration::from_millis)
        .map_err(|_| other(format!("{v:?} milliseconds")))
}

/// Reads a connection string,
/// `mongodb://[user:password@]host1[:port1][,host2...][/[authdb]][?options]`, into
/// [`Options`]. The options read are `replicaSet`, `authSource`, `authMechanism`
/// (`SCRAM-SHA-256` only), `tls` (or `ssl`), `tlsCAFile`, `tlsCertificateKeyFile`,
/// `connectTimeoutMS`, `socketTimeoutMS`, `serverSelectionTimeoutMS`, `maxPoolSize` and
/// `appName`, their names in any case; others are refused, as `tlsInsecure` and
/// `tlsAllowInvalidCertificates` are, so that nothing is silently left out. `mongodb+srv` is not
/// read: it needs DNS SRV and TXT lookups.
///
/// # Errors
///
/// A string of another scheme, an empty host, a bad escape, an option not read or with a bad
/// value.
pub fn parse_uri(uri: &str) -> Result<Options, Error> {
    let mut o = Options::default();
    let rest = uri
        .strip_prefix("mongodb://")
        .ok_or_else(|| other("a connection string starts with mongodb://"))?;
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (mut rest, auth_db) = rest.split_once('/').unwrap_or((rest, ""));
    if let Some(i) = rest.rfind('@') {
        let (cred, hosts) = rest.split_at(i);
        let (user, pass) = cred.split_once(':').unwrap_or((cred, ""));
        o.username = unescape(user, false)
            .map_err(|e| other(format!("the connection string's user: {e}")))?;
        o.password = unescape(pass, false)
            .map_err(|e| other(format!("the connection string's password: {e}")))?;
        rest = hosts.get(1..).unwrap_or_default();
    }
    for h in rest.split(',') {
        if h.is_empty() {
            return Err(other("an empty host in the connection string"));
        }
        o.hosts.push(with_port(h));
    }
    if !auth_db.is_empty() {
        o.auth_source = unescape(auth_db, false)
            .map_err(|e| other(format!("the connection string's database: {e}")))?;
    }
    let q =
        parse_query(query).map_err(|e| other(format!("the connection string's options: {e}")))?;
    let mut use_tls = false;
    let (mut ca_file, mut cert_file) = (String::new(), String::new());
    for (k, v) in q {
        match k.to_ascii_lowercase().as_str() {
            "replicaset" => o.replica_set = v,
            "authsource" => o.auth_source = v,
            "authmechanism" => {
                if v != "SCRAM-SHA-256" {
                    return Err(other(format!(
                        "authMechanism {v}: only SCRAM-SHA-256 is spoken"
                    )));
                }
            }
            "tls" | "ssl" => use_tls = v == "true",
            "tlscafile" => {
                ca_file = v;
                use_tls = true;
            }
            "tlscertificatekeyfile" => {
                cert_file = v;
                use_tls = true;
            }
            "connecttimeoutms" => o.connect_timeout = ms(&v)?,
            "sockettimeoutms" => o.timeout = ms(&v)?,
            "serverselectiontimeoutms" => o.server_selection_timeout = ms(&v)?,
            "maxpoolsize" => {
                // A negative size is the default, as an unset one is.
                let n = v
                    .parse::<i64>()
                    .map_err(|_| other(format!("maxPoolSize {v:?}")))?;
                o.max_conns = usize::try_from(n).unwrap_or(0);
            }
            "appname" => o.app_name = v,
            _ => {
                return Err(other(format!(
                    "the connection string's option {k} is not read"
                )));
            }
        }
    }
    if use_tls {
        o.tls = Some(Tls {
            ca_file,
            cert_key_file: cert_file,
            ..Tls::default()
        });
    }
    Ok(o)
}
