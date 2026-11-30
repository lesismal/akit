//! MQTT's packets (fit's `packet.go`): the control packets' types, version 5's properties, the
//! encoding of both, and the errors a server's answers make.

use std::fmt;

use akit_config::sync::valid_mqtt_string;

pub(crate) const TYPE_CONNECT: u8 = 1;
pub(crate) const TYPE_CONNACK: u8 = 2;
pub(crate) const TYPE_PUBLISH: u8 = 3;
pub(crate) const TYPE_PUBACK: u8 = 4;
pub(crate) const TYPE_PUBREC: u8 = 5;
pub(crate) const TYPE_PUBREL: u8 = 6;
pub(crate) const TYPE_PUBCOMP: u8 = 7;
pub(crate) const TYPE_SUBSCRIBE: u8 = 8;
pub(crate) const TYPE_SUBACK: u8 = 9;
pub(crate) const TYPE_UNSUBSCRIBE: u8 = 10;
pub(crate) const TYPE_UNSUBACK: u8 = 11;
pub(crate) const TYPE_PINGREQ: u8 = 12;
pub(crate) const TYPE_PINGRESP: u8 = 13;
pub(crate) const TYPE_DISCONNECT: u8 = 14;
pub(crate) const TYPE_AUTH: u8 = 15;

const TYPE_NAMES: [&str; 16] = [
    "",
    "CONNECT",
    "CONNACK",
    "PUBLISH",
    "PUBACK",
    "PUBREC",
    "PUBREL",
    "PUBCOMP",
    "SUBSCRIBE",
    "SUBACK",
    "UNSUBSCRIBE",
    "UNSUBACK",
    "PINGREQ",
    "PINGRESP",
    "DISCONNECT",
    "AUTH",
];

/// A packet type's name, of its type or its first byte's high four bits.
pub(crate) fn type_name(typ: u8) -> &'static str {
    TYPE_NAMES
        .get(usize::from(typ & 0x0F))
        .copied()
        .unwrap_or("")
}

pub(crate) const PROP_PAYLOAD_FORMAT: u8 = 0x01;
pub(crate) const PROP_MESSAGE_EXPIRY: u8 = 0x02;
pub(crate) const PROP_CONTENT_TYPE: u8 = 0x03;
pub(crate) const PROP_RESPONSE_TOPIC: u8 = 0x08;
pub(crate) const PROP_CORRELATION_DATA: u8 = 0x09;
pub(crate) const PROP_SUBSCRIPTION_ID: u8 = 0x0B;
pub(crate) const PROP_SESSION_EXPIRY: u8 = 0x11;
pub(crate) const PROP_ASSIGNED_CLIENT_ID: u8 = 0x12;
pub(crate) const PROP_SERVER_KEEP_ALIVE: u8 = 0x13;
pub(crate) const PROP_AUTH_METHOD: u8 = 0x15;
pub(crate) const PROP_AUTH_DATA: u8 = 0x16;
pub(crate) const PROP_REQUEST_PROBLEM_INFO: u8 = 0x17;
pub(crate) const PROP_WILL_DELAY: u8 = 0x18;
pub(crate) const PROP_REQUEST_RESP_INFO: u8 = 0x19;
pub(crate) const PROP_RESPONSE_INFO: u8 = 0x1A;
pub(crate) const PROP_SERVER_REFERENCE: u8 = 0x1C;
pub(crate) const PROP_REASON_STRING: u8 = 0x1F;
pub(crate) const PROP_RECEIVE_MAXIMUM: u8 = 0x21;
pub(crate) const PROP_TOPIC_ALIAS_MAXIMUM: u8 = 0x22;
pub(crate) const PROP_TOPIC_ALIAS: u8 = 0x23;
pub(crate) const PROP_MAXIMUM_QOS: u8 = 0x24;
pub(crate) const PROP_RETAIN_AVAILABLE: u8 = 0x25;
pub(crate) const PROP_USER_PROPERTY: u8 = 0x26;
pub(crate) const PROP_MAXIMUM_PACKET_SIZE: u8 = 0x27;
pub(crate) const PROP_WILDCARD_AVAILABLE: u8 = 0x28;
pub(crate) const PROP_SUB_ID_AVAILABLE: u8 = 0x29;
pub(crate) const PROP_SHARED_AVAILABLE: u8 = 0x2A;

/// The most a packet's remaining length can say: four bytes of variable byte integer.
pub const MAX_REMAINING: usize = 268_435_455;

/// The largest subscription identifier: a variable byte integer's most.
pub const MAX_SUBSCRIPTION_ID: u32 = 268_435_455;

/// An MQTT 5 user property: a name and a value, which may come more than once.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserProperty {
    /// The name.
    pub key: String,
    /// The value.
    pub value: String,
}

impl UserProperty {
    /// The property `key`, `value`.
    #[must_use]
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> UserProperty {
        UserProperty {
            key: key.into(),
            value: value.into(),
        }
    }
}

/// The MQTT 5 properties of a packet this client keeps.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Props {
    pub(crate) payload_utf8: bool,
    pub(crate) expiry: Option<u32>,
    pub(crate) content_type: String,
    pub(crate) response_topic: String,
    pub(crate) correlation: Option<Vec<u8>>,
    pub(crate) sub_ids: Vec<u32>,
    pub(crate) session_expiry: u32,
    pub(crate) assigned_id: String,
    pub(crate) server_keep_alive: Option<u16>,
    pub(crate) reason: String,
    pub(crate) receive_max: u16,
    pub(crate) alias_max: u16,
    pub(crate) alias: u16,
    pub(crate) max_qos: Option<u8>,
    pub(crate) retain_available: Option<u8>,
    pub(crate) sub_ids_available: Option<u8>,
    pub(crate) max_packet: u32,
    pub(crate) user: Vec<UserProperty>,
    pub(crate) auth_method: String,
    pub(crate) auth_data: Option<Vec<u8>>,
    pub(crate) will_delay: u32,
}

/// Appends `n` as a variable byte integer.
pub(crate) fn append_varint(b: &mut Vec<u8>, n: usize) {
    let mut n = n;
    loop {
        let mut c = u8::try_from(n & 0x7F).unwrap_or(0);
        n >>= 7;
        if n > 0 {
            c |= 0x80;
        }
        b.push(c);
        if n == 0 {
            return;
        }
    }
}

pub(crate) fn append_u16(b: &mut Vec<u8>, n: u16) {
    b.extend_from_slice(&n.to_be_bytes());
}

pub(crate) fn append_u32(b: &mut Vec<u8>, n: u32) {
    b.extend_from_slice(&n.to_be_bytes());
}

/// A string or binary's length, as its two bytes: what is past 65535 bytes is cut short of
/// nothing, its check being the caller's.
fn len16(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

pub(crate) fn append_string(b: &mut Vec<u8>, s: &str) {
    append_binary(b, s.as_bytes());
}

pub(crate) fn append_binary(b: &mut Vec<u8>, d: &[u8]) {
    let n = len16(d.len());
    append_u16(b, n);
    b.extend_from_slice(d.get(..usize::from(n)).unwrap_or(d));
}

/// A packet of a first byte and its body: the fixed header's remaining length goes between
/// them.
pub(crate) fn packet(first: u8, body: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(body.len().saturating_add(5));
    b.push(first);
    append_varint(&mut b, body.len());
    b.extend_from_slice(body);
    b
}

/// A packet's properties, written with their length before them.
#[derive(Debug, Default)]
pub(crate) struct PropsWriter {
    pub(crate) b: Vec<u8>,
}

impl PropsWriter {
    pub(crate) fn byte(&mut self, id: u8, v: u8) {
        self.b.push(id);
        self.b.push(v);
    }

    pub(crate) fn u16(&mut self, id: u8, v: u16) {
        self.b.push(id);
        append_u16(&mut self.b, v);
    }

    pub(crate) fn u32(&mut self, id: u8, v: u32) {
        self.b.push(id);
        append_u32(&mut self.b, v);
    }

    pub(crate) fn str(&mut self, id: u8, v: &str) {
        self.b.push(id);
        append_string(&mut self.b, v);
    }

    pub(crate) fn bin(&mut self, id: u8, v: &[u8]) {
        self.b.push(id);
        append_binary(&mut self.b, v);
    }

    pub(crate) fn varint(&mut self, id: u8, v: usize) {
        self.b.push(id);
        append_varint(&mut self.b, v);
    }

    pub(crate) fn user(&mut self, ups: &[UserProperty]) {
        for u in ups {
            self.b.push(PROP_USER_PROPERTY);
            append_string(&mut self.b, &u.key);
            append_string(&mut self.b, &u.value);
        }
    }

    /// Appends the properties' length and the properties to `b`.
    pub(crate) fn append_to(&self, b: &mut Vec<u8>) {
        append_varint(b, self.b.len());
        b.extend_from_slice(&self.b);
    }
}

/// Reads a packet's body; the first thing out of bounds or out of the protocol marks it
/// malformed, and what is read after is nothing.
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    b: &'a [u8],
    off: usize,
    pub(crate) bad: bool,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(b: &'a [u8]) -> Reader<'a> {
        Reader {
            b,
            off: 0,
            bad: false,
        }
    }

    pub(crate) fn left(&self) -> usize {
        self.b.len().saturating_sub(self.off)
    }

    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.bad || n > self.left() {
            self.bad = true;
            return None;
        }
        let end = self.off.saturating_add(n);
        let v = self.b.get(self.off..end);
        self.off = end;
        v
    }

    pub(crate) fn rest(&mut self) -> &'a [u8] {
        let n = self.left();
        self.take(n).unwrap_or_default()
    }

    pub(crate) fn byte(&mut self) -> u8 {
        self.take(1).and_then(|v| v.first().copied()).unwrap_or(0)
    }

    pub(crate) fn u16(&mut self) -> u16 {
        self.take(2)
            .and_then(|v| v.try_into().ok())
            .map_or(0, u16::from_be_bytes)
    }

    pub(crate) fn u32(&mut self) -> u32 {
        self.take(4)
            .and_then(|v| v.try_into().ok())
            .map_or(0, u32::from_be_bytes)
    }

    pub(crate) fn varint(&mut self) -> usize {
        let mut n = 0usize;
        let mut shift = 0u32;
        for _ in 0..4 {
            let c = self.byte();
            if self.bad {
                return 0;
            }
            n |= usize::from(c & 0x7F) << shift;
            if c & 0x80 == 0 {
                return n;
            }
            shift = shift.saturating_add(7);
        }
        self.bad = true;
        0
    }

    pub(crate) fn binary(&mut self) -> Option<Vec<u8>> {
        let n = self.u16();
        if self.bad {
            return None;
        }
        self.take(usize::from(n)).map(<[u8]>::to_vec)
    }

    /// A UTF-8 string, which may not hold a null character.
    pub(crate) fn string(&mut self) -> String {
        let b = self.binary().unwrap_or_default();
        match String::from_utf8(b) {
            Ok(s) if valid_mqtt_string(&s) => s,
            _ => {
                self.bad = true;
                String::new()
            }
        }
    }

    /// The properties of an MQTT 5 packet.
    pub(crate) fn props(&mut self) -> Props {
        let mut p = Props::default();
        let n = self.varint();
        if self.bad || n > self.left() {
            self.bad = true;
            return p;
        }
        let end = self.off.saturating_add(n);
        while !self.bad && self.off < end {
            let id = self.byte();
            match id {
                PROP_PAYLOAD_FORMAT => p.payload_utf8 = self.byte() == 1,
                PROP_MESSAGE_EXPIRY => p.expiry = Some(self.u32()),
                PROP_CONTENT_TYPE => p.content_type = self.string(),
                PROP_RESPONSE_TOPIC => p.response_topic = self.string(),
                PROP_CORRELATION_DATA => p.correlation = self.binary(),
                PROP_SUBSCRIPTION_ID => {
                    let v = self.varint();
                    p.sub_ids.push(u32::try_from(v).unwrap_or(u32::MAX));
                }
                PROP_SESSION_EXPIRY => p.session_expiry = self.u32(),
                PROP_ASSIGNED_CLIENT_ID => p.assigned_id = self.string(),
                PROP_SERVER_KEEP_ALIVE => p.server_keep_alive = Some(self.u16()),
                PROP_REASON_STRING => p.reason = self.string(),
                PROP_RECEIVE_MAXIMUM => p.receive_max = self.u16(),
                PROP_TOPIC_ALIAS_MAXIMUM => p.alias_max = self.u16(),
                PROP_TOPIC_ALIAS => p.alias = self.u16(),
                PROP_MAXIMUM_QOS => p.max_qos = Some(self.byte()),
                PROP_RETAIN_AVAILABLE => p.retain_available = Some(self.byte()),
                PROP_MAXIMUM_PACKET_SIZE => p.max_packet = self.u32(),
                PROP_USER_PROPERTY => {
                    let k = self.string();
                    let v = self.string();
                    p.user.push(UserProperty { key: k, value: v });
                }
                PROP_AUTH_METHOD => p.auth_method = self.string(),
                PROP_AUTH_DATA => p.auth_data = self.binary(),
                PROP_RESPONSE_INFO | PROP_SERVER_REFERENCE => {
                    self.string();
                }
                PROP_WILL_DELAY => p.will_delay = self.u32(),
                PROP_SUB_ID_AVAILABLE => p.sub_ids_available = Some(self.byte()),
                PROP_REQUEST_PROBLEM_INFO
                | PROP_REQUEST_RESP_INFO
                | PROP_WILDCARD_AVAILABLE
                | PROP_SHARED_AVAILABLE => {
                    self.byte();
                }
                _ => self.bad = true,
            }
        }
        if self.off != end {
            self.bad = true;
        }
        p
    }
}

/// The reason codes of MQTT 5's failures, by name.
pub(crate) fn reason_name(code: u8) -> &'static str {
    match code {
        0x04 => "disconnect with will message",
        0x11 => "no subscription existed",
        0x18 => "continue authentication",
        0x19 => "re-authenticate",
        0x80 => "unspecified error",
        0x81 => "malformed packet",
        0x82 => "protocol error",
        0x83 => "implementation specific error",
        0x84 => "unsupported protocol version",
        0x85 => "client identifier not valid",
        0x86 => "bad user name or password",
        0x87 => "not authorized",
        0x88 => "server unavailable",
        0x89 => "server busy",
        0x8A => "banned",
        0x8B => "server shutting down",
        0x8C => "bad authentication method",
        0x8D => "keep alive timeout",
        0x8E => "session taken over",
        0x8F => "topic filter invalid",
        0x90 => "topic name invalid",
        0x91 => "packet identifier in use",
        0x92 => "packet identifier not found",
        0x93 => "receive maximum exceeded",
        0x94 => "topic alias invalid",
        0x95 => "packet too large",
        0x96 => "message rate too high",
        0x97 => "quota exceeded",
        0x98 => "administrative action",
        0x99 => "payload format invalid",
        0x9A => "retain not supported",
        0x9B => "QoS not supported",
        0x9C => "use another server",
        0x9D => "server moved",
        0x9E => "shared subscriptions not supported",
        0x9F => "connection rate exceeded",
        0xA0 => "maximum connect time",
        0xA1 => "subscription identifiers not supported",
        0xA2 => "wildcard subscriptions not supported",
        _ => "unknown reason",
    }
}

/// MQTT 3.1.1's CONNACK return codes, by name.
fn connack_name_311(code: u8) -> &'static str {
    match code {
        1 => "unacceptable protocol version",
        2 => "identifier rejected",
        3 => "server unavailable",
        4 => "bad user name or password",
        5 => "not authorized",
        _ => "unknown return code",
    }
}

/// A reason code of 0x80 or more an MQTT 5 server answers with (fit's `ReasonError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReasonError {
    /// The packet that carried it: PUBACK, PUBREC, SUBACK, UNSUBACK, AUTH, DISCONNECT.
    pub packet: &'static str,
    /// The reason code.
    pub code: u8,
    /// The server's reason string, when it sent one.
    pub reason: String,
}

impl fmt::Display for ReasonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "mqtt: {} 0x{:02X} {}",
            self.packet,
            self.code,
            reason_name(self.code)
        )?;
        if !self.reason.is_empty() {
            write!(f, ": {}", self.reason)?;
        }
        Ok(())
    }
}

/// A CONNACK's refusal (fit's `ConnectError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError {
    /// The protocol's version, which says how `code` reads.
    pub version: u8,
    /// The return code (3.1.1) or reason code (5).
    pub code: u8,
    /// The server's reason string, in version 5.
    pub reason: String,
}

impl ConnectError {
    /// Whether the refusal is of the credentials: a bad user name or password, not authorized,
    /// or (in version 5) a bad authentication method.
    #[must_use]
    pub fn auth(&self) -> bool {
        if self.version == super::VERSION_311 {
            self.code == 4 || self.code == 5
        } else {
            matches!(self.code, 0x86 | 0x87 | 0x8C)
        }
    }
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.version == super::VERSION_311 {
            return write!(
                f,
                "mqtt: the server refused the connection: {} {}",
                self.code,
                connack_name_311(self.code)
            );
        }
        write!(
            f,
            "mqtt: the server refused the connection: 0x{:02X} {}",
            self.code,
            reason_name(self.code)
        )?;
        if !self.reason.is_empty() {
            write!(f, ": {}", self.reason)?;
        }
        Ok(())
    }
}

/// What went wrong with a connection or a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// [`Client::close`](super::Client::close) closed the connection (fit's `ErrClosed`).
    Closed,
    /// The server did not answer a ping within the keep-alive (fit's `ErrKeepAlive`).
    KeepAlive,
    /// A packet past the most bytes its receiver takes (fit's `ErrPacketTooLarge`).
    PacketTooLarge(String),
    /// The server does not take what a publish or a subscription asks (fit's
    /// `ErrNotSupported`).
    NotSupported(String),
    /// A packet that is not what MQTT says it must be (fit's `errMalformed`), and where.
    Malformed(String),
    /// A reason code of 0x80 or more.
    Reason(ReasonError),
    /// A CONNACK's refusal.
    Connect(ConnectError),
    /// A SCRAM exchange that went wrong (fit's `errSCRAM`).
    Scram(String),
    /// The call's context is done: the pipeline stops.
    Stopped,
    /// A wait for the server's answer passed its time; the connection is still up.
    Timeout(String),
    /// The connection could not be made, or was lost.
    Conn(String),
    /// Anything else: a request the client refuses, a protocol error of the server's.
    Other(String),
}

impl Error {
    pub(crate) fn other(s: impl Into<String>) -> Error {
        Error::Other(s.into())
    }

    /// Whether it is a refusal of the credentials ([`ConnectError::auth`]).
    #[must_use]
    pub fn is_auth(&self) -> bool {
        matches!(self, Error::Connect(c) if c.auth())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Closed => f.write_str("mqtt: the connection is closed"),
            Error::KeepAlive => {
                f.write_str("mqtt: the server did not answer a ping within the keep-alive")
            }
            Error::PacketTooLarge(s) => write!(
                f,
                "mqtt: a packet past the most bytes the receiver takes: {s}"
            ),
            Error::NotSupported(s) => write!(f, "mqtt: the server does not support it: {s}"),
            Error::Malformed(s) => write!(f, "mqtt: a malformed packet: {s}"),
            Error::Reason(r) => r.fmt(f),
            Error::Connect(c) => c.fmt(f),
            Error::Stopped => f.write_str("sync: the pipeline is stopping"),
            Error::Scram(s) | Error::Timeout(s) | Error::Conn(s) | Error::Other(s) => {
                f.write_str(s)
            }
        }
    }
}

impl std::error::Error for Error {}
