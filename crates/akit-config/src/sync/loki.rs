//! The `loki` sink's params (I210, fit's I219: `sync/loki`), read with fit's fields, defaults,
//! bounds and checks, and what it shares with the `otlp_logs` sink (`otlp.rs`): the connection's
//! params (fit's `fibrest.Connection`) and the record templates its labels and attributes are
//! made of (fit's `tmpl.ParseRecord`). The connectors are `akit-sync-loki`'s and
//! `akit-sync-otlp`'s, which read the secrets from their environment variables and the TLS files
//! when they load (`akit validate` loads them), as fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::collections::BTreeMap;
use std::time::Duration;

use super::codec::{self, Codec};
use super::transform::{env_name, one_of};
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{bytes, duration, text_at};

/// fit's `fibrest.DefaultModuleTimeout`: one request, from connecting to the end of its answer.
pub const DEFAULT_LOG_SINK_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's `DefaultMaxRequestBytes` of the loki sink: the lines of one push, 1 MiB.
pub const DEFAULT_LOKI_MAX_REQUEST_BYTES: u64 = 1 << 20;
/// The default `labels`: fit's `{"job": "fit", "namespace": "{$namespace}"}`, the gateway's name
/// akit's (decision 037).
pub const DEFAULT_LOKI_LABELS: [(&str, &str); 2] = [("job", "akit"), ("namespace", "{$namespace}")];

/// The fields of the sink `loki`'s params.
const SYNC_LOKI_SINK_FIELDS: &[&str] = &[
    "urls",
    "username",
    "password_env",
    "bearer_token_env",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "tenant",
    "tenant_field",
    "encoding",
    "labels",
    "structured_metadata",
    "codec",
    "timestamp_field",
    "max_request_bytes",
];

/// A piece of a record template (fit's `tmpl.Record`): the loki sink's labels and structured
/// metadata, the otlp_logs sink's resource and attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordPart {
    /// Text as it is.
    Text(String),
    /// `{name}`: the row's field `name` (after, or before when after is null) as text, empty
    /// when the row has none.
    Field(String),
    /// `{$namespace}`.
    Namespace,
    /// `{$op}`.
    Op,
    /// `{$source}`: the source module's name.
    Source,
    /// `{$key}`: the key as text.
    Key,
    /// `{$commit_time}`: RFC 3339 with nanoseconds, empty when unknown.
    CommitTime,
}

/// Parses a record template (fit's `tmpl.ParseRecord`): `{name}` a field, `{$namespace}`,
/// `{$op}`, `{$source}`, `{$key}` and `{$commit_time}` the record's parts, `{{` a brace.
///
/// # Errors
///
/// A `{` not closed, or a placeholder that names nothing.
pub fn parse_record_template(t: &str) -> Result<Vec<RecordPart>, String> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    while let Some(rest) = t.get(i..).filter(|r| !r.is_empty()) {
        if rest.starts_with("{{") {
            text.push('{');
            i = i.saturating_add(2);
            continue;
        }
        if !rest.starts_with('{') {
            let ch = rest.chars().next().unwrap_or('\u{fffd}');
            text.push(ch);
            i = i.saturating_add(ch.len_utf8());
            continue;
        }
        let Some(j) = rest.find('}') else {
            return Err(format!("a {{ at {i} is not closed"));
        };
        let name = rest.get(1..j).unwrap_or_default();
        let part = match name {
            "$namespace" => RecordPart::Namespace,
            "$op" => RecordPart::Op,
            "$source" => RecordPart::Source,
            "$key" => RecordPart::Key,
            "$commit_time" => RecordPart::CommitTime,
            n if n.is_empty() || n.starts_with('$') => {
                return Err(format!(
                    "{{{n}}} names nothing: a field, or one of $namespace, $op, $source, $key and $commit_time"
                ));
            }
            n => RecordPart::Field(n.to_owned()),
        };
        if !text.is_empty() {
            parts.push(RecordPart::Text(std::mem::take(&mut text)));
        }
        parts.push(part);
        i = i.saturating_add(j).saturating_add(1);
    }
    if !text.is_empty() {
        parts.push(RecordPart::Text(text));
    }
    Ok(parts)
}

/// What the log sinks' params say of their server (fit's `fibrest.Connection`): URLs tried in
/// turn, credentials from the environment, TLS, a timeout.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogConn {
    /// `urls` (required): each `http` or `https` with a host, no query, fragment or user,
    /// without a trailing `/`.
    pub urls: Vec<String>,
    /// `username`, for basic authentication, with `password_env` or none.
    pub username: String,
    /// `password_env`: the variable holding `username`'s password, read when the sink loads.
    pub password_env: String,
    /// `bearer_token_env`: the variable holding a token sent as `Authorization: Bearer`.
    pub bearer_token_env: String,
    /// `ca_file`: PEM certificates the server's is checked against, in place of the system's.
    pub ca_file: String,
    /// `cert_file`: a client certificate (PEM), with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s private key (PEM).
    pub key_file: String,
    /// `server_name`: the name the server's certificate must have, and the SNI sent.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_LOG_SINK_TIMEOUT`].
    pub timeout: Duration,
}

impl LogConn {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_LOG_SINK_TIMEOUT
        } else {
            self.timeout
        }
    }
}

/// `loki`'s `encoding`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LokiEncoding {
    /// `protobuf`, the default: logproto's `PushRequest`, compressed with snappy.
    #[default]
    Protobuf,
    /// `json`: Loki's JSON push.
    Json,
}

/// The sink `loki`'s params (fit's `syncloki.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LokiSink {
    /// The connection.
    pub conn: LogConn,
    /// `tenant`: sent as `X-Scope-OrgID`; none when empty.
    pub tenant: String,
    /// `tenant_field`: the row's field whose value is a record's tenant.
    pub tenant_field: String,
    /// `encoding`.
    pub encoding: LokiEncoding,
    /// `labels`, parsed, sorted by name; empty for [`DEFAULT_LOKI_LABELS`].
    pub labels: Vec<(String, Vec<RecordPart>)>,
    /// `structured_metadata`, parsed, sorted by name.
    pub structured_metadata: Vec<(String, Vec<RecordPart>)>,
    /// `codec`: `line` when `None`.
    pub codec: Option<Codec>,
    /// `timestamp_field`: the row's field holding a line's time.
    pub timestamp_field: String,
    /// `max_request_bytes`: 0 for [`DEFAULT_LOKI_MAX_REQUEST_BYTES`].
    pub max_request_bytes: u64,
}

impl LokiSink {
    /// `max_request_bytes`, or its default.
    #[must_use]
    pub fn max_request_bytes(&self) -> u64 {
        if self.max_request_bytes == 0 {
            DEFAULT_LOKI_MAX_REQUEST_BYTES
        } else {
            self.max_request_bytes
        }
    }

    /// `labels`, or [`DEFAULT_LOKI_LABELS`] parsed, sorted by name.
    #[must_use]
    pub fn labels(&self) -> Vec<(String, Vec<RecordPart>)> {
        if !self.labels.is_empty() {
            return self.labels.clone();
        }
        DEFAULT_LOKI_LABELS
            .iter()
            .map(|(n, t)| {
                (
                    (*n).to_owned(),
                    parse_record_template(t).unwrap_or_default(),
                )
            })
            .collect()
    }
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

/// Reads the connection's params of `o`, as fit's `fibrest.Connect` checks them (its checks
/// that need no file or environment).
pub(super) fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> LogConn {
    let mut c = LogConn::default();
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
                    format!(
                        "{u:?} is not an http or https URL of a host, with no query, fragment or user"
                    ),
                ),
            }
        }
    }
    for (key, field) in [
        ("username", &mut c.username),
        ("password_env", &mut c.password_env),
        ("bearer_token_env", &mut c.bearer_token_env),
        ("ca_file", &mut c.ca_file),
        ("cert_file", &mut c.cert_file),
        ("key_file", &mut c.key_file),
        ("server_name", &mut c.server_name),
    ] {
        if let Some((v, _)) = text_at(d, o, key) {
            *field = v;
        }
    }
    let at = |o: &Obj<'_>, k: &str| o.key_off(k).unwrap_or(o.off);
    for key in ["password_env", "bearer_token_env"] {
        let name = if key == "password_env" {
            &c.password_env
        } else {
            &c.bearer_token_env
        };
        if !name.is_empty() && !env_name(name) {
            d.error(
                at(o, key),
                &o.at(key),
                format!("{name:?} is not an environment variable's name"),
            );
        }
    }
    if c.username.contains([':', '\r', '\n']) {
        d.error(
            at(o, "username"),
            &o.at("username"),
            "a username has no ':' or line breaks",
        );
    }
    if !c.bearer_token_env.is_empty() && (!c.username.is_empty() || !c.password_env.is_empty()) {
        d.error(
            at(o, "bearer_token_env"),
            &o.at("bearer_token_env"),
            "a bearer token or a username, not both",
        );
    } else if !c.password_env.is_empty() && c.username.is_empty() {
        d.error(
            at(o, "password_env"),
            &o.at("password_env"),
            "password_env needs username",
        );
    }
    if c.cert_file.is_empty() != c.key_file.is_empty() {
        let a = o.key_off("cert_file").or(o.key_off("key_file"));
        d.error(
            a.unwrap_or(o.off),
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    c.timeout = duration(d, o, "timeout");
    c
}

/// Reads a map of record templates, `key` of `o`, sorted by name; `name_ok` checks a name, its
/// error what it returns.
pub(super) fn templates(
    d: &mut Decoder<'_>,
    o: &mut Obj<'_>,
    key: &str,
    name_ok: &dyn Fn(&str) -> Option<String>,
) -> Vec<(String, Vec<RecordPart>)> {
    let Some(v) = o.take(key) else {
        return Vec::new();
    };
    let at = o.at(key);
    let mut out: BTreeMap<String, Vec<RecordPart>> = BTreeMap::new();
    for (off, name, t) in d.string_map(v, &at) {
        if let Some(e) = name_ok(&name) {
            d.error(off, &at, e);
            continue;
        }
        match parse_record_template(&t) {
            Ok(p) => {
                out.insert(name, p);
            }
            Err(e) => d.error(off, &at, format!("{name}: {e}")),
        }
    }
    out.into_iter().collect()
}

/// Whether `s` is a Loki label's name: letters, digits and `_`, not starting with a digit.
fn label_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// The sink `loki`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> LokiSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return LokiSink::default();
    };
    let mut s = LokiSink {
        conn: conn(d, &mut o),
        ..LokiSink::default()
    };
    if let Some((t, at)) = text_at(d, &mut o, "tenant") {
        if t.contains(['\r', '\n', '|']) {
            d.error(at, &o.at("tenant"), "a tenant has no line breaks or |");
        }
        s.tenant = t;
    }
    for (key, field) in [
        ("tenant_field", &mut s.tenant_field),
        ("timestamp_field", &mut s.timestamp_field),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    s.encoding = match one_of(d, &mut o, "encoding", &["protobuf", "json"]) {
        Some(1) => LokiEncoding::Json,
        _ => LokiEncoding::Protobuf,
    };
    let names = |n: &str| {
        (!label_name(n) || n.starts_with("__")).then(|| {
            format!(
                "{n:?} is not a label's name: letters, digits and _, not starting with a digit or __"
            )
        })
    };
    s.labels = templates(d, &mut o, "labels", &names);
    s.structured_metadata = templates(d, &mut o, "structured_metadata", &names);
    s.codec = codec::member(d, &mut o);
    s.max_request_bytes = bytes(d, &mut o, "max_request_bytes");
    o.finish(d, SYNC_LOKI_SINK_FIELDS, &[]);
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn conf(sink: &str) -> Result<crate::model::Config, String> {
        crate::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "loki", "params": {sink}}}}}]}}]}}}}"#
            ),
            None,
        )
        .map_err(|e| e.to_string())
    }

    fn sink(params: &str) -> LokiSink {
        let c = conf(params).unwrap();
        let s = c.sync.unwrap();
        let crate::sync::SinkModule::Loki(k) = &s.pipelines[0].sinks[0].sink else {
            panic!("{:?}", s.pipelines[0].sinks[0].sink)
        };
        (**k).clone()
    }

    #[test]
    fn params() {
        let k = sink(
            r#"{"urls": ["http://loki:3100/", "https://logs.example.com/tenant-a"], "username": "u", "password_env": "P", "tenant": "team-a", "tenant_field": "team", "encoding": "json", "labels": {"job": "app", "level": "{level}"}, "structured_metadata": {"user": "{user}"}, "codec": {"module": "json"}, "timestamp_field": "at", "timeout": "5s", "max_request_bytes": 200}"#,
        );
        assert_eq!(
            k.conn.urls,
            ["http://loki:3100", "https://logs.example.com/tenant-a"]
        );
        assert_eq!(k.conn.timeout(), Duration::from_secs(5));
        assert_eq!(k.encoding, LokiEncoding::Json);
        assert_eq!(k.labels.len(), 2);
        assert_eq!(k.labels[0].0, "job");
        assert_eq!(k.labels[1].1, [RecordPart::Field("level".into())]);
        assert_eq!(k.max_request_bytes(), 200);
        assert!(k.codec.is_some());
        let d = sink(r#"{"urls": ["http://loki:3100"]}"#);
        assert_eq!(d.conn.timeout(), DEFAULT_LOG_SINK_TIMEOUT);
        assert_eq!(d.max_request_bytes(), DEFAULT_LOKI_MAX_REQUEST_BYTES);
        assert_eq!(d.encoding, LokiEncoding::Protobuf);
        let l = d.labels();
        assert_eq!(l[0], ("job".into(), vec![RecordPart::Text("akit".into())]));
        assert_eq!(l[1], ("namespace".into(), vec![RecordPart::Namespace]));
    }

    /// fit's TestProvisionErrors, the checks that need no file or environment.
    #[test]
    fn refused() {
        for (p, want) in [
            (
                r#"{"urls": ["http://x"], "labels": {"9bad": "x"}}"#,
                "not a label's name",
            ),
            (
                r#"{"urls": ["http://x"], "labels": {"__name": "x"}}"#,
                "not a label's name",
            ),
            (
                r#"{"urls": ["http://x"], "labels": {"a": "{"}}"#,
                "not closed",
            ),
            (
                r#"{"urls": ["http://x"], "structured_metadata": {"a": "{$nothing}"}}"#,
                "names nothing",
            ),
            (
                r#"{"urls": ["http://x"], "tenant": "a|b"}"#,
                "no line breaks",
            ),
            (r#"{"urls": ["ftp://x"]}"#, "not an http"),
            (r#"{"urls": ["http://x?a=1"]}"#, "not an http"),
            (r#"{"urls": []}"#, "no URLs"),
            (r#"{}"#, "urls"),
            (
                r#"{"urls": ["http://x"], "bearer_token_env": "T", "username": "u"}"#,
                "not both",
            ),
            (
                r#"{"urls": ["http://x"], "password_env": "P"}"#,
                "needs username",
            ),
            (r#"{"urls": ["http://x"], "username": "a:b"}"#, "no ':'"),
            (
                r#"{"urls": ["http://x"], "bearer_token_env": "1x"}"#,
                "environment variable",
            ),
            (r#"{"urls": ["http://x"], "cert_file": "c"}"#, "go together"),
            (
                r#"{"urls": ["http://x"], "encoding": "text"}"#,
                "not one of",
            ),
            (r#"{"urls": ["http://x"], "max_request_bytes": -1}"#, ""),
            (r#"{"urls": ["http://x"], "nope": 1}"#, "nope"),
        ] {
            let e = conf(p).unwrap_err();
            assert!(e.contains(want), "{p}: {e}");
        }
    }

    #[test]
    fn record_templates() {
        assert_eq!(
            parse_record_template("a{{b}-{x}{$op}{$source}{$key}{$commit_time}{$namespace}")
                .unwrap(),
            [
                RecordPart::Text("a{b}-".into()),
                RecordPart::Field("x".into()),
                RecordPart::Op,
                RecordPart::Source,
                RecordPart::Key,
                RecordPart::CommitTime,
                RecordPart::Namespace,
            ]
        );
        assert!(parse_record_template("{}").is_err());
        assert!(parse_record_template("{$record}").is_err());
        assert!(parse_record_template("x{").is_err());
        assert_eq!(parse_record_template("").unwrap(), []);
    }
}
