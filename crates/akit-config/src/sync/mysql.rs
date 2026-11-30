//! The `mysql` source's params (I181; fit's I174: `sync/mysql`'s `Source`), read with fit's
//! fields, defaults, bounds and checks. The connector itself is `akit-sync-mysql`'s.
//!
//! The connection's params ([`MysqlConn`], fit's `connParams`) come first, as the sink (I183)
//! will declare them too. What needs the environment or the files (the password, the TLS and key
//! files) is checked when the module loads, as fit checks it when it provisions the module. What
//! is left out is kept zero; the methods give fit's defaults.
//!
//! Where akit differs from fit: `tls_rsa` is refused (akio-tls has no RSA key exchange, which
//! fit names for MySQL 5.7's image), and `snapshot` other than `never` is not supported yet: the
//! snapshot comes with I182, so the source reads the binlog alone until then.

use std::collections::BTreeMap;
use std::time::Duration;

use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::medialib::path_match;
use crate::roles::{boolean, count, duration, text_at};

/// The server when `address` is left out.
pub const DEFAULT_MYSQL_ADDRESS: &str = "127.0.0.1:3306";
/// How long connecting, and each wait for the server, may take.
pub const DEFAULT_MYSQL_TIMEOUT: Duration = Duration::from_secs(60);
/// How long the server waits, with nothing to send, before it sends a heartbeat.
pub const DEFAULT_MYSQL_HEARTBEAT: Duration = Duration::from_secs(10);
/// The source's `batch_size` default (the snapshot's, I182).
pub const DEFAULT_MYSQL_BATCH_SIZE: usize = 1000;
/// The most `batch_size` may be.
pub const MAX_MYSQL_BATCH_SIZE: usize = 100_000;
/// The source's `chunk_rows` default (a job's snapshot, I182).
pub const DEFAULT_MYSQL_CHUNK_ROWS: u64 = 100_000;

/// The source's params: the connection's ([`MysqlConn`]), then its own.
const SYNC_MYSQL_SOURCE_FIELDS: &[&str] = &[
    "address",
    "username",
    "password_env",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "tls_rsa",
    "server_public_key_file",
    "timeout",
    "server_id",
    "tables",
    "exclude",
    "keys",
    "heartbeat",
    "snapshot",
    "batch_size",
    "chunk_rows",
];

fn or<T: PartialEq + Default>(v: T, def: T) -> T {
    if v == T::default() { def } else { v }
}

/// How to reach MySQL or MariaDB, the source's and (I183) the sink's alike (fit's `connParams`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MysqlConn {
    /// `address`: [`DEFAULT_MYSQL_ADDRESS`] when empty.
    pub address: String,
    /// `username` (required).
    pub username: String,
    /// `password_env`: the environment variable holding the password; none when empty.
    pub password_env: String,
    /// `database`: the sink's (I183); the source has none.
    pub database: String,
    /// `tls`: TLS required.
    pub tls: bool,
    /// `ca_file`: the CAs the server's certificate is checked against.
    pub ca_file: String,
    /// `cert_file`: a client certificate, with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s key.
    pub key_file: String,
    /// `server_name`: the name the server's certificate must have.
    pub server_name: String,
    /// `server_public_key_file`: the server's RSA key, for the password without TLS.
    pub server_public_key_file: String,
    /// `timeout`: zero for [`DEFAULT_MYSQL_TIMEOUT`].
    pub timeout: Duration,
}

impl MysqlConn {
    /// `address`, or its default.
    #[must_use]
    pub fn address(&self) -> &str {
        if self.address.is_empty() {
            DEFAULT_MYSQL_ADDRESS
        } else {
            &self.address
        }
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        or(self.timeout, DEFAULT_MYSQL_TIMEOUT)
    }
}

/// The source `mysql`'s params (fit's `syncmysql.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MysqlSource {
    /// How to reach the server.
    pub conn: MysqlConn,
    /// `server_id` (required, not 0): the replica's ID.
    pub server_id: u32,
    /// `tables`: db.table globs; every table but the system databases' when empty.
    pub tables: Vec<String>,
    /// `exclude`: db.table globs left out.
    pub exclude: Vec<String>,
    /// `keys`: key columns by db.table, in place of the primary key.
    pub keys: BTreeMap<String, Vec<String>>,
    /// `heartbeat`: zero for [`DEFAULT_MYSQL_HEARTBEAT`].
    pub heartbeat: Duration,
    /// `snapshot`: `initial` when empty; `always` or `never`. Only `never` is supported until
    /// I182.
    pub snapshot: String,
    /// `batch_size`: 0 for [`DEFAULT_MYSQL_BATCH_SIZE`].
    pub batch_size: usize,
    /// `chunk_rows`: 0 for [`DEFAULT_MYSQL_CHUNK_ROWS`].
    pub chunk_rows: u64,
}

impl MysqlSource {
    /// `heartbeat`, or its default.
    #[must_use]
    pub fn heartbeat(&self) -> Duration {
        or(self.heartbeat, DEFAULT_MYSQL_HEARTBEAT)
    }

    /// `snapshot`, or its default.
    #[must_use]
    pub fn snapshot(&self) -> &str {
        if self.snapshot.is_empty() {
            "initial"
        } else {
            &self.snapshot
        }
    }

    /// `batch_size`, or its default.
    #[must_use]
    pub fn batch_size(&self) -> usize {
        or(self.batch_size, DEFAULT_MYSQL_BATCH_SIZE)
    }

    /// `chunk_rows`, or its default.
    #[must_use]
    pub fn chunk_rows(&self) -> u64 {
        or(self.chunk_rows, DEFAULT_MYSQL_CHUNK_ROWS)
    }
}

/// Whether `s` is an environment variable's name (fit's `envName`).
fn env_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c == b'_' || c.is_ascii_alphabetic())
        && b.all(|c| c == b'_' || c.is_ascii_alphanumeric())
}

/// One of `allowed`, or empty when left out.
fn choice(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, allowed: &[&str]) -> String {
    match text_at(d, o, key) {
        Some((s, off)) if !s.is_empty() && !allowed.contains(&s.as_str()) => {
            d.error(
                off,
                &o.at(key),
                format!("{s:?} is not one of {}", allowed.join(", ")),
            );
            String::new()
        }
        Some((s, _)) => s,
        None => String::new(),
    }
}

/// The connection params, from `o`, checked as far as they can be without the environment or
/// the files (fit's `wireConfig`'s checks); `database` read when `with_database`.
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>, with_database: bool) -> MysqlConn {
    let mut c = MysqlConn::default();
    let mut fields = vec![
        ("address", &mut c.address),
        ("ca_file", &mut c.ca_file),
        ("cert_file", &mut c.cert_file),
        ("key_file", &mut c.key_file),
        ("server_name", &mut c.server_name),
        ("server_public_key_file", &mut c.server_public_key_file),
    ];
    if with_database {
        fields.push(("database", &mut c.database));
    }
    for (key, field) in fields {
        if let Some((s, _)) = text_at(d, o, key) {
            *field = s;
        }
    }
    match text_at(d, o, "username") {
        Some((s, off)) if s.is_empty() => d.error(off, &o.at("username"), "username is empty"),
        Some((s, _)) => c.username = s,
        None => d.error(o.off, &o.at("username"), "username is required"),
    }
    if let Some((s, off)) = text_at(d, o, "password_env") {
        if !s.is_empty() && !env_name(&s) {
            d.error(
                off,
                &o.at("password_env"),
                format!("{s:?} is not an environment variable's name"),
            );
        }
        c.password_env = s;
    }
    c.tls = boolean(d, o, "tls");
    let tls_rsa_off = o.key_off("tls_rsa");
    let tls_rsa = boolean(d, o, "tls_rsa");
    c.timeout = duration(d, o, "timeout");
    if !c.tls {
        for (key, v) in [
            ("ca_file", &c.ca_file),
            ("cert_file", &c.cert_file),
            ("key_file", &c.key_file),
            ("server_name", &c.server_name),
        ] {
            if !v.is_empty() {
                let off = o.key_off(key).unwrap_or(o.off);
                d.error(off, &o.at(key), format!("{key} needs tls"));
            }
        }
    }
    if tls_rsa {
        let off = tls_rsa_off.unwrap_or(o.off);
        if c.tls {
            d.error(
                off,
                &o.at("tls_rsa"),
                "TLS's RSA key exchange is not offered: akit's TLS has none (MySQL 5.7's image offers \
                 no other); connect to 5.7 without tls, with server_public_key_file for its password",
            );
        } else {
            d.error(off, &o.at("tls_rsa"), "tls_rsa needs tls");
        }
    }
    if c.cert_file.is_empty() != c.key_file.is_empty() {
        let off = o.key_off("cert_file").unwrap_or(o.off);
        d.error(
            off,
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    c
}

/// A `db.table` glob: valid, with one dot.
fn globs(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(v) = o.take(key) {
        let at = o.at(key);
        for (i, (off, g)) in d.strings(v, &at).into_iter().enumerate() {
            if path_match(&g, "").is_err() || g.matches('.').count() != 1 {
                d.error(
                    off,
                    &join_index(&at, i),
                    format!("{g:?} is not a db.table glob"),
                );
            } else {
                out.push(g);
            }
        }
    }
    out
}

/// The source `mysql`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> MysqlSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return MysqlSource::default();
    };
    let mut s = MysqlSource {
        conn: conn(d, &mut o, false),
        ..MysqlSource::default()
    };
    match o.take("server_id") {
        Some(v) => {
            let at = o.at("server_id");
            if let Some(n) = d.int(v, &at, 0, i64::from(u32::MAX)) {
                if n == 0 {
                    d.error(v.off, &at, "server_id may not be 0");
                }
                s.server_id = u32::try_from(n).unwrap_or(0);
            }
        }
        None => d.error(o.off, &o.at("server_id"), "server_id is required"),
    }
    s.tables = globs(d, &mut o, "tables");
    s.exclude = globs(d, &mut o, "exclude");
    if let Some(v) = o.take("keys") {
        let at = o.at("keys");
        if let crate::json::Kind::Object(members) = &v.kind {
            for m in members {
                let cat = crate::error::join_key(&at, &m.key);
                let cols: Vec<String> = d
                    .strings(&m.value, &cat)
                    .into_iter()
                    .map(|(_, c)| c)
                    .collect();
                if m.key.matches('.').count() != 1
                    || cols.is_empty()
                    || cols.iter().any(String::is_empty)
                {
                    d.error(
                        m.value.off,
                        &cat,
                        format!("{:?}: a key is a db.table and its columns", m.key),
                    );
                }
                s.keys.insert(m.key.clone(), cols);
            }
        } else {
            d.error(v.off, &at, "expected an object of column lists by db.table");
        }
    }
    let hb_off = o.key_off("heartbeat").unwrap_or(o.off);
    s.heartbeat = duration(d, &mut o, "heartbeat");
    if s.heartbeat() >= s.conn.timeout() {
        d.error(
            hb_off,
            &o.at("heartbeat"),
            format!(
                "heartbeat {:?} is not below timeout {:?}",
                s.heartbeat(),
                s.conn.timeout()
            ),
        );
    }
    let snap_off = o.key_off("snapshot").unwrap_or(o.off);
    s.snapshot = choice(d, &mut o, "snapshot", &["initial", "always", "never"]);
    if s.snapshot() != "never" {
        // The snapshot is I182's: until then the binlog alone, said so.
        d.not_yet(
            snap_off,
            &o.at("snapshot"),
            &format!(
                "the \"mysql\" source's snapshot {:?} (I182); \"never\" reads the binlog alone",
                s.snapshot()
            ),
        );
    }
    s.batch_size = count(
        d,
        &mut o,
        "batch_size",
        i64::try_from(MAX_MYSQL_BATCH_SIZE).unwrap_or(i64::MAX),
    );
    if let Some(v) = o.take("chunk_rows") {
        s.chunk_rows = d
            .int(v, &o.at("chunk_rows"), 0, i64::MAX)
            .and_then(|n| u64::try_from(n).ok())
            .unwrap_or(0);
    }
    o.finish(d, SYNC_MYSQL_SOURCE_FIELDS, &[]);
    s
}
