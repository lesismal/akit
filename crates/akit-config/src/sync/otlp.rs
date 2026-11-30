//! The `otlp_logs` sink's params (I210, fit's I219: `sync/otlp`), read with fit's fields,
//! defaults, bounds and checks; the connection and the record templates are the `loki` sink's
//! (`loki.rs`). The connector is `akit-sync-otlp`'s, which reads the secrets from their
//! environment variables, `headers_file` and the TLS files when it loads (`akit validate` loads
//! it), as fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use super::codec::{self, Codec};
use super::loki::{LogConn, RecordPart, conn, parse_record_template, templates};
use super::transform::one_of;
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::Decoder;
use crate::json::Node;
use crate::roles::{bytes, text_at};

/// fit's `DefaultMaxRequestBytes` of the otlp_logs sink: the log records of one export, 4 MiB.
pub const DEFAULT_OTLP_MAX_REQUEST_BYTES: u64 = 4 << 20;
/// The default `service_name`: fit's `fit`, kept although decision 037 renames the defaults that
/// name the gateway, since the v1 freeze promises it (`tests/compat/v1/config.txt`, written before
/// akit had the sink); `telemetry.service_name`'s is `akit`.
pub const DEFAULT_OTLP_SERVICE_NAME: &str = "fit";
/// The default `attributes`: fit's `{"fit.namespace": "{$namespace}", "fit.op": "{$op}"}`, the
/// gateway's name akit's (decision 037), as its span attributes are.
pub const DEFAULT_OTLP_ATTRIBUTES: [(&str, &str); 2] =
    [("akit.namespace", "{$namespace}"), ("akit.op", "{$op}")];
/// The path of OTLP/HTTP's logs.
pub const OTLP_LOGS_PATH: &str = "/v1/logs";

/// The fields of the sink `otlp_logs`'s params.
const SYNC_OTLP_LOGS_SINK_FIELDS: &[&str] = &[
    "urls",
    "username",
    "password_env",
    "bearer_token_env",
    "headers_file",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "encoding",
    "compression",
    "service_name",
    "resource",
    "attributes",
    "body",
    "codec",
    "timestamp_field",
    "severity_field",
    "trace_id_field",
    "span_id_field",
    "max_request_bytes",
];

/// `otlp_logs`'s `encoding`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OtlpEncoding {
    /// `protobuf`, the default (`application/x-protobuf`).
    #[default]
    Protobuf,
    /// `json` (`application/json`).
    Json,
}

/// `otlp_logs`'s `body`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OtlpBody {
    /// `line`, the default: the text the codec makes.
    #[default]
    Line,
    /// `row`: the record's row as a map of its fields, typed.
    Row,
}

/// The sink `otlp_logs`'s params (fit's `syncotlp.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OtlpLogsSink {
    /// The connection; its URLs all end in `/v1/logs`, or none does.
    pub conn: LogConn,
    /// `headers_file`: a file of `Name: value` lines sent with every export, read when the sink
    /// loads.
    pub headers_file: String,
    /// `encoding`.
    pub encoding: OtlpEncoding,
    /// `compression`: gzip, the default, when true.
    pub gzip: bool,
    /// `service_name`: empty for [`DEFAULT_OTLP_SERVICE_NAME`].
    pub service_name: String,
    /// `resource`, parsed, sorted by name.
    pub resource: Vec<(String, Vec<RecordPart>)>,
    /// `attributes`, parsed, sorted by name; empty for [`DEFAULT_OTLP_ATTRIBUTES`].
    pub attributes: Vec<(String, Vec<RecordPart>)>,
    /// `body`.
    pub body: OtlpBody,
    /// `codec`: `line` when `None`; none with `body` `row`.
    pub codec: Option<Codec>,
    /// `timestamp_field`.
    pub timestamp_field: String,
    /// `severity_field`.
    pub severity_field: String,
    /// `trace_id_field`.
    pub trace_id_field: String,
    /// `span_id_field`.
    pub span_id_field: String,
    /// `max_request_bytes`: 0 for [`DEFAULT_OTLP_MAX_REQUEST_BYTES`].
    pub max_request_bytes: u64,
}

impl OtlpLogsSink {
    /// `max_request_bytes`, or its default.
    #[must_use]
    pub fn max_request_bytes(&self) -> u64 {
        if self.max_request_bytes == 0 {
            DEFAULT_OTLP_MAX_REQUEST_BYTES
        } else {
            self.max_request_bytes
        }
    }

    /// `service_name`, or its default.
    #[must_use]
    pub fn service_name(&self) -> &str {
        if self.service_name.is_empty() {
            DEFAULT_OTLP_SERVICE_NAME
        } else {
            &self.service_name
        }
    }

    /// `attributes`, or [`DEFAULT_OTLP_ATTRIBUTES`] parsed, sorted by name.
    #[must_use]
    pub fn attributes(&self) -> Vec<(String, Vec<RecordPart>)> {
        if !self.attributes.is_empty() {
            return self.attributes.clone();
        }
        DEFAULT_OTLP_ATTRIBUTES
            .iter()
            .map(|(n, t)| {
                (
                    (*n).to_owned(),
                    parse_record_template(t).unwrap_or_default(),
                )
            })
            .collect()
    }

    /// The path the exports are posted to after each URL: [`OTLP_LOGS_PATH`], or none when the
    /// URLs end in it.
    #[must_use]
    pub fn path(&self) -> &'static str {
        if self.conn.urls.iter().any(|u| ends_in_logs(u)) {
            ""
        } else {
            OTLP_LOGS_PATH
        }
    }
}

fn ends_in_logs(u: &str) -> bool {
    u.trim_end_matches('/').ends_with(OTLP_LOGS_PATH)
}

/// The sink `otlp_logs`'s params.
pub(super) fn sink(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> OtlpLogsSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return OtlpLogsSink::default();
    };
    let mut s = OtlpLogsSink {
        conn: conn(d, &mut o),
        gzip: true,
        ..OtlpLogsSink::default()
    };
    let ends = s.conn.urls.iter().filter(|u| ends_in_logs(u)).count();
    if ends != 0 && ends != s.conn.urls.len() {
        let at = o.key_off("urls").unwrap_or(o.off);
        d.error(
            at,
            &o.at("urls"),
            "some URLs end in /v1/logs and some do not",
        );
    }
    for (key, field) in [
        ("headers_file", &mut s.headers_file),
        ("service_name", &mut s.service_name),
        ("timestamp_field", &mut s.timestamp_field),
        ("severity_field", &mut s.severity_field),
        ("trace_id_field", &mut s.trace_id_field),
        ("span_id_field", &mut s.span_id_field),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    s.encoding = match one_of(d, &mut o, "encoding", &["protobuf", "json"]) {
        Some(1) => OtlpEncoding::Json,
        _ => OtlpEncoding::Protobuf,
    };
    s.gzip = one_of(d, &mut o, "compression", &["gzip", "none"]) != Some(1);
    let body_at = o.key_off("body");
    s.body = match one_of(d, &mut o, "body", &["line", "row"]) {
        Some(1) => OtlpBody::Row,
        _ => OtlpBody::Line,
    };
    s.resource = templates(d, &mut o, "resource", &|n: &str| {
        if n.is_empty() {
            Some("an attribute without a name".into())
        } else if n == "service.name" || n == "service.version" {
            Some(format!("{n} is the sink's: service_name sets service.name"))
        } else {
            None
        }
    });
    s.attributes = templates(d, &mut o, "attributes", &|n: &str| {
        n.is_empty().then(|| "an attribute without a name".into())
    });
    let codec_at = o.key_off("codec");
    s.codec = codec::member(d, &mut o);
    if s.codec.is_some() && s.body == OtlpBody::Row {
        d.error(
            codec_at.or(body_at).unwrap_or(o.off),
            &o.at("codec"),
            "a codec makes a line: body row has none",
        );
    }
    s.max_request_bytes = bytes(d, &mut o, "max_request_bytes");
    o.finish(d, SYNC_OTLP_LOGS_SINK_FIELDS, &[]);
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn conf(sink: &str) -> Result<crate::model::Config, String> {
        crate::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "otlp_logs", "params": {sink}}}}}]}}]}}}}"#
            ),
            None,
        )
        .map_err(|e| e.to_string())
    }

    fn sink(params: &str) -> OtlpLogsSink {
        let c = conf(params).unwrap();
        let s = c.sync.unwrap();
        let crate::sync::SinkModule::OtlpLogs(k) = &s.pipelines[0].sinks[0].sink else {
            panic!("{:?}", s.pipelines[0].sinks[0].sink)
        };
        (**k).clone()
    }

    #[test]
    fn params() {
        let k = sink(
            r#"{"urls": ["http://c:4318/v1/logs/"], "bearer_token_env": "T", "headers_file": "h", "encoding": "json", "compression": "none", "service_name": "shop", "resource": {"host.name": "{host}"}, "attributes": {"k": "{$key}"}, "body": "row", "timestamp_field": "at", "severity_field": "sev", "trace_id_field": "t", "span_id_field": "s", "max_request_bytes": 400}"#,
        );
        assert_eq!(k.conn.urls, ["http://c:4318/v1/logs"]);
        assert_eq!(k.path(), "");
        assert_eq!(k.encoding, OtlpEncoding::Json);
        assert!(!k.gzip);
        assert_eq!(k.service_name(), "shop");
        assert_eq!(k.body, OtlpBody::Row);
        assert_eq!(k.attributes()[0].1, [RecordPart::Key]);
        assert_eq!(k.max_request_bytes(), 400);
        let d = sink(r#"{"urls": ["http://c:4318"]}"#);
        assert_eq!(d.path(), OTLP_LOGS_PATH);
        assert!(d.gzip);
        assert_eq!(d.service_name(), "fit");
        assert_eq!(d.max_request_bytes(), DEFAULT_OTLP_MAX_REQUEST_BYTES);
        let a = d.attributes();
        assert_eq!(a[0].0, "akit.namespace");
        assert_eq!(a[1], ("akit.op".into(), vec![RecordPart::Op]));
    }

    /// fit's TestProvisionErrors, the checks that need no file or environment.
    #[test]
    fn refused() {
        for (p, want) in [
            (
                r#"{"urls": ["http://x/v1/logs", "http://y"]}"#,
                "some URLs end",
            ),
            (
                r#"{"urls": ["http://x"], "resource": {"service.name": "x"}}"#,
                "the sink's",
            ),
            (
                r#"{"urls": ["http://x"], "attributes": {"": "x"}}"#,
                "without a name",
            ),
            (
                r#"{"urls": ["http://x"], "attributes": {"a": "{"}}"#,
                "not closed",
            ),
            (
                r#"{"urls": ["http://x"], "body": "row", "codec": {"module": "json"}}"#,
                "body row has none",
            ),
            (
                r#"{"urls": ["http://x"], "compression": "zstd"}"#,
                "not one of",
            ),
            (r#"{"urls": ["http://x"], "body": "text"}"#, "not one of"),
            (r#"{"urls": ["http://x"], "nope": 1}"#, "nope"),
        ] {
            let e = conf(p).unwrap_err();
            assert!(e.contains(want), "{p}: {e}");
        }
    }
}
