//! The `doris` sink's and source's params (I209, fit's I218: `sync/doris`), read with fit's
//! fields, defaults, bounds and checks. One module serves Apache Doris and StarRocks, `flavor`
//! naming the system. The connectors are `akit-sync-doris`'s, which read the password from its
//! environment variable, the TLS files and the time zone when they load (`akit validate` loads
//! them), as fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::collections::BTreeMap;
use std::time::Duration;

use super::clickhouse::{ChTablePart, parse_ch_table};
use super::transform::{env_name, one_of};
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{boolean, count, duration, text_at};

/// fit's `fibrest.DefaultModuleTimeout`: one load, from connecting to the end of its answer;
/// and the source's connecting and each query (fit's `syncmysql.DefaultTimeout`).
pub const DEFAULT_DORIS_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's `DefaultMaxRequestBytes`: the most bytes of one load's rows, 16 MiB.
pub const DEFAULT_DORIS_MAX_REQUEST_BYTES: usize = 16 << 20;
/// fit's `DefaultLabelPrefix`.
pub const DEFAULT_DORIS_LABEL_PREFIX: &str = "fit";
/// fit's `DefaultAddress`: a frontend's MySQL query port.
pub const DEFAULT_DORIS_ADDRESS: &str = "127.0.0.1:9030";
/// fit's `DefaultPageRows`: the rows one query of the source reads.
pub const DEFAULT_DORIS_PAGE_ROWS: usize = 10_000;
/// The most `page_rows` may be (fit's schema).
pub const MAX_DORIS_PAGE_ROWS: usize = 1_000_000;
/// fit's `DefaultPollInterval`.
pub const DEFAULT_DORIS_POLL_INTERVAL: Duration = Duration::from_secs(5);

const SYNC_DORIS_SINK_FIELDS: &[&str] = &[
    "urls",
    "username",
    "password_env",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "flavor",
    "database",
    "table",
    "format",
    "deletes",
    "partial_columns",
    "label_prefix",
    "time_zone",
    "properties",
    "max_request_bytes",
];

const SYNC_DORIS_SOURCE_FIELDS: &[&str] = &[
    "address",
    "username",
    "password_env",
    "database",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "table",
    "query",
    "key",
    "cursor",
    "deleted_column",
    "namespace",
    "snapshot",
    "page_rows",
    "poll_interval",
];

/// Whether `name`, in lower case, is a Stream Load header the sink sets itself, which
/// `properties` cannot set (fit's `reservedProps`).
#[must_use]
pub fn doris_reserved_property(name: &str) -> bool {
    matches!(
        name,
        "label"
            | "format"
            | "columns"
            | "read_json_by_line"
            | "strip_outer_array"
            | "column_separator"
            | "line_delimiter"
            | "enclose"
            | "escape"
            | "trim_double_quotes"
            | "partial_columns"
            | "partial_update"
            | "hidden_columns"
            | "merge_type"
            | "delete"
            | "jsonpaths"
            | "json_root"
            | "expect"
    )
}

/// The system loaded into (`flavor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DorisFlavor {
    /// `doris`: deletes set `__DORIS_DELETE_SIGN__`, partial updates are `partial_columns`.
    #[default]
    Doris,
    /// `starrocks`: deletes set `__op`, partial updates are `partial_update`.
    StarRocks,
}

/// How rows are sent (`format`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DorisFormat {
    /// `json`: an object of each row's columns.
    #[default]
    Json,
    /// `csv`: comma-separated values, quoted with escapes, null as `\N`.
    Csv,
}

/// How the sink writes deletes (`deletes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DorisDeletes {
    /// `sign`: the row before (or the key) with the flavor's delete column set to 1.
    #[default]
    Sign,
    /// `ignore`: not written.
    Ignore,
}

/// The sink `doris`'s params (fit's `syncdoris.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DorisSink {
    /// `urls` (required): frontends' (or backends') HTTP addresses, each `http` or `https` with
    /// a host, no query, fragment or user; a trailing `/` dropped.
    pub urls: Vec<String>,
    /// `username` (required), sent with basic authentication.
    pub username: String,
    /// `password_env`: the variable holding `username`'s password, read when the pipeline
    /// loads.
    pub password_env: String,
    /// `ca_file`: PEM certificates the server's is checked against, in place of the system's.
    pub ca_file: String,
    /// `cert_file`: a client certificate (PEM), with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s private key (PEM).
    pub key_file: String,
    /// `server_name`: the name the server's certificate must have, and the SNI sent.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_DORIS_TIMEOUT`].
    pub timeout: Duration,
    /// `flavor`.
    pub flavor: DorisFlavor,
    /// `database`: the database of a table named without one.
    pub database: String,
    /// `table`, parsed; `{namespace}` when left out.
    pub table: Vec<ChTablePart>,
    /// `format`.
    pub format: DorisFormat,
    /// `deletes`.
    pub deletes: DorisDeletes,
    /// `partial_columns`: update only the columns a run's rows have.
    pub partial_columns: bool,
    /// `label_prefix`: empty for [`DEFAULT_DORIS_LABEL_PREFIX`].
    pub label_prefix: String,
    /// `time_zone`, as written: UTC when empty, `local`, or an IANA name.
    pub time_zone: String,
    /// `properties`: Stream Load's other headers, by name.
    pub properties: BTreeMap<String, String>,
    /// `max_request_bytes`: 0 for [`DEFAULT_DORIS_MAX_REQUEST_BYTES`].
    pub max_request_bytes: usize,
}

impl DorisSink {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_DORIS_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// `max_request_bytes`, or its default.
    #[must_use]
    pub fn max_request_bytes(&self) -> usize {
        if self.max_request_bytes == 0 {
            DEFAULT_DORIS_MAX_REQUEST_BYTES
        } else {
            self.max_request_bytes
        }
    }

    /// `label_prefix`, or its default.
    #[must_use]
    pub fn label_prefix(&self) -> &str {
        if self.label_prefix.is_empty() {
            DEFAULT_DORIS_LABEL_PREFIX
        } else {
            &self.label_prefix
        }
    }
}

/// Where the source starts without a checkpoint (`snapshot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DorisSnapshot {
    /// `initial`: at the first row, reading what is there.
    #[default]
    Initial,
    /// `never`: after the greatest cursor value there now; needs `cursor`.
    Never,
}

/// The source `doris`'s params (fit's `syncdoris.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DorisSource {
    /// `address`: a frontend's MySQL query port; empty for [`DEFAULT_DORIS_ADDRESS`].
    pub address: String,
    /// `username` (required).
    pub username: String,
    /// `password_env`: the variable holding `username`'s password, read when the pipeline
    /// loads.
    pub password_env: String,
    /// `database`: the connection's default database.
    pub database: String,
    /// `tls`: connect over TLS, required.
    pub tls: bool,
    /// `ca_file`: needs `tls`.
    pub ca_file: String,
    /// `cert_file`: needs `tls` and `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s private key.
    pub key_file: String,
    /// `server_name`: needs `tls`.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_DORIS_TIMEOUT`].
    pub timeout: Duration,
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
    /// `namespace`: the records'; `table`, or `doris` for a query, when empty.
    pub namespace: String,
    /// `snapshot`.
    pub snapshot: DorisSnapshot,
    /// `page_rows`, at most [`MAX_DORIS_PAGE_ROWS`]: 0 for [`DEFAULT_DORIS_PAGE_ROWS`].
    pub page_rows: usize,
    /// `poll_interval`: zero for [`DEFAULT_DORIS_POLL_INTERVAL`].
    pub poll_interval: Duration,
}

impl DorisSource {
    /// `address`, or its default.
    #[must_use]
    pub fn address(&self) -> &str {
        if self.address.is_empty() {
            DEFAULT_DORIS_ADDRESS
        } else {
            &self.address
        }
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_DORIS_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// `page_rows`, or its default.
    #[must_use]
    pub fn page_rows(&self) -> usize {
        if self.page_rows == 0 {
            DEFAULT_DORIS_PAGE_ROWS
        } else {
            self.page_rows
        }
    }

    /// `poll_interval`, or its default.
    #[must_use]
    pub fn poll_interval(&self) -> Duration {
        if self.poll_interval.is_zero() {
            DEFAULT_DORIS_POLL_INTERVAL
        } else {
            self.poll_interval
        }
    }

    /// `namespace`, or its default: `table`, or `doris` for a query.
    #[must_use]
    pub fn namespace(&self) -> &str {
        if !self.namespace.is_empty() {
            &self.namespace
        } else if !self.table.is_empty() {
            &self.table
        } else {
            "doris"
        }
    }
}

/// Parses the sink's `table` template (fit's): `{namespace}` or `{$namespace}`, the rest text,
/// no other brace and no slash.
///
/// # Errors
///
/// A brace other than `{namespace}`'s, or a slash.
pub fn parse_doris_table(t: &str) -> Result<Vec<ChTablePart>, String> {
    let canon = t.replace("{$namespace}", "{namespace}");
    if canon.replace("{namespace}", "").contains(['{', '}', '/']) {
        return Err(format!(
            "{t:?} has a brace other than {{namespace}}'s (or {{$namespace}}'s), or a slash"
        ));
    }
    parse_ch_table(t)
}

/// Whether `s` is an `http` or `https` URL of a host, with no query, fragment or user (fit's
/// `fibrest.New` check), and it without a trailing `/`.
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

/// Whether `a` splits into a host and a port as Go's `net.SplitHostPort` splits it.
fn host_port(a: &str) -> bool {
    match a.strip_prefix('[') {
        Some(r) => r
            .split_once("]:")
            .is_some_and(|(h, p)| !h.contains(']') && !p.contains(':')),
        None => a.split_once(':').is_some_and(|(_, p)| !p.contains(':')),
    }
}

/// Whether `s` is a label prefix fit takes: 1 to 64 letters, digits, `_` and `-`.
#[must_use]
pub fn valid_label_prefix(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// `username` (required) and `password_env`, as fit's `fibrest.Authorization` and
/// `syncmysql.wireConfig` check them.
fn credentials(d: &mut Decoder<'_>, o: &mut Obj<'_>, http: bool) -> (String, String) {
    let mut user = String::new();
    let mut user_at = o.off;
    if let Some(v) = o.require(d, "username") {
        let at = o.at("username");
        if let Some(u) = d.string(v, &at) {
            user = u;
            user_at = v.off;
        }
        if user.is_empty() && http {
            d.error(v.off, &at, "no username");
        }
    }
    if http && user.contains([':', '\r', '\n']) {
        d.error(
            user_at,
            &o.at("username"),
            "a username has no ':' or line breaks",
        );
    }
    let mut password_env = String::new();
    if let Some((name, at)) = text_at(d, o, "password_env") {
        if !name.is_empty() && !env_name(&name) {
            d.error(
                at,
                &o.at("password_env"),
                format!("{name:?} is not an environment variable's name"),
            );
        }
        password_env = name;
    }
    (user, password_env)
}

/// The sink `doris`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> DorisSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return DorisSink::default();
    };
    let mut s = DorisSink::default();
    if let Some(v) = o.require(d, "urls") {
        let at = o.at("urls");
        let got = d.strings(v, &at);
        if got.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &at, "no URLs");
        }
        for (i, (uoff, u)) in got.into_iter().enumerate() {
            match base_url(&u) {
                Some(b) => s.urls.push(b),
                None => d.error(
                    uoff,
                    &join_index(&at, i),
                    format!(
                        "{u:?} is not an http or https URL of a host, with no query, fragment or user"
                    ),
                ),
            }
        }
    }
    (s.username, s.password_env) = credentials(d, &mut o, true);
    for (key, field) in [
        ("ca_file", &mut s.ca_file),
        ("cert_file", &mut s.cert_file),
        ("key_file", &mut s.key_file),
        ("server_name", &mut s.server_name),
        ("database", &mut s.database),
        ("time_zone", &mut s.time_zone),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    if s.cert_file.is_empty() != s.key_file.is_empty() {
        let at = o.key_off("cert_file").or(o.key_off("key_file"));
        d.error(
            at.unwrap_or(o.off),
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    if !s.time_zone.is_empty() && !crate::channels::zone_name_form(&s.time_zone) {
        let at = o.key_off("time_zone").unwrap_or(o.off);
        let tz = s.time_zone.clone();
        d.error(
            at,
            &o.at("time_zone"),
            format!("{tz:?} is not a time zone: an IANA name, as Asia/Shanghai, or Local"),
        );
    }
    s.timeout = duration(d, &mut o, "timeout");
    s.flavor = match one_of(d, &mut o, "flavor", &["doris", "starrocks"]) {
        Some(1) => DorisFlavor::StarRocks,
        _ => DorisFlavor::Doris,
    };
    let (tmpl, at) = text_at(d, &mut o, "table").unwrap_or((String::new(), o.off));
    match parse_doris_table(&tmpl) {
        Ok(parts) => s.table = parts,
        Err(e) => d.error(at, &o.at("table"), e),
    }
    s.format = match one_of(d, &mut o, "format", &["json", "csv"]) {
        Some(1) => DorisFormat::Csv,
        _ => DorisFormat::Json,
    };
    s.deletes = match one_of(d, &mut o, "deletes", &["sign", "ignore"]) {
        Some(1) => DorisDeletes::Ignore,
        _ => DorisDeletes::Sign,
    };
    s.partial_columns = boolean(d, &mut o, "partial_columns");
    if let Some((p, at)) = text_at(d, &mut o, "label_prefix") {
        if !valid_label_prefix(p.as_str()) && !p.is_empty() {
            d.error(
                at,
                &o.at("label_prefix"),
                format!("{p:?} is not 1 to 64 letters, digits, _ and -"),
            );
        }
        s.label_prefix = p;
    }
    if let Some(v) = o.take("properties") {
        let at = o.at("properties");
        for (poff, name, value) in d.string_map(v, &at) {
            let lower = name.to_ascii_lowercase();
            if doris_reserved_property(&lower) {
                d.error(poff, &at, format!("{name} is the sink's to set"));
            } else if name.is_empty()
                || name.contains([' ', '\t', '\r', '\n', ':'])
                || value.contains(['\r', '\n'])
            {
                d.error(
                    poff,
                    &at,
                    format!("{name:?}: {value:?} is not a header field"),
                );
            } else if ["authorization", "content-type", "content-length", "host"]
                .contains(&lower.as_str())
            {
                d.error(poff, &at, format!("{name} is the connector's to set"));
            } else {
                s.properties.insert(name, value);
            }
        }
    }
    s.max_request_bytes = count(d, &mut o, "max_request_bytes", i64::MAX);
    o.finish(d, SYNC_DORIS_SINK_FIELDS, &[]);
    s
}

/// The source `doris`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> DorisSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return DorisSource::default();
    };
    let mut s = DorisSource::default();
    if let Some((a, at)) = text_at(d, &mut o, "address") {
        if !a.is_empty() && !host_port(&a) {
            d.error(
                at,
                &o.at("address"),
                format!("{a:?} is not a host and port"),
            );
        }
        s.address = a;
    }
    (s.username, s.password_env) = credentials(d, &mut o, false);
    if let Some((v, _)) = text_at(d, &mut o, "database") {
        s.database = v;
    }
    s.tls = boolean(d, &mut o, "tls");
    for (name, slot) in [
        ("ca_file", &mut s.ca_file),
        ("cert_file", &mut s.cert_file),
        ("key_file", &mut s.key_file),
        ("server_name", &mut s.server_name),
    ] {
        if let Some((v, at)) = text_at(d, &mut o, name) {
            if !v.is_empty() && !s.tls {
                d.error(at, &o.at(name), format!("{name} needs tls"));
            }
            *slot = v;
        }
    }
    if s.tls && s.cert_file.is_empty() != s.key_file.is_empty() {
        let at = o.key_off("cert_file").or(o.key_off("key_file"));
        d.error(
            at.unwrap_or(o.off),
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    s.timeout = duration(d, &mut o, "timeout");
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
        Some(1) => DorisSnapshot::Never,
        _ => DorisSnapshot::Initial,
    };
    if s.snapshot == DorisSnapshot::Never && s.cursor.is_empty() {
        d.error(snap_at, &o.at("snapshot"), "never needs a cursor");
    }
    let max = i64::try_from(MAX_DORIS_PAGE_ROWS).unwrap_or(i64::MAX);
    s.page_rows = count(d, &mut o, "page_rows", max);
    s.poll_interval = duration(d, &mut o, "poll_interval");
    o.finish(d, SYNC_DORIS_SOURCE_FIELDS, &[]);
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn conf(sink: &str, source: &str) -> Result<crate::model::Config, String> {
        crate::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "doris", "params": {source}}}, "sinks": [{{"name": "s", "sink": {{"module": "doris", "params": {sink}}}}}]}}]}}}}"#
            ),
            None,
        )
        .map_err(|e| e.to_string())
    }

    const SOURCE: &str = r#"{"username": "u", "table": "t", "key": ["id"]}"#;
    const SINK: &str = r#"{"urls": ["http://x"], "username": "u"}"#;

    #[test]
    fn params() {
        let c = conf(
            r#"{"urls": ["http://fe:8030/"], "username": "root", "password_env": "P", "flavor": "starrocks", "format": "csv", "deletes": "ignore", "partial_columns": true, "label_prefix": "p-1", "table": "t_{$namespace}", "database": "shop", "properties": {"strict_mode": "true"}, "max_request_bytes": 10, "time_zone": "Asia/Shanghai"}"#,
            r#"{"address": "fe:9030", "username": "root", "query": "SELECT * FROM t", "key": ["k", "id"], "cursor": "at", "snapshot": "never", "page_rows": 5, "poll_interval": "1s", "deleted_column": "del"}"#,
        )
        .unwrap();
        let s = c.sync.unwrap();
        let p = &s.pipelines[0];
        let crate::sync::SinkModule::Doris(k) = &p.sinks[0].sink else {
            panic!("{:?}", p.sinks[0].sink)
        };
        assert_eq!(k.urls, ["http://fe:8030"]);
        assert_eq!(k.flavor, DorisFlavor::StarRocks);
        assert_eq!(k.format, DorisFormat::Csv);
        assert_eq!(k.deletes, DorisDeletes::Ignore);
        assert!(k.partial_columns);
        assert_eq!(k.label_prefix(), "p-1");
        assert_eq!(
            k.table,
            [ChTablePart::Text("t_".into()), ChTablePart::Namespace]
        );
        assert_eq!(
            k.properties.get("strict_mode").map(String::as_str),
            Some("true")
        );
        assert_eq!(k.max_request_bytes(), 10);
        assert_eq!(k.timeout(), DEFAULT_DORIS_TIMEOUT);
        let crate::sync::Source::Doris(r) = &p.source else {
            panic!("{:?}", p.source)
        };
        assert_eq!(r.key, ["k", "id"]);
        assert_eq!(r.snapshot, DorisSnapshot::Never);
        assert_eq!(r.page_rows(), 5);
        assert_eq!(r.namespace(), "doris");
        assert_eq!(r.address(), "fe:9030");
        assert_eq!(r.poll_interval(), Duration::from_secs(1));

        let c = conf(SINK, SOURCE).unwrap();
        let p = &c.sync.as_ref().unwrap().pipelines[0];
        let crate::sync::SinkModule::Doris(k) = &p.sinks[0].sink else {
            panic!()
        };
        assert_eq!(
            (k.flavor, k.format, k.deletes, k.label_prefix()),
            (
                DorisFlavor::Doris,
                DorisFormat::Json,
                DorisDeletes::Sign,
                "fit"
            )
        );
        assert_eq!(k.max_request_bytes(), DEFAULT_DORIS_MAX_REQUEST_BYTES);
        let crate::sync::Source::Doris(r) = &p.source else {
            panic!()
        };
        assert_eq!(
            (
                r.address(),
                r.page_rows(),
                r.poll_interval(),
                r.timeout(),
                r.namespace()
            ),
            (
                DEFAULT_DORIS_ADDRESS,
                DEFAULT_DORIS_PAGE_ROWS,
                DEFAULT_DORIS_POLL_INTERVAL,
                DEFAULT_DORIS_TIMEOUT,
                "t"
            )
        );
    }

    /// fit's `TestSinkProvisionErrors` and `TestSourceProvisionErrors`, those of its checks that
    /// need no file or environment.
    #[test]
    fn refusals() {
        for (sink, source, want) in [
            (
                r#"{"urls": ["http://x"], "username": "u", "properties": {"label": "x"}}"#,
                SOURCE,
                "the sink's to set",
            ),
            (
                r#"{"urls": ["http://x"], "username": "u", "properties": {"Authorization": "x"}}"#,
                SOURCE,
                "the connector's to set",
            ),
            (
                r#"{"urls": ["http://x"], "username": "u", "properties": {"a b": "x"}}"#,
                SOURCE,
                "not a header field",
            ),
            (
                r#"{"urls": ["http://x"], "username": "u", "label_prefix": "a b"}"#,
                SOURCE,
                "letters, digits",
            ),
            (
                r#"{"urls": ["http://x"], "username": "u", "table": "{x}"}"#,
                SOURCE,
                "brace",
            ),
            (
                r#"{"urls": ["http://x"], "username": "u", "table": "a/b"}"#,
                SOURCE,
                "slash",
            ),
            (
                r#"{"urls": ["http://x"], "username": "u", "time_zone": "Nowhere None"}"#,
                SOURCE,
                "time_zone",
            ),
            (
                r#"{"urls": ["http://x"], "username": ""}"#,
                SOURCE,
                "no username",
            ),
            (r#"{"urls": ["http://x"]}"#, SOURCE, "username"),
            (r#"{"urls": [], "username": "u"}"#, SOURCE, "no URLs"),
            (
                r#"{"urls": ["ftp://x"], "username": "u"}"#,
                SOURCE,
                "not an http or https URL",
            ),
            (
                r#"{"urls": ["http://x"], "username": "a:b"}"#,
                SOURCE,
                "no ':'",
            ),
            (
                r#"{"urls": ["http://x"], "username": "u", "cert_file": "c"}"#,
                SOURCE,
                "go together",
            ),
            (
                r#"{"urls": ["http://x"], "username": "u", "flavor": "mysql"}"#,
                SOURCE,
                "is not one of",
            ),
            (
                SINK,
                r#"{"username": "u", "key": ["id"]}"#,
                "either table or query",
            ),
            (
                SINK,
                r#"{"username": "u", "table": "t", "query": "q", "key": ["id"]}"#,
                "either table or query",
            ),
            (
                SINK,
                r#"{"username": "u", "table": "t", "key": []}"#,
                "no key columns",
            ),
            (
                SINK,
                r#"{"username": "u", "table": "t", "key": ["at"], "cursor": "at"}"#,
                "the cursor",
            ),
            (
                SINK,
                r#"{"username": "u", "table": "t", "key": ["id"], "snapshot": "never"}"#,
                "needs a cursor",
            ),
            (
                SINK,
                r#"{"username": "u", "table": "t", "key": ["id"], "address": "nohost"}"#,
                "host and port",
            ),
            (
                SINK,
                r#"{"username": "u", "table": "t", "key": ["id"], "ca_file": "c"}"#,
                "needs tls",
            ),
            (
                SINK,
                r#"{"username": "u", "table": "t", "key": ["id"], "page_rows": 1000001}"#,
                "page_rows",
            ),
            (SINK, r#"{"table": "t", "key": ["id"]}"#, "username"),
            (
                SINK,
                r#"{"username": "u", "table": "t", "key": ["id"], "extra": 1}"#,
                "extra",
            ),
        ] {
            let err = conf(sink, source).unwrap_err();
            assert!(err.contains(want), "{sink} {source}: {err}");
        }
    }
}
