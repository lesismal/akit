//! The sink `kafka` (fit's `synckafka.Sink`): each record a message of the topic its namespace
//! names (or `topic`'s template), its key the record's key (a string, bytes, a decimal or JSON as
//! they are, any other key as plain JSON), its value what the codec makes of it (`raw` when none
//! is named), and a keyed delete a tombstone; a key goes to the partition the Java client's
//! partitioner gives it, keyless records of a batch to one partition and the next batch's to the
//! next. A batch's messages go out together, a record batch per partition of at most
//! `max_batch_bytes`, the partitions' first batches in one produce, their second in the next.
//! Delivery is at least once.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akit_config::sync::{KafkaSink as Conf, valid_kafka_topic};
use akit_sync::{Codec, Ctx, JsonCodec, Op, Record, Sink, Value, WriteError};

use crate::wire::{
    Client, Code, Compression, Error, KRecord, ProduceBatch, ProduceOptions, TopicSpec,
    partition_for,
};

/// How long the sink trusts a topic's partition count.
const PARTITIONS_TTL: Duration = Duration::from_secs(60);

/// The sink `kafka`.
pub struct KafkaSink {
    conf: Conf,
    client: Arc<Client>,
    codec: Arc<dyn Codec>,
    opts: ProduceOptions,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    parts: HashMap<String, (i32, Instant)>,
    sticky: i32,
}

impl std::fmt::Debug for KafkaSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KafkaSink")
            .field("topic", &self.conf.topic)
            .finish_non_exhaustive()
    }
}

/// A record made into a message, and where it goes.
struct Message {
    index: usize,
    topic: String,
    partition: i32,
    rec: KRecord,
    size: usize,
}

/// Messages for one partition sent as one record batch.
struct Chunk {
    topic: String,
    partition: i32,
    msgs: Vec<Message>,
    size: usize,
}

impl KafkaSink {
    pub(crate) fn new(
        conf: Conf,
        client: Arc<Client>,
        codec: Arc<dyn Codec>,
        opts: ProduceOptions,
    ) -> KafkaSink {
        KafkaSink {
            conf,
            client,
            codec,
            opts,
            state: Mutex::new(State::default()),
        }
    }

    /// Connects and reads the cluster's metadata, and the topic's when it is fixed and none is
    /// to be created.
    ///
    /// # Errors
    ///
    /// No broker answering, or the topic missing.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let t = &self.conf.topic;
        let topics: Vec<&str> =
            if !t.is_empty() && !t.contains("{namespace}") && self.conf.create_topics.is_none() {
                vec![t.as_str()]
            } else {
                Vec::new()
            };
        crate::source::test_topics(&self.client, ctx, &topics)
    }

    fn topic_of(&self, r: &Record) -> String {
        if self.conf.topic.is_empty() {
            r.namespace.clone()
        } else {
            self.conf.topic.replace("{namespace}", &r.namespace)
        }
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

    /// `topic`'s partition count, the topic created when `create_topics` says to.
    fn partitions(&self, ctx: &Ctx, topic: &str) -> Result<i32, Error> {
        if let Some((n, at)) = lock(&self.state).parts.get(topic) {
            if at.elapsed() < PARTITIONS_TTL {
                return Ok(*n);
            }
        }
        let md = self.client.metadata(ctx, &[topic])?;
        match md.topic(topic) {
            Some(tm)
                if tm.err.as_ref().and_then(Error::code)
                    != Some(Code::UNKNOWN_TOPIC_OR_PARTITION) =>
            {
                if let Some(e) = &tm.err {
                    return Err(Error::Other(format!("kafka: topic {topic}: {e}")));
                }
            }
            _ => {
                let Some(c) = &self.conf.create_topics else {
                    return Err(Error::Other(format!(
                        "kafka: no topic {topic}, and create_topics is not set"
                    )));
                };
                let spec = TopicSpec {
                    name: topic.to_owned(),
                    partitions: c.partitions,
                    replication_factor: c.replication_factor,
                    configs: c.configs.clone(),
                };
                match self
                    .client
                    .create_topics(ctx, self.conf.conn.timeout(), &[spec])
                {
                    Ok(()) => {}
                    Err(Error::Topics(es))
                        if es
                            .iter()
                            .all(|e| e.code() == Some(Code::TOPIC_ALREADY_EXISTS)) => {}
                    Err(e) => {
                        return Err(Error::Other(format!("kafka: create topic {topic}: {e}")));
                    }
                }
            }
        }
        let n = self.client.partitions(ctx, topic)?;
        if n <= 0 {
            return Err(Error::Other(format!(
                "kafka: topic {topic} has no partitions"
            )));
        }
        lock(&self.state)
            .parts
            .insert(topic.to_owned(), (n, Instant::now()));
        Ok(n)
    }

    /// `r` made a message, its partition found.
    fn message(&self, ctx: &Ctx, r: &Arc<Record>, sticky: i32) -> Result<Message, WriteError> {
        let topic = self.topic_of(r);
        if !valid_kafka_topic(&topic) {
            return Err(
                WriteError::whole(format!("kafka: {topic:?} is not a topic's name")).permanent(),
            );
        }
        let key = Self::key_of(r).map_err(|e| WriteError::whole(e).permanent())?;
        let value = if r.op != Some(Op::Delete) || key.is_none() || self.conf.deletes_encode {
            let mut v = Vec::new();
            self.codec
                .encode(&mut v, std::slice::from_ref(r))
                .map_err(|e| WriteError::whole(format!("kafka: the codec: {e}")).permanent())?;
            if v.last() == Some(&b'\n') {
                v.pop();
            }
            Some(v)
        } else {
            None
        };
        let n = self
            .partitions(ctx, &topic)
            .map_err(|e| WriteError::whole(e.to_string()))?;
        let partition = match &key {
            Some(k) => partition_for(k, n),
            None => sticky.rem_euclid(n),
        };
        let ts = r.commit_time.map(|t| {
            t.secs
                .saturating_mul(1000)
                .saturating_add(i64::from(t.nanos / 1_000_000))
        });
        let size = key
            .as_ref()
            .map_or(0, Vec::len)
            .saturating_add(value.as_ref().map_or(0, Vec::len))
            .saturating_add(32);
        Ok(Message {
            index: 0,
            topic,
            partition,
            rec: KRecord {
                key,
                value,
                headers: Vec::new(),
                timestamp: ts,
                offset: 0,
            },
            size,
        })
    }

    /// Sends `msgs`, each partition's in order: the error is at the first record of the batch
    /// not written.
    fn produce(&self, ctx: &Ctx, msgs: Vec<Message>) -> Result<(), WriteError> {
        let max = self.conf.max_batch_bytes();
        let mut order: Vec<(String, i32)> = Vec::new();
        let mut queues: HashMap<(String, i32), std::collections::VecDeque<Chunk>> = HashMap::new();
        for m in msgs {
            let k = (m.topic.clone(), m.partition);
            let q = queues.entry(k.clone()).or_insert_with(|| {
                order.push(k);
                std::collections::VecDeque::new()
            });
            if q.back().is_none_or(|c| c.size.saturating_add(m.size) > max) {
                q.push_back(Chunk {
                    topic: m.topic.clone(),
                    partition: m.partition,
                    msgs: Vec::new(),
                    size: 0,
                });
            }
            if let Some(c) = q.back_mut() {
                c.size = c.size.saturating_add(m.size);
                c.msgs.push(m);
            }
        }
        let mut failed: Option<(usize, String, bool)> = None;
        let fail =
            |failed: &mut Option<(usize, String, bool)>, index: usize, e: String, perm: bool| {
                if failed.as_ref().is_none_or(|(i, _, _)| index < *i) {
                    *failed = Some((index, e, perm));
                }
            };
        loop {
            let mut round = Vec::new();
            for k in &order {
                if let Some(c) = queues
                    .get_mut(k)
                    .and_then(std::collections::VecDeque::pop_front)
                {
                    round.push((k.clone(), c));
                }
            }
            if round.is_empty() {
                break;
            }
            let batches: Vec<ProduceBatch> = round
                .iter()
                .map(|(_, c)| ProduceBatch {
                    topic: c.topic.clone(),
                    partition: c.partition,
                    records: c.msgs.iter().map(|m| m.rec.clone()).collect(),
                })
                .collect();
            let res = self
                .client
                .produce(ctx, self.opts, &batches)
                .map_err(|e| WriteError::whole(e.to_string()))?;
            for ((k, c), r) in round.into_iter().zip(res) {
                let first = c.msgs.first().map_or(0, |m| m.index);
                match r.err {
                    None => {}
                    Some(e) if e.code() == Some(Code::MESSAGE_TOO_LARGE) && c.msgs.len() > 1 => {
                        // Sent again a message at a time, to find the one too large.
                        if let Some(q) = queues.get_mut(&k) {
                            for m in c.msgs.into_iter().rev() {
                                q.push_front(Chunk {
                                    topic: c.topic.clone(),
                                    partition: c.partition,
                                    size: m.size,
                                    msgs: vec![m],
                                });
                            }
                        }
                    }
                    Some(e) => {
                        let perm = c.msgs.len() == 1
                            && matches!(
                                e.code(),
                                Some(Code::MESSAGE_TOO_LARGE | Code::CORRUPT_MESSAGE)
                            );
                        fail(
                            &mut failed,
                            first,
                            format!("kafka: produce to {}/{}: {e}", c.topic, c.partition),
                            perm,
                        );
                        if let Some(q) = queues.get_mut(&k) {
                            q.clear();
                        }
                    }
                }
            }
            if ctx.is_done() && failed.is_none() {
                return Err(WriteError::whole(akit_sync::Stopped.to_string()));
            }
        }
        match failed {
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

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The produce options of `conf`'s `acks`, `compression` (fit's default, `lz4`) and its level.
///
/// # Errors
///
/// A codec akit does not know.
pub(crate) fn produce_options(conf: &Conf) -> Result<ProduceOptions, String> {
    let acks = match conf.acks.as_str() {
        "leader" => crate::wire::Acks::Leader,
        "none" => crate::wire::Acks::None,
        _ => crate::wire::Acks::All,
    };
    let compression = match conf.compression.as_str() {
        "" => Compression::Lz4,
        c => Compression::parse(c)?,
    };
    Ok(ProduceOptions {
        acks,
        compression,
        level: conf.compression_level,
        timeout: conf.conn.timeout(),
    })
}

impl Sink for KafkaSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let sticky = {
            let mut s = lock(&self.state);
            s.sticky = s.sticky.wrapping_add(1);
            s.sticky
        };
        let mut msgs = Vec::with_capacity(batch.len());
        for (i, r) in batch.iter().enumerate() {
            match self.message(ctx, r, sticky) {
                Ok(mut m) => {
                    m.index = i;
                    msgs.push(m);
                }
                Err(mut e) => {
                    // The records before it are written first, so that the error's index tells
                    // the truth (fit returns it with none of them sent).
                    if i > 0 {
                        self.produce(ctx, msgs)?;
                        e.index = Some(i);
                    }
                    return Err(e);
                }
            }
        }
        self.produce(ctx, msgs)
    }
}
