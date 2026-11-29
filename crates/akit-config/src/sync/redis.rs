//! The `redis` source's and sink's params (I193, fit's I186: `sync/redis`), read with fit's
//! fields, defaults, bounds and checks. The connectors are `akit-sync-redis`'s, which read the
//! password from its environment variable and the TLS files when they load (`akit validate`
//! loads them), as fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{boolean, count, duration, text, text_at};

use super::wasm::{empty as empty_params, params_of as params_or_empty};

/// fit's `DefaultAddress`.
pub const DEFAULT_REDIS_ADDRESS: &str = "127.0.0.1:6379";
/// fit's `DefaultTimeout`.
pub const DEFAULT_REDIS_TIMEOUT: Duration = Duration::from_secs(10);
/// fit's `DefaultCount`.
pub const DEFAULT_REDIS_COUNT: usize = 1000;
/// The most `count` may be (fit's schema).
pub const MAX_REDIS_COUNT: usize = 100_000;
/// fit's `DefaultBlock`.
pub const DEFAULT_REDIS_BLOCK: Duration = Duration::from_secs(5);
/// fit's `DefaultMaxPipeline`.
pub const DEFAULT_REDIS_MAX_PIPELINE: usize = 1000;
/// The most `max_pipeline` may be (fit's schema).
pub const MAX_REDIS_PIPELINE: usize = 100_000;
/// The name the connections give themselves (`CLIENT SETNAME`; fit's is `fit-sync`).
pub const REDIS_CLIENT_NAME: &str = "akit-sync";

pub(crate) const SYNC_REDIS_SOURCE_FIELDS: &[&str] = &[
    "address",
    "username",
    "password_env",
    "db",
    "protocol",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "streams",
    "form",
    "namespace",
    "snapshot",
    "count",
    "block",
];
pub(crate) const SYNC_REDIS_SINK_FIELDS: &[&str] = &[
    "address",
    "username",
    "password_env",
    "db",
    "protocol",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "mode",
    "stream",
    "form",
    "op_field",
    "entry_id",
    "max_len",
    "key",
    "value",
    "ttl",
    "max_pipeline",
];

/// How the source and the sink reach the server (fit's `connParams`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RedisConn {
    /// `address`: a host and port; [`DEFAULT_REDIS_ADDRESS`] when empty.
    pub address: String,
    /// `username`: the ACL user, with `password_env`; the default user when empty.
    pub username: String,
    /// `password_env`: the environment variable holding the password, read when the connector
    /// loads; no authentication when empty.
    pub password_env: String,
    /// `db`: the database selected.
    pub db: u32,
    /// `protocol`: 2 or 3, or 0 for 3 when the server knows `HELLO`, 2 otherwise.
    pub protocol: u8,
    /// `tls`.
    pub tls: bool,
    /// `ca_file`.
    pub ca_file: String,
    /// `cert_file`, with `key_file`.
    pub cert_file: String,
    /// `key_file`.
    pub key_file: String,
    /// `server_name`: the address's host when empty.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_REDIS_TIMEOUT`].
    pub timeout: Duration,
}

impl RedisConn {
    /// `address`, or its default.
    #[must_use]
    pub fn address(&self) -> &str {
        if self.address.is_empty() {
            DEFAULT_REDIS_ADDRESS
        } else {
            &self.address
        }
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_REDIS_TIMEOUT
        } else {
            self.timeout
        }
    }
}

/// What a stream entry is: its fields, or a record in canonical JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RedisForm {
    /// `fields` (the default).
    #[default]
    Fields,
    /// `record`.
    Record,
}

/// The source `redis`'s params (fit's `syncredis.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RedisSource {
    /// How it reaches the server.
    pub conn: RedisConn,
    /// `streams` (required): the streams' keys, UTF-8, each once.
    pub streams: Vec<String>,
    /// `form`.
    pub form: RedisForm,
    /// `namespace`: the stream's key when empty (or, for `form: "record"`, the record's own).
    pub namespace: String,
    /// `snapshot: "never"`: a pipeline without a checkpoint starts after each stream's last
    /// entry; `initial` (false) at its first.
    pub snapshot_never: bool,
    /// `count`: 0 for [`DEFAULT_REDIS_COUNT`].
    pub count: usize,
    /// `block`: zero for [`DEFAULT_REDIS_BLOCK`].
    pub block: Duration,
}

impl RedisSource {
    /// `count`, or its default.
    #[must_use]
    pub fn count(&self) -> usize {
        if self.count == 0 {
            DEFAULT_REDIS_COUNT
        } else {
            self.count
        }
    }

    /// `block`, or its default.
    #[must_use]
    pub fn block(&self) -> Duration {
        if self.block.is_zero() {
            DEFAULT_REDIS_BLOCK
        } else {
            self.block
        }
    }
}

/// A piece of the sink's `stream` or `key` template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RedisPart {
    /// Text as it is.
    Text(String),
    /// `{namespace}`.
    Namespace,
    /// `{key}`: the key's text, a map's values joined by `:`.
    Key,
}

/// What a key of `mode: "keys"` holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RedisValue {
    /// `json` (the default): the row as plain JSON, `SET`.
    #[default]
    Json,
    /// `record`: the canonical JSON, `SET`.
    Record,
    /// `hash`: the row's fields, `HSET` in a `MULTI`.
    Hash,
}

/// The sink `redis`'s params (fit's `syncredis.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RedisSink {
    /// How it reaches the server.
    pub conn: RedisConn,
    /// `mode: "keys"`: one key per record; `stream` (false) entries added with `XADD`.
    pub keys: bool,
    /// `stream`, parsed: `{namespace}` when left out.
    pub stream: Vec<RedisPart>,
    /// `form`.
    pub form: RedisForm,
    /// `op_field`: none when empty.
    pub op_field: String,
    /// `entry_id: "key"`: the entry's ID is the record's key; `auto` (false) the server's.
    pub entry_id_key: bool,
    /// `max_len`: not trimmed when 0.
    pub max_len: i64,
    /// `key`, parsed: `{namespace}:{key}` when left out.
    pub key: Vec<RedisPart>,
    /// `value`.
    pub value: RedisValue,
    /// `ttl`: for ever when zero; at least a millisecond.
    pub ttl: Duration,
    /// `max_pipeline`: 0 for [`DEFAULT_REDIS_MAX_PIPELINE`].
    pub max_pipeline: usize,
}

impl RedisSink {
    /// `max_pipeline`, or its default.
    #[must_use]
    pub fn max_pipeline(&self) -> usize {
        if self.max_pipeline == 0 {
            DEFAULT_REDIS_MAX_PIPELINE
        } else {
            self.max_pipeline
        }
    }
}

/// Parses a `stream` or `key` template (fit's `parseTemplate`): text, `{namespace}` and `{key}`.
///
/// # Errors
///
/// A `{` without a `}`, a `}` without a `{`, or another placeholder.
pub fn parse_redis_template(t: &str) -> Result<Vec<RedisPart>, String> {
    let mut out = Vec::new();
    let mut rest = t;
    while !rest.is_empty() {
        let Some(i) = rest.find('{') else {
            out.push(RedisPart::Text(rest.to_owned()));
            break;
        };
        if i > 0 {
            out.push(RedisPart::Text(
                rest.get(..i).unwrap_or_default().to_owned(),
            ));
        }
        let after = rest.get(i..).unwrap_or_default();
        let Some(j) = after.find('}') else {
            return Err(format!("{t:?} has a {{ without a }}"));
        };
        match after.get(1..j).unwrap_or_default() {
            "namespace" => out.push(RedisPart::Namespace),
            "key" => out.push(RedisPart::Key),
            name => {
                return Err(format!(
                    "{t:?} has {{{name}}}: only {{namespace}} and {{key}}"
                ));
            }
        }
        rest = after.get(j.saturating_add(1)..).unwrap_or_default();
    }
    if t.replace("{namespace}", "")
        .replace("{key}", "")
        .contains('}')
    {
        return Err(format!("{t:?} has a }} without a {{"));
    }
    Ok(out)
}

/// `f` when it is set and not empty.
fn set(f: &Option<(String, usize)>) -> Option<&(String, usize)> {
    f.as_ref().filter(|(v, _)| !v.is_empty())
}

/// Whether `s` is an environment variable's name (fit's `envName`).
fn env_name(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A string member that must be one of `allowed`, or left out; empty when left out.
fn one_of(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, allowed: &[&str]) -> String {
    let Some((v, at)) = text_at(d, o, key) else {
        return String::new();
    };
    if !v.is_empty() && !allowed.contains(&v.as_str()) {
        d.error(
            at,
            &o.at(key),
            format!("{v:?} is not one of {}", allowed.join(", ")),
        );
    }
    v
}

/// The params the source and the sink share (fit's `options`, its checks that need no file or
/// environment).
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> RedisConn {
    let mut c = RedisConn::default();
    if let Some((a, at)) = text_at(d, o, "address") {
        if !a.is_empty() && !host_port(&a) {
            d.error(
                at,
                &o.at("address"),
                format!("{a:?} is not a host and port"),
            );
        }
        c.address = a;
    }
    let user_at = o.peek("username").map(|v| v.off);
    c.username = text(d, o, "username");
    if let Some((env, at)) = text_at(d, o, "password_env") {
        if !env.is_empty() && !env_name(&env) {
            d.error(
                at,
                &o.at("password_env"),
                format!("{env:?} is not an environment variable's name"),
            );
        }
        c.password_env = env;
    }
    if c.password_env.is_empty() && !c.username.is_empty() {
        d.error(
            user_at.unwrap_or(o.off),
            &o.at("username"),
            "username needs password_env",
        );
    }
    c.db = o
        .take("db")
        .and_then(|v| d.int(v, &o.at("db"), 0, i64::from(u32::MAX)))
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0);
    if let Some(v) = o.take("protocol") {
        let at = o.at("protocol");
        if let Some(p) = d.int(v, &at, 0, 3) {
            if p == 1 {
                d.error(v.off, &at, format!("{p} is not 2 or 3"));
            }
            c.protocol = u8::try_from(p).unwrap_or(0);
        }
    }
    c.tls = boolean(d, o, "tls");
    let tls_field = |d: &mut Decoder<'_>, o: &mut Obj<'_>, name: &str| -> String {
        let Some((v, at)) = text_at(d, o, name) else {
            return String::new();
        };
        if !v.is_empty() && !c.tls {
            d.error(at, &o.at(name), format!("{name} needs tls"));
        }
        v
    };
    let ca = tls_field(d, o, "ca_file");
    let cert = tls_field(d, o, "cert_file");
    let key = tls_field(d, o, "key_file");
    let name = tls_field(d, o, "server_name");
    if c.tls && cert.is_empty() != key.is_empty() {
        d.error(
            o.off,
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    (c.ca_file, c.cert_file, c.key_file, c.server_name) = (ca, cert, key, name);
    c.timeout = duration(d, o, "timeout");
    c
}

/// Whether `a` splits into a host and a port as Go's `net.SplitHostPort` splits it: a colon
/// before the port, and an IPv6 host in brackets.
fn host_port(a: &str) -> bool {
    match a.strip_prefix('[') {
        Some(r) => r
            .split_once("]:")
            .is_some_and(|(h, p)| !h.contains(']') && !p.contains(':')),
        None => a.split_once(':').is_some_and(|(_, p)| !p.contains(':')),
    }
}

/// The source `redis`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> RedisSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return RedisSource::default();
    };
    let mut s = RedisSource {
        conn: conn(d, &mut o),
        ..RedisSource::default()
    };
    if let Some(v) = o.require(d, "streams") {
        let at = o.at("streams");
        let all = d.strings(v, &at);
        if all.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &at, "no streams");
        }
        for (i, (soff, st)) in all.into_iter().enumerate() {
            if st.is_empty() || s.streams.contains(&st) {
                d.error(
                    soff,
                    &join_index(&at, i),
                    format!("{st:?} is empty, not UTF-8 or named twice"),
                );
            } else {
                s.streams.push(st);
            }
        }
    }
    if one_of(d, &mut o, "form", &["fields", "record"]) == "record" {
        s.form = RedisForm::Record;
    }
    s.namespace = text(d, &mut o, "namespace");
    s.snapshot_never = one_of(d, &mut o, "snapshot", &["initial", "never"]) == "never";
    s.count = count(d, &mut o, "count", as_i64(MAX_REDIS_COUNT));
    s.block = duration(d, &mut o, "block");
    o.finish(d, SYNC_REDIS_SOURCE_FIELDS, &[]);
    s
}

/// The sink `redis`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> RedisSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return RedisSink::default();
    };
    let mut s = RedisSink {
        conn: conn(d, &mut o),
        ..RedisSink::default()
    };
    let mode = one_of(d, &mut o, "mode", &["stream", "keys"]);
    s.keys = mode == "keys";
    let stream = text_at(d, &mut o, "stream");
    let form = text_at(d, &mut o, "form");
    let op_field = text_at(d, &mut o, "op_field");
    let entry_id = text_at(d, &mut o, "entry_id");
    let max_len_at = o.peek("max_len").map(|v| v.off);
    s.max_len = o
        .take("max_len")
        .and_then(|v| d.int(v, &o.at("max_len"), 0, i64::MAX))
        .unwrap_or(0);
    let key = text_at(d, &mut o, "key");
    let value = text_at(d, &mut o, "value");
    let ttl_at = o.peek("ttl").map(|v| v.off);
    s.ttl = duration(d, &mut o, "ttl");
    s.max_pipeline = count(d, &mut o, "max_pipeline", as_i64(MAX_REDIS_PIPELINE));
    let enum_of = |d: &mut Decoder<'_>,
                   o: &Obj<'_>,
                   f: &Option<(String, usize)>,
                   name: &str,
                   allowed: &[&str]| {
        if let Some((v, at)) = f {
            if !v.is_empty() && !allowed.contains(&v.as_str()) {
                d.error(
                    *at,
                    &o.at(name),
                    format!("{v:?} is not one of {}", allowed.join(", ")),
                );
            }
        }
    };
    enum_of(d, &o, &form, "form", &["fields", "record"]);
    enum_of(d, &o, &entry_id, "entry_id", &["auto", "key"]);
    enum_of(d, &o, &value, "value", &["json", "record", "hash"]);
    if s.keys {
        for (name, f) in [
            ("stream", &stream),
            ("form", &form),
            ("op_field", &op_field),
            ("entry_id", &entry_id),
        ] {
            if let Some((_, at)) = set(f) {
                d.error(*at, &o.at(name), format!("{name} is mode stream's"));
            }
        }
        if s.max_len != 0 {
            d.error(
                max_len_at.unwrap_or(o.off),
                &o.at("max_len"),
                "max_len is mode stream's",
            );
        }
        let (t, at) = set(&key).map_or(("{namespace}:{key}", o.off), |(v, at)| (v.as_str(), *at));
        match parse_redis_template(t) {
            Ok(p) => s.key = p,
            Err(e) => d.error(at, &o.at("key"), e),
        }
        s.value = match set(&value).map(|(v, _)| v.as_str()) {
            Some("record") => RedisValue::Record,
            Some("hash") => RedisValue::Hash,
            _ => RedisValue::Json,
        };
        if !s.ttl.is_zero() && s.ttl < Duration::from_millis(1) {
            d.error(
                ttl_at.unwrap_or(o.off),
                &o.at("ttl"),
                format!("{:?} is less than a millisecond", s.ttl),
            );
        }
    } else {
        if let Some((_, at)) = set(&key).or_else(|| set(&value)) {
            d.error(*at, &o.at("key"), "key and value are mode keys'");
        }
        if !s.ttl.is_zero() {
            d.error(ttl_at.unwrap_or(o.off), &o.at("ttl"), "ttl is mode keys'");
        }
        s.form = match set(&form).map(|(v, _)| v.as_str()) {
            Some("record") => RedisForm::Record,
            _ => RedisForm::Fields,
        };
        if let Some((_, at)) = set(&op_field) {
            if s.form == RedisForm::Record {
                d.error(
                    *at,
                    &o.at("op_field"),
                    "form record holds the operation already",
                );
            }
        }
        s.op_field = op_field.map(|(v, _)| v).unwrap_or_default();
        s.entry_id_key = set(&entry_id).is_some_and(|(v, _)| v == "key");
        let (t, at) = set(&stream).map_or(("{namespace}", o.off), |(v, at)| (v.as_str(), *at));
        match parse_redis_template(t) {
            Ok(p) => s.stream = p,
            Err(e) => d.error(at, &o.at("stream"), e),
        }
    }
    o.finish(d, SYNC_REDIS_SINK_FIELDS, &[]);
    s
}

fn as_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}
