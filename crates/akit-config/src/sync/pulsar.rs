//! The `pulsar` source's and sink's params (I204, fit's I213: `sync/pulsar`), read with fit's
//! fields, defaults, bounds and checks. The connectors are `akit-sync-pulsar`'s, which read the
//! token from its environment variable and the TLS files when they load (`akit validate` loads
//! them), as fit's `Provision` does.

use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{count, duration, text, text_at};

use super::codec::{self, Codec};
use super::wasm::{empty as empty_params, params_of as params_or_empty};

/// fit's `DefaultTimeout`.
pub const DEFAULT_PULSAR_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's `DefaultReceiverQueue`.
pub const DEFAULT_PULSAR_RECEIVER_QUEUE: usize = 1000;
/// The most `receiver_queue` may be.
pub const MAX_PULSAR_RECEIVER_QUEUE: usize = 100_000;
/// fit's `DefaultMaxBatchBytes`.
pub const DEFAULT_PULSAR_MAX_BATCH_BYTES: usize = 1 << 20;
/// fit's `DefaultMaxBatchMessages`.
pub const DEFAULT_PULSAR_MAX_BATCH_MESSAGES: usize = 1000;
/// fit's `DefaultProducerName`: kept, since the brokers deduplicate by it, so that a sink moved
/// from fit to akit carries on as the same producer.
pub const DEFAULT_PULSAR_PRODUCER_NAME: &str = "fit-sync";

pub(crate) const SYNC_PULSAR_SOURCE_FIELDS: &[&str] = &[
    "url",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "token_env",
    "timeout",
    "topics",
    "mode",
    "subscription",
    "subscription_type",
    "start",
    "codec",
    "namespace",
    "metadata_field",
    "tombstones",
    "receiver_queue",
];
pub(crate) const SYNC_PULSAR_SINK_FIELDS: &[&str] = &[
    "url",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "token_env",
    "timeout",
    "topic",
    "codec",
    "deletes",
    "producer_name",
    "compression",
    "max_batch_bytes",
    "max_batch_messages",
    "dedup",
];

/// How the source and the sink reach the brokers (fit's `connParams`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PulsarConn {
    /// `url` (required): `pulsar://host:6650`, or `pulsar+ssl://host:6651`, several hosts
    /// separated by commas.
    pub url: String,
    /// `ca_file`.
    pub ca_file: String,
    /// `cert_file`, with `key_file`.
    pub cert_file: String,
    /// `key_file`.
    pub key_file: String,
    /// `server_name`: each broker's host when empty.
    pub server_name: String,
    /// `token_env`: the variable holding a token (a JWT), read when the module loads; no
    /// authentication when empty.
    pub token_env: String,
    /// `timeout`: zero for [`DEFAULT_PULSAR_TIMEOUT`].
    pub timeout: Duration,
}

impl PulsarConn {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_PULSAR_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// Whether `url` is `pulsar+ssl://`.
    #[must_use]
    pub fn tls(&self) -> bool {
        self.url.starts_with("pulsar+ssl://")
    }
}

/// The source `pulsar`'s params (fit's `syncpulsar.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PulsarSource {
    /// How it reaches the brokers.
    pub conn: PulsarConn,
    /// `topics` (required), as written: every partition of each.
    pub topics: Vec<String>,
    /// `mode: "subscription"`: the durable subscription `subscription`, acknowledged
    /// cumulatively once every sink has the records; `reader` (false), a non-durable reader of
    /// each partition from the checkpoint's message IDs.
    pub mode_subscription: bool,
    /// `subscription`: the durable subscription's name.
    pub subscription: String,
    /// `subscription_type: "failover"`; `exclusive` (false) otherwise.
    pub failover: bool,
    /// `start: "latest"`; `earliest` (false) otherwise.
    pub start_latest: bool,
    /// `codec`: `raw` when `None`.
    pub codec: Option<Codec>,
    /// `namespace`: the codec's or the topic when empty.
    pub namespace: String,
    /// `metadata_field`: the field of `after` holding the message's metadata in the records a
    /// codec makes of rows.
    pub metadata_field: String,
    /// `tombstones: "skip"`: a message with a null value is nothing; `delete` (false) a delete
    /// of its key.
    pub tombstones_skip: bool,
    /// `receiver_queue`: 0 for [`DEFAULT_PULSAR_RECEIVER_QUEUE`].
    pub receiver_queue: usize,
}

impl PulsarSource {
    /// `receiver_queue`, or its default.
    #[must_use]
    pub fn receiver_queue(&self) -> usize {
        if self.receiver_queue == 0 {
            DEFAULT_PULSAR_RECEIVER_QUEUE
        } else {
            self.receiver_queue
        }
    }
}

/// The sink `pulsar`'s params (fit's `syncpulsar.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PulsarSink {
    /// How it reaches the brokers.
    pub conn: PulsarConn,
    /// `topic`: text with `{namespace}`; `{namespace}` when empty.
    pub topic: String,
    /// `codec`: `raw` when `None`.
    pub codec: Option<Codec>,
    /// `deletes: "encode"`; `tombstone` (false) otherwise.
    pub deletes_encode: bool,
    /// `producer_name`: [`DEFAULT_PULSAR_PRODUCER_NAME`] when empty.
    pub producer_name: String,
    /// `compression`: `none`, `lz4`, `zlib`, `zstd` or `snappy`; empty (`lz4`) when left out.
    pub compression: String,
    /// `max_batch_bytes`: 0 for [`DEFAULT_PULSAR_MAX_BATCH_BYTES`].
    pub max_batch_bytes: usize,
    /// `max_batch_messages`: 0 for [`DEFAULT_PULSAR_MAX_BATCH_MESSAGES`].
    pub max_batch_messages: usize,
    /// `dedup: "off"`; `read_back` (false) otherwise.
    pub dedup_off: bool,
}

impl PulsarSink {
    /// `producer_name`, or its default.
    #[must_use]
    pub fn producer_name(&self) -> &str {
        if self.producer_name.is_empty() {
            DEFAULT_PULSAR_PRODUCER_NAME
        } else {
            &self.producer_name
        }
    }

    /// `max_batch_bytes`, or its default.
    #[must_use]
    pub fn max_batch_bytes(&self) -> usize {
        if self.max_batch_bytes == 0 {
            DEFAULT_PULSAR_MAX_BATCH_BYTES
        } else {
            self.max_batch_bytes
        }
    }

    /// `max_batch_messages`, or its default.
    #[must_use]
    pub fn max_batch_messages(&self) -> usize {
        if self.max_batch_messages == 0 {
            DEFAULT_PULSAR_MAX_BATCH_MESSAGES
        } else {
            self.max_batch_messages
        }
    }
}

/// Whether `s` is a name Pulsar takes for a tenant or a namespace, or, when `local`, a topic
/// (fit's `validName`).
#[must_use]
pub fn valid_pulsar_name(s: &str, local: bool) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.=:".contains(c) || (local && c == '%'))
}

/// A topic's name in full, `persistent://tenant/namespace/topic` (fit's `fullTopic`): a bare
/// name is `public/default`'s, `tenant/namespace/topic` is persistent.
///
/// # Errors
///
/// A name Pulsar does not take.
pub fn pulsar_full_topic(s: &str) -> Result<String, String> {
    let (domain, rest) = s.split_once("://").unwrap_or(("persistent", s));
    if domain != "persistent" && domain != "non-persistent" {
        return Err(format!(
            "pulsar: {s:?} is not a topic's name: {domain}:// is not persistent:// or non-persistent://"
        ));
    }
    let parts: Vec<&str> = rest.split('/').collect();
    let parts = match parts.as_slice() {
        [t] => vec!["public", "default", t],
        [_, _, _] => parts,
        _ => {
            return Err(format!(
                "pulsar: {s:?} is not a topic's name: topic, tenant/namespace/topic or persistent://tenant/namespace/topic"
            ));
        }
    };
    for (i, p) in parts.iter().enumerate() {
        if !valid_pulsar_name(p, i == 2) {
            return Err(format!("pulsar: {s:?} is not a topic's name: {p:?}"));
        }
    }
    Ok(format!("{domain}://{}", parts.join("/")))
}

/// Whether `u` is a service URL (fit's `parseURL`): `pulsar://` or `pulsar+ssl://` and hosts,
/// each with a port or not, separated by commas.
fn valid_url(u: &str) -> bool {
    let Some(rest) = u
        .strip_prefix("pulsar://")
        .or_else(|| u.strip_prefix("pulsar+ssl://"))
    else {
        return false;
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    rest.split(',').all(|h| {
        let host = match h.strip_prefix('[') {
            Some(r) => r.split_once(']').map_or("", |(h, _)| h),
            None => h.split_once(':').map_or(h, |(h, _)| h),
        };
        !host.is_empty() && !h.contains(['/', '?', '#', '@', ' '])
    })
}

fn env_name(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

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

/// The params the source and the sink share (fit's `wireConfig`, its checks that need no file or
/// environment).
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> PulsarConn {
    let mut c = PulsarConn::default();
    if let Some(v) = o.require(d, "url") {
        let at = o.at("url");
        if let Some(u) = d.string(v, &at) {
            if !valid_url(&u) {
                d.error(
                    v.off,
                    &at,
                    format!("{u:?} is not a pulsar:// or pulsar+ssl:// URL of hosts and ports"),
                );
            }
            c.url = u;
        }
    }
    let tls = c.tls();
    for (name, slot) in [
        ("ca_file", &mut c.ca_file),
        ("cert_file", &mut c.cert_file),
        ("key_file", &mut c.key_file),
        ("server_name", &mut c.server_name),
    ] {
        if let Some((v, at)) = text_at(d, o, name) {
            if !v.is_empty() && !tls {
                d.error(at, &o.at(name), format!("{name} needs a pulsar+ssl:// url"));
            }
            *slot = v;
        }
    }
    if tls && c.cert_file.is_empty() != c.key_file.is_empty() {
        d.error(
            o.off,
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    if let Some((v, at)) = text_at(d, o, "token_env") {
        if !v.is_empty() && !env_name(&v) {
            d.error(
                at,
                &o.at("token_env"),
                format!("{v:?} is not an environment variable's name"),
            );
        }
        c.token_env = v;
    }
    c.timeout = duration(d, o, "timeout");
    c
}

/// The source `pulsar`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> PulsarSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return PulsarSource::default();
    };
    let mut s = PulsarSource {
        conn: conn(d, &mut o),
        ..PulsarSource::default()
    };
    if let Some(v) = o.require(d, "topics") {
        let at = o.at("topics");
        let all = d.strings(v, &at);
        if all.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &at, "no topics");
        }
        let mut seen = Vec::new();
        for (i, (toff, t)) in all.into_iter().enumerate() {
            match pulsar_full_topic(&t) {
                Ok(full) if !seen.contains(&full) => {
                    seen.push(full);
                    s.topics.push(t);
                }
                _ => d.error(
                    toff,
                    &join_index(&at, i),
                    format!("{t:?} is not a topic's name, or named twice"),
                ),
            }
        }
    }
    let mode_at = o.peek("mode").map_or(o.off, |v| v.off);
    s.mode_subscription = one_of(d, &mut o, "mode", &["reader", "subscription"]) == "subscription";
    let sub_at = o.peek("subscription").map_or(mode_at, |v| v.off);
    s.subscription = text(d, &mut o, "subscription");
    let sub_type = one_of(d, &mut o, "subscription_type", &["exclusive", "failover"]);
    s.failover = sub_type == "failover";
    if s.mode_subscription && s.subscription.is_empty() {
        d.error(
            sub_at,
            &o.at("subscription"),
            "mode subscription needs subscription",
        );
    }
    if !s.mode_subscription && (!s.subscription.is_empty() || !sub_type.is_empty()) {
        d.error(
            sub_at,
            &o.at("subscription"),
            "subscription and subscription_type need mode subscription",
        );
    }
    s.start_latest = one_of(d, &mut o, "start", &["earliest", "latest"]) == "latest";
    s.codec = codec::member(d, &mut o);
    s.namespace = text(d, &mut o, "namespace");
    s.metadata_field = text(d, &mut o, "metadata_field");
    s.tombstones_skip = one_of(d, &mut o, "tombstones", &["delete", "skip"]) == "skip";
    s.receiver_queue = count(
        d,
        &mut o,
        "receiver_queue",
        i64::try_from(MAX_PULSAR_RECEIVER_QUEUE).unwrap_or(i64::MAX),
    );
    o.finish(d, SYNC_PULSAR_SOURCE_FIELDS, &[]);
    s
}

/// The sink `pulsar`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> PulsarSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return PulsarSink::default();
    };
    let mut s = PulsarSink {
        conn: conn(d, &mut o),
        ..PulsarSink::default()
    };
    if let Some((t, at)) = text_at(d, &mut o, "topic") {
        if !t.is_empty() {
            let rest = t.replace("{namespace}", "");
            if rest.contains(['{', '}']) {
                d.error(
                    at,
                    &o.at("topic"),
                    format!("{t:?} is text with something other than {{namespace}}"),
                );
            } else if rest == t {
                if let Err(e) = pulsar_full_topic(&t) {
                    d.error(at, &o.at("topic"), e);
                }
            }
        }
        s.topic = t;
    }
    s.codec = codec::member(d, &mut o);
    s.deletes_encode = one_of(d, &mut o, "deletes", &["tombstone", "encode"]) == "encode";
    if let Some((n, at)) = text_at(d, &mut o, "producer_name") {
        if !n.is_empty() && !valid_pulsar_name(&n, false) {
            d.error(
                at,
                &o.at("producer_name"),
                format!("{n:?} has a character other than letters, digits and -_.=:"),
            );
        }
        s.producer_name = n;
    }
    s.compression = one_of(
        d,
        &mut o,
        "compression",
        &["none", "lz4", "zlib", "zstd", "snappy"],
    );
    s.max_batch_bytes = count(d, &mut o, "max_batch_bytes", i64::MAX);
    s.max_batch_messages = count(d, &mut o, "max_batch_messages", i64::MAX);
    s.dedup_off = one_of(d, &mut o, "dedup", &["read_back", "off"]) == "off";
    o.finish(d, SYNC_PULSAR_SINK_FIELDS, &[]);
    s
}
