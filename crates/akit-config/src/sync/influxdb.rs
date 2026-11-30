//! The `influxdb` sink's params (I211, fit's I220: `sync/influxdb`), read with fit's fields,
//! defaults, bounds and checks, and what the `tdengine` sink shares with it: the measurement's
//! template ([`parse_tsdb_template`]), the record-to-point mapping's checks and the URL's. The
//! connector is `akit-sync-influxdb`'s, which reads the token or the password from its
//! environment variable and the TLS files when it loads (`akit validate` loads it), as fit's
//! `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::time::Duration;

use super::transform::{env_name, one_of};
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::{Decoder, Obj};
use crate::json::Node;
use crate::roles::{bool_opt, bytes, duration, text_at};

/// fit's `DefaultMaxRequestBytes`: the most bytes of points, before gzip, of one request, 4 MiB.
pub const DEFAULT_INFLUX_MAX_REQUEST_BYTES: u64 = 4 << 20;
/// fit's `DefaultTimeout`: one request, from connecting to the end of its answer.
pub const DEFAULT_INFLUX_TIMEOUT: Duration = Duration::from_secs(30);

const SYNC_INFLUX_SINK_FIELDS: &[&str] = &[
    "url",
    "api",
    "org",
    "bucket",
    "database",
    "retention_policy",
    "token_env",
    "username",
    "password_env",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "measurement",
    "tags",
    "fields",
    "time_field",
    "precision",
    "deletes",
    "gzip",
    "max_request_bytes",
];

/// InfluxDB's write API (`api`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InfluxApi {
    /// `v2`, the default: `/api/v2/write` with `org` and `bucket` (InfluxDB 2, and 3's
    /// compatibility).
    #[default]
    V2,
    /// `v3`: `/api/v3/write_lp` with `database` (InfluxDB 3).
    V3,
    /// `v1`: `/write` with `database` and `retention_policy` (InfluxDB 1, and 2's
    /// compatibility).
    V1,
}

/// A timestamp's unit (`precision`, fit's `Precision`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TsdbPrecision {
    /// `ns`: nanoseconds, InfluxDB's default.
    #[default]
    Nanoseconds,
    /// `us`: microseconds.
    Microseconds,
    /// `ms`: milliseconds, TDengine's default.
    Milliseconds,
    /// `s`: seconds (InfluxDB only).
    Seconds,
}

impl TsdbPrecision {
    /// The name the params give it: `ns`, `us`, `ms`, `s`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            TsdbPrecision::Nanoseconds => "ns",
            TsdbPrecision::Microseconds => "us",
            TsdbPrecision::Milliseconds => "ms",
            TsdbPrecision::Seconds => "s",
        }
    }
}

/// What a delete does (`deletes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TsdbDeletes {
    /// `skip`, the default: left out, counted as written.
    #[default]
    Skip,
    /// `fail`: failed for good, which `on_error` takes.
    Fail,
}

/// A part of a measurement's (or a subtable's) template (fit's `tmpl.Part`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TsdbPart {
    /// Text as it is.
    Text(String),
    /// `{namespace}` (or `{$namespace}`): the record's namespace.
    Namespace,
    /// `{name}`: the row's field `name`, as text.
    Field(String),
}

/// Parses a template (fit's `tmpl.Parse`): `{namespace}` or `{$namespace}` the record's
/// namespace, `{name}` the row's field `name`, `{{` a brace; the rest text.
///
/// # Errors
///
/// A `{` not closed, `{}`, or `{$...}` other than `{$namespace}`.
pub fn parse_tsdb_template(t: &str) -> Result<Vec<TsdbPart>, String> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut i = 0usize;
    while let Some(rest) = t.get(i..) {
        if rest.is_empty() {
            break;
        }
        if rest.starts_with("{{") {
            text.push('{');
            i = i.saturating_add(2);
            continue;
        }
        if rest.starts_with('{') {
            let Some(j) = rest.find('}') else {
                return Err(format!("a {{ at {i} is not closed"));
            };
            let mut name = rest.get(1..j).unwrap_or_default();
            if name.is_empty() {
                return Err("{} names nothing".into());
            }
            if name == "$namespace" {
                name = "namespace";
            } else if name.starts_with('$') {
                return Err(format!(
                    "{{{name}}} names nothing: a field, {{namespace}} or {{$namespace}}"
                ));
            }
            if !text.is_empty() {
                parts.push(TsdbPart::Text(std::mem::take(&mut text)));
            }
            parts.push(if name == "namespace" {
                TsdbPart::Namespace
            } else {
                TsdbPart::Field(name.to_owned())
            });
            i = i.saturating_add(j).saturating_add(1);
            continue;
        }
        let Some(c) = rest.chars().next() else { break };
        text.push(c);
        i = i.saturating_add(c.len_utf8());
    }
    if !text.is_empty() {
        parts.push(TsdbPart::Text(text));
    }
    Ok(parts)
}

/// The sink `influxdb`'s params (fit's `syncinflux.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InfluxSink {
    /// `url` (required): `http` or `https`, with a host, no query, fragment or user; without a
    /// trailing `/`.
    pub url: String,
    /// `api`.
    pub api: InfluxApi,
    /// `org`: api v2's organization, its name or ID.
    pub org: String,
    /// `bucket`: api v2's bucket, required with it.
    pub bucket: String,
    /// `database`: api v3's and v1's database, required with them.
    pub database: String,
    /// `retention_policy`: api v1's; the database's default when empty.
    pub retention_policy: String,
    /// `token_env`: the variable holding an API token, read when the sink loads.
    pub token_env: String,
    /// `username`: api v1's basic authentication, with `password_env`.
    pub username: String,
    /// `password_env`: the variable holding `username`'s password, read when the sink loads.
    pub password_env: String,
    /// `ca_file`: PEM certificates the server's is checked against, in place of the system's.
    pub ca_file: String,
    /// `cert_file`: a client certificate (PEM), with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s private key (PEM).
    pub key_file: String,
    /// `server_name`: the name the server's certificate must have, and the SNI sent.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_INFLUX_TIMEOUT`].
    pub timeout: Duration,
    /// `measurement`: a template ([`parse_tsdb_template`]); `{namespace}` when empty.
    pub measurement: String,
    /// `tags`: the row's fields that are the point's tags.
    pub tags: Vec<String>,
    /// `fields`: the row's fields written; every one but the tags and `time_field` when empty.
    pub fields: Vec<String>,
    /// `time_field`: the row's field the point's time is read from; the commit time when empty.
    pub time_field: String,
    /// `precision`.
    pub precision: TsdbPrecision,
    /// `deletes`.
    pub deletes: TsdbDeletes,
    /// `gzip`: `None` (left out) is on.
    pub gzip: Option<bool>,
    /// `max_request_bytes`: 0 for [`DEFAULT_INFLUX_MAX_REQUEST_BYTES`].
    pub max_request_bytes: u64,
}

impl InfluxSink {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_INFLUX_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// `max_request_bytes`, or its default.
    #[must_use]
    pub fn max_request_bytes(&self) -> u64 {
        if self.max_request_bytes == 0 {
            DEFAULT_INFLUX_MAX_REQUEST_BYTES
        } else {
            self.max_request_bytes
        }
    }

    /// `gzip`, or its default (on).
    #[must_use]
    pub fn gzip(&self) -> bool {
        self.gzip.unwrap_or(true)
    }

    /// `measurement`, or its default.
    #[must_use]
    pub fn measurement(&self) -> &str {
        if self.measurement.is_empty() {
            "{namespace}"
        } else {
            &self.measurement
        }
    }
}

/// Whether `s` is an `http` or `https` URL of a host, with no query, fragment or user (fit's
/// `fibrest.New`), and it without a trailing `/`.
pub(super) fn base_url(s: &str) -> Option<String> {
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

/// Where `key` is in `o`, or `o` itself.
pub(super) fn at_of(o: &Obj<'_>, key: &str) -> usize {
    o.key_off(key).unwrap_or(o.off)
}

/// Reads `url` (required), checked as fit's client checks it.
pub(super) fn url(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> String {
    let Some(v) = o.require(d, "url") else {
        return String::new();
    };
    let at = o.at("url");
    let Some(u) = d.string(v, &at) else {
        return String::new();
    };
    match base_url(&u) {
        Some(b) => b,
        None => {
            d.error(
                v.off,
                &at,
                format!(
                    "{u:?} is not an http or https URL of a host, with no query, fragment or user"
                ),
            );
            u
        }
    }
}

/// Reads a list of field names.
pub(super) fn names(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> Vec<String> {
    match o.take(key) {
        Some(v) => {
            let at = o.at(key);
            d.strings(v, &at).into_iter().map(|(_, s)| s).collect()
        }
        None => Vec::new(),
    }
}

/// The mapping's params of `o` (fit's `NewMapping`): `measurement`, `tags`, `fields` and
/// `time_field`, checked: the template parses, a tag is named once and not empty, a field is
/// not empty, a tag or the time field.
pub(super) struct Mapping {
    pub(super) measurement: String,
    pub(super) tags: Vec<String>,
    pub(super) fields: Vec<String>,
    pub(super) time_field: String,
}

pub(super) fn mapping(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Mapping {
    let mut m = Mapping {
        measurement: String::new(),
        tags: names(d, o, "tags"),
        fields: names(d, o, "fields"),
        time_field: String::new(),
    };
    if let Some((v, off)) = text_at(d, o, "measurement") {
        let t = if v.is_empty() { "{namespace}" } else { &v };
        if let Err(e) = parse_tsdb_template(t) {
            d.error(off, &o.at("measurement"), e);
        }
        m.measurement = v;
    }
    if let Some((v, _)) = text_at(d, o, "time_field") {
        m.time_field = v;
    }
    let mut seen: Vec<&str> = Vec::new();
    for t in &m.tags {
        if t.is_empty() || seen.contains(&t.as_str()) {
            d.error(
                at_of(o, "tags"),
                &o.at("tags"),
                format!("{t:?} is empty or named twice"),
            );
        }
        seen.push(t);
    }
    for f in &m.fields {
        if f.is_empty() || seen.contains(&f.as_str()) || *f == m.time_field {
            d.error(
                at_of(o, "fields"),
                &o.at("fields"),
                format!("{f:?} is empty, or a tag, or the time_field"),
            );
        }
    }
    m
}

/// Reads `name`'s variable name of `o`, checked as fit's `fibrest.Secret` checks it.
pub(super) fn secret_name(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> String {
    let Some((v, off)) = text_at(d, o, key) else {
        return String::new();
    };
    if !v.is_empty() && !env_name(&v) {
        d.error(
            off,
            &o.at(key),
            format!("{v:?} is not an environment variable's name"),
        );
    }
    v
}

/// The TLS params of `o`: `ca_file`, `cert_file`, `key_file` (together) and `server_name`.
pub(super) fn tls(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> [String; 4] {
    let mut out: [String; 4] = Default::default();
    for (i, key) in ["ca_file", "cert_file", "key_file", "server_name"]
        .iter()
        .enumerate()
    {
        if let Some((v, _)) = text_at(d, o, key) {
            if let Some(slot) = out.get_mut(i) {
                *slot = v;
            }
        }
    }
    let [_, cert, key, _] = &out;
    if cert.is_empty() != key.is_empty() {
        let a = o.key_off("cert_file").or(o.key_off("key_file"));
        d.error(
            a.unwrap_or(o.off),
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    out
}

/// Reads `deletes`.
pub(super) fn deletes(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> TsdbDeletes {
    match one_of(d, o, "deletes", &["skip", "fail"]) {
        Some(1) => TsdbDeletes::Fail,
        _ => TsdbDeletes::Skip,
    }
}

/// The sink `influxdb`'s params, with fit's `Provision` checks that need no environment or file.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> InfluxSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return InfluxSink::default();
    };
    let mut s = InfluxSink {
        url: url(d, &mut o),
        ..InfluxSink::default()
    };
    s.api = match one_of(d, &mut o, "api", &["v2", "v3", "v1"]) {
        Some(1) => InfluxApi::V3,
        Some(2) => InfluxApi::V1,
        _ => InfluxApi::V2,
    };
    for (key, field) in [
        ("org", &mut s.org),
        ("bucket", &mut s.bucket),
        ("database", &mut s.database),
        ("retention_policy", &mut s.retention_policy),
        ("username", &mut s.username),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    s.token_env = secret_name(d, &mut o, "token_env");
    s.password_env = secret_name(d, &mut o, "password_env");
    [s.ca_file, s.cert_file, s.key_file, s.server_name] = tls(d, &mut o);
    s.timeout = duration(d, &mut o, "timeout");
    let m = mapping(d, &mut o);
    (s.measurement, s.tags, s.fields, s.time_field) =
        (m.measurement, m.tags, m.fields, m.time_field);
    s.precision = match one_of(d, &mut o, "precision", &["ns", "us", "ms", "s"]) {
        Some(1) => TsdbPrecision::Microseconds,
        Some(2) => TsdbPrecision::Milliseconds,
        Some(3) => TsdbPrecision::Seconds,
        _ => TsdbPrecision::Nanoseconds,
    };
    s.deletes = deletes(d, &mut o);
    s.gzip = bool_opt(d, &mut o, "gzip");
    s.max_request_bytes = bytes(d, &mut o, "max_request_bytes");
    let mut err = |o: &Obj<'_>, key: &str, msg: &str| d.error(at_of(o, key), &o.at(key), msg);
    match s.api {
        InfluxApi::V2 => {
            if s.bucket.is_empty() {
                err(&o, "bucket", "api v2 needs a bucket");
            }
            if !s.database.is_empty() || !s.retention_policy.is_empty() {
                err(
                    &o,
                    "database",
                    "database and retention_policy are api v1's and v3's: v2 takes org and bucket",
                );
            }
        }
        InfluxApi::V3 => {
            if s.database.is_empty() {
                err(&o, "database", "api v3 needs a database");
            }
            if !s.org.is_empty() || !s.bucket.is_empty() || !s.retention_policy.is_empty() {
                err(
                    &o,
                    "org",
                    "org, bucket and retention_policy are not api v3's: it takes database",
                );
            }
        }
        InfluxApi::V1 => {
            if s.database.is_empty() {
                err(&o, "database", "api v1 needs a database");
            }
            if !s.org.is_empty() || !s.bucket.is_empty() {
                err(
                    &o,
                    "org",
                    "org and bucket are api v2's: v1 takes database and retention_policy",
                );
            }
        }
    }
    let user = !s.username.is_empty() || !s.password_env.is_empty();
    if !s.token_env.is_empty() && user {
        err(&o, "token_env", "a token or a username, not both");
    } else if !s.username.is_empty() && !s.password_env.is_empty() {
        if s.api != InfluxApi::V1 {
            err(
                &o,
                "username",
                "username and password_env are api v1's: v2 and v3 take token_env",
            );
        }
    } else if user {
        err(&o, "username", "username and password_env go together");
    }
    if s.username.contains([':', '\r', '\n']) {
        err(&o, "username", "a username has no ':' or line breaks");
    }
    o.finish(d, SYNC_INFLUX_SINK_FIELDS, &[]);
    s
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use crate::sync::{DEFAULT_TD_MAX_REQUEST_BYTES, SinkModule, TdMode, check_td_ident};

    fn sinks(params: &[&str]) -> Result<Vec<SinkModule>, String> {
        let sinks: Vec<String> = params
            .iter()
            .enumerate()
            .map(|(i, p)| format!(r#"{{"name": "s{i}", "sink": {p}}}"#))
            .collect();
        let c = crate::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{}]}}]}}}}"#,
                sinks.join(", ")
            ),
            None,
        )
        .map_err(|e| e.to_string())?;
        Ok(c.sync.unwrap().pipelines[0]
            .sinks
            .iter()
            .map(|s| s.sink.clone())
            .collect())
    }

    /// fit's `tmpl_test.go` (`TestTemplates`): the templates' parts, and those that do not parse.
    #[test]
    fn templates() {
        use TsdbPart::{Field, Namespace, Text};
        for (t, want) in [
            ("{namespace}", vec![Namespace]),
            (
                "{$namespace}_{dev}",
                vec![Namespace, Text("_".into()), Field("dev".into())],
            ),
            (
                "m_{dev}_x",
                vec![Text("m_".into()), Field("dev".into()), Text("_x".into())],
            ),
            ("{{a}", vec![Text("{a}".into())]),
            ("plain", vec![Text("plain".into())]),
            ("", vec![]),
            ("é{a}", vec![Text("é".into()), Field("a".into())]),
        ] {
            assert_eq!(parse_tsdb_template(t).unwrap(), want, "{t}");
        }
        for bad in ["{", "a{}b", "{$op}", "{$}"] {
            assert!(parse_tsdb_template(bad).is_err(), "{bad}");
        }
    }

    /// The params, their defaults, and the tdengine sink's.
    #[test]
    fn params() {
        let got = sinks(&[
            r#"{"module": "influxdb", "params": {"url": "https://i:8086/", "org": "o", "bucket": "b", "token_env": "T", "tags": ["a"], "fields": ["v"], "time_field": "at", "precision": "ms", "deletes": "fail", "gzip": false, "max_request_bytes": 10, "timeout": "5s"}}"#,
            r#"{"module": "influxdb", "params": {"url": "http://i", "api": "v1", "database": "d", "retention_policy": "r", "username": "u", "password_env": "P"}}"#,
            r#"{"module": "tdengine", "params": {"url": "http://t:6041", "username": "root", "password_env": "P", "database": "d", "mode": "sql", "subtable": "d_{dev}", "time_column": "t", "precision": "ns"}}"#,
            r#"{"module": "tdengine", "params": {"url": "http://t:6041", "username": "root", "password_env": "P", "database": "d"}}"#,
        ])
        .unwrap();
        let SinkModule::Influxdb(a) = &got[0] else {
            panic!("{:?}", got[0])
        };
        assert_eq!(a.url, "https://i:8086");
        assert_eq!(
            (a.api, a.precision, a.deletes),
            (
                InfluxApi::V2,
                TsdbPrecision::Milliseconds,
                TsdbDeletes::Fail
            )
        );
        assert!(!a.gzip());
        assert_eq!(
            (a.max_request_bytes(), a.timeout()),
            (10, Duration::from_secs(5))
        );
        assert_eq!(a.measurement(), "{namespace}");
        assert_eq!((a.tags.len(), a.fields.len()), (1, 1));
        let SinkModule::Influxdb(b) = &got[1] else {
            panic!("{:?}", got[1])
        };
        assert_eq!(
            (b.api, b.precision),
            (InfluxApi::V1, TsdbPrecision::Nanoseconds)
        );
        assert!(b.gzip());
        assert_eq!(
            (b.max_request_bytes(), b.timeout()),
            (DEFAULT_INFLUX_MAX_REQUEST_BYTES, DEFAULT_INFLUX_TIMEOUT)
        );
        let SinkModule::Tdengine(t) = &got[2] else {
            panic!("{:?}", got[2])
        };
        assert_eq!(
            (t.mode, t.precision, t.time_column()),
            (TdMode::Sql, TsdbPrecision::Nanoseconds, "t")
        );
        let SinkModule::Tdengine(t) = &got[3] else {
            panic!("{:?}", got[3])
        };
        assert_eq!(
            (t.mode, t.precision, t.time_column()),
            (TdMode::Schemaless, TsdbPrecision::Milliseconds, "ts")
        );
        assert_eq!(t.max_request_bytes(), DEFAULT_TD_MAX_REQUEST_BYTES);
        assert!(check_td_ident(&"x".repeat(193)).is_err());
        assert!(check_td_ident("a\nb").is_err());
        check_td_ident("ok").unwrap();
    }
}
