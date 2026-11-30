//! The `mqtt` source's and sink's params (I205, fit's I214: `sync/mqtt`), read with fit's
//! fields, defaults, bounds and checks. The connectors are `akit-sync-mqtt`'s, which read the
//! password from its environment variable and the TLS files when they load (`akit validate`
//! loads them), as fit's `Provision` does.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::{Kind, Node};
use crate::roles::{boolean, count, duration, text, text_at};

use super::codec::{self, Codec};
use super::wasm::{empty as empty_params, params_of as params_or_empty};

/// fit's `DefaultTimeout`.
pub const DEFAULT_MQTT_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's `DefaultKeepAlive`.
pub const DEFAULT_MQTT_KEEP_ALIVE: Duration = Duration::from_secs(60);
/// fit's `DefaultSessionExpiry`.
pub const DEFAULT_MQTT_SESSION_EXPIRY: Duration = Duration::from_secs(24 * 3600);
/// fit's source's `DefaultReceiveMaximum`.
pub const DEFAULT_MQTT_RECEIVE_MAXIMUM: usize = 128;
/// fit's `DefaultIdle`.
pub const DEFAULT_MQTT_IDLE: Duration = Duration::from_secs(5);
/// fit's sink's `DefaultMaxInflight`.
pub const DEFAULT_MQTT_MAX_INFLIGHT: usize = 64;
/// fit's wire's `DefaultMaxPacketSize`.
pub const DEFAULT_MQTT_MAX_PACKET_SIZE: usize = 1 << 20;
/// The most a variable byte integer says: a packet's remaining length, a subscription
/// identifier.
pub const MQTT_MAX_VARINT: usize = 268_435_455;
/// The sink's topic when `topic` is left out.
pub const DEFAULT_MQTT_TOPIC: &str = "{namespace}";

/// The SCRAM methods `auth_method` takes.
pub const MQTT_AUTH_METHODS: &[&str] = &["SCRAM-SHA-1", "SCRAM-SHA-256", "SCRAM-SHA-512"];

pub(crate) const SYNC_MQTT_SOURCE_FIELDS: &[&str] = &[
    "servers",
    "client_id",
    "version",
    "username",
    "password_env",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "keep_alive",
    "max_packet_size",
    "will",
    "auth_method",
    "topics",
    "qos",
    "session_expiry",
    "receive_maximum",
    "codec",
    "namespace",
    "idle",
];
pub(crate) const SYNC_MQTT_SINK_FIELDS: &[&str] = &[
    "servers",
    "client_id",
    "version",
    "username",
    "password_env",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "keep_alive",
    "max_packet_size",
    "will",
    "auth_method",
    "topic",
    "qos",
    "retain",
    "codec",
    "message_expiry",
    "content_type",
    "user_properties",
    "max_inflight",
];
pub(crate) const SYNC_MQTT_WILL_FIELDS: &[&str] = &[
    "topic",
    "payload",
    "qos",
    "retain",
    "delay",
    "message_expiry",
    "content_type",
    "user_properties",
];

/// A connection's will message (fit's `Will`), which the broker publishes once the connection
/// ends other than by akit closing it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MqttWill {
    /// `topic` (required): a topic name.
    pub topic: String,
    /// `payload`, as text.
    pub payload: String,
    /// `qos`: 0, 1 or 2.
    pub qos: u8,
    /// `retain`.
    pub retain: bool,
    /// `delay`: version 5 only.
    pub delay: Duration,
    /// `message_expiry`: version 5 only.
    pub message_expiry: Duration,
    /// `content_type`: version 5 only.
    pub content_type: String,
    /// `user_properties`, by name: version 5 only.
    pub user_properties: BTreeMap<String, String>,
}

/// How the source and the sink reach the brokers (fit's `connParams`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MqttConn {
    /// `servers` (required): `host:port` each, tried in turn.
    pub servers: Vec<String>,
    /// `client_id`: required of the source; the sink's is random when empty.
    pub client_id: String,
    /// `version: "3.1.1"`; 5 (false) otherwise.
    pub v311: bool,
    /// `username`.
    pub username: String,
    /// `password_env`: the variable holding the password, read when the module loads.
    pub password_env: String,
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
    /// `timeout`: zero for [`DEFAULT_MQTT_TIMEOUT`].
    pub timeout: Duration,
    /// `keep_alive`: zero for [`DEFAULT_MQTT_KEEP_ALIVE`]; at most 65535s.
    pub keep_alive: Duration,
    /// `max_packet_size`: 0 for [`DEFAULT_MQTT_MAX_PACKET_SIZE`].
    pub max_packet_size: usize,
    /// `will`.
    pub will: Option<MqttWill>,
    /// `auth_method`: one of [`MQTT_AUTH_METHODS`], version 5 only; none when empty.
    pub auth_method: String,
}

impl MqttConn {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_MQTT_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// `keep_alive`, or its default.
    #[must_use]
    pub fn keep_alive(&self) -> Duration {
        if self.keep_alive.is_zero() {
            DEFAULT_MQTT_KEEP_ALIVE
        } else {
            self.keep_alive
        }
    }

    /// `max_packet_size`, or its default.
    #[must_use]
    pub fn max_packet_size(&self) -> usize {
        if self.max_packet_size == 0 {
            DEFAULT_MQTT_MAX_PACKET_SIZE
        } else {
            self.max_packet_size
        }
    }
}

/// The source `mqtt`'s params (fit's `syncmqtt.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MqttSource {
    /// How it reaches the brokers.
    pub conn: MqttConn,
    /// `topics` (required): the topic filters subscribed to.
    pub topics: Vec<String>,
    /// `qos`: 1 when `None`.
    pub qos: Option<u8>,
    /// `session_expiry`: zero for [`DEFAULT_MQTT_SESSION_EXPIRY`].
    pub session_expiry: Duration,
    /// `receive_maximum`: 0 for [`DEFAULT_MQTT_RECEIVE_MAXIMUM`].
    pub receive_maximum: usize,
    /// `codec`: the source's own form when `None`.
    pub codec: Option<Codec>,
    /// `namespace`: the codec's or the topic when empty.
    pub namespace: String,
    /// `idle`: zero for [`DEFAULT_MQTT_IDLE`].
    pub idle: Duration,
}

impl MqttSource {
    /// `qos`, or its default.
    #[must_use]
    pub fn qos(&self) -> u8 {
        self.qos.unwrap_or(1)
    }

    /// `session_expiry`, or its default.
    #[must_use]
    pub fn session_expiry(&self) -> Duration {
        if self.session_expiry.is_zero() {
            DEFAULT_MQTT_SESSION_EXPIRY
        } else {
            self.session_expiry
        }
    }

    /// `receive_maximum`, or its default.
    #[must_use]
    pub fn receive_maximum(&self) -> usize {
        if self.receive_maximum == 0 {
            DEFAULT_MQTT_RECEIVE_MAXIMUM
        } else {
            self.receive_maximum
        }
    }

    /// `idle`, or its default.
    #[must_use]
    pub fn idle(&self) -> Duration {
        if self.idle.is_zero() {
            DEFAULT_MQTT_IDLE
        } else {
            self.idle
        }
    }
}

/// The sink `mqtt`'s params (fit's `syncmqtt.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MqttSink {
    /// How it reaches the brokers.
    pub conn: MqttConn,
    /// `topic`: text with `{namespace}` and `{key}`; [`DEFAULT_MQTT_TOPIC`] when empty.
    pub topic: String,
    /// `qos`: 1 when `None`.
    pub qos: Option<u8>,
    /// `retain`.
    pub retain: bool,
    /// `codec`: the source's own form (after's `payload`) when `None`.
    pub codec: Option<Codec>,
    /// `message_expiry`: version 5 only.
    pub message_expiry: Duration,
    /// `content_type`: version 5 only.
    pub content_type: String,
    /// `user_properties`, by name: version 5 only.
    pub user_properties: BTreeMap<String, String>,
    /// `max_inflight`: 0 for [`DEFAULT_MQTT_MAX_INFLIGHT`].
    pub max_inflight: usize,
}

impl MqttSink {
    /// `qos`, or its default.
    #[must_use]
    pub fn qos(&self) -> u8 {
        self.qos.unwrap_or(1)
    }

    /// `max_inflight`, or its default.
    #[must_use]
    pub fn max_inflight(&self) -> usize {
        if self.max_inflight == 0 {
            DEFAULT_MQTT_MAX_INFLIGHT
        } else {
            self.max_inflight
        }
    }

    /// `topic`, or its default.
    #[must_use]
    pub fn topic(&self) -> &str {
        if self.topic.is_empty() {
            DEFAULT_MQTT_TOPIC
        } else {
            &self.topic
        }
    }
}

/// Whether `s` is a string MQTT takes: at most 65535 bytes, without null characters (it is
/// UTF-8, being a `str`).
#[must_use]
pub fn valid_mqtt_string(s: &str) -> bool {
    s.len() <= 65535 && !s.contains('\0')
}

/// Why `name` is not a topic a message may be published to (fit's `ValidTopicName`): `None`
/// when it is one.
#[must_use]
pub fn mqtt_topic_name_error(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("an empty topic name")
    } else if !valid_mqtt_string(name) {
        Some("a topic name of more than 65535 bytes, not UTF-8, or with a null character")
    } else if name.contains(['+', '#']) {
        Some("a topic name with a wildcard, + or #")
    } else {
        None
    }
}

/// Why `filter` is not one a client may subscribe to (fit's `ValidTopicFilter`): `None` when it
/// is one. `+` stands for a whole level, `#` for the last and those under it;
/// `$share/group/filter` is a shared subscription.
#[must_use]
pub fn mqtt_topic_filter_error(filter: &str) -> Option<&'static str> {
    if filter.is_empty() {
        return Some("an empty topic filter");
    }
    if !valid_mqtt_string(filter) {
        return Some(
            "a topic filter of more than 65535 bytes, not UTF-8, or with a null character",
        );
    }
    let mut f = filter;
    if let Some(rest) = filter.strip_prefix("$share/") {
        match rest.split_once('/') {
            Some((group, sf))
                if !group.is_empty() && !group.contains(['+', '#']) && !sf.is_empty() =>
            {
                f = sf;
            }
            _ => return Some("a shared subscription is $share/group/filter"),
        }
    }
    let levels: Vec<&str> = f.split('/').collect();
    let last = levels.len().saturating_sub(1);
    for (i, l) in levels.iter().enumerate() {
        if *l == "#" && i != last {
            return Some("# is not the topic filter's last level");
        }
        if l.len() > 1 && l.contains(['+', '#']) {
            return Some("a wildcard, + or #, is not a whole level of the topic filter");
        }
    }
    None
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

/// An optional QoS: 0, 1 or 2.
fn qos(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Option<u8> {
    let v = o.take("qos")?;
    d.int(v, &o.at("qos"), 0, 2)
        .and_then(|n| u8::try_from(n).ok())
}

/// A map of strings, by name.
fn string_map(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    if let Some(v) = o.take(key) {
        let at = o.at(key);
        for (_, k, val) in d.string_map(v, &at) {
            m.insert(k, val);
        }
    }
    m
}

/// The fields version 3.1.1 cannot carry, each refused when set.
fn need_v5(d: &mut Decoder<'_>, o: &Obj<'_>, set: &[(&str, bool, usize)]) {
    for (name, is_set, off) in set {
        if *is_set {
            d.error(*off, &o.at(name), format!("{name} needs version 5"));
        }
    }
}

fn will(d: &mut Decoder<'_>, o: &mut Obj<'_>, v311: bool) -> Option<MqttWill> {
    let v = o.take("will")?;
    let at = o.at("will");
    let mut w = d.object(v, &at)?;
    let mut out = MqttWill::default();
    let (t, toff) = match w.require(d, "topic") {
        Some(n) => (d.string(n, &w.at("topic")).unwrap_or_default(), n.off),
        None => (String::new(), w.off),
    };
    if w.has("topic") || !t.is_empty() {
        if let Some(e) = mqtt_topic_name_error(&t) {
            d.error(toff, &w.at("topic"), e);
        }
    }
    out.topic = t;
    if let Some((p, poff)) = text_at(d, &mut w, "payload") {
        if p.len() > 65535 {
            d.error(
                poff,
                &w.at("payload"),
                format!("{} bytes, past 65535", p.len()),
            );
        }
        out.payload = p;
    }
    out.qos = qos(d, &mut w).unwrap_or(0);
    out.retain = boolean(d, &mut w, "retain");
    let off = |w: &Obj<'_>, k: &str| w.peek(k).map_or(w.off, |n| n.off);
    let (doff, eoff, coff, uoff) = (
        off(&w, "delay"),
        off(&w, "message_expiry"),
        off(&w, "content_type"),
        off(&w, "user_properties"),
    );
    out.delay = duration(d, &mut w, "delay");
    out.message_expiry = duration(d, &mut w, "message_expiry");
    out.content_type = text(d, &mut w, "content_type");
    out.user_properties = string_map(d, &mut w, "user_properties");
    if v311 {
        need_v5(
            d,
            &w,
            &[
                ("delay", !out.delay.is_zero(), doff),
                ("message_expiry", !out.message_expiry.is_zero(), eoff),
                ("content_type", !out.content_type.is_empty(), coff),
                ("user_properties", !out.user_properties.is_empty(), uoff),
            ],
        );
    }
    w.finish(d, SYNC_MQTT_WILL_FIELDS, &[]);
    Some(out)
}

/// The params the source and the sink share (fit's `wireConfig`, its checks that need no file or
/// environment).
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> MqttConn {
    let mut c = MqttConn::default();
    if let Some(v) = o.require(d, "servers") {
        let at = o.at("servers");
        let all = d.strings(v, &at);
        if all.is_empty() && matches!(v.kind, Kind::Array(_)) {
            d.error(v.off, &at, "no servers");
        }
        for (i, (soff, s)) in all.into_iter().enumerate() {
            if !host_port(&s) {
                d.error(
                    soff,
                    &join_index(&at, i),
                    format!("{s:?} is not a host and port"),
                );
            }
            c.servers.push(s);
        }
    }
    let cid_at = o.peek("client_id").map_or(o.off, |v| v.off);
    c.client_id = text(d, o, "client_id");
    if !valid_mqtt_string(&c.client_id) {
        d.error(
            cid_at,
            &o.at("client_id"),
            "a client ID of more than 65535 bytes or with a null character",
        );
    }
    if let Some((v, at)) = text_at(d, o, "version") {
        match v.as_str() {
            "3.1.1" => c.v311 = true,
            "" | "5" => {}
            _ => d.error(
                at,
                &o.at("version"),
                format!("{v:?} is not one of 3.1.1, 5"),
            ),
        }
    }
    c.username = text(d, o, "username");
    let pw_at = o.peek("password_env").map_or(o.off, |v| v.off);
    c.password_env = text(d, o, "password_env");
    if !c.password_env.is_empty() {
        if !env_name(&c.password_env) {
            d.error(
                pw_at,
                &o.at("password_env"),
                format!("{:?} is not an environment variable's name", c.password_env),
            );
        } else if c.username.is_empty() && c.v311 {
            d.error(
                pw_at,
                &o.at("password_env"),
                "MQTT 3.1.1 sends a password only with a username",
            );
        }
    }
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
    c.timeout = duration(d, o, "timeout");
    let ka_at = o.peek("keep_alive").map_or(o.off, |v| v.off);
    c.keep_alive = duration(d, o, "keep_alive");
    if c.keep_alive > Duration::from_secs(65535) {
        d.error(
            ka_at,
            &o.at("keep_alive"),
            format!("{:?} is past 65535s", c.keep_alive),
        );
    }
    c.max_packet_size = count(
        d,
        o,
        "max_packet_size",
        i64::try_from(MQTT_MAX_VARINT).unwrap_or(i64::MAX),
    );
    c.will = will(d, o, c.v311);
    if let Some((m, at)) = text_at(d, o, "auth_method") {
        if !m.is_empty() {
            if !MQTT_AUTH_METHODS.contains(&m.as_str()) {
                d.error(
                    at,
                    &o.at("auth_method"),
                    format!("{m:?} is not one of {}", MQTT_AUTH_METHODS.join(", ")),
                );
            } else if c.v311 {
                d.error(
                    at,
                    &o.at("auth_method"),
                    "enhanced authentication needs version 5",
                );
            } else if c.username.is_empty() || c.password_env.is_empty() {
                d.error(
                    at,
                    &o.at("auth_method"),
                    format!("{m} needs a username and password_env"),
                );
            }
        }
        c.auth_method = m;
    }
    c
}

/// The source `mqtt`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> MqttSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return MqttSource::default();
    };
    let has_id = o.has("client_id");
    let mut s = MqttSource {
        conn: conn(d, &mut o),
        ..MqttSource::default()
    };
    if s.conn.client_id.is_empty() {
        d.error(
            o.off,
            &o.at("client_id"),
            if has_id {
                "no client ID: it names the session"
            } else {
                "client_id is required"
            },
        );
    }
    if let Some(v) = o.require(d, "topics") {
        let at = o.at("topics");
        let all = d.strings(v, &at);
        if all.is_empty() && matches!(v.kind, Kind::Array(_)) {
            d.error(v.off, &at, "no topics");
        }
        for (i, (toff, t)) in all.into_iter().enumerate() {
            if mqtt_topic_filter_error(&t).is_some() || s.topics.contains(&t) {
                d.error(
                    toff,
                    &join_index(&at, i),
                    format!("{t:?} is not a topic filter, or named twice"),
                );
            } else {
                s.topics.push(t);
            }
        }
    }
    s.qos = qos(d, &mut o);
    s.session_expiry = duration(d, &mut o, "session_expiry");
    s.receive_maximum = count(d, &mut o, "receive_maximum", 65535);
    s.codec = codec::member(d, &mut o);
    s.namespace = text(d, &mut o, "namespace");
    s.idle = duration(d, &mut o, "idle");
    o.finish(d, SYNC_MQTT_SOURCE_FIELDS, &[]);
    s
}

/// The sink `mqtt`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> MqttSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return MqttSink::default();
    };
    let mut s = MqttSink {
        conn: conn(d, &mut o),
        ..MqttSink::default()
    };
    if let Some((t, at)) = text_at(d, &mut o, "topic") {
        if !t.is_empty() {
            let rest = t.replace("{namespace}", "").replace("{key}", "");
            if rest.contains(['{', '}', '+', '#'])
                || (rest == t && mqtt_topic_name_error(&t).is_some())
            {
                d.error(
                    at,
                    &o.at("topic"),
                    format!("{t:?} is not a topic name, or text with {{namespace}} and {{key}}"),
                );
            }
        }
        s.topic = t;
    }
    s.qos = qos(d, &mut o);
    s.retain = boolean(d, &mut o, "retain");
    s.codec = codec::member(d, &mut o);
    let off_of = |o: &Obj<'_>, k: &str| o.peek(k).map_or(o.off, |n| n.off);
    let (eoff, coff, uoff) = (
        off_of(&o, "message_expiry"),
        off_of(&o, "content_type"),
        off_of(&o, "user_properties"),
    );
    s.message_expiry = duration(d, &mut o, "message_expiry");
    s.content_type = text(d, &mut o, "content_type");
    s.user_properties = string_map(d, &mut o, "user_properties");
    if s.conn.v311 {
        need_v5(
            d,
            &o,
            &[
                ("message_expiry", !s.message_expiry.is_zero(), eoff),
                ("content_type", !s.content_type.is_empty(), coff),
                ("user_properties", !s.user_properties.is_empty(), uoff),
            ],
        );
    }
    s.max_inflight = count(d, &mut o, "max_inflight", 65535);
    o.finish(d, SYNC_MQTT_SINK_FIELDS, &[]);
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// fit's `TestTopics`, the names and filters.
    #[test]
    fn topics() {
        let long = "a".repeat(65536);
        for (name, ok) in [
            ("a", true),
            ("a/b/", true),
            ("/", true),
            ("$SYS/x", true),
            ("", false),
            ("a+", false),
            ("a/#", false),
            ("a\0", false),
            (long.as_str(), false),
        ] {
            assert_eq!(mqtt_topic_name_error(name).is_none(), ok, "{name:?}");
        }
        for (f, ok) in [
            ("a", true),
            ("#", true),
            ("+", true),
            ("a/+/b", true),
            ("a/#", true),
            ("+/+", true),
            ("$share/g/a/#", true),
            ("", false),
            ("a/#/b", false),
            ("a+", false),
            ("a/b#", false),
            ("$share/g", false),
            ("$share//a", false),
            ("$share/g+/a", false),
            ("$share/g/", false),
        ] {
            assert_eq!(mqtt_topic_filter_error(f).is_none(), ok, "{f:?}");
        }
    }
}
