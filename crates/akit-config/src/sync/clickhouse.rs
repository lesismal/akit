//! The `clickhouse` sink's and source's params (I177, fit's I170: `sync/clickhouse`), read with
//! fit's fields, defaults, bounds and checks. The connectors are `akit-sync-clickhouse`'s, which
//! read the password from its environment variable and the TLS files when they load (`akit
//! validate` loads them), as fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::collections::BTreeMap;
use std::time::Duration;

use super::transform::{env_name, one_of};
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{boolean, bytes, count, duration, text_at};

/// fit's `DefaultTimeout`: one request, from connecting to the end of its answer.
pub const DEFAULT_CH_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's `DefaultMaxRequestBytes`: the most bytes of one INSERT's rows, 8 MiB.
pub const DEFAULT_CH_MAX_REQUEST_BYTES: usize = 8 << 20;
/// fit's `DefaultVersionColumn`.
pub const DEFAULT_CH_VERSION_COLUMN: &str = "_version";
/// fit's `DefaultDeletedColumn`.
pub const DEFAULT_CH_DELETED_COLUMN: &str = "_deleted";
/// fit's `DefaultPageRows`: the rows one query of the source reads.
pub const DEFAULT_CH_PAGE_ROWS: usize = 10_000;
/// The most `page_rows` may be (fit's schema).
pub const MAX_CH_PAGE_ROWS: usize = 1_000_000;
/// fit's `DefaultPollInterval`.
pub const DEFAULT_CH_POLL_INTERVAL: Duration = Duration::from_secs(5);

const SYNC_CH_SINK_FIELDS: &[&str] = &[
    "urls",
    "username",
    "password_env",
    "database",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "settings",
    "table",
    "plain",
    "version_column",
    "version_field",
    "deleted_column",
    "deletes",
    "max_request_bytes",
];

const SYNC_CH_SOURCE_FIELDS: &[&str] = &[
    "urls",
    "username",
    "password_env",
    "database",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "settings",
    "table",
    "query",
    "key",
    "cursor",
    "deleted_column",
    "namespace",
    "snapshot",
    "page_rows",
    "poll_interval",
    "chunk_rows",
];

/// The connection's params, which the sink and the source both have (fit's `ConnParams`), and
/// `settings`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClickHouseConn {
    /// `urls` (required): the server's HTTP interface, each `http` or `https` with a host, no
    /// query, fragment or user; a trailing `/` dropped.
    pub urls: Vec<String>,
    /// `username`, sent with basic authentication; the server's default user when empty.
    pub username: String,
    /// `password_env`: the variable holding `username`'s password, read when the pipeline
    /// loads; needs `username`.
    pub password_env: String,
    /// `database`: the database of a table named without one; the user's default when empty.
    pub database: String,
    /// `ca_file`: PEM certificates the server's is checked against, in place of the system's.
    pub ca_file: String,
    /// `cert_file`: a client certificate (PEM), with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s private key (PEM).
    pub key_file: String,
    /// `server_name`: the name the server's certificate must have, and the SNI sent.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_CH_TIMEOUT`].
    pub timeout: Duration,
    /// `settings`: ClickHouse settings sent with every query, by name.
    pub settings: BTreeMap<String, String>,
}

impl ClickHouseConn {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_CH_TIMEOUT
        } else {
            self.timeout
        }
    }
}

/// A piece of the sink's `table` template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChTablePart {
    /// Text as it is.
    Text(String),
    /// `{namespace}` (or `{$namespace}`): the record's namespace.
    Namespace,
}

/// How the sink writes deletes (`deletes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChDeletes {
    /// `flag`: a row with the deleted column set to 1.
    #[default]
    Flag,
    /// `delete`: a lightweight `DELETE` of the key's rows; inserts then not deduplicated.
    Delete,
    /// `ignore`: not written.
    Ignore,
}

/// The sink `clickhouse`'s params (fit's `syncclickhouse.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClickHouseSink {
    /// The connection's params and `settings`.
    pub conn: ClickHouseConn,
    /// `table`, parsed; `{namespace}` when left out.
    pub table: Vec<ChTablePart>,
    /// `plain`: rows written without the version and deleted columns.
    pub plain: bool,
    /// `version_column`: empty for [`DEFAULT_CH_VERSION_COLUMN`].
    pub version_column: String,
    /// `version_field`: a field of the row whose value is the version; the commit time when
    /// empty.
    pub version_field: String,
    /// `deleted_column`: empty for [`DEFAULT_CH_DELETED_COLUMN`].
    pub deleted_column: String,
    /// `deletes`.
    pub deletes: ChDeletes,
    /// `max_request_bytes`: 0 for [`DEFAULT_CH_MAX_REQUEST_BYTES`].
    pub max_request_bytes: usize,
}

impl ClickHouseSink {
    /// `version_column`, or its default.
    #[must_use]
    pub fn version_column(&self) -> &str {
        if self.version_column.is_empty() {
            DEFAULT_CH_VERSION_COLUMN
        } else {
            &self.version_column
        }
    }

    /// `deleted_column`, or its default.
    #[must_use]
    pub fn deleted_column(&self) -> &str {
        if self.deleted_column.is_empty() {
            DEFAULT_CH_DELETED_COLUMN
        } else {
            &self.deleted_column
        }
    }

    /// `max_request_bytes`, or its default.
    #[must_use]
    pub fn max_request_bytes(&self) -> usize {
        if self.max_request_bytes == 0 {
            DEFAULT_CH_MAX_REQUEST_BYTES
        } else {
            self.max_request_bytes
        }
    }
}

/// Where the source starts without a checkpoint (`snapshot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChSnapshot {
    /// `initial`: at the first row, reading what is there.
    #[default]
    Initial,
    /// `never`: after the greatest cursor value there now; needs `cursor`.
    Never,
}

/// The source `clickhouse`'s params (fit's `syncclickhouse.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClickHouseSource {
    /// The connection's params and `settings`.
    pub conn: ClickHouseConn,
    /// `table`: the table read; either it or `query`.
    pub table: String,
    /// `query`: a SELECT whose rows are read; either it or `table`.
    pub query: String,
    /// `key` (required): the columns that identify a row, in order.
    pub key: Vec<String>,
    /// `cursor`: a column polled by; none when empty.
    pub cursor: String,
    /// `deleted_column`: a column whose true value makes a row a delete; none when empty.
    pub deleted_column: String,
    /// `namespace`: the records'; `table`, or `clickhouse` for a query, when empty.
    pub namespace: String,
    /// `snapshot`.
    pub snapshot: ChSnapshot,
    /// `page_rows`, at most [`MAX_CH_PAGE_ROWS`]: 0 for [`DEFAULT_CH_PAGE_ROWS`].
    pub page_rows: usize,
    /// `poll_interval`: zero for [`DEFAULT_CH_POLL_INTERVAL`].
    pub poll_interval: Duration,
    /// `chunk_rows`: in a job, the rows of a chunk of the key; not split when 0.
    pub chunk_rows: u64,
}

impl ClickHouseSource {
    /// `page_rows`, or its default.
    #[must_use]
    pub fn page_rows(&self) -> usize {
        if self.page_rows == 0 {
            DEFAULT_CH_PAGE_ROWS
        } else {
            self.page_rows
        }
    }

    /// `poll_interval`, or its default.
    #[must_use]
    pub fn poll_interval(&self) -> Duration {
        if self.poll_interval.is_zero() {
            DEFAULT_CH_POLL_INTERVAL
        } else {
            self.poll_interval
        }
    }

    /// `namespace`, or its default: `table`, or `clickhouse` for a query.
    #[must_use]
    pub fn namespace(&self) -> &str {
        if !self.namespace.is_empty() {
            &self.namespace
        } else if !self.table.is_empty() {
            &self.table
        } else {
            "clickhouse"
        }
    }
}

/// Parses the sink's `table` template (fit's): `{namespace}` or `{$namespace}`, the rest text.
///
/// # Errors
///
/// A brace other than `{namespace}`'s.
pub fn parse_ch_table(t: &str) -> Result<Vec<ChTablePart>, String> {
    let canon = t.replace("{$namespace}", "{namespace}");
    let tmpl = if canon.is_empty() {
        "{namespace}"
    } else {
        canon.as_str()
    };
    if tmpl.replace("{namespace}", "").contains(['{', '}']) {
        return Err(format!(
            "{t:?} has a brace other than {{namespace}}'s (or {{$namespace}}'s)"
        ));
    }
    let mut parts = Vec::new();
    let mut rest = tmpl;
    while !rest.is_empty() {
        match rest.find("{namespace}") {
            Some(i) => {
                let text = rest.get(..i).unwrap_or_default();
                if !text.is_empty() {
                    parts.push(ChTablePart::Text(text.to_owned()));
                }
                parts.push(ChTablePart::Namespace);
                rest = rest.get(i.saturating_add(11)..).unwrap_or_default();
            }
            None => {
                parts.push(ChTablePart::Text(rest.to_owned()));
                break;
            }
        }
    }
    Ok(parts)
}

/// Whether `s` is an `http` or `https` URL of a host, with no query, fragment or user (fit's
/// check of `urls`), and it without a trailing `/`.
fn base_url(s: &str) -> Option<String> {
    let (scheme, rest) = s.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    if rest.contains(['?', '#']) || rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let host = rest.split('/').next().unwrap_or_default();
    if host.is_empty() || host.contains('@') || host.starts_with(':') {
        return None;
    }
    Some(s.strip_suffix('/').unwrap_or(s).to_owned())
}

/// Whether `s` is a setting's name (fit's `^[A-Za-z_][A-Za-z0-9_]*$`).
fn setting_name(s: &str) -> bool {
    env_name(s)
}

/// Reads the connection's params and `settings` of `o`, as fit's `NewConn` and
/// `checkSettings` check them.
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> ClickHouseConn {
    let mut c = ClickHouseConn::default();
    if let Some(v) = o.require(d, "urls") {
        let at = o.at("urls");
        let got = d.strings(v, &at);
        if got.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &at, "no URLs");
        }
        for (i, (uoff, u)) in got.into_iter().enumerate() {
            match base_url(&u) {
                Some(b) => c.urls.push(b),
                None => d.error(
                    uoff,
                    &join_index(&at, i),
                    format!("{u:?} is not an http or https URL of a host, with no query or user"),
                ),
            }
        }
    }
    let username = text_at(d, o, "username");
    let password_env = text_at(d, o, "password_env");
    let (user, user_at) = username.unwrap_or((String::new(), o.off));
    if let Some((name, at)) = &password_env {
        if !name.is_empty() {
            if !env_name(name) {
                d.error(
                    *at,
                    &o.at("password_env"),
                    format!("{name:?} is not an environment variable's name"),
                );
            }
            if user.is_empty() {
                d.error(*at, &o.at("password_env"), "password_env needs username");
            }
        }
    }
    if user.contains([':', '\r', '\n']) {
        d.error(
            user_at,
            &o.at("username"),
            "a username has no ':' or line breaks",
        );
    }
    c.username = user;
    c.password_env = password_env.map(|(p, _)| p).unwrap_or_default();
    for (key, field) in [
        ("database", &mut c.database),
        ("ca_file", &mut c.ca_file),
        ("cert_file", &mut c.cert_file),
        ("key_file", &mut c.key_file),
        ("server_name", &mut c.server_name),
    ] {
        if let Some((v, _)) = text_at(d, o, key) {
            *field = v;
        }
    }
    if c.cert_file.is_empty() != c.key_file.is_empty() {
        let at = o.key_off("cert_file").or(o.key_off("key_file"));
        d.error(
            at.unwrap_or(o.off),
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    c.timeout = duration(d, o, "timeout");
    if let Some(v) = o.take("settings") {
        let at = o.at("settings");
        for (off, k, val) in d.string_map(v, &at) {
            if !setting_name(&k) {
                d.error(off, &at, format!("{k:?} is not a setting's name"));
            } else if matches!(
                k.as_str(),
                "query" | "database" | "insert_deduplication_token" | "insert_deduplicate"
            ) || k.starts_with("param_")
            {
                d.error(off, &at, format!("{k} is the connector's to set"));
            } else {
                c.settings.insert(k, val);
            }
        }
    }
    c
}

/// The sink `clickhouse`'s params.
pub(super) fn sink(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> ClickHouseSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return ClickHouseSink::default();
    };
    let mut s = ClickHouseSink {
        conn: conn(d, &mut o),
        ..ClickHouseSink::default()
    };
    let (tmpl, at) = text_at(d, &mut o, "table").unwrap_or((String::new(), o.off));
    match parse_ch_table(&tmpl) {
        Ok(parts) => s.table = parts,
        Err(e) => d.error(at, &o.at("table"), e),
    }
    s.plain = boolean(d, &mut o, "plain");
    for (key, field) in [
        ("version_column", &mut s.version_column),
        ("version_field", &mut s.version_field),
        ("deleted_column", &mut s.deleted_column),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    let deletes_at = o.key_off("deletes").unwrap_or(o.off);
    s.deletes = match one_of(d, &mut o, "deletes", &["flag", "delete", "ignore"]) {
        Some(1) => ChDeletes::Delete,
        Some(2) => ChDeletes::Ignore,
        _ => ChDeletes::Flag,
    };
    if s.plain && s.deletes == ChDeletes::Flag {
        d.error(
            deletes_at,
            &o.at("deletes"),
            "plain rows have no deleted column: deletes must be delete or ignore",
        );
    }
    if s.plain && !s.version_field.is_empty() {
        let at = o.key_off("version_field").unwrap_or(o.off);
        d.error(at, &o.at("version_field"), "plain rows have no version");
    }
    s.max_request_bytes = count(d, &mut o, "max_request_bytes", i64::MAX);
    o.finish(d, SYNC_CH_SINK_FIELDS, &[]);
    s
}

/// The source `clickhouse`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> ClickHouseSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return ClickHouseSource::default();
    };
    let mut s = ClickHouseSource {
        conn: conn(d, &mut o),
        ..ClickHouseSource::default()
    };
    for (key, field) in [
        ("table", &mut s.table),
        ("query", &mut s.query),
        ("cursor", &mut s.cursor),
        ("deleted_column", &mut s.deleted_column),
        ("namespace", &mut s.namespace),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    if s.table.is_empty() == s.query.is_empty() {
        let at = o.key_off("table").or(o.key_off("query")).unwrap_or(o.off);
        d.error(at, &o.at("table"), "either table or query");
    }
    if let Some(v) = o.require(d, "key") {
        let at = o.at("key");
        let got = d.strings(v, &at);
        if got.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &at, "no key columns");
        }
        for (i, (koff, k)) in got.into_iter().enumerate() {
            if k.is_empty() || k == s.cursor {
                d.error(
                    koff,
                    &join_index(&at, i),
                    format!("{k:?} is empty or the cursor"),
                );
            }
            s.key.push(k);
        }
    }
    let snap_at = o.key_off("snapshot").unwrap_or(o.off);
    s.snapshot = match one_of(d, &mut o, "snapshot", &["initial", "never"]) {
        Some(1) => ChSnapshot::Never,
        _ => ChSnapshot::Initial,
    };
    if s.snapshot == ChSnapshot::Never && s.cursor.is_empty() {
        d.error(snap_at, &o.at("snapshot"), "never needs a cursor");
    }
    let max = i64::try_from(MAX_CH_PAGE_ROWS).unwrap_or(i64::MAX);
    s.page_rows = count(d, &mut o, "page_rows", max);
    s.poll_interval = duration(d, &mut o, "poll_interval");
    s.chunk_rows = bytes(d, &mut o, "chunk_rows");
    o.finish(d, SYNC_CH_SOURCE_FIELDS, &[]);
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn conf(sink: &str, source: &str) -> Result<crate::model::Config, String> {
        crate::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "clickhouse", "params": {source}}}, "sinks": [{{"name": "s", "sink": {{"module": "clickhouse", "params": {sink}}}}}]}}]}}}}"#
            ),
            None,
        )
        .map_err(|e| e.to_string())
    }

    #[test]
    fn tables() {
        assert_eq!(parse_ch_table(""), Ok(vec![ChTablePart::Namespace]));
        assert_eq!(
            parse_ch_table("x_{$namespace}_{namespace}y"),
            Ok(vec![
                ChTablePart::Text("x_".into()),
                ChTablePart::Namespace,
                ChTablePart::Text("_".into()),
                ChTablePart::Namespace,
                ChTablePart::Text("y".into()),
            ])
        );
        assert_eq!(
            parse_ch_table("db.t"),
            Ok(vec![ChTablePart::Text("db.t".into())])
        );
        assert!(parse_ch_table("{nope}").unwrap_err().contains("brace"));
        assert!(parse_ch_table("a}").is_err());
    }

    #[test]
    fn params() {
        let c = conf(
            r#"{"urls": ["http://a:8123/"], "username": "u", "password_env": "P", "settings": {"async_insert": "1"}, "deletes": "delete", "table": "t_{namespace}", "max_request_bytes": 10}"#,
            r#"{"urls": ["https://b:8443"], "query": "SELECT * FROM t", "key": ["k", "id"], "cursor": "at", "snapshot": "never", "page_rows": 5, "poll_interval": "1s", "chunk_rows": 7}"#,
        )
        .unwrap();
        let s = c.sync.unwrap();
        let p = &s.pipelines[0];
        let crate::sync::SinkModule::ClickHouse(k) = &p.sinks[0].sink else {
            panic!("{:?}", p.sinks[0].sink)
        };
        assert_eq!(k.conn.urls, ["http://a:8123"]);
        assert_eq!(
            k.conn.settings.get("async_insert").map(String::as_str),
            Some("1")
        );
        assert_eq!(k.deletes, ChDeletes::Delete);
        assert_eq!(k.max_request_bytes(), 10);
        assert_eq!(k.conn.timeout(), DEFAULT_CH_TIMEOUT);
        let crate::sync::Source::ClickHouse(r) = &p.source else {
            panic!("{:?}", p.source)
        };
        assert_eq!(r.key, ["k", "id"]);
        assert_eq!(r.snapshot, ChSnapshot::Never);
        assert_eq!((r.page_rows(), r.chunk_rows), (5, 7));
        assert_eq!(r.namespace(), "clickhouse");
        assert_eq!(r.poll_interval(), Duration::from_secs(1));
        for (sink, source, want) in [
            (
                r#"{"urls": ["http://a"], "username": "a:b"}"#,
                r#"{"urls": ["http://a"], "table": "t", "key": ["id"]}"#,
                "no ':'",
            ),
            (
                r#"{"urls": ["http://a"], "settings": {"database": "x"}}"#,
                r#"{"urls": ["http://a"], "table": "t", "key": ["id"]}"#,
                "connector's to set",
            ),
            (
                r#"{"urls": ["http://a"], "settings": {"1x": "x"}}"#,
                r#"{"urls": ["http://a"], "table": "t", "key": ["id"]}"#,
                "not a setting's name",
            ),
            (
                r#"{"urls": ["http://a"], "cert_file": "c"}"#,
                r#"{"urls": ["http://a"], "table": "t", "key": ["id"]}"#,
                "go together",
            ),
            (
                r#"{"urls": ["http://a"]}"#,
                r#"{"urls": ["http://a"], "table": "t", "key": [""]}"#,
                "empty or the cursor",
            ),
            (
                r#"{"urls": ["http://a"]}"#,
                r#"{"urls": ["http://a"], "table": "t", "key": ["id"], "snapshot": "x"}"#,
                "is not one of",
            ),
            (
                r#"{"urls": ["http://a"]}"#,
                r#"{"urls": ["http://a"], "table": "t", "key": ["id"], "extra": 1}"#,
                "extra",
            ),
        ] {
            let err = conf(sink, source).unwrap_err();
            assert!(err.contains(want), "{sink} {source}: {err}");
        }
    }
}
