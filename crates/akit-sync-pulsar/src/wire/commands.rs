//! The commands (fit's `commands.go`): the `BaseCommand` types, the message IDs, what the client
//! reads of the broker's commands, and the commands it sends.

use std::cmp::Ordering;
use std::fmt;

use super::errors::Error;
use super::proto::{Pb, PbReader, WIRE_BYTES};

// The types of BaseCommand, which are also the numbers of the fields that hold each command.
pub(crate) const T_CONNECT: u32 = 2;
pub(crate) const T_CONNECTED: u32 = 3;
pub(crate) const T_SUBSCRIBE: u32 = 4;
pub(crate) const T_PRODUCER: u32 = 5;
pub(crate) const T_SEND: u32 = 6;
pub(crate) const T_SEND_RECEIPT: u32 = 7;
pub(crate) const T_SEND_ERROR: u32 = 8;
pub(crate) const T_MESSAGE: u32 = 9;
pub(crate) const T_ACK: u32 = 10;
pub(crate) const T_FLOW: u32 = 11;
pub(crate) const T_SUCCESS: u32 = 13;
pub(crate) const T_ERROR: u32 = 14;
pub(crate) const T_CLOSE_PRODUCER: u32 = 15;
pub(crate) const T_CLOSE_CONSUMER: u32 = 16;
pub(crate) const T_PRODUCER_SUCCESS: u32 = 17;
pub(crate) const T_PING: u32 = 18;
pub(crate) const T_PONG: u32 = 19;
pub(crate) const T_PARTITIONED_METADATA: u32 = 21;
pub(crate) const T_PARTITIONED_METADATA_RESPONSE: u32 = 22;
pub(crate) const T_LOOKUP: u32 = 23;
pub(crate) const T_LOOKUP_RESPONSE: u32 = 24;
pub(crate) const T_CONSUMER_STATS: u32 = 25;
pub(crate) const T_CONSUMER_STATS_RESPONSE: u32 = 26;
pub(crate) const T_REACHED_END_OF_TOPIC: u32 = 27;
pub(crate) const T_GET_LAST_MESSAGE_ID: u32 = 29;
pub(crate) const T_GET_LAST_MESSAGE_ID_RESPONSE: u32 = 30;
pub(crate) const T_AUTH_CHALLENGE: u32 = 36;
pub(crate) const T_AUTH_RESPONSE: u32 = 37;

/// The protocol's version the client speaks: v19, Pulsar 2.10's, which the brokers of 2.10 and
/// later speak too.
pub(crate) const PROTOCOL_VERSION: i64 = 19;

// The lookup responses' types.
#[cfg(test)]
pub(crate) const LOOKUP_REDIRECT: u64 = 0;
pub(crate) const LOOKUP_CONNECT: u64 = 1;
pub(crate) const LOOKUP_FAILED: u64 = 2;

/// A subscription's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubType {
    /// One consumer; a second is refused.
    #[default]
    Exclusive,
    /// One active consumer of each partition, others standing by.
    Failover,
}

impl SubType {
    fn wire(self) -> i64 {
        match self {
            SubType::Exclusive => 0,
            SubType::Failover => 2,
        }
    }
}

/// Where a new durable subscription starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InitialPosition {
    /// After the newest message.
    #[default]
    Latest,
    /// At the oldest message kept.
    Earliest,
}

/// A message's place in a topic's ledgers: its ledger and entry, the partition, and its index in
/// the entry's batch (-1 when the entry is a single message).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MessageId {
    /// The ledger.
    pub ledger: i64,
    /// The entry in the ledger.
    pub entry: i64,
    /// The partition, -1 when the broker does not say.
    pub partition: i32,
    /// The index in the entry's batch, -1 for an entry that is not a batch, or the whole of one.
    pub batch_index: i32,
    /// How many messages the entry's batch holds; 0 when it is not a batch.
    pub batch_size: i32,
}

/// What a reader starts at for a topic's first message.
pub const EARLIEST_ID: MessageId = MessageId {
    ledger: -1,
    entry: -1,
    partition: -1,
    batch_index: -1,
    batch_size: 0,
};

/// What a reader starts at for what comes after a topic's last message.
pub const LATEST_ID: MessageId = MessageId {
    ledger: i64::MAX,
    entry: i64::MAX,
    partition: -1,
    batch_index: -1,
    batch_size: 0,
};

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}:{}:{}",
            self.ledger, self.entry, self.partition, self.batch_index
        )
    }
}

fn index(i: i32) -> i64 {
    if i < 0 { i64::MAX } else { i64::from(i) }
}

impl MessageId {
    /// The ID of a whole entry: `ledger`, `entry`, no partition, batch index -1.
    #[must_use]
    pub fn entry(ledger: i64, entry: i64) -> MessageId {
        MessageId {
            ledger,
            entry,
            partition: -1,
            batch_index: -1,
            batch_size: 0,
        }
    }

    /// Orders by ledger, entry and batch index, an index of -1 (an entry that is not a batch,
    /// or the whole of one) after every other.
    #[must_use]
    pub fn compare(&self, o: &MessageId) -> Ordering {
        self.ledger
            .cmp(&o.ledger)
            .then(self.entry.cmp(&o.entry))
            .then(index(self.batch_index).cmp(&index(o.batch_index)))
    }

    pub(crate) fn pb(&self) -> Pb {
        let p = Pb::new()
            .uint(1, u64::from_ne_bytes(self.ledger.to_ne_bytes()))
            .uint(2, u64::from_ne_bytes(self.entry.to_ne_bytes()))
            .int(3, i64::from(self.partition))
            .int(4, i64::from(self.batch_index));
        if self.batch_size > 0 {
            p.int(6, i64::from(self.batch_size))
        } else {
            p
        }
    }

    pub(crate) fn decode(b: &[u8]) -> Result<MessageId, Error> {
        let mut m = MessageId {
            partition: -1,
            batch_index: -1,
            ..MessageId::default()
        };
        let mut r = PbReader::new(b);
        while let Some(f) = r.field() {
            match f {
                1 => m.ledger = r.int(),
                2 => m.entry = r.int(),
                3 => m.partition = r.int32(),
                4 => m.batch_index = r.int32(),
                6 => m.batch_size = r.int32(),
                _ => r.skip(),
            }
        }
        r.check()?;
        Ok(m)
    }
}

/// A message's property.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeyValue {
    /// Its name.
    pub key: String,
    /// Its value.
    pub value: String,
}

impl KeyValue {
    /// The property `key` of `value`.
    #[must_use]
    pub fn new(key: &str, value: &str) -> KeyValue {
        KeyValue {
            key: key.to_owned(),
            value: value.to_owned(),
        }
    }

    pub(crate) fn decode(b: &[u8]) -> Result<KeyValue, Error> {
        let mut kv = KeyValue::default();
        let mut r = PbReader::new(b);
        while let Some(f) = r.field() {
            match f {
                1 => kv.key = r.str(),
                2 => kv.value = r.str(),
                _ => r.skip(),
            }
        }
        r.check()?;
        Ok(kv)
    }
}

pub(crate) fn properties(mut p: Pb, f: u32, kvs: &[KeyValue]) -> Pb {
    for kv in kvs {
        p = p.msg(f, &Pb::new().str(1, &kv.key).str(2, &kv.value));
    }
    p
}

/// A command of type `t` in a BaseCommand.
pub(crate) fn base(t: u32, inner: &Pb) -> Vec<u8> {
    Pb::new().uint(1, u64::from(t)).msg(t, inner).0
}

/// A command the broker sent: the fields the client reads of every type, in one.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Command {
    pub(crate) typ: u32,
    pub(crate) request_id: u64,
    pub(crate) producer_id: u64,
    pub(crate) consumer_id: u64,
    pub(crate) sequence_id: u64,
    // CONNECTED, AUTH_CHALLENGE.
    pub(crate) server_version: String,
    pub(crate) max_message_size: i32,
    pub(crate) auth_method: String,
    // ERROR, SEND_ERROR and the failures of the responses.
    pub(crate) server_error: i32,
    pub(crate) message: String,
    pub(crate) failed: bool,
    // PARTITIONED_METADATA_RESPONSE.
    pub(crate) partitions: u32,
    // LOOKUP_RESPONSE.
    pub(crate) broker_url: String,
    pub(crate) broker_url_tls: String,
    pub(crate) lookup_type: u64,
    pub(crate) authoritative: bool,
    pub(crate) proxy: bool,
    // PRODUCER_SUCCESS.
    pub(crate) producer_name: String,
    pub(crate) last_sequence_id: i64,
    pub(crate) producer_ready: bool,
    // SEND_RECEIPT, MESSAGE, GET_LAST_MESSAGE_ID_RESPONSE.
    pub(crate) message_id: MessageId,
    pub(crate) redelivery: u32,
    // CONSUMER_STATS_RESPONSE.
    pub(crate) backlog: u64,
}

impl Command {
    /// Reads a BaseCommand.
    pub(crate) fn decode(b: &[u8]) -> Result<Command, Error> {
        let mut c = Command {
            last_sequence_id: -1,
            producer_ready: true,
            ..Command::default()
        };
        let mut r = PbReader::new(b);
        let mut fields: Vec<(u32, &[u8])> = Vec::new();
        while let Some(f) = r.field() {
            if f == 1 {
                c.typ = u32::try_from(r.uint()).unwrap_or(0);
            } else if r.wt == WIRE_BYTES {
                let v = r.bytes();
                fields.push((f, v));
            } else {
                r.skip();
            }
        }
        if r.check().is_err() || c.typ == 0 {
            return Err(Error::frame("a command that does not parse"));
        }
        let inner = fields
            .iter()
            .rev()
            .find(|(f, _)| *f == c.typ)
            .map_or(&[][..], |(_, v)| *v);
        let mut r = PbReader::new(inner);
        while let Some(f) = r.field() {
            c.field(&mut r, f)
                .map_err(|e| e.context(format!("pulsar: command {}", c.typ)))?;
        }
        r.check()
            .map_err(|e| e.context(format!("pulsar: command {}", c.typ)))?;
        Ok(c)
    }

    /// Reads field `f` of the command.
    fn field(&mut self, r: &mut PbReader<'_>, f: u32) -> Result<(), Error> {
        match (self.typ, f) {
            (T_CONNECTED | T_AUTH_CHALLENGE, 1) => self.server_version = r.str(),
            (T_CONNECTED, 3) => self.max_message_size = r.int32(),
            (T_AUTH_CHALLENGE, 2) => {
                let mut ar = PbReader::new(r.bytes());
                while let Some(f) = ar.field() {
                    if f == 1 {
                        self.auth_method = ar.str();
                    } else {
                        ar.skip();
                    }
                }
                ar.check()?;
            }
            (T_PARTITIONED_METADATA_RESPONSE, 1) => {
                self.partitions = u32::try_from(r.uint()).unwrap_or(u32::MAX);
            }
            (T_PARTITIONED_METADATA_RESPONSE, 2)
            | (T_LOOKUP_RESPONSE, 4)
            | (T_PRODUCER_SUCCESS | T_SUCCESS | T_ERROR | T_CONSUMER_STATS_RESPONSE, 1)
            | (T_GET_LAST_MESSAGE_ID_RESPONSE, 2) => self.request_id = r.uint(),
            (T_PARTITIONED_METADATA_RESPONSE, 3) => self.failed = r.uint() == 1,
            (T_PARTITIONED_METADATA_RESPONSE, 4)
            | (T_LOOKUP_RESPONSE, 6)
            | (T_ERROR | T_CONSUMER_STATS_RESPONSE, 2)
            | (T_SEND_ERROR, 3) => {
                self.server_error = r.int32();
                if self.typ == T_CONSUMER_STATS_RESPONSE {
                    self.failed = true;
                }
            }
            (T_PARTITIONED_METADATA_RESPONSE, 5)
            | (T_LOOKUP_RESPONSE, 7)
            | (T_ERROR | T_CONSUMER_STATS_RESPONSE, 3)
            | (T_SEND_ERROR, 4) => self.message = r.str(),
            (T_LOOKUP_RESPONSE, 1) => self.broker_url = r.str(),
            (T_LOOKUP_RESPONSE, 2) => self.broker_url_tls = r.str(),
            (T_LOOKUP_RESPONSE, 3) => {
                self.lookup_type = r.uint();
                self.failed = self.lookup_type == LOOKUP_FAILED;
            }
            (T_LOOKUP_RESPONSE, 5) => self.authoritative = r.uint() != 0,
            (T_LOOKUP_RESPONSE, 8) => self.proxy = r.uint() != 0,
            (T_PRODUCER_SUCCESS, 2) => self.producer_name = r.str(),
            (T_PRODUCER_SUCCESS, 3) => self.last_sequence_id = r.int(),
            (T_PRODUCER_SUCCESS, 6) => self.producer_ready = r.uint() != 0,
            (T_SEND_RECEIPT | T_SEND_ERROR | T_CLOSE_PRODUCER, 1) => self.producer_id = r.uint(),
            (T_SEND_RECEIPT | T_SEND_ERROR, 2) => self.sequence_id = r.uint(),
            (T_SEND_RECEIPT, 3) | (T_MESSAGE, 2) | (T_GET_LAST_MESSAGE_ID_RESPONSE, 1) => {
                self.message_id = MessageId::decode(r.bytes())?;
            }
            (T_MESSAGE | T_CLOSE_CONSUMER | T_REACHED_END_OF_TOPIC, 1) => {
                self.consumer_id = r.uint();
            }
            (T_MESSAGE, 3) => self.redelivery = u32::try_from(r.uint()).unwrap_or(u32::MAX),
            (T_CONSUMER_STATS_RESPONSE, 15) => self.backlog = r.uint(),
            _ => r.skip(),
        }
        Ok(())
    }
}

// The commands the client sends.

pub(crate) fn connect_cmd(client_version: &str, token: &str, proxy_to: &str) -> Vec<u8> {
    let mut p = Pb::new().str(1, client_version);
    if !token.is_empty() {
        p = p.bytes(3, token.as_bytes()).str(5, "token");
    }
    p = p.int(4, PROTOCOL_VERSION);
    if !proxy_to.is_empty() {
        p = p.str(6, proxy_to);
    }
    // feature_flags: supports_auth_refresh.
    p = p.msg(10, &Pb::new().bool(1, true));
    base(T_CONNECT, &p)
}

pub(crate) fn auth_response_cmd(client_version: &str, method: &str, token: &str) -> Vec<u8> {
    base(
        T_AUTH_RESPONSE,
        &Pb::new()
            .str(1, client_version)
            .msg(2, &Pb::new().str(1, method).bytes(2, token.as_bytes()))
            .int(3, PROTOCOL_VERSION),
    )
}

pub(crate) fn partitioned_metadata_cmd(topic: &str, req: u64) -> Vec<u8> {
    base(
        T_PARTITIONED_METADATA,
        &Pb::new().str(1, topic).uint(2, req),
    )
}

pub(crate) fn lookup_cmd(topic: &str, req: u64, authoritative: bool) -> Vec<u8> {
    base(
        T_LOOKUP,
        &Pb::new().str(1, topic).uint(2, req).bool(3, authoritative),
    )
}

pub(crate) fn producer_cmd(topic: &str, id: u64, req: u64, name: &str) -> Vec<u8> {
    let mut p = Pb::new().str(1, topic).uint(2, id).uint(3, req);
    if !name.is_empty() {
        // user_provided_producer_name.
        p = p.str(4, name).bool(9, true);
    }
    base(T_PRODUCER, &p)
}

pub(crate) fn send_cmd(producer: u64, seq: u64, n: usize, highest: u64) -> Vec<u8> {
    base(
        T_SEND,
        &Pb::new()
            .uint(1, producer)
            .uint(2, seq)
            .uint(3, u64::try_from(n).unwrap_or(u64::MAX))
            .uint(6, highest),
    )
}

/// What a SUBSCRIBE says.
#[derive(Debug, Clone, Default)]
pub(crate) struct SubscribeCmd<'a> {
    pub(crate) topic: &'a str,
    pub(crate) subscription: &'a str,
    pub(crate) consumer_name: &'a str,
    pub(crate) sub_type: SubType,
    pub(crate) consumer: u64,
    pub(crate) req: u64,
    pub(crate) durable: bool,
    pub(crate) start: Option<MessageId>,
    pub(crate) initial: InitialPosition,
}

pub(crate) fn subscribe_cmd(o: &SubscribeCmd<'_>) -> Vec<u8> {
    let mut p = Pb::new()
        .str(1, o.topic)
        .str(2, o.subscription)
        .int(3, o.sub_type.wire())
        .uint(4, o.consumer)
        .uint(5, o.req);
    if !o.consumer_name.is_empty() {
        p = p.str(6, o.consumer_name);
    }
    p = p.bool(8, o.durable);
    if let Some(s) = &o.start {
        p = p.msg(9, &s.pb());
    }
    let initial = match o.initial {
        InitialPosition::Latest => 0,
        InitialPosition::Earliest => 1,
    };
    base(T_SUBSCRIBE, &p.int(13, initial))
}

pub(crate) fn flow_cmd(consumer: u64, permits: usize) -> Vec<u8> {
    base(
        T_FLOW,
        &Pb::new()
            .uint(1, consumer)
            .uint(2, u64::try_from(permits).unwrap_or(u64::from(u32::MAX))),
    )
}

/// A cumulative acknowledgement (`ack_type` 1) of `id`.
pub(crate) fn ack_cmd(consumer: u64, id: &MessageId) -> Vec<u8> {
    base(
        T_ACK,
        &Pb::new().uint(1, consumer).uint(2, 1).msg(3, &id.pb()),
    )
}

pub(crate) fn close_producer_cmd(id: u64, req: u64) -> Vec<u8> {
    base(T_CLOSE_PRODUCER, &Pb::new().uint(1, id).uint(2, req))
}

pub(crate) fn close_consumer_cmd(id: u64, req: u64) -> Vec<u8> {
    base(T_CLOSE_CONSUMER, &Pb::new().uint(1, id).uint(2, req))
}

pub(crate) fn get_last_message_id_cmd(consumer: u64, req: u64) -> Vec<u8> {
    base(
        T_GET_LAST_MESSAGE_ID,
        &Pb::new().uint(1, consumer).uint(2, req),
    )
}

pub(crate) fn consumer_stats_cmd(consumer: u64, req: u64) -> Vec<u8> {
    base(T_CONSUMER_STATS, &Pb::new().uint(1, req).uint(4, consumer))
}

pub(crate) fn ping_cmd() -> Vec<u8> {
    base(T_PING, &Pb::new())
}

pub(crate) fn pong_cmd() -> Vec<u8> {
    base(T_PONG, &Pb::new())
}
