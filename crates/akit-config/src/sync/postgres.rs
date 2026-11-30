//! The `postgres` source's params (I185, fit's I178: `sync/postgres`'s `Source`) and the sink's
//! (I187, fit's I180: `sync/postgres/sink`'s `Sink`), read with fit's fields, defaults, bounds and
//! checks. The connector itself is `akit-sync-postgres`'s.
//!
//! What is left out is kept empty or zero; the methods give fit's defaults for it. What can only
//! be checked where the pipeline runs is checked when the module loads (`akit validate` loads
//! it): the password's variable set, the TLS files read, `spool_dir` a directory.
//!
//! The connection's params ([`PostgresConn`]) are the source's and the sink's; the sink's
//! `database` is optional (the user's name, as the server has it), and its `timeout` its own.
//! `snapshot` (`initial`, the default, or `never`), `snapshot_parallel` and `chunk_rows` are the
//! snapshot's (I186, fit's I179).

use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{boolean, bytes, count, duration, text_at};

use super::wasm::{empty as empty_params, params_of as params_or_empty};

/// fit's source `DefaultStatusInterval`.
pub const DEFAULT_POSTGRES_STATUS_INTERVAL: Duration = Duration::from_secs(10);
/// fit's source `DefaultLagWarning`: 1 GiB.
pub const DEFAULT_POSTGRES_LAG_WARNING: u64 = 1 << 30;
/// fit's source `connect_timeout` default.
pub const DEFAULT_POSTGRES_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The address when none is given (fit's).
pub const DEFAULT_POSTGRES_ADDRESS: &str = "127.0.0.1:5432";
/// fit's source `DefaultChunkRows`: the rows of a chunk of the snapshot.
pub const DEFAULT_POSTGRES_CHUNK_ROWS: i64 = 100_000;
/// fit's source `DefaultParallel`: the snapshot's chunks read at once.
pub const DEFAULT_POSTGRES_SNAPSHOT_PARALLEL: usize = 4;
/// The most `snapshot_parallel` takes (fit's `max:"64"`).
pub const MAX_POSTGRES_SNAPSHOT_PARALLEL: i64 = 64;
/// The sink's `timeout` default (fit's `DefaultTimeout`).
pub const DEFAULT_POSTGRES_SINK_TIMEOUT: Duration = Duration::from_secs(60);
/// The sink's `table` default.
pub const DEFAULT_POSTGRES_TABLE: &str = "{namespace}";
/// The sink's `copy_min_rows` default (fit's `DefaultCopyMinRows`).
pub const DEFAULT_POSTGRES_COPY_MIN_ROWS: usize = 100;
/// The sink's `max_statement_rows` default (fit's `DefaultMaxStatementRows`).
pub const DEFAULT_POSTGRES_MAX_STATEMENT_ROWS: usize = 1000;
/// The most `max_statement_rows` takes: a statement's most parameters.
pub const MAX_POSTGRES_STATEMENT_ROWS: i64 = 65_535;
/// The sink's `checkpoint_table` default (fit's `_fit_sync_checkpoints`, named for akit).
pub const DEFAULT_POSTGRES_CHECKPOINT_TABLE: &str = "_akit_sync_checkpoints";

pub(crate) const SYNC_POSTGRES_SOURCE_FIELDS: &[&str] = &[
    "address",
    "user",
    "password_env",
    "database",
    "sslmode",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "channel_binding",
    "connect_timeout",
    "publication",
    "slot",
    "tables",
    "create",
    "snapshot",
    "snapshot_parallel",
    "chunk_rows",
    "streaming",
    "spool_dir",
    "status_interval",
    "lag_warning",
];

/// The sink's params: the connection's ([`PostgresConn`]), then its own.
pub(crate) const SYNC_POSTGRES_SINK_FIELDS: &[&str] = &[
    "address",
    "user",
    "password_env",
    "database",
    "sslmode",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "channel_binding",
    "timeout",
    "table",
    "key_columns",
    "transactions",
    "checkpoint",
    "checkpoint_table",
    "copy",
    "copy_min_rows",
    "max_statement_rows",
];

// Values, not fields: arrays, which the compatibility gate's scan of field lists leaves.
const SSL_MODES: [&str; 4] = ["disable", "require", "verify-ca", "verify-full"];
const CHANNEL_BINDINGS: [&str; 3] = ["prefer", "require", "disable"];
const STREAMINGS: [&str; 2] = ["auto", "off"];
const SNAPSHOTS: [&str; 2] = ["initial", "never"];
const TRANSACTIONS: [&str; 2] = ["batch", "source"];
const CHECKPOINTS: [&str; 2] = ["file", "sink"];
const COPIES: [&str; 3] = ["auto", "always", "never"];

fn or<T: PartialEq + Default>(v: T, def: T) -> T {
    if v == T::default() { def } else { v }
}

/// How a connection to PostgreSQL is made: the params the source and the sink `postgres` share
/// (fit's).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PostgresConn {
    /// `address`: `host:port`, or a host (port 5432); [`DEFAULT_POSTGRES_ADDRESS`] when empty.
    pub address: String,
    /// `user` (required).
    pub user: String,
    /// `password_env`: the variable holding the password, read when the module loads; none
    /// when empty.
    pub password_env: String,
    /// `database`: required for the source.
    pub database: String,
    /// `sslmode`: `disable`, `require`, `verify-ca` or `verify-full` (when empty).
    pub sslmode: String,
    /// `ca_file`: the roots the server's certificate is checked against, the system's when
    /// empty.
    pub ca_file: String,
    /// `cert_file`: a client certificate, with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s key.
    pub key_file: String,
    /// `server_name`: the name the certificate must have, `address`'s host when empty.
    pub server_name: String,
    /// `channel_binding`: `prefer` (when empty), `require` or `disable`.
    pub channel_binding: String,
}

impl PostgresConn {
    /// `address`, or its default.
    #[must_use]
    pub fn address(&self) -> &str {
        if self.address.is_empty() {
            DEFAULT_POSTGRES_ADDRESS
        } else {
            &self.address
        }
    }

    /// `sslmode`, or its default.
    #[must_use]
    pub fn sslmode(&self) -> &str {
        if self.sslmode.is_empty() {
            "verify-full"
        } else {
            &self.sslmode
        }
    }

    /// `channel_binding`, or its default.
    #[must_use]
    pub fn channel_binding(&self) -> &str {
        if self.channel_binding.is_empty() {
            "prefer"
        } else {
            &self.channel_binding
        }
    }
}

/// The source `postgres`'s params (fit's `syncpostgres.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PostgresSource {
    /// The connection.
    pub conn: PostgresConn,
    /// `connect_timeout`: zero for [`DEFAULT_POSTGRES_CONNECT_TIMEOUT`].
    pub connect_timeout: Duration,
    /// `publication` (required): 1 to 63 bytes.
    pub publication: String,
    /// `slot` (required): 1 to 63 lowercase letters, digits and underscores.
    pub slot: String,
    /// `tables`, as written: `schema.table`, or `table` in `public`; required with `create`.
    pub tables: Vec<String>,
    /// `create`: the publication and the slot made when missing.
    pub create: bool,
    /// `snapshot`: `initial` (when empty) or `never`.
    pub snapshot: String,
    /// `snapshot_parallel`: 0 for [`DEFAULT_POSTGRES_SNAPSHOT_PARALLEL`], at most 64.
    pub snapshot_parallel: usize,
    /// `chunk_rows`: 0 for [`DEFAULT_POSTGRES_CHUNK_ROWS`].
    pub chunk_rows: i64,
    /// `streaming`: `auto` (when empty) or `off`.
    pub streaming: String,
    /// `spool_dir`: the system's temporary directory when empty.
    pub spool_dir: String,
    /// `status_interval`: zero for [`DEFAULT_POSTGRES_STATUS_INTERVAL`].
    pub status_interval: Duration,
    /// `lag_warning`, in bytes: 0 for [`DEFAULT_POSTGRES_LAG_WARNING`].
    pub lag_warning: u64,
}

impl PostgresSource {
    /// `connect_timeout`, or its default.
    #[must_use]
    pub fn connect_timeout(&self) -> Duration {
        or(self.connect_timeout, DEFAULT_POSTGRES_CONNECT_TIMEOUT)
    }

    /// `status_interval`, or its default.
    #[must_use]
    pub fn status_interval(&self) -> Duration {
        or(self.status_interval, DEFAULT_POSTGRES_STATUS_INTERVAL)
    }

    /// `lag_warning`, or its default.
    #[must_use]
    pub fn lag_warning(&self) -> u64 {
        or(self.lag_warning, DEFAULT_POSTGRES_LAG_WARNING)
    }

    /// Whether `snapshot` is `never`: no snapshot, the changes alone.
    #[must_use]
    pub fn snapshot_never(&self) -> bool {
        self.snapshot == "never"
    }

    /// `snapshot_parallel`, or its default.
    #[must_use]
    pub fn snapshot_parallel(&self) -> usize {
        or(self.snapshot_parallel, DEFAULT_POSTGRES_SNAPSHOT_PARALLEL)
    }

    /// `chunk_rows`, or its default.
    #[must_use]
    pub fn chunk_rows(&self) -> i64 {
        if self.chunk_rows <= 0 {
            DEFAULT_POSTGRES_CHUNK_ROWS
        } else {
            self.chunk_rows
        }
    }

    /// Whether `streaming` is `off`.
    #[must_use]
    pub fn streaming_off(&self) -> bool {
        self.streaming == "off"
    }

    /// `tables`, each split into its schema and its name.
    #[must_use]
    pub fn table_names(&self) -> Vec<(String, String)> {
        self.tables
            .iter()
            .map(|t| {
                let (s, n) = split_table(t);
                (s.to_owned(), n.to_owned())
            })
            .collect()
    }
}

/// The sink `postgres`'s params (fit's `syncpgsink.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PostgresSink {
    /// The connection; `database` optional.
    pub conn: PostgresConn,
    /// `timeout`: zero for [`DEFAULT_POSTGRES_SINK_TIMEOUT`].
    pub timeout: Duration,
    /// `table`: a template of `{namespace}` (or `{$namespace}`), no other brace;
    /// [`DEFAULT_POSTGRES_TABLE`] when empty.
    pub table: String,
    /// `key_columns`: the key's fields when empty.
    pub key_columns: Vec<String>,
    /// `transactions`: `batch` (when empty, unless `checkpoint` is `sink`) or `source`.
    pub transactions: String,
    /// `checkpoint`: `file` (when empty) or `sink`.
    pub checkpoint: String,
    /// `checkpoint_table`: [`DEFAULT_POSTGRES_CHECKPOINT_TABLE`] when empty.
    pub checkpoint_table: String,
    /// `copy`: `auto` (when empty), `always` or `never`.
    pub copy: String,
    /// `copy_min_rows`: 0 for [`DEFAULT_POSTGRES_COPY_MIN_ROWS`].
    pub copy_min_rows: usize,
    /// `max_statement_rows`: 0 for [`DEFAULT_POSTGRES_MAX_STATEMENT_ROWS`].
    pub max_statement_rows: usize,
}

impl PostgresSink {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        or(self.timeout, DEFAULT_POSTGRES_SINK_TIMEOUT)
    }

    /// `table`, or its default.
    #[must_use]
    pub fn table(&self) -> &str {
        if self.table.is_empty() {
            DEFAULT_POSTGRES_TABLE
        } else {
            &self.table
        }
    }

    /// Whether the checkpoint is kept in the sink's table too (`checkpoint: sink`).
    #[must_use]
    pub fn checkpoint_in_sink(&self) -> bool {
        self.checkpoint == "sink"
    }

    /// Whether each source transaction is one of the server's: `transactions: source`, which
    /// `checkpoint: sink` implies.
    #[must_use]
    pub fn source_transactions(&self) -> bool {
        self.transactions == "source" || self.checkpoint_in_sink()
    }

    /// `checkpoint_table`, or its default.
    #[must_use]
    pub fn checkpoint_table(&self) -> &str {
        if self.checkpoint_table.is_empty() {
            DEFAULT_POSTGRES_CHECKPOINT_TABLE
        } else {
            &self.checkpoint_table
        }
    }

    /// Whether a run of `rows` upserts is copied, as `copy` and `copy_min_rows` say.
    #[must_use]
    pub fn copies(&self, rows: usize) -> bool {
        match self.copy.as_str() {
            "always" => true,
            "never" => false,
            _ => rows >= or(self.copy_min_rows, DEFAULT_POSTGRES_COPY_MIN_ROWS),
        }
    }

    /// `max_statement_rows`, or its default.
    #[must_use]
    pub fn max_statement_rows(&self) -> usize {
        or(self.max_statement_rows, DEFAULT_POSTGRES_MAX_STATEMENT_ROWS)
    }
}

/// Splits `schema.table` at its first dot; a table alone is in `public` (fit's `splitTable`).
#[must_use]
pub fn split_table(t: &str) -> (&str, &str) {
    t.split_once('.').unwrap_or(("public", t))
}

/// Whether `s` is a slot's name: 1 to 63 lowercase letters, digits and underscores.
fn slot_name(s: &str) -> bool {
    (1..=63).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

/// Whether `a` is a host and port as Go's `net.SplitHostPort` reads one, its port a number: what
/// fit's check lets through when `a` has a colon.
fn host_port(a: &str) -> bool {
    let (host, port) = match a.strip_prefix('[') {
        Some(r) => match r.split_once("]:") {
            Some((h, p)) => (h, p),
            None => return false,
        },
        None => match a.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => (h, p),
            _ => return false,
        },
    };
    !host.is_empty() && port.parse::<u16>().is_ok()
}

/// An enum member: one of `values`, or `None` when left out or not one of them (an error then).
fn one_of(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, values: &[&str]) -> Option<String> {
    let (s, off) = text_at(d, o, key)?;
    if values.contains(&s.as_str()) {
        return Some(s);
    }
    let list = values
        .iter()
        .map(|v| format!("{v:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    d.error(off, &o.at(key), format!("{s:?} is not one of {list}"));
    None
}

/// The connection's params, `database` required when `need_database`.
pub(super) fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>, need_database: bool) -> PostgresConn {
    let mut c = PostgresConn::default();
    if let Some((a, off)) = text_at(d, o, "address") {
        if a.contains(':') && !host_port(&a) {
            d.error(
                off,
                &o.at("address"),
                format!("{a:?} is not a host and port"),
            );
        }
        c.address = a;
    }
    if let Some(v) = o.require(d, "user") {
        c.user = d.string(v, &o.at("user")).unwrap_or_default();
    }
    if let Some((e, off)) = text_at(d, o, "password_env") {
        if !e.is_empty() && !crate::assistant::env_name(&e) {
            d.error(
                off,
                &o.at("password_env"),
                format!("{e:?} is not an environment variable's name"),
            );
        }
        c.password_env = e;
    }
    if need_database {
        if let Some(v) = o.require(d, "database") {
            c.database = d.string(v, &o.at("database")).unwrap_or_default();
        }
    } else if let Some((s, _)) = text_at(d, o, "database") {
        c.database = s;
    }
    c.sslmode = one_of(d, o, "sslmode", &SSL_MODES).unwrap_or_default();
    let mut files: Vec<(&str, usize)> = Vec::new();
    for (key, field) in [
        ("ca_file", &mut c.ca_file),
        ("cert_file", &mut c.cert_file),
        ("key_file", &mut c.key_file),
        ("server_name", &mut c.server_name),
    ] {
        if let Some((s, off)) = text_at(d, o, key) {
            if !s.is_empty() {
                files.push((key, off));
            }
            *field = s;
        }
    }
    let cb = text_at(d, o, "channel_binding");
    if let Some((s, off)) = &cb {
        if CHANNEL_BINDINGS.contains(&s.as_str()) {
            c.channel_binding.clone_from(s);
        } else {
            d.error(
                *off,
                &o.at("channel_binding"),
                format!(
                    "{s:?} is not one of {}",
                    CHANNEL_BINDINGS
                        .iter()
                        .map(|v| format!("{v:?}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
    }
    if c.sslmode == "disable" {
        for (key, off) in files {
            d.error(
                off,
                &o.at(key),
                format!("{key} needs TLS, which sslmode disable turns off"),
            );
        }
        if let Some((s, off)) = &cb {
            if s == "require" {
                d.error(
                    *off,
                    &o.at("channel_binding"),
                    "channel binding needs TLS, which sslmode disable turns off",
                );
            }
        }
    } else if c.cert_file.is_empty() != c.key_file.is_empty() {
        let off = files
            .iter()
            .find(|(k, _)| *k == "cert_file" || *k == "key_file")
            .map_or(o.off, |(_, off)| *off);
        d.error(
            off,
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    c
}

/// The source `postgres`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> PostgresSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return PostgresSource::default();
    };
    let mut s = PostgresSource {
        conn: conn(d, &mut o, true),
        ..PostgresSource::default()
    };
    s.connect_timeout = duration(d, &mut o, "connect_timeout");
    if let Some(v) = o.require(d, "publication") {
        let at = o.at("publication");
        if let Some(p) = d.string(v, &at) {
            if p.is_empty() || p.len() > 63 || p.contains('\0') {
                d.error(
                    v.off,
                    &at,
                    format!("{p:?} is not a publication's name: 1 to 63 bytes"),
                );
            }
            s.publication = p;
        }
    }
    if let Some(v) = o.require(d, "slot") {
        let at = o.at("slot");
        if let Some(p) = d.string(v, &at) {
            if !slot_name(&p) {
                d.error(
                    v.off,
                    &at,
                    format!(
                        "{p:?} is not a slot's name: 1 to 63 lowercase letters, digits and underscores"
                    ),
                );
            }
            s.slot = p;
        }
    }
    let tables_off = o.off;
    if let Some(v) = o.take("tables") {
        let at = o.at("tables");
        let mut seen: Vec<String> = Vec::new();
        for (i, (toff, t)) in d.strings(v, &at).into_iter().enumerate() {
            let (schema, name) = split_table(&t);
            let full = format!("{schema}.{name}");
            if schema.is_empty() || name.is_empty() || t.contains('\0') || seen.contains(&full) {
                d.error(
                    toff,
                    &join_index(&at, i),
                    format!("{t:?} is not schema.table or table, or is named twice"),
                );
            }
            seen.push(full);
            s.tables.push(t);
        }
    }
    s.create = boolean(d, &mut o, "create");
    if s.create && s.tables.is_empty() {
        d.error(
            tables_off,
            &o.at("tables"),
            "create needs the tables the publication is made for",
        );
    }
    s.snapshot = one_of(d, &mut o, "snapshot", &SNAPSHOTS).unwrap_or_default();
    if let Some(v) = o.take("snapshot_parallel") {
        s.snapshot_parallel = d
            .int(
                v,
                &o.at("snapshot_parallel"),
                0,
                MAX_POSTGRES_SNAPSHOT_PARALLEL,
            )
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(0);
    }
    if let Some(v) = o.take("chunk_rows") {
        s.chunk_rows = d.int(v, &o.at("chunk_rows"), 0, i64::MAX).unwrap_or(0);
    }
    s.streaming = one_of(d, &mut o, "streaming", &STREAMINGS).unwrap_or_default();
    if let Some((dir, _)) = text_at(d, &mut o, "spool_dir") {
        s.spool_dir = dir;
    }
    s.status_interval = duration(d, &mut o, "status_interval");
    s.lag_warning = bytes(d, &mut o, "lag_warning");
    o.finish(d, SYNC_POSTGRES_SOURCE_FIELDS, &[]);
    s
}

/// The sink `postgres`'s params.
pub(super) fn sink(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> PostgresSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return PostgresSink::default();
    };
    let mut s = PostgresSink {
        conn: conn(d, &mut o, false),
        ..PostgresSink::default()
    };
    s.timeout = duration(d, &mut o, "timeout");
    if let Some((t, toff)) = text_at(d, &mut o, "table") {
        let canon = t.replace("{$namespace}", "{namespace}");
        if canon.replace("{namespace}", "").contains(['{', '}']) {
            d.error(
                toff,
                &o.at("table"),
                format!("{t:?} has a brace other than {{namespace}}'s (or {{$namespace}}'s)"),
            );
        }
        s.table = t;
    }
    if let Some(v) = o.take("key_columns") {
        let at = o.at("key_columns");
        for (i, (koff, k)) in d.strings(v, &at).into_iter().enumerate() {
            if k.is_empty() {
                d.error(koff, &join_index(&at, i), "a column without a name");
            } else if s.key_columns.contains(&k) {
                d.error(koff, &join_index(&at, i), format!("{k} is named twice"));
            }
            s.key_columns.push(k);
        }
    }
    let tx_off = o.off;
    s.transactions = one_of(d, &mut o, "transactions", &TRANSACTIONS).unwrap_or_default();
    s.checkpoint = one_of(d, &mut o, "checkpoint", &CHECKPOINTS).unwrap_or_default();
    if s.checkpoint_in_sink() && s.transactions == "batch" {
        d.error(
            tx_off,
            &o.at("transactions"),
            "batch cannot go with checkpoint sink: a batch's transaction may end inside a source transaction",
        );
    }
    if let Some((t, toff)) = text_at(d, &mut o, "checkpoint_table") {
        if !t.is_empty() && (t.starts_with('.') || t.ends_with('.') || t.contains('\0')) {
            d.error(
                toff,
                &o.at("checkpoint_table"),
                format!("{t:?} is not a table's name: schema.table or table"),
            );
        }
        s.checkpoint_table = t;
    }
    s.copy = one_of(d, &mut o, "copy", &COPIES).unwrap_or_default();
    s.copy_min_rows = count(d, &mut o, "copy_min_rows", i64::MAX);
    s.max_statement_rows = count(d, &mut o, "max_statement_rows", MAX_POSTGRES_STATEMENT_ROWS);
    o.finish(d, SYNC_POSTGRES_SINK_FIELDS, &[]);
    s
}
