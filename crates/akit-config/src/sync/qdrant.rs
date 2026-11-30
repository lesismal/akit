//! The `qdrant` sink's params (I212, fit's I221: `sync/qdrant`), read with fit's fields,
//! defaults, bounds and checks, and what it shares with the `milvus` sink (`milvus.rs`): the
//! connection's params (fit's `fibrest.Params` of one `url`) and the name templates a
//! collection is made of (fit's `tmpl.Parse`). The connectors are `akit-sync-qdrant`'s and
//! `akit-sync-milvus`'s, which read the secrets from their environment variables and the TLS
//! files when they load (`akit validate` loads them), as fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::time::Duration;

use super::transform::env_name;
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::{Decoder, Obj};
use crate::json::Node;
use crate::roles::{bytes, duration, required, text_at};

/// fit's `fibrest.DefaultTimeout` as the vector sinks use it: one request, from connecting to the
/// end of its answer.
pub const DEFAULT_VECTOR_SINK_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's `DefaultMaxRequestBytes` of the qdrant and milvus sinks: 8 MiB.
pub const DEFAULT_VECTOR_MAX_REQUEST_BYTES: u64 = 8 << 20;
/// fit's `DefaultVectorField` of the qdrant sink.
pub const DEFAULT_QDRANT_VECTOR_FIELD: &str = "embedding";

/// The fields of the sink `qdrant`'s params.
const SYNC_QDRANT_SINK_FIELDS: &[&str] = &[
    "url",
    "api_key_env",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "collection",
    "vector_field",
    "vector_name",
    "payload",
    "max_request_bytes",
];

/// A piece of a name template (fit's `tmpl.Part`): a collection's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollectionPart {
    /// Text as it is.
    Text(String),
    /// `{namespace}` (or `{$namespace}`): the record's namespace.
    Namespace,
    /// `{name}`: the row's field `name` as text, which a record must have.
    Field(String),
}

/// Parses a name template (fit's `tmpl.Parse`): text, `{namespace}` (or `{$namespace}`) and
/// `{field}`s, `{{` a brace; no other name starts with `$`.
///
/// # Errors
///
/// A `{` not closed, `{}`, or a `$` name other than `$namespace`.
pub fn parse_collection_template(t: &str) -> Result<Vec<CollectionPart>, String> {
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
            "" => return Err("{} names nothing".into()),
            "namespace" | "$namespace" => CollectionPart::Namespace,
            n if n.starts_with('$') => {
                return Err(format!(
                    "{{{n}}} names nothing: a field, {{namespace}} or {{$namespace}}"
                ));
            }
            n => CollectionPart::Field(n.to_owned()),
        };
        if !text.is_empty() {
            parts.push(CollectionPart::Text(std::mem::take(&mut text)));
        }
        parts.push(part);
        i = i.saturating_add(j).saturating_add(1);
    }
    if !text.is_empty() {
        parts.push(CollectionPart::Text(text));
    }
    Ok(parts)
}

/// A name template's text when it has no placeholder (fit's `tmpl.Static`).
#[must_use]
pub fn static_collection(parts: &[CollectionPart]) -> Option<String> {
    let mut b = String::new();
    for p in parts {
        match p {
            CollectionPart::Text(t) => b.push_str(t),
            _ => return None,
        }
    }
    Some(b)
}

/// What the vector sinks' params say of their server (fit's `fibrest.Params` of one `url`): the
/// URL, TLS, a timeout.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VectorConn {
    /// `url` (required): `http` or `https` with a host, no query, fragment or user, without a
    /// trailing `/`.
    pub url: String,
    /// `ca_file`: PEM certificates the server's is checked against, in place of the system's.
    pub ca_file: String,
    /// `cert_file`: a client certificate (PEM), with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s private key (PEM).
    pub key_file: String,
    /// `server_name`: the name the server's certificate must have, and the SNI sent.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_VECTOR_SINK_TIMEOUT`].
    pub timeout: Duration,
}

impl VectorConn {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_VECTOR_SINK_TIMEOUT
        } else {
            self.timeout
        }
    }
}

/// The sink `qdrant`'s params (fit's `syncqdrant.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QdrantSink {
    /// The connection.
    pub conn: VectorConn,
    /// `api_key_env`: the variable holding an API key, sent as the `api-key` header.
    pub api_key_env: String,
    /// `collection` (required), parsed.
    pub collection: Vec<CollectionPart>,
    /// `vector_field`: empty for [`DEFAULT_QDRANT_VECTOR_FIELD`].
    pub vector_field: String,
    /// `vector_name`: the collection's named vector; its one unnamed vector when empty.
    pub vector_name: String,
    /// `payload`: the row's fields kept in the payload; every field but the vector's when empty.
    pub payload: Vec<String>,
    /// `max_request_bytes`: 0 for [`DEFAULT_VECTOR_MAX_REQUEST_BYTES`].
    pub max_request_bytes: u64,
}

impl QdrantSink {
    /// `vector_field`, or its default.
    #[must_use]
    pub fn vector_field(&self) -> &str {
        if self.vector_field.is_empty() {
            DEFAULT_QDRANT_VECTOR_FIELD
        } else {
            &self.vector_field
        }
    }

    /// `max_request_bytes`, or its default.
    #[must_use]
    pub fn max_request_bytes(&self) -> u64 {
        if self.max_request_bytes == 0 {
            DEFAULT_VECTOR_MAX_REQUEST_BYTES
        } else {
            self.max_request_bytes
        }
    }
}

/// Whether `s` is an `http` or `https` URL of a host, with no query, fragment or user (fit's
/// check of `url`), and it without a trailing `/`.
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

/// Reads the connection's params of `o`, as fit's `fibrest.New` checks them (its checks that
/// need no file).
pub(super) fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> VectorConn {
    let mut c = VectorConn::default();
    let (u, at) = required(d, o, "url");
    if o.key_off("url").is_some() {
        match base_url(&u) {
            Some(b) => c.url = b,
            None => d.error(
                at,
                &o.at("url"),
                format!(
                    "{u:?} is not an http or https URL of a host, with no query, fragment or user"
                ),
            ),
        }
    }
    for (key, field) in [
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

/// Reads `key`, the name of an environment variable, of `o`; empty when left out.
pub(super) fn env_field(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> String {
    let Some((v, at)) = text_at(d, o, key) else {
        return String::new();
    };
    if !v.is_empty() && !env_name(&v) {
        d.error(
            at,
            &o.at(key),
            format!("{v:?} is not an environment variable's name"),
        );
    }
    v
}

/// Reads the required `collection` template of `o`.
pub(super) fn collection(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Vec<CollectionPart> {
    let (t, at) = required(d, o, "collection");
    match parse_collection_template(&t) {
        Ok(p) => p,
        Err(e) => {
            d.error(at, &o.at("collection"), e);
            Vec::new()
        }
    }
}

/// Reads a list of field names, `key` of `o`; empty when left out.
pub(super) fn names(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> Vec<String> {
    let Some(v) = o.take(key) else {
        return Vec::new();
    };
    let at = o.at(key);
    d.strings(v, &at).into_iter().map(|(_, s)| s).collect()
}

/// The sink `qdrant`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> QdrantSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return QdrantSink::default();
    };
    let mut s = QdrantSink {
        conn: conn(d, &mut o),
        ..QdrantSink::default()
    };
    s.api_key_env = env_field(d, &mut o, "api_key_env");
    s.collection = collection(d, &mut o);
    for (key, field) in [
        ("vector_field", &mut s.vector_field),
        ("vector_name", &mut s.vector_name),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    s.payload = names(d, &mut o, "payload");
    s.max_request_bytes = bytes(d, &mut o, "max_request_bytes");
    o.finish(d, SYNC_QDRANT_SINK_FIELDS, &[]);
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn conf(sink: &str) -> Result<crate::model::Config, String> {
        crate::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "qdrant", "params": {sink}}}}}]}}]}}}}"#
            ),
            None,
        )
        .map_err(|e| e.to_string())
    }

    fn sink(params: &str) -> QdrantSink {
        let c = conf(params).unwrap();
        let s = c.sync.unwrap();
        let crate::sync::SinkModule::Qdrant(k) = &s.pipelines[0].sinks[0].sink else {
            panic!("{:?}", s.pipelines[0].sinks[0].sink)
        };
        (**k).clone()
    }

    #[test]
    fn params() {
        let k = sink(
            r#"{"url": "https://qdrant:6333/", "api_key_env": "K", "ca_file": "ca.pem", "server_name": "q", "timeout": "5s", "collection": "c_{namespace}_{$namespace}_{kind}{{", "vector_field": "v", "vector_name": "text", "payload": ["a", "b"], "max_request_bytes": 200}"#,
        );
        assert_eq!(k.conn.url, "https://qdrant:6333");
        assert_eq!(k.conn.timeout(), Duration::from_secs(5));
        assert_eq!(k.api_key_env, "K");
        assert_eq!(
            k.collection,
            [
                CollectionPart::Text("c_".into()),
                CollectionPart::Namespace,
                CollectionPart::Text("_".into()),
                CollectionPart::Namespace,
                CollectionPart::Text("_".into()),
                CollectionPart::Field("kind".into()),
                CollectionPart::Text("{".into()),
            ]
        );
        assert_eq!(k.vector_field(), "v");
        assert_eq!(k.payload, ["a", "b"]);
        assert_eq!(k.max_request_bytes(), 200);
        let d = sink(r#"{"url": "http://q:6333", "collection": "c"}"#);
        assert_eq!(d.conn.timeout(), DEFAULT_VECTOR_SINK_TIMEOUT);
        assert_eq!(d.vector_field(), DEFAULT_QDRANT_VECTOR_FIELD);
        assert_eq!(d.max_request_bytes(), DEFAULT_VECTOR_MAX_REQUEST_BYTES);
        assert_eq!(static_collection(&d.collection).as_deref(), Some("c"));
        assert_eq!(static_collection(&k.collection), None);
    }

    /// fit's TestProvisionErrors, the checks that need no file or environment.
    #[test]
    fn refused() {
        for (p, want) in [
            (r#"{"url": "http://x", "collection": "{"}"#, "not closed"),
            (
                r#"{"url": "http://x", "collection": "{}"}"#,
                "names nothing",
            ),
            (
                r#"{"url": "http://x", "collection": "{$op}"}"#,
                "names nothing",
            ),
            (r#"{"url": "ftp://x", "collection": "c"}"#, "not an http"),
            (r#"{"url": "http://x?a", "collection": "c"}"#, "not an http"),
            (r#"{"collection": "c"}"#, "url"),
            (r#"{"url": "http://x"}"#, "collection"),
            (
                r#"{"url": "http://x", "collection": "c", "api_key_env": "1x"}"#,
                "environment variable",
            ),
            (
                r#"{"url": "http://x", "collection": "c", "cert_file": "c"}"#,
                "go together",
            ),
            (
                r#"{"url": "http://x", "collection": "c", "max_request_bytes": -1}"#,
                "",
            ),
            (
                r#"{"url": "http://x", "collection": "c", "nope": 1}"#,
                "nope",
            ),
        ] {
            let e = conf(p).unwrap_err();
            assert!(e.contains(want), "{p}: {e}");
        }
    }
}
