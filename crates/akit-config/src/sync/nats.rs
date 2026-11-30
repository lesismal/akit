//! The `nats` source's and sink's params (I203, fit's I212: `sync/nats`), read with fit's fields,
//! defaults, bounds and checks. The connectors are `akit-sync-nats`'s, which read the token and
//! password from their environment variables and the NKey, creds and TLS files when they load
//! (`akit validate` loads them), as fit's `Provision` does.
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
pub const DEFAULT_NATS_TIMEOUT: Duration = Duration::from_secs(10);
/// fit's `DefaultBatch`.
pub const DEFAULT_NATS_BATCH: usize = 256;
/// fit's `DefaultMaxWait`.
pub const DEFAULT_NATS_MAX_WAIT: Duration = Duration::from_secs(5);
/// fit's `DefaultAckWait`.
pub const DEFAULT_NATS_ACK_WAIT: Duration = Duration::from_secs(60);
/// fit's `DefaultMaxAckPending`.
pub const DEFAULT_NATS_MAX_ACK_PENDING: usize = 10_000;
/// fit's `DefaultBuffer`.
pub const DEFAULT_NATS_BUFFER: usize = 10_000;
/// fit's `DefaultMaxInFlight`.
pub const DEFAULT_NATS_MAX_IN_FLIGHT: usize = 256;
/// The connections' name when `name` is left out (fit's is `fit-sync`).
pub const NATS_CONNECTION_NAME: &str = "akit-sync";

pub(crate) const SYNC_NATS_SOURCE_FIELDS: &[&str] = &[
    "servers",
    "name",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "token_env",
    "username",
    "password_env",
    "nkey_file",
    "creds_file",
    "timeout",
    "mode",
    "stream",
    "consumer",
    "create_consumer",
    "subjects",
    "queue",
    "start",
    "ack_wait",
    "max_ack_pending",
    "batch",
    "max_wait",
    "buffer",
    "codec",
    "namespace",
    "metadata_field",
];
pub(crate) const SYNC_NATS_SINK_FIELDS: &[&str] = &[
    "servers",
    "name",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "token_env",
    "username",
    "password_env",
    "nkey_file",
    "creds_file",
    "timeout",
    "mode",
    "subject",
    "codec",
    "max_in_flight",
];

/// How the source and the sink reach the servers (fit's `connParams`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NatsConn {
    /// `servers` (required): `host:port` each.
    pub servers: Vec<String>,
    /// `name`: [`NATS_CONNECTION_NAME`] when empty.
    pub name: String,
    /// `tls`.
    pub tls: bool,
    /// `ca_file`.
    pub ca_file: String,
    /// `cert_file`, with `key_file`.
    pub cert_file: String,
    /// `key_file`.
    pub key_file: String,
    /// `server_name`: each server's host when empty.
    pub server_name: String,
    /// `token_env`: the environment variable holding a token.
    pub token_env: String,
    /// `username`, with `password_env`.
    pub username: String,
    /// `password_env`.
    pub password_env: String,
    /// `nkey_file`: a user's NKey seed.
    pub nkey_file: String,
    /// `creds_file`: a user's JWT and NKey seed.
    pub creds_file: String,
    /// `timeout`: zero for [`DEFAULT_NATS_TIMEOUT`].
    pub timeout: Duration,
}

impl NatsConn {
    /// `name`, or its default.
    #[must_use]
    pub fn name(&self) -> &str {
        if self.name.is_empty() {
            NATS_CONNECTION_NAME
        } else {
            &self.name
        }
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_NATS_TIMEOUT
        } else {
            self.timeout
        }
    }
}

/// The source `nats`'s params (fit's `syncnats.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NatsSource {
    /// How it reaches the servers.
    pub conn: NatsConn,
    /// `mode: "core"`: core subjects at most once; JetStream (false) when left out.
    pub core: bool,
    /// `stream`: needed with JetStream.
    pub stream: String,
    /// `consumer`: needed with JetStream.
    pub consumer: String,
    /// `create_consumer`.
    pub create_consumer: bool,
    /// `subjects`: a consumer made's filters, or core's subscriptions.
    pub subjects: Vec<String>,
    /// `queue`: core's queue group.
    pub queue: String,
    /// `start: "new"`: a consumer made without a checkpoint starts after the stream's last
    /// message; `all` (false), its first.
    pub start_new: bool,
    /// `ack_wait`: zero for [`DEFAULT_NATS_ACK_WAIT`].
    pub ack_wait: Duration,
    /// `max_ack_pending`: 0 for [`DEFAULT_NATS_MAX_ACK_PENDING`].
    pub max_ack_pending: usize,
    /// `batch`: 0 for [`DEFAULT_NATS_BATCH`].
    pub batch: usize,
    /// `max_wait`: zero for [`DEFAULT_NATS_MAX_WAIT`].
    pub max_wait: Duration,
    /// `buffer`: 0 for [`DEFAULT_NATS_BUFFER`].
    pub buffer: usize,
    /// `codec`: `raw` when `None`.
    pub codec: Option<Codec>,
    /// `namespace`: the codec's, or the message's subject, when empty.
    pub namespace: String,
    /// `metadata_field`: none when empty.
    pub metadata_field: String,
}

impl NatsSource {
    /// `ack_wait`, or its default.
    #[must_use]
    pub fn ack_wait(&self) -> Duration {
        or_dur(self.ack_wait, DEFAULT_NATS_ACK_WAIT)
    }

    /// `max_ack_pending`, or its default.
    #[must_use]
    pub fn max_ack_pending(&self) -> usize {
        or(self.max_ack_pending, DEFAULT_NATS_MAX_ACK_PENDING)
    }

    /// `batch`, or its default.
    #[must_use]
    pub fn batch(&self) -> usize {
        or(self.batch, DEFAULT_NATS_BATCH)
    }

    /// `max_wait`, or its default.
    #[must_use]
    pub fn max_wait(&self) -> Duration {
        or_dur(self.max_wait, DEFAULT_NATS_MAX_WAIT)
    }

    /// `buffer`, or its default.
    #[must_use]
    pub fn buffer(&self) -> usize {
        or(self.buffer, DEFAULT_NATS_BUFFER)
    }
}

/// The sink `nats`'s params (fit's `syncnats.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NatsSink {
    /// How it reaches the servers.
    pub conn: NatsConn,
    /// `mode: "core"`: published to core NATS at most once; JetStream (false) when left out.
    pub core: bool,
    /// `subject`: text with `{namespace}`; `{namespace}` when empty.
    pub subject: String,
    /// `codec`: `raw` when `None`.
    pub codec: Option<Codec>,
    /// `max_in_flight`: 0 for [`DEFAULT_NATS_MAX_IN_FLIGHT`].
    pub max_in_flight: usize,
}

impl NatsSink {
    /// `subject`, or its default.
    #[must_use]
    pub fn subject(&self) -> &str {
        if self.subject.is_empty() {
            "{namespace}"
        } else {
            &self.subject
        }
    }

    /// `max_in_flight`, or its default.
    #[must_use]
    pub fn max_in_flight(&self) -> usize {
        or(self.max_in_flight, DEFAULT_NATS_MAX_IN_FLIGHT)
    }
}

fn or(v: usize, def: usize) -> usize {
    if v == 0 { def } else { v }
}

fn or_dur(v: Duration, def: Duration) -> Duration {
    if v.is_zero() { def } else { v }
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

/// Whether `s` may be published to: tokens of no white space and no wildcards (fit's
/// `validSubject`).
#[must_use]
pub fn nats_subject(s: &str) -> bool {
    !s.is_empty()
        && !s.contains([' ', '\t', '\r', '\n', '*', '>'])
        && s.split('.').all(|t| !t.is_empty())
}

/// Whether `s` may be subscribed to: a subject whose tokens may be `*` or, last, `>` (fit's
/// `validFilter`).
#[must_use]
pub fn nats_filter(s: &str) -> bool {
    if s.is_empty() || s.contains([' ', '\t', '\r', '\n']) {
        return false;
    }
    let t: Vec<&str> = s.split('.').collect();
    let last = t.len().saturating_sub(1);
    t.iter().enumerate().all(|(i, x)| {
        !x.is_empty() && !(*x == ">" && i != last) && !(x.len() > 1 && x.contains(['*', '>']))
    })
}

/// Whether `s` may name a stream, a consumer or a queue group (fit's `validName`).
#[must_use]
pub fn nats_name(s: &str) -> bool {
    !s.is_empty() && !s.contains([' ', '\t', '\r', '\n', '.', '*', '>', '/', '\\'])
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
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> NatsConn {
    let mut c = NatsConn::default();
    if let Some(v) = o.require(d, "servers") {
        let at = o.at("servers");
        let all = d.strings(v, &at);
        if all.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &at, "no servers");
        }
        for (i, (aoff, a)) in all.into_iter().enumerate() {
            if !host_port(&a) {
                d.error(
                    aoff,
                    &join_index(&at, i),
                    format!("{a:?} is not a host and port"),
                );
            }
            c.servers.push(a);
        }
    }
    c.name = text(d, o, "name");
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
    let env = |d: &mut Decoder<'_>, o: &mut Obj<'_>, field: &str| -> String {
        let Some((v, at)) = text_at(d, o, field) else {
            return String::new();
        };
        if !v.is_empty() && !env_name(&v) {
            d.error(
                at,
                &o.at(field),
                format!("{v:?} is not an environment variable's name"),
            );
        }
        v
    };
    let token_at = o.peek("token_env").map_or(o.off, |v| v.off);
    c.token_env = env(d, o, "token_env");
    let user_at = o.peek("username").map_or(o.off, |v| v.off);
    c.username = text(d, o, "username");
    c.password_env = env(d, o, "password_env");
    c.nkey_file = text(d, o, "nkey_file");
    c.creds_file = text(d, o, "creds_file");
    let methods = [&c.token_env, &c.username, &c.nkey_file, &c.creds_file]
        .iter()
        .filter(|m| !m.is_empty())
        .count();
    if methods > 1 {
        d.error(
            token_at,
            &o.at("token_env"),
            "token_env, username, nkey_file and creds_file are each a way to authenticate: name one",
        );
    }
    if c.username.is_empty() != c.password_env.is_empty() {
        d.error(
            user_at,
            &o.at("username"),
            "username and password_env go together",
        );
    }
    c.timeout = duration(d, o, "timeout");
    c
}

/// `mode`: whether it is `core`.
fn mode(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> bool {
    one_of(d, o, "mode", &["jetstream", "core"]) == "core"
}

/// The source `nats`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> NatsSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return NatsSource::default();
    };
    let mut s = NatsSource {
        conn: conn(d, &mut o),
        ..NatsSource::default()
    };
    s.core = mode(d, &mut o);
    let stream_at = o.peek("stream").map_or(o.off, |v| v.off);
    s.stream = text(d, &mut o, "stream");
    let consumer_at = o.peek("consumer").map_or(o.off, |v| v.off);
    s.consumer = text(d, &mut o, "consumer");
    s.create_consumer = boolean(d, &mut o, "create_consumer");
    let subjects_at = o.peek("subjects").map_or(o.off, |v| v.off);
    if let Some(v) = o.take("subjects") {
        let at = o.at("subjects");
        for (i, (soff, f)) in d.strings(v, &at).into_iter().enumerate() {
            if !nats_filter(&f) {
                d.error(soff, &join_index(&at, i), format!("{f:?} is not a subject"));
            }
            s.subjects.push(f);
        }
    }
    let queue_at = o.peek("queue").map_or(o.off, |v| v.off);
    s.queue = text(d, &mut o, "queue");
    if s.core {
        if s.subjects.is_empty() {
            d.error(subjects_at, &o.at("subjects"), "mode core needs subjects");
        }
        if !s.queue.is_empty() && !nats_name(&s.queue) {
            d.error(
                queue_at,
                &o.at("queue"),
                format!("{:?} is not a queue group's name", s.queue),
            );
        }
    } else {
        if !nats_name(&s.stream) {
            d.error(
                stream_at,
                &o.at("stream"),
                format!(
                    "mode jetstream needs a stream, and {:?} is not a stream's name",
                    s.stream
                ),
            );
        }
        if !nats_name(&s.consumer) {
            d.error(
                consumer_at,
                &o.at("consumer"),
                format!(
                    "mode jetstream needs a consumer, and {:?} is not a consumer's name",
                    s.consumer
                ),
            );
        }
        if !s.queue.is_empty() {
            d.error(queue_at, &o.at("queue"), "queue is for mode core");
        }
    }
    s.start_new = one_of(d, &mut o, "start", &["all", "new"]) == "new";
    s.ack_wait = duration(d, &mut o, "ack_wait");
    s.max_ack_pending = count(d, &mut o, "max_ack_pending", i64::from(i32::MAX));
    s.batch = count(d, &mut o, "batch", 10_000);
    s.max_wait = duration(d, &mut o, "max_wait");
    s.buffer = count(d, &mut o, "buffer", 1_000_000);
    s.codec = codec::member(d, &mut o);
    s.namespace = text(d, &mut o, "namespace");
    s.metadata_field = text(d, &mut o, "metadata_field");
    o.finish(d, SYNC_NATS_SOURCE_FIELDS, &[]);
    s
}

/// The sink `nats`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> NatsSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return NatsSink::default();
    };
    let mut s = NatsSink {
        conn: conn(d, &mut o),
        ..NatsSink::default()
    };
    s.core = mode(d, &mut o);
    if let Some((subj, at)) = text_at(d, &mut o, "subject") {
        let rest = subj.replace("{namespace}", "x");
        if !subj.is_empty() && (rest.contains(['{', '}']) || !nats_subject(&rest)) {
            d.error(
                at,
                &o.at("subject"),
                format!("{subj:?} is not a subject, or text with {{namespace}}"),
            );
        }
        s.subject = subj;
    }
    s.codec = codec::member(d, &mut o);
    s.max_in_flight = count(d, &mut o, "max_in_flight", 100_000);
    o.finish(d, SYNC_NATS_SINK_FIELDS, &[]);
    s
}
