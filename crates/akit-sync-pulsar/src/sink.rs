//! The sink `pulsar` (fit's `syncpulsar.Sink`): each record a message of the topic its namespace
//! names (or `topic`'s template), its key the record's key (a string as it is, bytes in base64,
//! any other key as plain JSON), which the Java client's default router (the key's Java string
//! hash) places in a partition, so that a key's messages stay in order; its value what the codec
//! makes of it (`raw` when none is named), and a delete a message with a null value. A batch's
//! messages for a partition go out as Pulsar batches, compressed (`lz4`), from a producer of
//! `producer_name`, whose sequence IDs carry on from the broker's, for its deduplication.
//!
//! Each message carries the property `fit-id`, made from the record's origin (a Kafka offset, a
//! Pulsar message ID, a CDC transaction and place) or, without one, its position
//! ([`akit_sync::record_ids`]); with `dedup read_back` the sink reads back the last messages it
//! stored of each partition when it makes its producer, and drops the records of a batch written
//! again that are stored already, so that a batch sent twice after a crash is stored once.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use akit_config::sync::{PulsarSink as Conf, pulsar_full_topic};
use akit_sync::{Codec, Ctx, JsonCodec, Op, Record, Sink, Value, WriteError, record_ids};

use crate::source::reader_name;
use crate::wire::{
    Compression, KeyValue, Kind, LATEST_ID, MessageId, ProducerMessage, SubscribeOptions,
    key_string,
};
use crate::{Api, Dialer, Holder, ProducerApi, partition_name, test_topics};

/// The property holding a message's ID.
pub const ID_PROPERTY: &str = "fit-id";
/// How long the sink trusts a topic's partition count.
const PARTITIONS_TTL: Duration = Duration::from_secs(60);
/// How many IDs of the messages stored the sink keeps of each partition, to drop them when they
/// come again.
pub(crate) const STORED_WINDOW: usize = 100_000;
/// How many of a partition's last entries the sink reads back.
const READ_BACK_ENTRIES: i64 = 64;
/// The read-back reader's receive queue.
const READ_BACK_QUEUE: usize = 1000;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A partition's producer, and the IDs of what it stored.
pub(crate) struct SinkProducer {
    p: Box<dyn ProducerApi>,
    pub(crate) stored: HashSet<String>,
    order: VecDeque<String>,
}

impl SinkProducer {
    pub(crate) fn store(&mut self, id: &str) {
        if !self.stored.insert(id.to_owned()) {
            return;
        }
        self.order.push_back(id.to_owned());
        if self.order.len() > STORED_WINDOW {
            if let Some(old) = self.order.pop_front() {
                self.stored.remove(&old);
            }
        }
    }
}

#[derive(Default)]
struct State {
    parts: HashMap<String, (u32, Instant)>,
    producers: HashMap<String, SinkProducer>,
    sticky: u32,
}

/// The sink `pulsar`.
pub struct PulsarSink {
    conf: Conf,
    pub(crate) compression: Compression,
    codec: Arc<dyn Codec>,
    cl: Holder,
    st: Mutex<State>,
}

impl std::fmt::Debug for PulsarSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PulsarSink")
            .field("topic", &self.conf.topic)
            .finish_non_exhaustive()
    }
}

/// Java's `String.hashCode` of `s`, the Java client's default hashing of a key for its
/// partition, made positive.
#[must_use]
pub fn java_string_hash(s: &str) -> i32 {
    let mut h: i32 = 0;
    for c in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(i32::from(c));
    }
    h & 0x7fff_ffff
}

/// A record made into a message, and where it goes.
struct Msg {
    index: usize,
    id: String,
    part: String,
    msg: ProducerMessage,
    size: usize,
}

/// A failure of a write: the first record not written, why, and whether trying again cannot
/// cure it.
#[derive(Default)]
struct Failed(Option<(usize, String, bool)>);

impl Failed {
    fn at(&mut self, index: usize, e: String, permanent: bool) {
        if self.0.as_ref().is_none_or(|(i, _, _)| index < *i) {
            self.0 = Some((index, e, permanent));
        }
    }

    fn result(self) -> Result<(), WriteError> {
        match self.0 {
            None => Ok(()),
            Some((i, e, perm)) => {
                let we = if i == 0 {
                    WriteError::whole(e)
                } else {
                    WriteError::at(i, e)
                };
                Err(if perm { we.permanent() } else { we })
            }
        }
    }
}

impl PulsarSink {
    pub(crate) fn new(
        conf: Conf,
        dial: Dialer,
        codec: Arc<dyn Codec>,
    ) -> Result<PulsarSink, String> {
        let compression = match conf.compression.as_str() {
            "" => Compression::Lz4,
            c => Compression::parse(c)?,
        };
        Ok(PulsarSink {
            conf,
            compression,
            codec,
            cl: Holder::new(dial),
            st: Mutex::new(State::default()),
        })
    }

    /// Connects, on a client of its own, and reads the topic's partitions when it is fixed.
    ///
    /// # Errors
    ///
    /// No broker answering, or the topic's partitions not read.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let t = &self.conf.topic;
        let topics = if !t.is_empty() && !t.contains("{namespace}") {
            vec![pulsar_full_topic(t)?]
        } else {
            Vec::new()
        };
        test_topics(&self.cl.dial, ctx, &topics)
    }

    /// A record's key as a message's: strings, bytes, decimals and JSON as they are, null as
    /// none, anything else as plain JSON.
    fn key_of(r: &Record) -> Result<Option<Vec<u8>>, String> {
        Ok(match &r.key {
            Value::Null => None,
            Value::String(s) | Value::Decimal(s) | Value::Json(s) => Some(s.as_bytes().to_vec()),
            Value::Bytes(b) => Some(b.clone()),
            k => {
                let mut row = Record::default();
                row.after = k.clone();
                let mut b = Vec::new();
                JsonCodec::new(akit_config::sync::JsonForm::Plain)
                    .encode(&mut b, &[Arc::new(row)])?;
                if b.last() == Some(&b'\n') {
                    b.pop();
                }
                Some(b)
            }
        })
    }

    /// `topic`'s partition count, 0 when it is not partitioned.
    fn partitions(
        &self,
        st: &mut State,
        ctx: &Ctx,
        c: &dyn Api,
        topic: &str,
    ) -> Result<u32, String> {
        if let Some((n, at)) = st.parts.get(topic) {
            if at.elapsed() < PARTITIONS_TTL {
                return Ok(*n);
            }
        }
        let n = c
            .partitioned_metadata(ctx, topic)
            .map_err(|e| format!("pulsar: the partitions of {topic}: {e}"))?;
        st.parts.insert(topic.to_owned(), (n, Instant::now()));
        Ok(n)
    }

    /// `r` made a message, its partition found.
    fn message(
        &self,
        st: &mut State,
        ctx: &Ctx,
        c: &dyn Api,
        r: &Arc<Record>,
    ) -> Result<Msg, WriteError> {
        let name = if self.conf.topic.is_empty() {
            r.namespace.clone()
        } else {
            self.conf.topic.replace("{namespace}", &r.namespace)
        };
        let topic = pulsar_full_topic(&name).map_err(|e| WriteError::whole(e).permanent())?;
        let key = Self::key_of(r).map_err(|e| WriteError::whole(e).permanent())?;
        let mut pm = ProducerMessage {
            key,
            event_time: r.commit_time.map_or(0, |t| {
                u64::try_from(
                    t.secs
                        .saturating_mul(1000)
                        .saturating_add(i64::from(t.nanos / 1_000_000)),
                )
                .unwrap_or(0)
            }),
            ..ProducerMessage::default()
        };
        if r.op == Some(Op::Delete) && pm.key.is_some() && !self.conf.deletes_encode {
            pm.null = true;
        } else {
            let mut v = Vec::new();
            self.codec
                .encode(&mut v, std::slice::from_ref(r))
                .map_err(|e| WriteError::whole(format!("pulsar: the codec: {e}")).permanent())?;
            if v.last() == Some(&b'\n') {
                v.pop();
            }
            pm.payload = v;
        }
        let n = self
            .partitions(st, ctx, c, &topic)
            .map_err(WriteError::whole)?;
        let mut p = 0;
        if n > 0 {
            p = match &pm.key {
                Some(k) => u32::try_from(java_string_hash(&key_string(k).0))
                    .unwrap_or(0)
                    .checked_rem(n)
                    .unwrap_or(0),
                None => st.sticky.checked_rem(n).unwrap_or(0),
            };
        }
        let size = pm
            .key
            .as_ref()
            .map_or(0, Vec::len)
            .saturating_add(pm.payload.len())
            .saturating_add(64);
        Ok(Msg {
            index: 0,
            id: String::new(),
            part: partition_name(&topic, n, p),
            msg: pm,
            size,
        })
    }

    /// `part`'s producer, made, and what it stored read back, when there is none.
    fn producer<'a>(
        &self,
        st: &'a mut State,
        ctx: &Ctx,
        c: &dyn Api,
        part: &str,
    ) -> Result<&'a mut SinkProducer, String> {
        if !st.producers.contains_key(part) {
            let p = c
                .create_producer(ctx, part, self.conf.producer_name(), self.compression)
                .map_err(|e| format!("pulsar: the producer of {part}: {e}"))?;
            let mut sp = SinkProducer {
                p,
                stored: HashSet::new(),
                order: VecDeque::new(),
            };
            if !self.conf.dedup_off {
                if let Err(e) = self.read_back(ctx, c, part, &mut sp) {
                    sp.p.close(ctx);
                    return Err(format!(
                        "pulsar: reading back the last message of {part}: {e}"
                    ));
                }
            }
            st.producers.insert(part.to_owned(), sp);
        }
        st.producers
            .get_mut(part)
            .ok_or_else(|| format!("pulsar: the producer of {part}: gone"))
    }

    /// Reads the last entries of `part`, up to [`READ_BACK_ENTRIES`] of its last ledger, and
    /// keeps the IDs of the messages in them the producer's name sent: a sink batch written
    /// again finds there what it stored before, unless it took more Pulsar batches of the
    /// partition than that.
    fn read_back(
        &self,
        ctx: &Ctx,
        c: &dyn Api,
        part: &str,
        sp: &mut SinkProducer,
    ) -> Result<(), String> {
        let cs = c
            .subscribe(
                ctx,
                part,
                &SubscribeOptions {
                    subscription: reader_name("akit-read-back-"),
                    start: Some(LATEST_ID),
                    receiver_queue: 1,
                    ..SubscribeOptions::default()
                },
            )
            .map_err(|e| e.to_string())?;
        let last = cs.last_message_id(ctx);
        cs.close(ctx);
        let last = last.map_err(|e| e.to_string())?;
        if last.entry < 0 {
            return Ok(());
        }
        let before = MessageId::entry(
            last.ledger,
            last.entry.saturating_sub(READ_BACK_ENTRIES).max(-1),
        );
        let cs = c
            .subscribe(
                ctx,
                part,
                &SubscribeOptions {
                    subscription: reader_name("akit-read-back-"),
                    start: Some(before),
                    receiver_queue: READ_BACK_QUEUE,
                    ..SubscribeOptions::default()
                },
            )
            .map_err(|e| e.to_string())?;
        let deadline = Instant::now()
            .checked_add(self.conf.conn.timeout())
            .unwrap_or_else(Instant::now);
        let end = MessageId::entry(last.ledger, last.entry);
        let res = (|| {
            loop {
                let m = cs.receive(ctx, Some(deadline)).map_err(|e| e.to_string())?;
                let entry = MessageId::entry(m.id.ledger, m.id.entry);
                let cmp = entry.compare(&end);
                if cmp == std::cmp::Ordering::Greater {
                    return Ok(());
                }
                if m.producer_name == sp.p.name() {
                    for kv in &m.properties {
                        if kv.key == ID_PROPERTY {
                            sp.store(&kv.value);
                        }
                    }
                }
                if cmp == std::cmp::Ordering::Equal
                    && (m.id.batch_size == 0
                        || m.id.batch_index == m.id.batch_size.saturating_sub(1))
                {
                    return Ok(());
                }
            }
        })();
        cs.close(ctx);
        res
    }

    fn drop_producer(st: &mut State, part: &str) {
        if let Some(mut sp) = st.producers.remove(part) {
            sp.p.close(&Ctx::new());
        }
    }

    fn drop_producers(st: &mut State) {
        let ctx = Ctx::new();
        for (_, mut sp) in st.producers.drain() {
            sp.p.close(&ctx);
        }
    }

    /// Sends `msgs`: grouped by partition, in order, each partition's in Pulsar batches of at
    /// most `max_batch_bytes` and `max_batch_messages`, all of them in flight together; the
    /// records already stored are dropped.
    fn send(
        &self,
        st: &mut State,
        ctx: &Ctx,
        c: &dyn Api,
        msgs: Vec<Msg>,
    ) -> Result<(), WriteError> {
        let max_bytes = self.conf.max_batch_bytes();
        let max_msgs = self.conf.max_batch_messages();
        let mut order: Vec<String> = Vec::new();
        let mut groups: HashMap<String, Vec<Msg>> = HashMap::new();
        for m in msgs {
            let g = groups.entry(m.part.clone()).or_insert_with(|| {
                order.push(m.part.clone());
                Vec::new()
            });
            g.push(m);
        }
        struct Flight {
            part: String,
            seq: u64,
            msgs: Vec<Msg>,
        }
        let mut flights: Vec<Flight> = Vec::new();
        let mut failed = Failed::default();
        for part in &order {
            let group = groups.remove(part).unwrap_or_default();
            let first = group.first().map_or(0, |m| m.index);
            let sp = match self.producer(st, ctx, c, part) {
                Ok(sp) => sp,
                Err(e) => {
                    failed.at(first, e, false);
                    continue;
                }
            };
            let mut chunk: Vec<Msg> = Vec::new();
            let mut size = 0usize;
            let mut chunks: Vec<Vec<Msg>> = Vec::new();
            for m in group {
                if sp.stored.contains(&m.id) {
                    continue;
                }
                if !chunk.is_empty()
                    && (size.saturating_add(m.size) > max_bytes || chunk.len() >= max_msgs)
                {
                    chunks.push(std::mem::take(&mut chunk));
                    size = 0;
                }
                size = size.saturating_add(m.size);
                chunk.push(m);
            }
            if !chunk.is_empty() {
                chunks.push(chunk);
            }
            let mut broken = false;
            for chunk in chunks {
                let pms: Vec<ProducerMessage> = chunk.iter().map(|m| m.msg.clone()).collect();
                match sp.p.send(&pms) {
                    Ok(seq) => flights.push(Flight {
                        part: part.clone(),
                        seq,
                        msgs: chunk,
                    }),
                    Err(e) => {
                        let perm = chunk.len() == 1 && e.kind() == Kind::TooLarge;
                        failed.at(
                            chunk.first().map_or(first, |m| m.index),
                            format!("pulsar: send to {part}: {e}"),
                            perm,
                        );
                        broken = true;
                        break;
                    }
                }
            }
            if broken {
                Self::drop_producer(st, part);
            }
        }
        for f in flights {
            let Some(sp) = st.producers.get_mut(&f.part) else {
                continue;
            };
            match sp.p.receipt(ctx, f.seq) {
                Ok(_) => {
                    for m in &f.msgs {
                        sp.store(&m.id);
                    }
                }
                Err(e) if e.kind() == Kind::Stopped => {
                    Self::drop_producers(st);
                    return Err(WriteError::whole(akit_sync::Stopped.to_string()));
                }
                Err(e) => {
                    failed.at(
                        f.msgs.first().map_or(0, |m| m.index),
                        format!("pulsar: send to {}: {e}", f.part),
                        false,
                    );
                    Self::drop_producer(st, &f.part);
                }
            }
        }
        failed.result()
    }
}

impl Sink for PulsarSink {
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let c = self
            .cl
            .get()
            .map_err(|e| WriteError::whole(e.to_string()))?;
        let mut st = lock(&self.st);
        st.sticky = st.sticky.wrapping_add(1);
        let ids = record_ids(batch);
        let mut msgs = Vec::with_capacity(batch.len());
        for (i, r) in batch.iter().enumerate() {
            match self.message(&mut st, ctx, c.as_ref(), r) {
                Ok(mut m) => {
                    m.index = i;
                    m.id = ids.get(i).cloned().unwrap_or_default();
                    m.msg.properties = vec![KeyValue::new(ID_PROPERTY, &m.id)];
                    msgs.push(m);
                }
                Err(mut e) => {
                    // The records before it are written first, so that the error's index tells
                    // the truth (fit returns it with none of them sent).
                    if i > 0 {
                        self.send(&mut st, ctx, c.as_ref(), msgs)?;
                        e.index = Some(i);
                    }
                    return Err(e);
                }
            }
        }
        self.send(&mut st, ctx, c.as_ref(), msgs)
    }

    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }
}

#[cfg(test)]
impl SinkProducer {
    pub(crate) fn new_for_test(p: Box<dyn ProducerApi>) -> SinkProducer {
        SinkProducer {
            p,
            stored: HashSet::new(),
            order: VecDeque::new(),
        }
    }
}

#[cfg(test)]
impl PulsarSink {
    pub(crate) fn producer_count(&self) -> usize {
        lock(&self.st).producers.len()
    }

    pub(crate) fn drop_client(&self) {
        self.cl.close();
    }
}
