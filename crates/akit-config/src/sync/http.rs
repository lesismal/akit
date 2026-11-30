//! The `http` source's and sink's params, and the `sync_ingest` handler's (I178, fit's I171:
//! `sync/httpsync` and `handler/syncingest`), read with fit's fields, defaults, bounds and
//! checks. The connectors and the handler are `akit-sync-http`'s, which read the sink's secrets
//! from their environment variables and its TLS files when it loads (`akit validate` loads it),
//! as fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::collections::BTreeMap;
use std::time::Duration;

use super::codec::{self, Codec};
use super::transform::{env_name, one_of};
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::Decoder;
use crate::json::Node;
use crate::roles::{bytes, count, duration, text_at};

/// fit's `DefaultMaxPendingRequests`: the requests the source holds, taken and not yet
/// answered for good.
pub const DEFAULT_HTTP_MAX_PENDING_REQUESTS: usize = 1024;
/// The most `max_pending_requests` may be (fit's schema).
pub const MAX_HTTP_PENDING_REQUESTS: usize = 1_000_000;
/// fit's `DefaultMaxPendingBytes`: the bytes of bodies taken and not yet read, 64 MiB.
pub const DEFAULT_HTTP_MAX_PENDING_BYTES: u64 = 64 << 20;
/// fit's `DefaultNamespace`: the namespace of records that come without one.
pub const DEFAULT_HTTP_NAMESPACE: &str = "http";
/// fit's sink `DefaultTimeout`: one request, from connecting to the end of its answer.
pub const DEFAULT_HTTP_SINK_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's `DefaultMaxRequestBytes`: the most bytes of one request's body, 8 MiB.
pub const DEFAULT_HTTP_MAX_REQUEST_BYTES: u64 = 8 << 20;
/// fit's `DefaultIdempotencyHeader`.
pub const DEFAULT_HTTP_IDEMPOTENCY_HEADER: &str = "Idempotency-Key";
/// fit's handler `DefaultTimeout`: how long a request waits for its records' acknowledgement.
pub const DEFAULT_INGEST_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's handler `DefaultMaxBodyBytes`: the largest body taken, 8 MiB.
pub const DEFAULT_INGEST_MAX_BODY_BYTES: u64 = 8 << 20;
/// fit's handler `MaxBodyBytes`: the most `max_body_bytes` may be, 1 GiB.
pub const MAX_INGEST_BODY_BYTES: u64 = 1 << 30;
/// fit's handler `DefaultRetryAfter`.
pub const DEFAULT_INGEST_RETRY_AFTER: Duration = Duration::from_secs(1);

const SYNC_HTTP_SOURCE_FIELDS: &[&str] = &[
    "codec",
    "framing",
    "form",
    "namespace",
    "max_pending_requests",
    "max_pending_bytes",
];

const SYNC_HTTP_SINK_FIELDS: &[&str] = &[
    "url",
    "method",
    "format",
    "form",
    "codec",
    "content_type",
    "headers",
    "username",
    "password_env",
    "bearer_token_env",
    "idempotency_header",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "max_request_bytes",
];

/// The fields of the `sync_ingest` handler's params.
const SYNC_INGEST_FIELDS: &[&str] = &["pipeline", "timeout", "max_body_bytes", "retry_after"];

/// What the source's codec is handed (`framing`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HttpFraming {
    /// `lines`, the default: each line of the body, empty ones skipped, a trailing `\r` dropped.
    #[default]
    Lines,
    /// `body`: the whole body at once.
    Body,
}

/// What a JSON object is, without a codec (`form`, the `json` codec's).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HttpForm {
    /// `plain`, the default: a row, a message record whose `after` holds its members.
    #[default]
    Plain,
    /// `record`: a whole record in its canonical JSON.
    Record,
}

/// The source `http`'s params (fit's `httpsync.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HttpSource {
    /// `codec`: what makes records of a body in place of JSON; `None` for JSON and NDJSON.
    pub codec: Option<Codec>,
    /// `framing`, with `codec`.
    pub framing: HttpFraming,
    /// `form`, without `codec`.
    pub form: HttpForm,
    /// `namespace`: empty for [`DEFAULT_HTTP_NAMESPACE`].
    pub namespace: String,
    /// `max_pending_requests`, at most [`MAX_HTTP_PENDING_REQUESTS`]: 0 for
    /// [`DEFAULT_HTTP_MAX_PENDING_REQUESTS`].
    pub max_pending_requests: usize,
    /// `max_pending_bytes`: 0 for [`DEFAULT_HTTP_MAX_PENDING_BYTES`].
    pub max_pending_bytes: u64,
}

impl HttpSource {
    /// `namespace`, or its default.
    #[must_use]
    pub fn namespace(&self) -> &str {
        if self.namespace.is_empty() {
            DEFAULT_HTTP_NAMESPACE
        } else {
            &self.namespace
        }
    }

    /// `max_pending_requests`, or its default.
    #[must_use]
    pub fn max_pending_requests(&self) -> usize {
        if self.max_pending_requests == 0 {
            DEFAULT_HTTP_MAX_PENDING_REQUESTS
        } else {
            self.max_pending_requests
        }
    }

    /// `max_pending_bytes`, or its default.
    #[must_use]
    pub fn max_pending_bytes(&self) -> u64 {
        if self.max_pending_bytes == 0 {
            DEFAULT_HTTP_MAX_PENDING_BYTES
        } else {
            self.max_pending_bytes
        }
    }
}

/// The sink's request method (`method`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HttpMethod {
    /// `POST`, the default.
    #[default]
    Post,
    /// `PUT`.
    Put,
}

/// How the sink writes a batch without a codec (`format`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HttpFormat {
    /// `ndjson`, the default: a line of JSON a record (`application/x-ndjson`).
    #[default]
    Ndjson,
    /// `json`: a JSON array of them (`application/json`).
    Json,
}

/// The sink `http`'s params (fit's `httpsync.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HttpSink {
    /// `url` (required): `http` or `https`, with a host, no fragment or user.
    pub url: String,
    /// `method`.
    pub method: HttpMethod,
    /// `format`, without `codec`.
    pub format: HttpFormat,
    /// `form`, without `codec`.
    pub form: HttpForm,
    /// `codec`: what writes the batch in place of `format` and `form`.
    pub codec: Option<Codec>,
    /// `content_type`: a codec's body's; empty for `application/octet-stream`.
    pub content_type: String,
    /// `headers`: header fields every request carries, by name.
    pub headers: BTreeMap<String, String>,
    /// `username`, for basic authentication with `password_env`.
    pub username: String,
    /// `password_env`: the variable holding `username`'s password, read when the sink loads.
    pub password_env: String,
    /// `bearer_token_env`: the variable holding a token sent as `Authorization: Bearer`.
    pub bearer_token_env: String,
    /// `idempotency_header`: empty for [`DEFAULT_HTTP_IDEMPOTENCY_HEADER`].
    pub idempotency_header: String,
    /// `ca_file`: PEM certificates the endpoint's is checked against, in place of the system's.
    pub ca_file: String,
    /// `cert_file`: a client certificate (PEM), with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s private key (PEM).
    pub key_file: String,
    /// `server_name`: the name the endpoint's certificate must have, and the SNI sent.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_HTTP_SINK_TIMEOUT`].
    pub timeout: Duration,
    /// `max_request_bytes`: 0 for [`DEFAULT_HTTP_MAX_REQUEST_BYTES`].
    pub max_request_bytes: u64,
}

impl HttpSink {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_HTTP_SINK_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// `max_request_bytes`, or its default.
    #[must_use]
    pub fn max_request_bytes(&self) -> u64 {
        if self.max_request_bytes == 0 {
            DEFAULT_HTTP_MAX_REQUEST_BYTES
        } else {
            self.max_request_bytes
        }
    }

    /// `idempotency_header`, or its default.
    #[must_use]
    pub fn idempotency_header(&self) -> &str {
        if self.idempotency_header.is_empty() {
            DEFAULT_HTTP_IDEMPOTENCY_HEADER
        } else {
            &self.idempotency_header
        }
    }

    /// The `Content-Type` of the requests' bodies: `content_type` (or
    /// `application/octet-stream`) with a codec, else `format`'s.
    #[must_use]
    pub fn content_type(&self) -> &str {
        match (&self.codec, self.format) {
            (Some(_), _) if self.content_type.is_empty() => "application/octet-stream",
            (Some(_), _) => &self.content_type,
            (None, HttpFormat::Json) => "application/json",
            (None, HttpFormat::Ndjson) => "application/x-ndjson",
        }
    }
}

/// The handler `sync_ingest`'s params (fit's `syncingest.Ingest`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncIngest {
    /// `pipeline` (required): the sync pipeline whose `http` source takes the bodies.
    pub pipeline: String,
    /// `timeout`: zero for [`DEFAULT_INGEST_TIMEOUT`].
    pub timeout: Duration,
    /// `max_body_bytes`, at most [`MAX_INGEST_BODY_BYTES`]: 0 for
    /// [`DEFAULT_INGEST_MAX_BODY_BYTES`].
    pub max_body_bytes: u64,
    /// `retry_after`: zero for [`DEFAULT_INGEST_RETRY_AFTER`].
    pub retry_after: Duration,
}

impl SyncIngest {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_INGEST_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// `max_body_bytes`, or its default.
    #[must_use]
    pub fn max_body_bytes(&self) -> u64 {
        if self.max_body_bytes == 0 {
            DEFAULT_INGEST_MAX_BODY_BYTES
        } else {
            self.max_body_bytes
        }
    }

    /// The `Retry-After` a 503 carries: `retry_after` (or its default) in whole seconds,
    /// rounded up, at least 1.
    #[must_use]
    pub fn retry_after_secs(&self) -> u64 {
        let d = if self.retry_after.is_zero() {
            DEFAULT_INGEST_RETRY_AFTER
        } else {
            self.retry_after
        };
        let s = d.as_secs();
        let s = if d.subsec_nanos() > 0 {
            s.saturating_add(1)
        } else {
            s
        };
        s.max(1)
    }
}

/// Whether `name` is an HTTP token (RFC 9110), as a header field's name is (fit's
/// `validToken`).
#[must_use]
pub fn valid_token(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c))
}

/// Whether `s` is an `http` or `https` URL of a host, with no fragment or user (fit's check of
/// the sink's `url`).
fn http_url(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once("://") else {
        return false;
    };
    if scheme != "http" && scheme != "https" {
        return false;
    }
    if rest.contains('#') || rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let host = rest.split(['/', '?']).next().unwrap_or_default();
    !(host.is_empty() || host.contains('@') || host.starts_with(':'))
}

/// The source `http`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> HttpSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return HttpSource::default();
    };
    let mut s = HttpSource {
        codec: codec::member(d, &mut o),
        ..HttpSource::default()
    };
    let framing_at = o.key_off("framing");
    s.framing = match one_of(d, &mut o, "framing", &["lines", "body"]) {
        Some(1) => HttpFraming::Body,
        _ => HttpFraming::Lines,
    };
    if let Some(at) = framing_at {
        if s.codec.is_none() {
            d.error(
                at,
                &o.at("framing"),
                "framing is codec's: without one the body is JSON",
            );
        }
    }
    s.form = match one_of(d, &mut o, "form", &["plain", "record"]) {
        Some(1) => HttpForm::Record,
        _ => HttpForm::Plain,
    };
    if let Some((v, _)) = text_at(d, &mut o, "namespace") {
        s.namespace = v;
    }
    let max = i64::try_from(MAX_HTTP_PENDING_REQUESTS).unwrap_or(i64::MAX);
    s.max_pending_requests = count(d, &mut o, "max_pending_requests", max);
    s.max_pending_bytes = bytes(d, &mut o, "max_pending_bytes");
    o.finish(d, SYNC_HTTP_SOURCE_FIELDS, &[]);
    s
}

/// The sink `http`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> HttpSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return HttpSink::default();
    };
    let mut s = HttpSink::default();
    if let Some(v) = o.require(d, "url") {
        let at = o.at("url");
        if let Some(u) = d.string(v, &at) {
            if !http_url(&u) {
                d.error(
                    v.off,
                    &at,
                    format!(
                        "{u:?} is not an http or https URL of a host, with no fragment or user"
                    ),
                );
            }
            s.url = u;
        }
    }
    s.method = match one_of(d, &mut o, "method", &["POST", "PUT"]) {
        Some(1) => HttpMethod::Put,
        _ => HttpMethod::Post,
    };
    let format_at = o.key_off("format");
    s.format = match one_of(d, &mut o, "format", &["ndjson", "json"]) {
        Some(1) => HttpFormat::Json,
        _ => HttpFormat::Ndjson,
    };
    let form_at = o.key_off("form");
    s.form = match one_of(d, &mut o, "form", &["plain", "record"]) {
        Some(1) => HttpForm::Record,
        _ => HttpForm::Plain,
    };
    let codec_at = o.key_off("codec");
    s.codec = codec::member(d, &mut o);
    if s.codec.is_some() && (format_at.is_some() || form_at.is_some()) {
        d.error(
            codec_at.unwrap_or(o.off),
            &o.at("codec"),
            "a codec, or format and form, not both",
        );
    }
    if let Some((ct, at)) = text_at(d, &mut o, "content_type") {
        if !ct.is_empty() && s.codec.is_none() {
            d.error(
                at,
                &o.at("content_type"),
                "content_type is a codec's: format sets its own",
            );
        } else if ct.contains(['\r', '\n', '\0']) {
            d.error(at, &o.at("content_type"), "a line break or NUL");
        }
        s.content_type = ct;
    }
    if let Some((h, _)) = text_at(d, &mut o, "idempotency_header") {
        s.idempotency_header = h;
    }
    let idem = s.idempotency_header().to_owned();
    if !valid_token(&idem) {
        let at = o.key_off("idempotency_header").unwrap_or(o.off);
        d.error(
            at,
            &o.at("idempotency_header"),
            format!("{idem:?} is not a valid header name"),
        );
    }
    if let Some(v) = o.take("headers") {
        let at = o.at("headers");
        for (hoff, name, value) in d.string_map(v, &at) {
            if !valid_token(&name) {
                d.error(hoff, &at, format!("{name:?} is not a valid header name"));
            } else if value.contains(['\r', '\n', '\0']) {
                d.error(
                    hoff,
                    &at,
                    format!("the value of {name} holds a line break or NUL"),
                );
            } else if ["Authorization", "Content-Type", "Content-Length", "Host"]
                .iter()
                .any(|r| r.eq_ignore_ascii_case(&name))
                || name.eq_ignore_ascii_case(&idem)
            {
                d.error(hoff, &at, format!("{name} is set by the sink"));
            } else {
                s.headers.insert(name, value);
            }
        }
    }
    for (key, field) in [
        ("username", &mut s.username),
        ("password_env", &mut s.password_env),
        ("bearer_token_env", &mut s.bearer_token_env),
        ("ca_file", &mut s.ca_file),
        ("cert_file", &mut s.cert_file),
        ("key_file", &mut s.key_file),
        ("server_name", &mut s.server_name),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    let at = |o: &crate::decode::Obj<'_>, k: &str| o.key_off(k).unwrap_or(o.off);
    for key in ["password_env", "bearer_token_env"] {
        let name = if key == "password_env" {
            &s.password_env
        } else {
            &s.bearer_token_env
        };
        if !name.is_empty() && !env_name(name) {
            d.error(
                at(&o, key),
                &o.at(key),
                format!("{name:?} is not an environment variable's name"),
            );
        }
    }
    if !s.bearer_token_env.is_empty() && (!s.username.is_empty() || !s.password_env.is_empty()) {
        d.error(
            at(&o, "bearer_token_env"),
            &o.at("bearer_token_env"),
            "a bearer token or a username, not both",
        );
    } else if s.username.is_empty() != s.password_env.is_empty() {
        d.error(
            at(&o, "username"),
            &o.at("username"),
            "username and password_env go together",
        );
    }
    if s.username.contains([':', '\r', '\n']) {
        d.error(
            at(&o, "username"),
            &o.at("username"),
            "a username has no ':' or line breaks",
        );
    }
    if s.cert_file.is_empty() != s.key_file.is_empty() {
        let a = o.key_off("cert_file").or(o.key_off("key_file"));
        d.error(
            a.unwrap_or(o.off),
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    s.timeout = duration(d, &mut o, "timeout");
    s.max_request_bytes = bytes(d, &mut o, "max_request_bytes");
    o.finish(d, SYNC_HTTP_SINK_FIELDS, &[]);
    s
}

/// The handler `sync_ingest`'s params.
pub(crate) fn sync_ingest(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> Option<SyncIngest> {
    let none = empty_params(off);
    let mut o = d.object(params_or_empty(params, &none), pp)?;
    let mut h = SyncIngest::default();
    if let Some(v) = o.require(d, "pipeline") {
        let at = o.at("pipeline");
        if let Some(p) = d.string(v, &at) {
            if p.is_empty() {
                d.error(v.off, &at, "no pipeline");
            }
            h.pipeline = p;
        }
    }
    h.timeout = duration(d, &mut o, "timeout");
    let max = i64::try_from(MAX_INGEST_BODY_BYTES).unwrap_or(i64::MAX);
    h.max_body_bytes = o
        .take("max_body_bytes")
        .and_then(|v| d.int(v, &o.at("max_body_bytes"), 0, max))
        .and_then(|n| u64::try_from(n).ok())
        .unwrap_or(0);
    h.retry_after = duration(d, &mut o, "retry_after");
    o.finish(d, SYNC_INGEST_FIELDS, &[]);
    Some(h)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn conf(sink: &str, source: &str) -> Result<crate::model::Config, String> {
        crate::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "http", "params": {source}}}, "sinks": [{{"name": "s", "sink": {{"module": "http", "params": {sink}}}}}]}}]}}}}"#
            ),
            None,
        )
        .map_err(|e| e.to_string())
    }

    fn ingest(params: &str) -> Result<crate::model::Config, String> {
        crate::from_json(
            &format!(
                r#"{{"listeners": [{{"name": "web", "address": ":8080"}}], "routes": [{{"handler": {{"module": "sync_ingest", "params": {params}}}}}]}}"#
            ),
            None,
        )
        .map_err(|e| e.to_string())
    }

    #[test]
    fn params() {
        let c = conf(
            r#"{"url": "https://c.example.com/ingest?x=1", "method": "PUT", "format": "json", "form": "record", "headers": {"X-Tenant": "a"}, "bearer_token_env": "T", "idempotency_header": "X-Dedup", "timeout": "5s", "max_request_bytes": 10}"#,
            r#"{"codec": {"module": "csv"}, "framing": "body", "namespace": "events", "max_pending_requests": 3, "max_pending_bytes": 100}"#,
        )
        .unwrap();
        let s = c.sync.unwrap();
        let p = &s.pipelines[0];
        let crate::sync::SinkModule::Http(k) = &p.sinks[0].sink else {
            panic!("{:?}", p.sinks[0].sink)
        };
        assert_eq!(k.method, HttpMethod::Put);
        assert_eq!(k.format, HttpFormat::Json);
        assert_eq!(k.form, HttpForm::Record);
        assert_eq!(k.content_type(), "application/json");
        assert_eq!(k.headers.get("X-Tenant").map(String::as_str), Some("a"));
        assert_eq!(k.idempotency_header(), "X-Dedup");
        assert_eq!(
            (k.timeout(), k.max_request_bytes()),
            (Duration::from_secs(5), 10)
        );
        let crate::sync::Source::Http(r) = &p.source else {
            panic!("{:?}", p.source)
        };
        assert_eq!(r.framing, HttpFraming::Body);
        assert_eq!(r.namespace(), "events");
        assert_eq!((r.max_pending_requests(), r.max_pending_bytes()), (3, 100));

        let c = conf(r#"{"url": "http://h"}"#, "{}").unwrap();
        let s = c.sync.unwrap();
        let crate::sync::SinkModule::Http(k) = &s.pipelines[0].sinks[0].sink else {
            panic!()
        };
        assert_eq!(k.content_type(), "application/x-ndjson");
        assert_eq!(k.idempotency_header(), DEFAULT_HTTP_IDEMPOTENCY_HEADER);
        assert_eq!(k.timeout(), DEFAULT_HTTP_SINK_TIMEOUT);
        let crate::sync::Source::Http(r) = &s.pipelines[0].source else {
            panic!()
        };
        assert_eq!(r.namespace(), "http");
        assert_eq!(r.max_pending_requests(), DEFAULT_HTTP_MAX_PENDING_REQUESTS);
    }

    /// fit's `TestSinkProvisionRefuses`, `TestSinkProvisionFiles` and `TestSourceProvision`:
    /// what the config refuses (the variables' values and the files are the sink's to read).
    #[test]
    fn refusals() {
        for (sink, source, want) in [
            (r#"{"url": "ftp://h/x"}"#, "{}", "url"),
            (r#"{"url": "http://u@h"}"#, "{}", "url"),
            (r#"{"url": "http://h#f"}"#, "{}", "url"),
            (
                r#"{"url": "http://h", "headers": {"Authorization": "x"}}"#,
                "{}",
                "set by the sink",
            ),
            (
                r#"{"url": "http://h", "headers": {"Idempotency-Key": "x"}}"#,
                "{}",
                "set by the sink",
            ),
            (
                r#"{"url": "http://h", "headers": {"Bad Name": "x"}}"#,
                "{}",
                "valid header name",
            ),
            (
                r#"{"url": "http://h", "headers": {"": "x"}}"#,
                "{}",
                "valid header name",
            ),
            (
                r#"{"url": "http://h", "headers": {"X-A": "a\nb"}}"#,
                "{}",
                "line break",
            ),
            (r#"{"url": "http://h", "username": "u"}"#, "{}", "username"),
            (
                r#"{"url": "http://h", "bearer_token_env": "T", "username": "u"}"#,
                "{}",
                "not both",
            ),
            (
                r#"{"url": "http://h", "bearer_token_env": "1BAD"}"#,
                "{}",
                "environment variable",
            ),
            (
                r#"{"url": "http://h", "username": "a:b", "password_env": "P"}"#,
                "{}",
                "no ':'",
            ),
            (
                r#"{"url": "http://h", "content_type": "text/csv"}"#,
                "{}",
                "codec",
            ),
            (
                r#"{"url": "http://h", "codec": {"module": "csv"}, "format": "json"}"#,
                "{}",
                "not both",
            ),
            (
                r#"{"url": "http://h", "codec": {"module": "line"}, "content_type": "text/x\r\nX: y"}"#,
                "{}",
                "line break",
            ),
            (
                r#"{"url": "http://h", "cert_file": "/x"}"#,
                "{}",
                "together",
            ),
            (
                r#"{"url": "http://h", "idempotency_header": "a b"}"#,
                "{}",
                "idempotency_header",
            ),
            (r#"{"url": "http://h", "method": "GET"}"#, "{}", "method"),
            (
                r#"{"url": "http://h"}"#,
                r#"{"framing": "body"}"#,
                "framing",
            ),
            (r#"{"url": "http://h"}"#, r#"{"form": "x"}"#, "form"),
            (
                r#"{"url": "http://h"}"#,
                r#"{"max_pending_requests": 1000001}"#,
                "max_pending_requests",
            ),
            (r#"{"url": "http://h"}"#, r#"{"extra": 1}"#, "extra"),
            ("{}", "{}", "url"),
        ] {
            let err = conf(sink, source).unwrap_err();
            assert!(err.contains(want), "{sink} {source}: {err}");
        }
    }

    #[test]
    fn handler() {
        let c = ingest(
            r#"{"pipeline": "p", "timeout": "10s", "max_body_bytes": 64, "retry_after": "1500ms"}"#,
        )
        .unwrap();
        let crate::model::Handler::SyncIngest(h) = &c.routes[0].handler else {
            panic!("{:?}", c.routes[0].handler)
        };
        assert_eq!(h.pipeline, "p");
        assert_eq!(h.timeout(), Duration::from_secs(10));
        assert_eq!(h.max_body_bytes(), 64);
        assert_eq!(h.retry_after_secs(), 2);
        let d = SyncIngest::default();
        assert_eq!(
            (d.timeout(), d.max_body_bytes(), d.retry_after_secs()),
            (DEFAULT_INGEST_TIMEOUT, DEFAULT_INGEST_MAX_BODY_BYTES, 1)
        );
        for (params, want) in [
            (r#"{"pipeline": ""}"#, "no pipeline"),
            ("{}", "pipeline"),
            (
                r#"{"pipeline": "p", "max_body_bytes": 1073741825}"#,
                "max_body_bytes",
            ),
            (r#"{"pipeline": "p", "x": 1}"#, "x"),
        ] {
            let err = ingest(params).unwrap_err();
            assert!(err.contains(want), "{params}: {err}");
        }
    }
}
