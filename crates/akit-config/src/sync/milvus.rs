//! The `milvus` sink's params (I212, fit's I221: `sync/milvus`), read with fit's fields,
//! defaults, bounds and checks; the connection and the collection's template are the `qdrant`
//! sink's (`qdrant.rs`). The connector is `akit-sync-milvus`'s, which reads the secrets from
//! their environment variables and the TLS files when it loads (`akit validate` loads it), as
//! fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use super::qdrant::{
    CollectionPart, DEFAULT_VECTOR_MAX_REQUEST_BYTES, VectorConn, collection, conn, env_field,
    names,
};
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::Decoder;
use crate::json::Node;
use crate::roles::{bytes, text_at};

/// fit's `DefaultPrimaryKey` of the milvus sink.
pub const DEFAULT_MILVUS_PRIMARY_KEY: &str = "id";

/// The fields of the sink `milvus`'s params.
const SYNC_MILVUS_SINK_FIELDS: &[&str] = &[
    "url",
    "token_env",
    "username",
    "password_env",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "database",
    "collection",
    "primary_key",
    "fields",
    "max_request_bytes",
];

/// The sink `milvus`'s params (fit's `syncmilvus.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MilvusSink {
    /// The connection.
    pub conn: VectorConn,
    /// `token_env`: the variable holding a token sent as `Authorization: Bearer`.
    pub token_env: String,
    /// `username`, with `password_env`, sent as the token `user:password`.
    pub username: String,
    /// `password_env`: the variable holding `username`'s password.
    pub password_env: String,
    /// `database`: `default` (Milvus's) when empty.
    pub database: String,
    /// `collection` (required), parsed.
    pub collection: Vec<CollectionPart>,
    /// `primary_key`: empty for [`DEFAULT_MILVUS_PRIMARY_KEY`].
    pub primary_key: String,
    /// `fields`: the row's fields written beside the primary key; every field when empty.
    pub fields: Vec<String>,
    /// `max_request_bytes`: 0 for [`DEFAULT_VECTOR_MAX_REQUEST_BYTES`].
    pub max_request_bytes: u64,
}

impl MilvusSink {
    /// `primary_key`, or its default.
    #[must_use]
    pub fn primary_key(&self) -> &str {
        if self.primary_key.is_empty() {
            DEFAULT_MILVUS_PRIMARY_KEY
        } else {
            &self.primary_key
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

/// Whether `s` is a Milvus field's name as fit checks `primary_key`:
/// `^[A-Za-z_][A-Za-z0-9_]*$`.
fn field_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// The sink `milvus`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> MilvusSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return MilvusSink::default();
    };
    let mut s = MilvusSink {
        conn: conn(d, &mut o),
        ..MilvusSink::default()
    };
    s.token_env = env_field(d, &mut o, "token_env");
    s.password_env = env_field(d, &mut o, "password_env");
    for (key, field) in [
        ("username", &mut s.username),
        ("database", &mut s.database),
        ("primary_key", &mut s.primary_key),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    let at = |o: &crate::decode::Obj<'_>, k: &str| o.key_off(k).unwrap_or(o.off);
    let pk = s.primary_key().to_owned();
    if !field_name(&pk) {
        d.error(
            at(&o, "primary_key"),
            &o.at("primary_key"),
            format!("{pk:?} is not a field's name"),
        );
    }
    let (user, pw) = (!s.username.is_empty(), !s.password_env.is_empty());
    if !s.token_env.is_empty() && (user || pw) {
        d.error(
            at(&o, "token_env"),
            &o.at("token_env"),
            "a token or a username, not both",
        );
    } else if user != pw {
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
    s.collection = collection(d, &mut o);
    s.fields = names(d, &mut o, "fields");
    s.max_request_bytes = bytes(d, &mut o, "max_request_bytes");
    o.finish(d, SYNC_MILVUS_SINK_FIELDS, &[]);
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use std::time::Duration;

    use super::*;

    fn conf(sink: &str) -> Result<crate::model::Config, String> {
        crate::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "milvus", "params": {sink}}}}}]}}]}}}}"#
            ),
            None,
        )
        .map_err(|e| e.to_string())
    }

    fn sink(params: &str) -> MilvusSink {
        let c = conf(params).unwrap();
        let s = c.sync.unwrap();
        let crate::sync::SinkModule::Milvus(k) = &s.pipelines[0].sinks[0].sink else {
            panic!("{:?}", s.pipelines[0].sinks[0].sink)
        };
        (**k).clone()
    }

    #[test]
    fn params() {
        let k = sink(
            r#"{"url": "http://milvus:19530", "username": "u", "password_env": "P", "timeout": "5s", "database": "db", "collection": "c_{namespace}", "primary_key": "pk", "fields": ["v"], "max_request_bytes": 300}"#,
        );
        assert_eq!(k.conn.url, "http://milvus:19530");
        assert_eq!(k.conn.timeout(), Duration::from_secs(5));
        assert_eq!((k.username.as_str(), k.password_env.as_str()), ("u", "P"));
        assert_eq!(k.database, "db");
        assert_eq!(k.primary_key(), "pk");
        assert_eq!(k.fields, ["v"]);
        assert_eq!(k.max_request_bytes(), 300);
        let d = sink(r#"{"url": "http://m", "token_env": "T", "collection": "c"}"#);
        assert_eq!(d.primary_key(), DEFAULT_MILVUS_PRIMARY_KEY);
        assert_eq!(d.max_request_bytes(), DEFAULT_VECTOR_MAX_REQUEST_BYTES);
        assert_eq!(d.token_env, "T");
    }

    /// fit's TestProvisionErrors, the checks that need no file or environment.
    #[test]
    fn refused() {
        for (p, want) in [
            (r#"{"url": "http://x", "collection": "{"}"#, "collection"),
            (
                r#"{"url": "http://x", "collection": "c", "primary_key": "a b"}"#,
                "primary_key",
            ),
            (
                r#"{"url": "http://x", "collection": "c", "token_env": "T", "username": "u"}"#,
                "token_env",
            ),
            (
                r#"{"url": "http://x", "collection": "c", "username": "u"}"#,
                "username",
            ),
            (
                r#"{"url": "http://x", "collection": "c", "password_env": "P"}"#,
                "username",
            ),
            (
                r#"{"url": "http://x", "collection": "c", "username": "a:b", "password_env": "P"}"#,
                "no ':'",
            ),
            (
                r#"{"url": "http://x", "collection": "c", "token_env": "1x"}"#,
                "environment variable",
            ),
            (r#"{"url": "ftp://x", "collection": "c"}"#, "url"),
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
