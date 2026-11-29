//! The `kafka` source's and sink's params (I192, fit's I185: `sync/kafka`), read with fit's
//! fields, defaults, bounds and checks. The connectors are `akit-sync-kafka`'s, which read the
//! SASL password from its environment variable and the TLS files when they load (`akit validate`
//! loads them), as fit's `Provision` does.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{boolean, count, duration, text, text_at};

use super::codec::{self, Codec};
use super::wasm::{empty as empty_params, params_of as params_or_empty};

/// fit's `DefaultTimeout`.
pub const DEFAULT_KAFKA_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's `DefaultMaxWait`.
pub const DEFAULT_KAFKA_MAX_WAIT: Duration = Duration::from_millis(500);
/// fit's `DefaultPartitionMaxBytes`.
pub const DEFAULT_KAFKA_PARTITION_MAX_BYTES: usize = 1 << 20;
/// fit's `DefaultMaxBatchBytes`.
pub const DEFAULT_KAFKA_MAX_BATCH_BYTES: usize = 1 << 20;
/// The connections' client ID when `client_id` is left out (fit's is `fit-sync`).
pub const KAFKA_CLIENT_ID: &str = "akit-sync";

pub(crate) const SYNC_KAFKA_SOURCE_FIELDS: &[&str] = &[
    "brokers",
    "client_id",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "sasl",
    "username",
    "password_env",
    "timeout",
    "topics",
    "codec",
    "namespace",
    "start",
    "offset_reset",
    "tombstones",
    "read_uncommitted",
    "max_wait",
    "partition_max_bytes",
];
pub(crate) const SYNC_KAFKA_SINK_FIELDS: &[&str] = &[
    "brokers",
    "client_id",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "sasl",
    "username",
    "password_env",
    "timeout",
    "topic",
    "codec",
    "deletes",
    "acks",
    "compression",
    "compression_level",
    "max_batch_bytes",
    "create_topics",
];
pub(crate) const SYNC_KAFKA_CREATE_TOPICS_FIELDS: &[&str] =
    &["partitions", "replication_factor", "configs"];

/// How the source and the sink reach the brokers (fit's `connParams`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KafkaConn {
    /// `brokers` (required): the bootstrap brokers, `host:port` each.
    pub brokers: Vec<String>,
    /// `client_id`: [`KAFKA_CLIENT_ID`] when empty.
    pub client_id: String,
    /// `tls`.
    pub tls: bool,
    /// `ca_file`.
    pub ca_file: String,
    /// `cert_file`, with `key_file`.
    pub cert_file: String,
    /// `key_file`.
    pub key_file: String,
    /// `server_name`: each broker's host when empty.
    pub server_name: String,
    /// `sasl`: `PLAIN`, `SCRAM-SHA-256` or `SCRAM-SHA-512`, upper case; none when empty.
    pub sasl: String,
    /// `username`.
    pub username: String,
    /// `password_env`: the variable holding the SASL password, read when the module loads.
    pub password_env: String,
    /// `timeout`: zero for [`DEFAULT_KAFKA_TIMEOUT`].
    pub timeout: Duration,
}

impl KafkaConn {
    /// `client_id`, or its default.
    #[must_use]
    pub fn client_id(&self) -> &str {
        if self.client_id.is_empty() {
            KAFKA_CLIENT_ID
        } else {
            &self.client_id
        }
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_KAFKA_TIMEOUT
        } else {
            self.timeout
        }
    }
}

/// The source `kafka`'s params (fit's `synckafka.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KafkaSource {
    /// How it reaches the brokers.
    pub conn: KafkaConn,
    /// `topics` (required): every partition of each.
    pub topics: Vec<String>,
    /// `codec`: `raw` when `None`.
    pub codec: Option<Codec>,
    /// `namespace`: the codec's or the topic when empty.
    pub namespace: String,
    /// `start: "latest"`: a pipeline without a checkpoint starts after each partition's newest
    /// message; `earliest` (false) at its oldest.
    pub start_latest: bool,
    /// `offset_reset`: `error` (empty), `earliest` or `latest`.
    pub offset_reset: String,
    /// `tombstones: "skip"`: a message with a null value is nothing; `delete` (false) a delete
    /// of its key.
    pub tombstones_skip: bool,
    /// `read_uncommitted`.
    pub read_uncommitted: bool,
    /// `max_wait`: zero for [`DEFAULT_KAFKA_MAX_WAIT`].
    pub max_wait: Duration,
    /// `partition_max_bytes`: 0 for [`DEFAULT_KAFKA_PARTITION_MAX_BYTES`].
    pub partition_max_bytes: usize,
}

impl KafkaSource {
    /// `max_wait`, or its default.
    #[must_use]
    pub fn max_wait(&self) -> Duration {
        if self.max_wait.is_zero() {
            DEFAULT_KAFKA_MAX_WAIT
        } else {
            self.max_wait
        }
    }

    /// `partition_max_bytes`, or its default, at most 1 GiB.
    #[must_use]
    pub fn partition_max_bytes(&self) -> usize {
        if self.partition_max_bytes == 0 {
            DEFAULT_KAFKA_PARTITION_MAX_BYTES
        } else {
            self.partition_max_bytes.min(1 << 30)
        }
    }
}

/// How the sink `kafka` creates a topic (fit's `TopicCreate`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KafkaTopicCreate {
    /// `partitions`: the brokers' default when 0.
    pub partitions: i32,
    /// `replication_factor`: the brokers' default when 0.
    pub replication_factor: i16,
    /// `configs`.
    pub configs: BTreeMap<String, String>,
}

/// The sink `kafka`'s params (fit's `synckafka.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KafkaSink {
    /// How it reaches the brokers.
    pub conn: KafkaConn,
    /// `topic`: text with `{namespace}`; `{namespace}` when empty.
    pub topic: String,
    /// `codec`: `raw` when `None`.
    pub codec: Option<Codec>,
    /// `deletes: "encode"`; `tombstone` (false) otherwise.
    pub deletes_encode: bool,
    /// `acks`: `all` (empty), `leader` or `none`.
    pub acks: String,
    /// `compression`: `none`, `gzip`, `snappy`, `lz4` or `zstd`; empty when left out.
    pub compression: String,
    /// `compression_level`: 0 to 22.
    pub compression_level: i32,
    /// `max_batch_bytes`: 0 for [`DEFAULT_KAFKA_MAX_BATCH_BYTES`].
    pub max_batch_bytes: usize,
    /// `create_topics`: a missing topic fails its records when `None`.
    pub create_topics: Option<KafkaTopicCreate>,
}

impl KafkaSink {
    /// `max_batch_bytes`, or its default.
    #[must_use]
    pub fn max_batch_bytes(&self) -> usize {
        if self.max_batch_bytes == 0 {
            DEFAULT_KAFKA_MAX_BATCH_BYTES
        } else {
            self.max_batch_bytes
        }
    }
}

/// Whether `t` is a name Kafka takes for a topic (fit's `validTopic`).
#[must_use]
pub fn valid_kafka_topic(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 249
        && t != "."
        && t != ".."
        && t.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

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
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> KafkaConn {
    let mut c = KafkaConn::default();
    if let Some(v) = o.require(d, "brokers") {
        let at = o.at("brokers");
        let all = d.strings(v, &at);
        if all.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &at, "no brokers");
        }
        for (i, (boff, b)) in all.into_iter().enumerate() {
            if !host_port(&b) {
                d.error(
                    boff,
                    &join_index(&at, i),
                    format!("{b:?} is not a host and port"),
                );
            }
            c.brokers.push(b);
        }
    }
    c.client_id = text(d, o, "client_id");
    c.tls = boolean(d, o, "tls");
    for (name, slot) in [
        ("ca_file", &mut c.ca_file),
        ("cert_file", &mut c.cert_file),
        ("key_file", &mut c.key_file),
        ("server_name", &mut c.server_name),
    ] {
        if let Some((v, at)) = text_at(d, o, name) {
            if !v.is_empty() && !c.tls {
                d.error(at, &o.at(name), format!("{name} needs tls"));
            }
            *slot = v;
        }
    }
    if c.tls && c.cert_file.is_empty() != c.key_file.is_empty() {
        d.error(
            o.off,
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    let sasl_at = o.peek("sasl").map_or(o.off, |v| v.off);
    c.sasl = text(d, o, "sasl").to_ascii_uppercase();
    let user_at = o.peek("username").map_or(o.off, |v| v.off);
    c.username = text(d, o, "username");
    let pw_at = o.peek("password_env").map_or(o.off, |v| v.off);
    c.password_env = text(d, o, "password_env");
    match c.sasl.as_str() {
        "" => {
            if !c.username.is_empty() || !c.password_env.is_empty() {
                d.error(
                    sasl_at,
                    &o.at("sasl"),
                    "username and password_env need sasl",
                );
            }
        }
        "PLAIN" | "SCRAM-SHA-256" | "SCRAM-SHA-512" => {
            if c.username.is_empty() {
                d.error(user_at, &o.at("username"), "sasl needs username");
            } else if !env_name(&c.password_env) {
                d.error(
                    pw_at,
                    &o.at("password_env"),
                    format!("{:?} is not an environment variable's name", c.password_env),
                );
            }
        }
        s => d.error(
            sasl_at,
            &o.at("sasl"),
            format!("{s:?} is not PLAIN, SCRAM-SHA-256 or SCRAM-SHA-512"),
        ),
    }
    c.timeout = duration(d, o, "timeout");
    c
}

/// The source `kafka`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> KafkaSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return KafkaSource::default();
    };
    let mut s = KafkaSource {
        conn: conn(d, &mut o),
        ..KafkaSource::default()
    };
    if let Some(v) = o.require(d, "topics") {
        let at = o.at("topics");
        let all = d.strings(v, &at);
        if all.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &at, "no topics");
        }
        for (i, (toff, t)) in all.into_iter().enumerate() {
            if !valid_kafka_topic(&t) || s.topics.contains(&t) {
                d.error(
                    toff,
                    &join_index(&at, i),
                    format!("{t:?} is not a topic's name, or named twice"),
                );
            } else {
                s.topics.push(t);
            }
        }
    }
    s.codec = codec::member(d, &mut o);
    s.namespace = text(d, &mut o, "namespace");
    s.start_latest = one_of(d, &mut o, "start", &["earliest", "latest"]) == "latest";
    s.offset_reset = one_of(d, &mut o, "offset_reset", &["error", "earliest", "latest"]);
    s.tombstones_skip = one_of(d, &mut o, "tombstones", &["delete", "skip"]) == "skip";
    s.read_uncommitted = boolean(d, &mut o, "read_uncommitted");
    s.max_wait = duration(d, &mut o, "max_wait");
    s.partition_max_bytes = count(d, &mut o, "partition_max_bytes", i64::MAX);
    o.finish(d, SYNC_KAFKA_SOURCE_FIELDS, &[]);
    s
}

/// The sink `kafka`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> KafkaSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return KafkaSink::default();
    };
    let mut s = KafkaSink {
        conn: conn(d, &mut o),
        ..KafkaSink::default()
    };
    if let Some((t, at)) = text_at(d, &mut o, "topic") {
        if !t.is_empty() {
            let rest = t.replace("{namespace}", "");
            if rest.contains(['{', '}']) || (rest == t && !valid_kafka_topic(&t)) {
                d.error(
                    at,
                    &o.at("topic"),
                    format!("{t:?} is not a topic's name, or text with {{namespace}}"),
                );
            }
        }
        s.topic = t;
    }
    s.codec = codec::member(d, &mut o);
    s.deletes_encode = one_of(d, &mut o, "deletes", &["tombstone", "encode"]) == "encode";
    s.acks = one_of(d, &mut o, "acks", &["all", "leader", "none"]);
    s.compression = one_of(
        d,
        &mut o,
        "compression",
        &["none", "gzip", "snappy", "lz4", "zstd"],
    );
    s.compression_level = i32::try_from(count(d, &mut o, "compression_level", 22)).unwrap_or(0);
    s.max_batch_bytes = count(d, &mut o, "max_batch_bytes", i64::MAX);
    if let Some(v) = o.take("create_topics") {
        let at = o.at("create_topics");
        if let Some(mut c) = d.object(v, &at) {
            let mut t = KafkaTopicCreate {
                partitions: i32::try_from(count(d, &mut c, "partitions", i64::from(i32::MAX)))
                    .unwrap_or(0),
                ..KafkaTopicCreate::default()
            };
            if let Some(rv) = c.take("replication_factor") {
                let rat = c.at("replication_factor");
                if let Some(n) = d.int(rv, &rat, i64::MIN, i64::from(i16::MAX)) {
                    if n < 0 {
                        d.error(rv.off, &at, format!("replication_factor {n} is below 0"));
                    } else {
                        t.replication_factor = i16::try_from(n).unwrap_or(0);
                    }
                }
            }
            if let Some(cv) = c.take("configs") {
                let cat = c.at("configs");
                for (_, k, v) in d.string_map(cv, &cat) {
                    t.configs.insert(k, v);
                }
            }
            c.finish(d, SYNC_KAFKA_CREATE_TOPICS_FIELDS, &[]);
            s.create_topics = Some(t);
        }
    }
    o.finish(d, SYNC_KAFKA_SINK_FIELDS, &[]);
    s
}
