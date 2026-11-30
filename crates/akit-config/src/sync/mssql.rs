//! The `mssql` source's and sink's params (I206 to I208; fit's I215 to I217: `sync/mssql`), read
//! with fit's fields, defaults, bounds and checks. The connector itself is `akit-sync-mssql`'s.
//!
//! Both declare the same connection params first ([`MssqlConn`], fit's `ConnParams`), `auth`
//! among them. What needs the environment or the files (the password, the CA file) is checked
//! when the module loads, as fit checks it when it provisions the module. What is left out is
//! kept zero; the methods give fit's defaults.

use std::collections::BTreeMap;
use std::time::Duration;

use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::medialib::path_match;
use crate::roles::{boolean, count, duration, text_at};

/// The server when `address` is left out.
pub const DEFAULT_MSSQL_ADDRESS: &str = "127.0.0.1:1433";
/// How long connecting, and each wait for the server, may take.
pub const DEFAULT_MSSQL_TIMEOUT: Duration = Duration::from_secs(60);
/// The source's `batch_size` default.
pub const DEFAULT_MSSQL_BATCH_SIZE: usize = 1000;
/// The most `batch_size` may be.
pub const MAX_MSSQL_BATCH_SIZE: usize = 100_000;
/// The source's `poll_interval` default.
pub const DEFAULT_MSSQL_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// The source's `window_transactions` default.
pub const DEFAULT_MSSQL_WINDOW_TRANSACTIONS: usize = 1000;
/// The most `window_transactions` may be.
pub const MAX_MSSQL_WINDOW_TRANSACTIONS: usize = 100_000;
/// The source's `window_rows` default.
pub const DEFAULT_MSSQL_WINDOW_ROWS: usize = 10_000;
/// The most `window_rows` may be.
pub const MAX_MSSQL_WINDOW_ROWS: usize = 1_000_000;
/// The sink's `table` default.
pub const DEFAULT_MSSQL_TABLE: &str = "{namespace}";
/// The sink's `checkpoint_table` default.
pub const DEFAULT_MSSQL_CHECKPOINT_TABLE: &str = "_akit_sync_checkpoints";
/// The sink's `bulk_rows` default.
pub const DEFAULT_MSSQL_BULK_ROWS: usize = 1000;
/// Entra ID's token endpoint when `authority` is left out.
pub const DEFAULT_MSSQL_AUTHORITY: &str = "https://login.microsoftonline.com";
/// The krb5.conf read when `krb5_conf` is left out.
pub const DEFAULT_MSSQL_KRB5_CONF: &str = "/etc/krb5.conf";

/// The source's params: the connection's ([`MssqlConn`]), then its own.
const SYNC_MSSQL_SOURCE_FIELDS: &[&str] = &[
    "address",
    "username",
    "password_env",
    "database",
    "encrypt",
    "ca_file",
    "server_name",
    "timeout",
    "auth",
    "tables",
    "exclude",
    "keys",
    "mode",
    "snapshot",
    "batch_size",
    "poll_interval",
    "window_transactions",
    "window_rows",
];
/// The sink's params: the connection's ([`MssqlConn`]), then its own.
const SYNC_MSSQL_SINK_FIELDS: &[&str] = &[
    "address",
    "username",
    "password_env",
    "database",
    "encrypt",
    "ca_file",
    "server_name",
    "timeout",
    "auth",
    "table",
    "upsert",
    "identity_insert",
    "transactions",
    "ddl",
    "checkpoint",
    "checkpoint_table",
    "bulk_rows",
];
/// `auth`'s params: `method`, then entra's, then kerberos's.
const SYNC_MSSQL_AUTH_FIELDS: &[&str] = &[
    "method",
    "tenant_id",
    "client_id",
    "client_secret_env",
    "client_certificate_file",
    "managed_identity",
    "token_env",
    "token_file",
    "authority",
    "realm",
    "kdc",
    "krb5_conf",
    "keytab_file",
    "spn",
];
// Each method's share of `auth`'s params, arrays rather than slices: the compatibility gate maps
// every `&[&str]` list of this file to an object of the config.
const ENTRA_FIELDS: [&str; 8] = [
    "tenant_id",
    "client_id",
    "client_secret_env",
    "client_certificate_file",
    "managed_identity",
    "token_env",
    "token_file",
    "authority",
];
const KERBEROS_FIELDS: [&str; 5] = ["realm", "kdc", "krb5_conf", "keytab_file", "spn"];

fn or<T: PartialEq + Default>(v: T, def: T) -> T {
    if v == T::default() { def } else { v }
}

/// How the connection is encrypted (`encrypt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MssqlEncrypt {
    /// `on` (the default): TLS negotiated in TDS's pre-login, refused by a server that cannot.
    #[default]
    On,
    /// `strict`: TDS 8, TLS first.
    Strict,
    /// `off`: none; a server that requires it refuses the connection.
    Off,
}

/// A login other than SQL authentication's (`auth`, I206b; fit's `Auth`): Kerberos, NTLMv2 or Entra ID.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MssqlAuth {
    /// `method` (required): `entra`, `kerberos` or `ntlm`.
    pub method: String,
    /// `tenant_id` (entra).
    pub tenant_id: String,
    /// `client_id` (entra).
    pub client_id: String,
    /// `client_secret_env` (entra).
    pub client_secret_env: String,
    /// `client_certificate_file` (entra).
    pub client_certificate_file: String,
    /// `managed_identity` (entra).
    pub managed_identity: bool,
    /// `token_env` (entra).
    pub token_env: String,
    /// `token_file` (entra).
    pub token_file: String,
    /// `authority` (entra): [`DEFAULT_MSSQL_AUTHORITY`] when empty.
    pub authority: String,
    /// `realm` (kerberos).
    pub realm: String,
    /// `kdc` (kerberos).
    pub kdc: Vec<String>,
    /// `krb5_conf` (kerberos): [`DEFAULT_MSSQL_KRB5_CONF`] when empty.
    pub krb5_conf: String,
    /// `keytab_file` (kerberos).
    pub keytab_file: String,
    /// `spn` (kerberos).
    pub spn: String,
}

/// How to reach SQL Server, the source's and the sink's alike (fit's `ConnParams`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MssqlConn {
    /// `address`: [`DEFAULT_MSSQL_ADDRESS`] when empty.
    pub address: String,
    /// `username`: the SQL login (or, with `auth`, the Windows account).
    pub username: String,
    /// `password_env`: the environment variable holding the password.
    pub password_env: String,
    /// `database`: required by the source; the login's default for the sink when empty.
    pub database: String,
    /// `encrypt`.
    pub encrypt: MssqlEncrypt,
    /// `ca_file`: the CAs the server's certificate is checked against.
    pub ca_file: String,
    /// `server_name`: the name the server's certificate must have.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_MSSQL_TIMEOUT`].
    pub timeout: Duration,
    /// `auth`: SQL authentication when `None`.
    pub auth: Option<MssqlAuth>,
}

impl MssqlConn {
    /// `address`, or its default.
    #[must_use]
    pub fn address(&self) -> &str {
        if self.address.is_empty() {
            DEFAULT_MSSQL_ADDRESS
        } else {
            &self.address
        }
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        or(self.timeout, DEFAULT_MSSQL_TIMEOUT)
    }
}

/// The source `mssql`'s params (fit's `syncmssql.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MssqlSource {
    /// How to reach SQL Server.
    pub conn: MssqlConn,
    /// `tables`: schema.table globs; every table with CDC (or change tracking) when empty.
    pub tables: Vec<String>,
    /// `exclude`: schema.table globs left out.
    pub exclude: Vec<String>,
    /// `keys`: key columns by schema.table, in place of the primary key.
    pub keys: BTreeMap<String, Vec<String>>,
    /// `mode`: `cdc` when empty; `change_tracking`.
    pub mode: String,
    /// `snapshot`: `initial` when empty; `always` or `never`.
    pub snapshot: String,
    /// `batch_size`: 0 for [`DEFAULT_MSSQL_BATCH_SIZE`].
    pub batch_size: usize,
    /// `poll_interval`: zero for [`DEFAULT_MSSQL_POLL_INTERVAL`].
    pub poll_interval: Duration,
    /// `window_transactions`: 0 for [`DEFAULT_MSSQL_WINDOW_TRANSACTIONS`].
    pub window_transactions: usize,
    /// `window_rows`: 0 for [`DEFAULT_MSSQL_WINDOW_ROWS`].
    pub window_rows: usize,
}

impl MssqlSource {
    /// Whether changes come from change tracking rather than CDC.
    #[must_use]
    pub fn change_tracking(&self) -> bool {
        self.mode == "change_tracking"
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
        or(self.batch_size, DEFAULT_MSSQL_BATCH_SIZE)
    }

    /// `poll_interval`, or its default.
    #[must_use]
    pub fn poll_interval(&self) -> Duration {
        or(self.poll_interval, DEFAULT_MSSQL_POLL_INTERVAL)
    }

    /// `window_transactions`, or its default.
    #[must_use]
    pub fn window_transactions(&self) -> usize {
        or(self.window_transactions, DEFAULT_MSSQL_WINDOW_TRANSACTIONS)
    }

    /// `window_rows`, or its default.
    #[must_use]
    pub fn window_rows(&self) -> usize {
        or(self.window_rows, DEFAULT_MSSQL_WINDOW_ROWS)
    }
}

/// The sink `mssql`'s params (fit's `syncmssql.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MssqlSink {
    /// How to reach SQL Server.
    pub conn: MssqlConn,
    /// `table`: a template of `{namespace}` (or `{$namespace}`); [`DEFAULT_MSSQL_TABLE`] when
    /// empty.
    pub table: String,
    /// `upsert`: `merge` when empty; `update_insert`.
    pub upsert: String,
    /// `identity_insert`.
    pub identity_insert: bool,
    /// `transactions`: `source` when empty; `batch`.
    pub transactions: String,
    /// `ddl`: `report` when empty; `stop`.
    pub ddl: String,
    /// `checkpoint`: `file` when empty; `sink`.
    pub checkpoint: String,
    /// `checkpoint_table`: [`DEFAULT_MSSQL_CHECKPOINT_TABLE`] when empty.
    pub checkpoint_table: String,
    /// `bulk_rows`: 0 for [`DEFAULT_MSSQL_BULK_ROWS`].
    pub bulk_rows: usize,
}

impl MssqlSink {
    /// `table`, or its default.
    #[must_use]
    pub fn table(&self) -> &str {
        if self.table.is_empty() {
            DEFAULT_MSSQL_TABLE
        } else {
            &self.table
        }
    }

    /// Whether rows are written by `MERGE` (the default) rather than an update then an insert.
    #[must_use]
    pub fn merge(&self) -> bool {
        self.upsert != "update_insert"
    }

    /// Whether every batch is one transaction.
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
            DEFAULT_MSSQL_CHECKPOINT_TABLE
        } else {
            &self.checkpoint_table
        }
    }

    /// `bulk_rows`, or its default.
    #[must_use]
    pub fn bulk_rows(&self) -> usize {
        or(self.bulk_rows, DEFAULT_MSSQL_BULK_ROWS)
    }
}

/// Whether `s` is an environment variable's name (fit's `envName`).
fn env_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c == b'_' || c.is_ascii_alphabetic())
        && b.all(|c| c == b'_' || c.is_ascii_alphanumeric())
}

fn env_at(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> String {
    match text_at(d, o, key) {
        Some((s, off)) => {
            if !s.is_empty() && !env_name(&s) {
                d.error(
                    off,
                    &o.at(key),
                    format!("{s:?} is not an environment variable's name"),
                );
            }
            s
        }
        None => String::new(),
    }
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

fn as_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn auth(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<MssqlAuth> {
    let mut o = d.object(n, path)?;
    let mut a = MssqlAuth::default();
    if let Some(v) = o.require(d, "method") {
        let at = o.at("method");
        if let Some(m) = d.string(v, &at) {
            if ["entra", "kerberos", "ntlm"].contains(&m.as_str()) {
                a.method = m;
            } else {
                d.error(
                    v.off,
                    &at,
                    format!("{m:?} is not one of entra, kerberos, ntlm"),
                );
            }
        }
    }
    // Each method's params; the others' refused.
    let own: &[&str] = match a.method.as_str() {
        "entra" => &ENTRA_FIELDS,
        "kerberos" => &KERBEROS_FIELDS,
        _ => &[],
    };
    for f in ENTRA_FIELDS.iter().chain(&KERBEROS_FIELDS) {
        if !a.method.is_empty() && !own.contains(f) {
            if let Some(off) = o.key_off(f) {
                d.error(
                    off,
                    &o.at(f),
                    format!("{f} is not a param of method {}", a.method),
                );
            }
        }
    }
    for (key, field) in [
        ("tenant_id", &mut a.tenant_id),
        ("client_id", &mut a.client_id),
        ("client_certificate_file", &mut a.client_certificate_file),
        ("token_file", &mut a.token_file),
        ("authority", &mut a.authority),
        ("realm", &mut a.realm),
        ("krb5_conf", &mut a.krb5_conf),
        ("keytab_file", &mut a.keytab_file),
        ("spn", &mut a.spn),
    ] {
        if let Some((s, _)) = text_at(d, &mut o, key) {
            *field = s;
        }
    }
    a.client_secret_env = env_at(d, &mut o, "client_secret_env");
    a.token_env = env_at(d, &mut o, "token_env");
    a.managed_identity = boolean(d, &mut o, "managed_identity");
    if let Some(v) = o.take("kdc") {
        let at = o.at("kdc");
        for (i, (off, k)) in d.strings(v, &at).into_iter().enumerate() {
            if k.trim().is_empty() || k.contains(['/', '@', ',']) {
                d.error(
                    off,
                    &join_index(&at, i),
                    format!("{k:?} is not a host or host:port"),
                );
            } else {
                a.kdc.push(k);
            }
        }
    }
    if a.method == "entra" {
        let ways = [
            !a.client_secret_env.is_empty(),
            !a.client_certificate_file.is_empty(),
            a.managed_identity,
            !a.token_env.is_empty(),
            !a.token_file.is_empty(),
        ]
        .into_iter()
        .filter(|b| *b)
        .count();
        if ways != 1 {
            d.error(
                o.off,
                path,
                "entra takes one of client_secret_env, client_certificate_file, managed_identity, token_env and token_file",
            );
        }
        if (!a.client_secret_env.is_empty() || !a.client_certificate_file.is_empty())
            && (a.tenant_id.is_empty() || a.client_id.is_empty())
        {
            d.error(
                o.off,
                path,
                "a service principal needs tenant_id and client_id",
            );
        }
    }
    o.finish(d, SYNC_MSSQL_AUTH_FIELDS, &[]);
    Some(a)
}

/// The connection params, from `o`, checked as far as they can be without the environment or
/// the files.
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> MssqlConn {
    let mut c = MssqlConn::default();
    for (key, field) in [
        ("address", &mut c.address),
        ("username", &mut c.username),
        ("database", &mut c.database),
        ("ca_file", &mut c.ca_file),
        ("server_name", &mut c.server_name),
    ] {
        if let Some((s, _)) = text_at(d, o, key) {
            *field = s;
        }
    }
    c.password_env = env_at(d, o, "password_env");
    c.encrypt = match choice(d, o, "encrypt", &["on", "strict", "off"]).as_str() {
        "strict" => MssqlEncrypt::Strict,
        "off" => MssqlEncrypt::Off,
        _ => MssqlEncrypt::On,
    };
    if c.encrypt == MssqlEncrypt::Off {
        for key in ["ca_file", "server_name"] {
            if let Some(off) = o.key_off(key) {
                d.error(off, &o.at(key), format!("{key} needs encrypt on or strict"));
            }
        }
    }
    c.timeout = duration(d, o, "timeout");
    if let Some(v) = o.take("auth") {
        c.auth = auth(d, v, &o.at("auth"));
    }
    match &c.auth {
        None if c.username.is_empty() => {
            d.error(
                o.off,
                &o.at("username"),
                "username is needed for SQL authentication",
            );
        }
        None if c.password_env.is_empty() => {
            d.error(
                o.off,
                &o.at("password_env"),
                "SQL authentication needs password_env",
            );
        }
        Some(a) if a.method == "entra" && !c.password_env.is_empty() => {
            d.error(o.off, &o.at("password_env"), "entra takes no password_env");
        }
        Some(a) if a.method == "entra" && c.encrypt == MssqlEncrypt::Off => {
            d.error(
                o.off,
                &o.at("encrypt"),
                "entra's token is not sent with encrypt off",
            );
        }
        Some(a) if a.method != "entra" && c.username.is_empty() => {
            d.error(
                o.off,
                &o.at("username"),
                format!("{} needs username", a.method),
            );
        }
        _ => {}
    }
    c
}

fn globs(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(v) = o.take(key) {
        let at = o.at(key);
        for (i, (off, g)) in d.strings(v, &at).into_iter().enumerate() {
            if g.is_empty() || path_match(&g, "").is_err() {
                d.error(
                    off,
                    &join_index(&at, i),
                    format!("{g:?} is not a schema.table glob"),
                );
            } else {
                out.push(g);
            }
        }
    }
    out
}

/// The source `mssql`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> MssqlSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return MssqlSource::default();
    };
    let mut s = MssqlSource {
        conn: conn(d, &mut o),
        ..MssqlSource::default()
    };
    if s.conn.database.is_empty() {
        d.error(
            o.off,
            &o.at("database"),
            "database is needed: the database whose tables are read",
        );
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
                if cols.is_empty() || cols.iter().any(String::is_empty) {
                    d.error(m.value.off, &cat, "a key names its columns");
                }
                s.keys.insert(m.key.clone(), cols);
            }
        } else {
            d.error(
                v.off,
                &at,
                "expected an object of column lists by schema.table",
            );
        }
    }
    s.mode = choice(d, &mut o, "mode", &["cdc", "change_tracking"]);
    s.snapshot = choice(d, &mut o, "snapshot", &["initial", "always", "never"]);
    s.batch_size = count(d, &mut o, "batch_size", as_i64(MAX_MSSQL_BATCH_SIZE));
    s.poll_interval = duration(d, &mut o, "poll_interval");
    s.window_transactions = count(
        d,
        &mut o,
        "window_transactions",
        as_i64(MAX_MSSQL_WINDOW_TRANSACTIONS),
    );
    s.window_rows = count(d, &mut o, "window_rows", as_i64(MAX_MSSQL_WINDOW_ROWS));
    o.finish(d, SYNC_MSSQL_SOURCE_FIELDS, &[]);
    s
}

/// The sink `mssql`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> MssqlSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return MssqlSink::default();
    };
    let mut s = MssqlSink {
        conn: conn(d, &mut o),
        ..MssqlSink::default()
    };
    if let Some((t, toff)) = text_at(d, &mut o, "table") {
        if !t.is_empty() && t.trim().is_empty() {
            d.error(toff, &o.at("table"), "the table is empty");
        }
        s.table = t;
    }
    s.upsert = choice(d, &mut o, "upsert", &["merge", "update_insert"]);
    s.identity_insert = boolean(d, &mut o, "identity_insert");
    s.transactions = choice(d, &mut o, "transactions", &["source", "batch"]);
    s.ddl = choice(d, &mut o, "ddl", &["report", "stop"]);
    s.checkpoint = choice(d, &mut o, "checkpoint", &["file", "sink"]);
    if let Some((t, _)) = text_at(d, &mut o, "checkpoint_table") {
        s.checkpoint_table = t;
    }
    s.bulk_rows = count(d, &mut o, "bulk_rows", i64::MAX);
    o.finish(d, SYNC_MSSQL_SINK_FIELDS, &[]);
    s
}
