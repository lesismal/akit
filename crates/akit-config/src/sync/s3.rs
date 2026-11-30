//! The `s3` sink's and source's params (I194, fit's I187: `sync/s3`), read with fit's fields,
//! defaults, bounds and checks. The connectors are `akit-sync-s3`'s, which read the secrets from
//! their environment variables and the CA file when they load (`akit validate` loads them), as
//! fit's `NewConn` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::time::Duration;

use super::codec::{self, Codec};
use super::transform::{env_name, one_of};
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::{Decoder, Obj};
use crate::json::Node;
use crate::roles::{boolean, duration, text_at};

/// fit's `DefaultRegion`.
pub const DEFAULT_S3_REGION: &str = "us-east-1";
/// fit's `DefaultTimeout`: one request, from connecting to the end of its answer.
pub const DEFAULT_S3_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's `DefaultKeyTemplate`.
pub const DEFAULT_S3_KEY: &str = "{namespace}/{date}/{timestamp}-{position}{ext}";
/// fit's `DefaultMaxObjectBytes`: the most bytes of lines in one object, 64 MiB.
pub const DEFAULT_S3_MAX_OBJECT_BYTES: u64 = 64 << 20;
/// fit's `MaxObjectBytes`: the most a single `PUT` takes, 5 GiB.
pub const MAX_S3_OBJECT_BYTES: u64 = 5 << 30;
/// fit's `DefaultPollInterval`.
pub const DEFAULT_S3_POLL_INTERVAL: Duration = Duration::from_secs(30);
/// fit's `DefaultRangeBytes`: the bytes one ranged `GET` reads, 8 MiB.
pub const DEFAULT_S3_RANGE_BYTES: u64 = 8 << 20;
/// The most `range_bytes` and `max_line_bytes` may be (fit's schema), 64 MiB.
pub const MAX_S3_RANGE_BYTES: u64 = 64 << 20;
/// fit's `DefaultMaxLineBytes`, 1 MiB.
pub const DEFAULT_S3_MAX_LINE_BYTES: usize = 1 << 20;

const SYNC_S3_SINK_FIELDS: &[&str] = &[
    "endpoint",
    "region",
    "bucket",
    "addressing",
    "access_key_id",
    "secret_access_key_env",
    "session_token_env",
    "ca_file",
    "server_name",
    "timeout",
    "key",
    "codec",
    "gzip",
    "max_object_bytes",
];

const SYNC_S3_SOURCE_FIELDS: &[&str] = &[
    "endpoint",
    "region",
    "bucket",
    "addressing",
    "access_key_id",
    "secret_access_key_env",
    "session_token_env",
    "ca_file",
    "server_name",
    "timeout",
    "prefix",
    "start_after",
    "codec",
    "decompress",
    "namespace",
    "poll_interval",
    "range_bytes",
    "max_line_bytes",
];

/// The connection's params, which the sink and the source both have (fit's `ConnParams`), as
/// fit's `NewConn` checks them; the secrets are read by the connector.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct S3Conn {
    /// `endpoint`: `scheme://host[:port]`, no path; empty for AWS's endpoint of `region`.
    pub endpoint: String,
    /// `region`: empty for [`DEFAULT_S3_REGION`].
    pub region: String,
    /// `bucket` (required).
    pub bucket: String,
    /// `addressing`: the bucket in the host (`true`, virtual) or in the path (`false`), as
    /// written or by its default (virtual for AWS, path for an endpoint).
    pub virtual_host: bool,
    /// `access_key_id`: requests are not signed when empty.
    pub access_key_id: String,
    /// `secret_access_key_env`: the variable holding the secret.
    pub secret_access_key_env: String,
    /// `session_token_env`: the variable holding a session token; none when empty.
    pub session_token_env: String,
    /// `ca_file`: PEM certificates the server's is checked against, in place of the system's.
    pub ca_file: String,
    /// `server_name`: the name the server's certificate must have, and the SNI sent.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_S3_TIMEOUT`].
    pub timeout: Duration,
}

impl S3Conn {
    /// `region`, or its default.
    #[must_use]
    pub fn region(&self) -> &str {
        if self.region.is_empty() {
            DEFAULT_S3_REGION
        } else {
            &self.region
        }
    }

    /// `endpoint`, or AWS's of `region`.
    #[must_use]
    pub fn endpoint(&self) -> String {
        if self.endpoint.is_empty() {
            format!("https://s3.{}.amazonaws.com", self.region())
        } else {
            self.endpoint.clone()
        }
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_S3_TIMEOUT
        } else {
            self.timeout
        }
    }
}

/// A placeholder of the sink's `key` template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum S3KeyPh {
    /// `{namespace}`, a leading `/` dropped.
    Namespace,
    /// `{date}`, as `2006-01-02`.
    Date,
    /// `{yyyy}`.
    Year,
    /// `{mm}`.
    Month,
    /// `{dd}`.
    Day,
    /// `{hh}`.
    Hour,
    /// `{timestamp}`, as `20060102T150405.000000000Z`.
    Timestamp,
    /// `{position}`, 20 hex digits.
    Position,
    /// `{ext}`, the codec's extension and `.gz` when gzipped.
    Ext,
}

/// A piece of the sink's `key` template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum S3KeyPart {
    /// Text as it is.
    Text(String),
    /// A placeholder.
    Ph(S3KeyPh),
}

/// Parses the sink's `key` template (fit's `parseKey`); the default when empty.
///
/// # Errors
///
/// A brace not closed, a `}` with no `{`, an unknown placeholder, or no `{position}`.
pub fn parse_s3_key(t: &str) -> Result<Vec<S3KeyPart>, String> {
    let tmpl = if t.is_empty() { DEFAULT_S3_KEY } else { t };
    let mut parts = Vec::new();
    let mut rest = tmpl;
    while !rest.is_empty() {
        let Some(i) = rest.find('{') else {
            if rest.contains('}') {
                return Err(format!("{tmpl:?}: a }} with no {{"));
            }
            parts.push(S3KeyPart::Text(rest.to_owned()));
            break;
        };
        let (text, from) = rest.split_at(i);
        if text.contains('}') {
            return Err(format!("{tmpl:?}: a }} with no {{"));
        }
        let Some(j) = from.find('}') else {
            return Err(format!("{tmpl:?}: a {{ is not closed"));
        };
        let name = from.get(1..j).unwrap_or_default();
        let ph = match name {
            "namespace" => S3KeyPh::Namespace,
            "date" => S3KeyPh::Date,
            "yyyy" => S3KeyPh::Year,
            "mm" => S3KeyPh::Month,
            "dd" => S3KeyPh::Day,
            "hh" => S3KeyPh::Hour,
            "timestamp" => S3KeyPh::Timestamp,
            "position" => S3KeyPh::Position,
            "ext" => S3KeyPh::Ext,
            _ => {
                return Err(format!(
                    "{tmpl:?}: {{{name}}} is not one of {{namespace}}, {{date}}, {{yyyy}}, {{mm}}, {{dd}}, {{hh}}, {{timestamp}}, {{position}} and {{ext}}"
                ));
            }
        };
        if !text.is_empty() {
            parts.push(S3KeyPart::Text(text.to_owned()));
        }
        parts.push(S3KeyPart::Ph(ph));
        rest = from.get(j.saturating_add(1)..).unwrap_or_default();
    }
    if !parts.contains(&S3KeyPart::Ph(S3KeyPh::Position)) {
        return Err(format!(
            "{tmpl:?} has no {{position}}: two objects would have one name"
        ));
    }
    Ok(parts)
}

/// The sink `s3`'s params (fit's `syncs3.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct S3Sink {
    /// The connection's params.
    pub conn: S3Conn,
    /// `key`, parsed; the default's parts when left out.
    pub key: Vec<S3KeyPart>,
    /// `codec`: `line` when `None`.
    pub codec: Option<Codec>,
    /// `gzip`.
    pub gzip: bool,
    /// `max_object_bytes`, at most [`MAX_S3_OBJECT_BYTES`]: 0 for
    /// [`DEFAULT_S3_MAX_OBJECT_BYTES`].
    pub max_object_bytes: u64,
}

impl S3Sink {
    /// `max_object_bytes`, or its default.
    #[must_use]
    pub fn max_object_bytes(&self) -> u64 {
        if self.max_object_bytes == 0 {
            DEFAULT_S3_MAX_OBJECT_BYTES
        } else {
            self.max_object_bytes.min(MAX_S3_OBJECT_BYTES)
        }
    }
}

/// Which objects the source gunzips (`decompress`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum S3Decompress {
    /// `auto`: those whose keys end in `.gz`.
    #[default]
    Auto,
    /// `gzip`: every one.
    Gzip,
    /// `none`: none.
    None,
}

/// The source `s3`'s params (fit's `syncs3.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct S3Source {
    /// The connection's params.
    pub conn: S3Conn,
    /// `prefix`: the keys read begin with it.
    pub prefix: String,
    /// `start_after`: where a pipeline without a checkpoint starts.
    pub start_after: String,
    /// `codec`: `line` when `None`.
    pub codec: Option<Codec>,
    /// `decompress`.
    pub decompress: S3Decompress,
    /// `namespace`: the records'; the object's key when empty.
    pub namespace: String,
    /// `poll_interval`: zero for [`DEFAULT_S3_POLL_INTERVAL`].
    pub poll_interval: Duration,
    /// `range_bytes`, at most [`MAX_S3_RANGE_BYTES`]: 0 for [`DEFAULT_S3_RANGE_BYTES`].
    pub range_bytes: u64,
    /// `max_line_bytes`, at most [`MAX_S3_RANGE_BYTES`]: 0 for [`DEFAULT_S3_MAX_LINE_BYTES`].
    pub max_line_bytes: usize,
}

impl S3Source {
    /// `poll_interval`, or its default.
    #[must_use]
    pub fn poll_interval(&self) -> Duration {
        if self.poll_interval.is_zero() {
            DEFAULT_S3_POLL_INTERVAL
        } else {
            self.poll_interval
        }
    }

    /// `range_bytes`, or its default.
    #[must_use]
    pub fn range_bytes(&self) -> u64 {
        if self.range_bytes == 0 {
            DEFAULT_S3_RANGE_BYTES
        } else {
            self.range_bytes
        }
    }

    /// `max_line_bytes`, or its default.
    #[must_use]
    pub fn max_line_bytes(&self) -> usize {
        if self.max_line_bytes == 0 {
            DEFAULT_S3_MAX_LINE_BYTES
        } else {
            self.max_line_bytes
        }
    }
}

/// Whether `s` is a region's name (fit's `^[A-Za-z0-9-]+$`).
fn region_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

/// Whether `s` is a bucket's name (fit's `^[a-z0-9][a-z0-9.\-_]{1,62}$`).
fn bucket_name(s: &str) -> bool {
    let mut b = s.bytes();
    (3..=63).contains(&s.len())
        && b.next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && b.all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'-' | b'_')
        })
}

/// `s` as an endpoint, `scheme://authority` with the scheme in lower case, when it is an `http`
/// or `https` URL of a host with no path (but `/`), query, fragment or user (fit's check).
pub fn parse_s3_endpoint(s: &str) -> Option<(String, String)> {
    let (scheme, rest) = s.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    if rest.contains(['?', '#']) || rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty()
        || host.contains('@')
        || host.starts_with(':')
        || !path.trim_matches('/').is_empty()
    {
        return None;
    }
    Some((scheme, host.to_owned()))
}

/// Reads the connection's params of `o`, as fit's `NewConn` checks them.
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> S3Conn {
    let mut c = S3Conn::default();
    let mut endpoint_ok = true;
    if let Some((e, at)) = text_at(d, o, "endpoint") {
        if !e.is_empty() {
            match parse_s3_endpoint(&e) {
                Some((scheme, host)) => c.endpoint = format!("{scheme}://{host}"),
                None => {
                    endpoint_ok = false;
                    d.error(
                        at,
                        &o.at("endpoint"),
                        format!(
                            "{e:?} is not an http or https URL of a host, with no path, query or user"
                        ),
                    );
                }
            }
        }
    }
    if let Some((r, _)) = text_at(d, o, "region") {
        c.region = r;
    }
    if !region_name(c.region()) {
        let at = o.key_off("region").unwrap_or(o.off);
        d.error(
            at,
            &o.at("region"),
            format!("{:?} is not a region's name", c.region),
        );
    }
    if let Some(v) = o.require(d, "bucket") {
        let at = o.at("bucket");
        if let Some(b) = d.string(v, &at) {
            if !bucket_name(&b) {
                d.error(
                    v.off,
                    &at,
                    format!(
                        "{b:?} is not a bucket's name: lower-case letters, digits, '.', '-' and '_', 3 to 63 of them"
                    ),
                );
            }
            c.bucket = b;
        }
    }
    let addr_at = o.key_off("addressing").unwrap_or(o.off);
    c.virtual_host = match one_of(d, o, "addressing", &["path", "virtual"]) {
        Some(0) => false,
        Some(_) => true,
        None => c.endpoint.is_empty() && endpoint_ok,
    };
    if c.virtual_host && c.bucket.contains('.') && c.endpoint().starts_with("https://") {
        d.error(
            addr_at,
            &o.at("addressing"),
            format!(
                "the bucket {:?} has a dot, which no certificate of the endpoint covers as a host's name: use addressing path",
                c.bucket
            ),
        );
    }
    for (key, field) in [
        ("access_key_id", &mut c.access_key_id),
        ("secret_access_key_env", &mut c.secret_access_key_env),
        ("session_token_env", &mut c.session_token_env),
        ("ca_file", &mut c.ca_file),
        ("server_name", &mut c.server_name),
    ] {
        if let Some((v, _)) = text_at(d, o, key) {
            *field = v;
        }
    }
    for key in ["secret_access_key_env", "session_token_env"] {
        let name = if key == "secret_access_key_env" {
            &c.secret_access_key_env
        } else {
            &c.session_token_env
        };
        if !name.is_empty() && !env_name(name) {
            let at = o.key_off(key).unwrap_or(o.off);
            d.error(
                at,
                &o.at(key),
                format!("{name:?} is not an environment variable's name"),
            );
        }
    }
    let ak_at = o.key_off("access_key_id").unwrap_or(o.off);
    if c.access_key_id.is_empty() != c.secret_access_key_env.is_empty() {
        let at = o
            .key_off("access_key_id")
            .or(o.key_off("secret_access_key_env"))
            .unwrap_or(o.off);
        d.error(
            at,
            &o.at("access_key_id"),
            "access_key_id and secret_access_key_env go together",
        );
    } else if !c.session_token_env.is_empty() && c.access_key_id.is_empty() {
        let at = o.key_off("session_token_env").unwrap_or(o.off);
        d.error(
            at,
            &o.at("session_token_env"),
            "session_token_env needs access_key_id",
        );
    } else if c.access_key_id.contains(['/', ',', ' ', '\r', '\n']) {
        d.error(
            ak_at,
            &o.at("access_key_id"),
            "an access key's ID has no '/', ',', spaces or line breaks",
        );
    }
    c.timeout = duration(d, o, "timeout");
    c
}

fn int_at(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, max: u64) -> u64 {
    o.take(key)
        .and_then(|v| d.int(v, &o.at(key), 0, i64::try_from(max).unwrap_or(i64::MAX)))
        .and_then(|n| u64::try_from(n).ok())
        .unwrap_or(0)
}

/// The sink `s3`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> S3Sink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return S3Sink::default();
    };
    let mut s = S3Sink {
        conn: conn(d, &mut o),
        ..S3Sink::default()
    };
    let (tmpl, at) = text_at(d, &mut o, "key").unwrap_or((String::new(), o.off));
    match parse_s3_key(&tmpl) {
        Ok(parts) => s.key = parts,
        Err(e) => d.error(at, &o.at("key"), e),
    }
    s.codec = codec::member(d, &mut o);
    s.gzip = boolean(d, &mut o, "gzip");
    s.max_object_bytes = int_at(d, &mut o, "max_object_bytes", MAX_S3_OBJECT_BYTES);
    o.finish(d, SYNC_S3_SINK_FIELDS, &[]);
    s
}

/// The source `s3`'s params.
pub(super) fn source(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> S3Source {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return S3Source::default();
    };
    let mut s = S3Source {
        conn: conn(d, &mut o),
        ..S3Source::default()
    };
    for (key, field) in [
        ("prefix", &mut s.prefix),
        ("start_after", &mut s.start_after),
        ("namespace", &mut s.namespace),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    s.codec = codec::member(d, &mut o);
    s.decompress = match one_of(d, &mut o, "decompress", &["auto", "gzip", "none"]) {
        Some(1) => S3Decompress::Gzip,
        Some(2) => S3Decompress::None,
        _ => S3Decompress::Auto,
    };
    s.poll_interval = duration(d, &mut o, "poll_interval");
    s.range_bytes = int_at(d, &mut o, "range_bytes", MAX_S3_RANGE_BYTES);
    s.max_line_bytes =
        usize::try_from(int_at(d, &mut o, "max_line_bytes", MAX_S3_RANGE_BYTES)).unwrap_or(0);
    o.finish(d, SYNC_S3_SOURCE_FIELDS, &[]);
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn conf(sink: &str, source: &str) -> Result<crate::model::Config, String> {
        crate::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "s3", "params": {source}}}, "sinks": [{{"name": "s", "sink": {{"module": "s3", "params": {sink}}}}}]}}]}}}}"#
            ),
            None,
        )
        .map_err(|e| e.to_string())
    }

    #[test]
    fn keys() {
        use S3KeyPart::{Ph, Text};
        assert_eq!(
            parse_s3_key("").unwrap(),
            vec![
                Ph(S3KeyPh::Namespace),
                Text("/".into()),
                Ph(S3KeyPh::Date),
                Text("/".into()),
                Ph(S3KeyPh::Timestamp),
                Text("-".into()),
                Ph(S3KeyPh::Position),
                Ph(S3KeyPh::Ext),
            ]
        );
        assert_eq!(
            parse_s3_key("{position}.part").unwrap(),
            vec![Ph(S3KeyPh::Position), Text(".part".into())]
        );
        for (t, want) in [
            ("{namespace}/{date}", "{position}"),
            ("{position}/{nope}", "{nope}"),
            ("{position", "not closed"),
            ("a}{position}", "a } with no {"),
            ("{position}}", "a } with no {"),
            ("{position}/a}b", "a } with no {"),
        ] {
            let e = parse_s3_key(t).unwrap_err();
            assert!(e.contains(want), "{t}: {e}");
        }
    }

    #[test]
    fn names() {
        assert!(bucket_name("logs") && bucket_name("a.b-c_d") && bucket_name("0ab"));
        assert!(
            !bucket_name("B!")
                && !bucket_name("ab")
                && !bucket_name("-ab")
                && !bucket_name(&"a".repeat(64))
        );
        assert!(region_name("eu-west-1") && !region_name("eu west") && !region_name(""));
        assert_eq!(
            parse_s3_endpoint("HTTP://minio:9000/"),
            Some(("http".into(), "minio:9000".into()))
        );
        for bad in [
            "ftp://h",
            "http://h/path",
            "http://u@h",
            "http://h?x",
            "http://",
            "h",
        ] {
            assert_eq!(parse_s3_endpoint(bad), None, "{bad}");
        }
    }

    #[test]
    fn params() {
        let c = conf(
            r#"{"bucket": "logs", "endpoint": "http://minio:9000", "access_key_id": "AK", "secret_access_key_env": "S", "session_token_env": "T", "key": "{position}", "codec": {"module": "json"}, "gzip": true, "max_object_bytes": 10, "timeout": "5s"}"#,
            r#"{"bucket": "logs", "region": "eu-west-1", "prefix": "in/", "start_after": "in/a", "decompress": "none", "namespace": "n", "poll_interval": "1s", "range_bytes": 7, "max_line_bytes": 9}"#,
        )
        .unwrap();
        let s = c.sync.unwrap();
        let p = &s.pipelines[0];
        let crate::sync::SinkModule::S3(k) = &p.sinks[0].sink else {
            panic!("{:?}", p.sinks[0].sink)
        };
        assert_eq!(k.conn.endpoint, "http://minio:9000");
        assert!(!k.conn.virtual_host && k.gzip);
        assert_eq!(k.max_object_bytes(), 10);
        assert_eq!(k.conn.timeout(), Duration::from_secs(5));
        assert_eq!(k.codec.as_ref().map(Codec::name), Some("json"));
        let crate::sync::Source::S3(r) = &p.source else {
            panic!("{:?}", p.source)
        };
        assert!(r.conn.virtual_host);
        assert_eq!(r.conn.endpoint(), "https://s3.eu-west-1.amazonaws.com");
        assert_eq!(r.decompress, S3Decompress::None);
        assert_eq!((r.range_bytes(), r.max_line_bytes()), (7, 9));
        assert_eq!(r.poll_interval(), Duration::from_secs(1));
        let d = conf(r#"{"bucket": "logs"}"#, r#"{"bucket": "logs"}"#).unwrap();
        let d = &d.sync.unwrap().pipelines[0];
        let crate::sync::Source::S3(r) = &d.source else {
            panic!()
        };
        assert_eq!(
            (r.range_bytes(), r.max_line_bytes(), r.poll_interval()),
            (
                DEFAULT_S3_RANGE_BYTES,
                DEFAULT_S3_MAX_LINE_BYTES,
                DEFAULT_S3_POLL_INTERVAL
            )
        );
        for (sink, want) in [
            (r#"{"bucket": "B!"}"#, "bucket"),
            (r#"{}"#, "bucket"),
            (r#"{"bucket": "logs", "endpoint": "ftp://h"}"#, "endpoint"),
            (
                r#"{"bucket": "logs", "endpoint": "http://h/path"}"#,
                "endpoint",
            ),
            (
                r#"{"bucket": "logs", "access_key_id": "AK"}"#,
                "go together",
            ),
            (r#"{"bucket": "a.b", "addressing": "virtual"}"#, "dot"),
            (r#"{"bucket": "a.b"}"#, "dot"),
            (
                r#"{"bucket": "logs", "key": "{namespace}/{date}"}"#,
                "{position}",
            ),
            (r#"{"bucket": "logs", "region": "eu west"}"#, "region"),
            (
                r#"{"bucket": "logs", "session_token_env": "T"}"#,
                "needs access_key_id",
            ),
            (
                r#"{"bucket": "logs", "access_key_id": "A/B", "secret_access_key_env": "S"}"#,
                "no '/'",
            ),
            (
                r#"{"bucket": "logs", "access_key_id": "AK", "secret_access_key_env": "1X"}"#,
                "environment variable's name",
            ),
            (r#"{"bucket": "logs", "addressing": "x"}"#, "is not one of"),
            (
                r#"{"bucket": "logs", "max_object_bytes": 5368709121}"#,
                "max_object_bytes",
            ),
            (r#"{"bucket": "logs", "extra": 1}"#, "extra"),
        ] {
            let err = conf(sink, r#"{"bucket": "logs"}"#).unwrap_err();
            assert!(err.contains(want), "{sink}: {err}");
        }
        // A dot with virtual addressing over HTTP is taken: no certificate to cover it.
        conf(
            r#"{"bucket": "a.b", "endpoint": "http://h", "addressing": "virtual"}"#,
            r#"{"bucket": "logs"}"#,
        )
        .unwrap();
        for (source, want) in [
            (r#"{"bucket": "logs", "decompress": "x"}"#, "is not one of"),
            (
                r#"{"bucket": "logs", "range_bytes": 67108865}"#,
                "range_bytes",
            ),
            (r#"{"bucket": "logs", "key": "{position}"}"#, "key"),
        ] {
            let err = conf(r#"{"bucket": "logs"}"#, source).unwrap_err();
            assert!(err.contains(want), "{source}: {err}");
        }
    }
}
