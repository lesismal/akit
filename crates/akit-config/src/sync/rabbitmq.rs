//! The `rabbitmq` source's and sink's params (I202, fit's I211: `sync/rabbitmq`), read with fit's
//! fields, defaults, bounds and checks. The connectors are `akit-sync-rabbitmq`'s, which read the
//! password from its environment variable and the TLS files when they load (`akit validate`
//! loads them), as fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{boolean, count, duration, text, text_at};

use super::codec::{self, Codec};
use super::wasm::{empty as empty_params, params_of as params_or_empty};

/// fit's `DefaultTimeout`.
pub const DEFAULT_RABBITMQ_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's `DefaultHeartbeat`.
pub const DEFAULT_RABBITMQ_HEARTBEAT: Duration = Duration::from_secs(30);
/// fit's `DefaultFrameMax`.
pub const DEFAULT_RABBITMQ_FRAME_MAX: usize = 128 << 10;
/// fit's `DefaultMaxBytes`.
pub const DEFAULT_RABBITMQ_MAX_MESSAGE_BYTES: usize = 16 << 20;
/// fit's `DefaultPrefetch`.
pub const DEFAULT_RABBITMQ_PREFETCH: usize = 1000;
/// fit's `DefaultIdleEnd`.
pub const DEFAULT_RABBITMQ_IDLE_END: Duration = Duration::from_secs(2);
/// The name the connections give themselves (fit's is `fit-sync`).
pub const RABBITMQ_CONNECTION_NAME: &str = "akit-sync";

pub(crate) const SYNC_RABBITMQ_SOURCE_FIELDS: &[&str] = &[
    "addresses",
    "vhost",
    "auth",
    "username",
    "password_env",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "heartbeat",
    "frame_max",
    "max_message_bytes",
    "queues",
    "streams",
    "stream_start",
    "prefetch",
    "codec",
    "namespace",
    "metadata_field",
    "idle_end",
];
pub(crate) const SYNC_RABBITMQ_SINK_FIELDS: &[&str] = &[
    "addresses",
    "vhost",
    "auth",
    "username",
    "password_env",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "heartbeat",
    "frame_max",
    "max_message_bytes",
    "exchange",
    "routing_key",
    "codec",
    "content_type",
    "transient",
    "unroutable",
];

/// How the source and the sink reach the broker (fit's `connParams`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RabbitConn {
    /// `addresses` (required): the nodes, `host:port` each, tried in order.
    pub addresses: Vec<String>,
    /// `vhost`: `/` when empty.
    pub vhost: String,
    /// `auth: "EXTERNAL"`: the TLS client certificate authenticates; PLAIN (false) with
    /// `username` and `password_env`.
    pub external: bool,
    /// `username`, for PLAIN.
    pub username: String,
    /// `password_env`: the environment variable holding the password, read when the connector
    /// loads.
    pub password_env: String,
    /// `tls`.
    pub tls: bool,
    /// `ca_file`.
    pub ca_file: String,
    /// `cert_file`, with `key_file`.
    pub cert_file: String,
    /// `key_file`.
    pub key_file: String,
    /// `server_name`: each node's host when empty.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_RABBITMQ_TIMEOUT`].
    pub timeout: Duration,
    /// `heartbeat`: zero for [`DEFAULT_RABBITMQ_HEARTBEAT`].
    pub heartbeat: Duration,
    /// `frame_max`: 0 for [`DEFAULT_RABBITMQ_FRAME_MAX`].
    pub frame_max: usize,
    /// `max_message_bytes`: 0 for [`DEFAULT_RABBITMQ_MAX_MESSAGE_BYTES`].
    pub max_message_bytes: usize,
}

impl RabbitConn {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_RABBITMQ_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// `heartbeat`, or its default.
    #[must_use]
    pub fn heartbeat(&self) -> Duration {
        if self.heartbeat.is_zero() {
            DEFAULT_RABBITMQ_HEARTBEAT
        } else {
            self.heartbeat
        }
    }

    /// `frame_max`, or its default.
    #[must_use]
    pub fn frame_max(&self) -> usize {
        if self.frame_max == 0 {
            DEFAULT_RABBITMQ_FRAME_MAX
        } else {
            self.frame_max
        }
    }

    /// `max_message_bytes`, or its default.
    #[must_use]
    pub fn max_message_bytes(&self) -> usize {
        if self.max_message_bytes == 0 {
            DEFAULT_RABBITMQ_MAX_MESSAGE_BYTES
        } else {
            self.max_message_bytes
        }
    }
}

/// Where a stream the checkpoint has no offset of starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RabbitStreamStart {
    /// `first` (the default): its oldest message kept.
    #[default]
    First,
    /// `last`: its last chunk.
    Last,
    /// `next`: after its end.
    Next,
}

impl RabbitStreamStart {
    /// Its name, as `x-stream-offset` takes it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            RabbitStreamStart::First => "first",
            RabbitStreamStart::Last => "last",
            RabbitStreamStart::Next => "next",
        }
    }
}

/// The source `rabbitmq`'s params (fit's `syncrabbitmq.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RabbitSource {
    /// How it reaches the broker.
    pub conn: RabbitConn,
    /// `queues`: the classic and quorum queues consumed.
    pub queues: Vec<String>,
    /// `streams`: the stream queues consumed.
    pub streams: Vec<String>,
    /// `stream_start`.
    pub stream_start: RabbitStreamStart,
    /// `prefetch`: 0 for [`DEFAULT_RABBITMQ_PREFETCH`].
    pub prefetch: usize,
    /// `codec`: `raw` when `None`.
    pub codec: Option<Codec>,
    /// `namespace`: the codec's, or the queue's name, when empty.
    pub namespace: String,
    /// `metadata_field`: none when empty.
    pub metadata_field: String,
    /// `idle_end`: zero for [`DEFAULT_RABBITMQ_IDLE_END`].
    pub idle_end: Duration,
}

impl RabbitSource {
    /// `prefetch`, or its default.
    #[must_use]
    pub fn prefetch(&self) -> usize {
        if self.prefetch == 0 {
            DEFAULT_RABBITMQ_PREFETCH
        } else {
            self.prefetch
        }
    }

    /// `idle_end`, or its default.
    #[must_use]
    pub fn idle_end(&self) -> Duration {
        if self.idle_end.is_zero() {
            DEFAULT_RABBITMQ_IDLE_END
        } else {
            self.idle_end
        }
    }
}

/// The sink `rabbitmq`'s params (fit's `syncrabbitmq.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RabbitSink {
    /// How it reaches the broker.
    pub conn: RabbitConn,
    /// `exchange`: the default exchange when empty.
    pub exchange: String,
    /// `routing_key`: text with `{namespace}` and `{key}`; `{namespace}` when empty.
    pub routing_key: String,
    /// `codec`: `raw` when `None`.
    pub codec: Option<Codec>,
    /// `content_type`: none when empty.
    pub content_type: String,
    /// `transient`: delivery mode 1; persistent (2) when false.
    pub transient: bool,
    /// `unroutable: "drop"`: the broker drops a message no queue takes; `error` (false) fails its
    /// record.
    pub drop_unroutable: bool,
}

impl RabbitSink {
    /// `routing_key`, or its default.
    #[must_use]
    pub fn routing_key(&self) -> &str {
        if self.routing_key.is_empty() {
            "{namespace}"
        } else {
            &self.routing_key
        }
    }
}

/// Whether `s` is an environment variable's name (fit's `envName`).
fn env_name(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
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

/// The params the source and the sink share (fit's `wireConfig`, its checks that need no file
/// or environment).
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> RabbitConn {
    let mut c = RabbitConn::default();
    if let Some(v) = o.require(d, "addresses") {
        let at = o.at("addresses");
        let all = d.strings(v, &at);
        if all.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &at, "no addresses");
        }
        for (i, (aoff, a)) in all.into_iter().enumerate() {
            if !host_port(&a) {
                d.error(
                    aoff,
                    &join_index(&at, i),
                    format!("{a:?} is not a host and port"),
                );
            }
            c.addresses.push(a);
        }
    }
    c.vhost = text(d, o, "vhost");
    let auth_at = o.peek("auth").map_or(o.off, |v| v.off);
    let auth = text(d, o, "auth");
    let user_at = o.peek("username").map_or(o.off, |v| v.off);
    c.username = text(d, o, "username");
    let env_at = o.peek("password_env").map_or(o.off, |v| v.off);
    c.password_env = text(d, o, "password_env");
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
    match auth.to_ascii_uppercase().as_str() {
        "" | "PLAIN" => {
            if c.username.is_empty() {
                d.error(user_at, &o.at("username"), "PLAIN needs username");
            } else if !env_name(&c.password_env) {
                d.error(
                    env_at,
                    &o.at("password_env"),
                    format!("{:?} is not an environment variable's name", c.password_env),
                );
            }
        }
        "EXTERNAL" => {
            c.external = true;
            if !c.tls || c.cert_file.is_empty() {
                d.error(
                    auth_at,
                    &o.at("auth"),
                    "EXTERNAL needs tls and cert_file: the client certificate is the credential",
                );
            }
            if !c.username.is_empty() || !c.password_env.is_empty() {
                d.error(
                    auth_at,
                    &o.at("auth"),
                    "EXTERNAL takes no username or password_env",
                );
            }
        }
        _ => d.error(
            auth_at,
            &o.at("auth"),
            format!("{auth:?} is not PLAIN or EXTERNAL"),
        ),
    }
    c.timeout = duration(d, o, "timeout");
    c.heartbeat = duration(d, o, "heartbeat");
    c.frame_max = count(d, o, "frame_max", i64::from(u32::MAX));
    c.max_message_bytes = count(d, o, "max_message_bytes", i64::from(i32::MAX));
    c
}

/// The source `rabbitmq`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> RabbitSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return RabbitSource::default();
    };
    let mut s = RabbitSource {
        conn: conn(d, &mut o),
        ..RabbitSource::default()
    };
    let mut seen: Vec<String> = Vec::new();
    for field in ["queues", "streams"] {
        let Some(v) = o.take(field) else {
            continue;
        };
        let at = o.at(field);
        for (i, (qoff, q)) in d.strings(v, &at).into_iter().enumerate() {
            if q.is_empty() || q.len() > 255 || seen.contains(&q) {
                d.error(
                    qoff,
                    &join_index(&at, i),
                    format!("{q:?} is empty, longer than 255 bytes, or named twice"),
                );
                continue;
            }
            seen.push(q.clone());
            if field == "queues" {
                s.queues.push(q);
            } else {
                s.streams.push(q);
            }
        }
    }
    if s.queues.is_empty() && s.streams.is_empty() {
        d.error(o.off, &o.at("queues"), "no queues or streams");
    }
    s.stream_start = match one_of(d, &mut o, "stream_start", &["first", "last", "next"]).as_str() {
        "last" => RabbitStreamStart::Last,
        "next" => RabbitStreamStart::Next,
        _ => RabbitStreamStart::First,
    };
    s.prefetch = count(d, &mut o, "prefetch", 65535);
    s.codec = codec::member(d, &mut o);
    s.namespace = text(d, &mut o, "namespace");
    s.metadata_field = text(d, &mut o, "metadata_field");
    s.idle_end = duration(d, &mut o, "idle_end");
    o.finish(d, SYNC_RABBITMQ_SOURCE_FIELDS, &[]);
    s
}

/// The sink `rabbitmq`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> RabbitSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return RabbitSink::default();
    };
    let mut s = RabbitSink {
        conn: conn(d, &mut o),
        ..RabbitSink::default()
    };
    if let Some((e, at)) = text_at(d, &mut o, "exchange") {
        if e.len() > 255 {
            d.error(at, &o.at("exchange"), "longer than 255 bytes");
        }
        s.exchange = e;
    }
    if let Some((rk, at)) = text_at(d, &mut o, "routing_key") {
        if rk
            .replace("{namespace}", "")
            .replace("{key}", "")
            .contains(['{', '}'])
        {
            d.error(
                at,
                &o.at("routing_key"),
                format!("{rk:?} is not text with {{namespace}} and {{key}}"),
            );
        }
        s.routing_key = rk;
    }
    s.codec = codec::member(d, &mut o);
    s.content_type = text(d, &mut o, "content_type");
    s.transient = boolean(d, &mut o, "transient");
    s.drop_unroutable = one_of(d, &mut o, "unroutable", &["error", "drop"]) == "drop";
    o.finish(d, SYNC_RABBITMQ_SINK_FIELDS, &[]);
    s
}
