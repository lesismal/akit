//! The `mysql` source's params (I181 and I182; fit's I174 and I175: `sync/mysql`'s `Source`) and
//! the `mysql` sink's (I183; fit's I176: `Sink`), read with fit's fields, defaults, bounds and
//! checks. The connectors themselves are `akit-sync-mysql`'s.
//!
//! The connection's params ([`MysqlConn`], fit's `connParams`) come first, as both declare
//! them. What needs the environment or the files (the password, the TLS and key
//! files) is checked when the module loads, as fit checks it when it provisions the module. What
//! is left out is kept zero; the methods give fit's defaults.
//!
//! Where akit differs from fit: `tls_rsa` is refused (akio-tls has no RSA key exchange, which
//! fit names for MySQL 5.7's image).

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
/// The source's `batch_size` default: the rows a snapshot's query reads.
pub const DEFAULT_MYSQL_BATCH_SIZE: usize = 1000;
/// The most `batch_size` may be.
pub const MAX_MYSQL_BATCH_SIZE: usize = 100_000;
/// The source's `chunk_rows` default: the rows of a chunk of a job's snapshot.
pub const DEFAULT_MYSQL_CHUNK_ROWS: u64 = 100_000;
/// The sink's `table` default: the record's namespace.
pub const DEFAULT_MYSQL_TABLE: &str = "{namespace}";
/// The sink's `checkpoint_table` default (fit's `_fit_sync_checkpoints`, renamed as akit's
/// defaults are, decision 037).
pub const DEFAULT_MYSQL_CHECKPOINT_TABLE: &str = "_akit_sync_checkpoints";
/// The sink's `max_transaction_bytes` against TiDB when left out: well below its
/// `txn-total-size-limit` of 100 MiB, which counts a row's indexes too.
pub const DEFAULT_TIDB_TRANSACTION_BYTES: u64 = 16 << 20;
/// The sink's `max_transaction_bytes` against MySQL and MariaDB when left out: fit has none, but
/// the rows of a source transaction held open across batches are kept to be written again on a
/// new connection, and akit bounds every buffer (rule 11).
pub const DEFAULT_MYSQL_TRANSACTION_BYTES: u64 = 256 << 20;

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

/// The sink's params: the connection's ([`MysqlConn`], `database` among them), then its own.
const SYNC_MYSQL_SINK_FIELDS: &[&str] = &[
    "address",
    "username",
    "password_env",
    "database",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "tls_rsa",
    "server_public_key_file",
    "timeout",
    "table",
    "transactions",
    "ddl",
    "checkpoint",
    "checkpoint_table",
    "max_transaction_bytes",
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
    /// `snapshot`: `initial` when empty; `always` or `never`.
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

/// The sink `mysql`'s params (fit's `syncmysql.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MysqlSink {
    /// How to reach the server, and the database of a table named without one.
    pub conn: MysqlConn,
    /// `table`: a template of `{namespace}` (or `{$namespace}`); [`DEFAULT_MYSQL_TABLE`] when
    /// empty.
    pub table: String,
    /// `transactions`: `source` when empty; `batch`.
    pub transactions: String,
    /// `ddl`: `report` when empty; `stop`.
    pub ddl: String,
    /// `checkpoint`: `file` when empty; `sink`.
    pub checkpoint: String,
    /// `checkpoint_table`: [`DEFAULT_MYSQL_CHECKPOINT_TABLE`] when empty.
    pub checkpoint_table: String,
    /// `max_transaction_bytes`: 0 for [`DEFAULT_MYSQL_TRANSACTION_BYTES`] against MySQL and
    /// MariaDB, and [`DEFAULT_TIDB_TRANSACTION_BYTES`] against TiDB.
    pub max_transaction_bytes: u64,
}

impl MysqlSink {
    /// `table`, or its default.
    #[must_use]
    pub fn table(&self) -> &str {
        if self.table.is_empty() {
            DEFAULT_MYSQL_TABLE
        } else {
            &self.table
        }
    }

    /// Whether a batch's source transactions go in one of the server's.
    #[must_use]
    pub fn batch_transactions(&self) -> bool {
        self.transactions == "batch"
    }

    /// Whether a `ddl` record fails.
    #[must_use]
    pub fn ddl_stops(&self) -> bool {
        self.ddl == "stop"
    }

    /// Whether the checkpoint is kept in the sink's table.
    #[must_use]
    pub fn checkpoint_in_sink(&self) -> bool {
        self.checkpoint == "sink"
    }

    /// `checkpoint_table`, or its default.
    #[must_use]
    pub fn checkpoint_table(&self) -> &str {
        if self.checkpoint_table.is_empty() {
            DEFAULT_MYSQL_CHECKPOINT_TABLE
        } else {
            &self.checkpoint_table
        }
    }

    /// The most bytes of values one of the server's transactions holds, against TiDB (`tidb`)
    /// or another server: its default when left out or 0.
    #[must_use]
    pub fn max_transaction_bytes(&self, tidb: bool) -> u64 {
        match (self.max_transaction_bytes, tidb) {
            (0, true) => DEFAULT_TIDB_TRANSACTION_BYTES,
            (0, false) => DEFAULT_MYSQL_TRANSACTION_BYTES,
            (n, _) => n,
        }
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
    s.snapshot = choice(d, &mut o, "snapshot", &["initial", "always", "never"]);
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

/// The sink `mysql`'s params, with fit's checks: a `table` with a brace other than
/// `{namespace}`'s, a `checkpoint_table` without a database when `database` is not set.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> MysqlSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return MysqlSink::default();
    };
    let mut s = MysqlSink {
        conn: conn(d, &mut o, true),
        ..MysqlSink::default()
    };
    if let Some((t, toff)) = text_at(d, &mut o, "table") {
        let tmpl = t.replace("{$namespace}", "{namespace}");
        if tmpl.replace("{namespace}", "").contains(['{', '}']) {
            d.error(
                toff,
                &o.at("table"),
                format!("{t:?} has a brace other than {{namespace}}'s (or {{$namespace}}'s)"),
            );
        }
        s.table = t;
    }
    s.transactions = choice(d, &mut o, "transactions", &["source", "batch"]);
    s.ddl = choice(d, &mut o, "ddl", &["report", "stop"]);
    s.checkpoint = choice(d, &mut o, "checkpoint", &["file", "sink"]);
    let ck_off = o.key_off("checkpoint_table").unwrap_or(o.off);
    if let Some((t, _)) = text_at(d, &mut o, "checkpoint_table") {
        s.checkpoint_table = t;
    }
    if s.checkpoint_in_sink() && !s.checkpoint_table().contains('.') && s.conn.database.is_empty() {
        d.error(
            ck_off,
            &o.at("checkpoint_table"),
            format!(
                "{} names no database, and database is not set",
                s.checkpoint_table()
            ),
        );
    }
    if let Some(v) = o.take("max_transaction_bytes") {
        s.max_transaction_bytes = d
            .int(v, &o.at("max_transaction_bytes"), 0, i64::MAX)
            .and_then(|n| u64::try_from(n).ok())
            .unwrap_or(0);
    }
    o.finish(d, SYNC_MYSQL_SINK_FIELDS, &[]);
    s
}
