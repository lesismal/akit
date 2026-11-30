//! The source `pulsar` (fit's `syncpulsar.Source`): topics read, every partition of each. As a
//! reader (`mode reader`), from the message IDs in the pipeline's checkpoint, with nothing kept
//! on the broker; or through a durable subscription (`mode subscription`), acknowledged
//! cumulatively once every sink has the records, the message IDs still in the checkpoint so that
//! nothing read before is emitted again. Each message goes through a codec (`raw` when none is
//! named) into records, whose key is the message's key unless the codec sets one, and whose
//! namespace is the topic unless the codec or `namespace` sets one; a message record also holds
//! the message's topic, ID, properties, producer and times. A message with a null value is a
//! delete of its key. In a job (mode `once`) it reads up to each partition's last message as it
//! was when the job started.
//!
//! The position, `{"ids": {partition: {"ledger", "entry", "batch"}}}`, is the last message
//! emitted of each partition (batch -1 once its entry is done), on the last record of each
//! message. The pipeline tells the source what every sink has ([`Source::acknowledged`]): the
//! run's thread acknowledges it, woken for it; once the run has ended its consumers stay open,
//! and an acknowledgement that comes late is handed to the connection's reader thread, which
//! sends it: the pipeline's thread never writes.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use akit_config::sync::{PulsarSource as Conf, pulsar_full_topic};
use akit_config::value::{Value as J, parse};
use akit_sync::json::append_string;
use akit_sync::{
    Codec, Ctx, Field, LAG_MESSAGES, Op, Origin, Record, Run, Source, Time, Tx, Value,
};

use crate::wire::{
    EARLIEST_ID, InitialPosition, LATEST_ID, Message, MessageId, Notify, SubType, SubscribeOptions,
};
use crate::{Api, ConsumerApi, Dialer, Holder, partition_name, test_topics};

/// How often the source looks for partitions added to its topics.
pub(crate) const PARTITIONS_EVERY: Duration = Duration::from_secs(60);
/// How many messages are taken of a partition before the next partition's turn.
const TAKE_AT_ONCE: usize = 256;
/// How often the source asks for its subscription's backlog, as its lag.
const LAG_EVERY: Duration = Duration::from_secs(10);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A partition's place in the position: the last message emitted, its batch index -1 when its
/// entry is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MsgId {
    pub(crate) ledger: i64,
    pub(crate) entry: i64,
    pub(crate) batch: i32,
}

impl MsgId {
    pub(crate) fn wire(self) -> MessageId {
        MessageId {
            batch_index: self.batch,
            ..MessageId::entry(self.ledger, self.entry)
        }
    }
}

/// The position: each partition's last message emitted, by the partition's full name, as Go's
/// `json.Marshal` writes fit's (keys sorted).
pub(crate) fn marshal(ids: &BTreeMap<String, MsgId>) -> String {
    let mut b = String::from("{\"ids\":{");
    for (i, (k, v)) in ids.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        append_string(&mut b, k);
        b.push_str(&format!(
            ":{{\"ledger\":{},\"entry\":{},\"batch\":{}}}",
            v.ledger, v.entry, v.batch
        ));
    }
    b.push_str("}}");
    b
}

/// A position, read as Go reads fit's (names in any case, others ignored).
pub(crate) fn unmarshal(s: &str) -> Result<BTreeMap<String, MsgId>, String> {
    let J::Object(top) = parse(s).map_err(|e| e.to_string())? else {
        return Err("not an object".to_owned());
    };
    let mut out = BTreeMap::new();
    for (k, v) in top {
        if !k.eq_ignore_ascii_case("ids") {
            continue;
        }
        match v {
            J::Null => {}
            J::Object(parts) => {
                for (name, id) in parts {
                    let mut m = MsgId::default();
                    match id {
                        J::Null => {}
                        J::Object(fs) => {
                            for (f, n) in fs {
                                let num = || match &n {
                                    J::Number(n) => n
                                        .parse::<i64>()
                                        .map_err(|_| format!("{f}: {n} is not an integer")),
                                    other => Err(format!("{f}: {other:?}")),
                                };
                                match f.to_ascii_lowercase().as_str() {
                                    "ledger" => m.ledger = num()?,
                                    "entry" => m.entry = num()?,
                                    "batch" => {
                                        m.batch = i32::try_from(num()?)
                                            .map_err(|_| format!("batch of {name}"))?;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        other => return Err(format!("{name}: {other:?}")),
                    }
                    out.insert(name, m);
                }
            }
            other => return Err(format!("ids: {other:?}")),
        }
    }
    Ok(out)
}

/// A partition read, as the acknowledgements see it.
pub(crate) struct AckPart {
    pub(crate) name: String,
    pub(crate) cs: Arc<dyn ConsumerApi>,
    /// The last ID acknowledged.
    pub(crate) acked: Option<MessageId>,
}

/// What a run's acknowledgements need: what the sinks have of each partition, and the
/// partitions' consumers.
#[derive(Default)]
struct Acks {
    running: bool,
    want: BTreeMap<String, MsgId>,
    parts: Vec<AckPart>,
}

/// A run, and once it has ended its consumers, kept for the acknowledgements that come late.
struct Session {
    notify: Arc<Notify>,
    acks: Mutex<Acks>,
}

impl Session {
    fn close(&self, ctx: &Ctx) {
        let parts = std::mem::take(&mut lock(&self.acks).parts);
        for p in parts {
            p.cs.close(ctx);
        }
    }
}

/// Acknowledges `p` up to `id`: its entry when `id` ends it, or the entry before, for a batch
/// read in part (the rest of it comes again after a restart, and is passed over by its ID).
pub(crate) fn ack_part(p: &mut AckPart, id: MsgId) -> Result<(), String> {
    let mut to = MessageId::entry(id.ledger, id.entry);
    if id.batch >= 0 {
        if id.entry == 0 {
            return Ok(());
        }
        to.entry = to.entry.saturating_sub(1);
    }
    if p.acked.is_some_and(|a| to.compare(&a) != Ordering::Greater) {
        return Ok(());
    }
    p.cs.ack_cumulative(&to)
        .map_err(|e| format!("pulsar: acknowledge {} at {to}: {e}", p.name))?;
    p.acked = Some(to);
    Ok(())
}

fn ack_all(a: &mut Acks) -> Result<(), String> {
    let Acks { want, parts, .. } = a;
    for p in parts.iter_mut() {
        if let Some(id) = want.get(&p.name) {
            ack_part(p, *id)?;
        }
    }
    Ok(())
}

/// The source `pulsar`.
pub struct PulsarSource {
    conf: Conf,
    /// The topics in full.
    pub(crate) topics: Vec<String>,
    codec: Arc<dyn Codec>,
    cl: Holder,
    sess: Mutex<Option<Arc<Session>>>,
    pub(crate) partitions_every: Duration,
}

impl std::fmt::Debug for PulsarSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PulsarSource")
            .field("topics", &self.topics)
            .finish_non_exhaustive()
    }
}

/// A partition the run reads.
struct Part {
    /// As written in `topics`.
    topic: String,
    /// The partition's full name.
    name: String,
    cs: Arc<dyn ConsumerApi>,
    /// The last message emitted, `None` before one.
    last: Option<MsgId>,
    /// Where a fresh run started at `latest` stands before it emits (the partition's last
    /// message then), saved as its start.
    mark: Option<MsgId>,
    /// The last message a job reads, `None` in a stream.
    end: Option<MessageId>,
    done: bool,
}

/// A run of the source.
struct Reader<'a> {
    s: &'a PulsarSource,
    c: Arc<dyn Api>,
    run: &'a Run<'a>,
    sess: Arc<Session>,
    parts: Vec<Part>,
    /// Partitions known of each topic.
    counts: BTreeMap<String, u32>,
    from: BTreeMap<String, MsgId>,
}

fn text(b: &[u8]) -> Value {
    match std::str::from_utf8(b) {
        Ok(s) => Value::String(s.to_owned()),
        Err(_) => Value::Bytes(b.to_vec()),
    }
}

fn time_of(ms: u64) -> Option<Time> {
    if ms == 0 {
        return None;
    }
    let secs = i64::try_from(ms / 1000).unwrap_or(i64::MAX);
    let nanos = u32::try_from(ms % 1000)
        .unwrap_or(0)
        .saturating_mul(1_000_000);
    Some(Time::utc(secs, nanos))
}

/// A reader's subscription's name, its own each time.
pub(crate) fn reader_name(prefix: &str) -> String {
    let mut b = [0u8; 8];
    if akio_crypto::rand::fill_random(&mut b).is_err() {
        let t = Time::now();
        b = (u64::from(t.nanos) ^ u64::from_ne_bytes(t.secs.to_ne_bytes())).to_be_bytes();
    }
    let mut s = String::from(prefix);
    for x in b {
        s.push_str(&format!("{x:02x}"));
    }
    s
}

impl PulsarSource {
    pub(crate) fn new(
        conf: Conf,
        dial: Dialer,
        codec: Arc<dyn Codec>,
    ) -> Result<PulsarSource, String> {
        let topics = conf
            .topics
            .iter()
            .map(|t| pulsar_full_topic(t))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PulsarSource {
            conf,
            topics,
            codec,
            cl: Holder::new(dial),
            sess: Mutex::new(None),
            partitions_every: PARTITIONS_EVERY,
        })
    }

    /// Connects, on a client of its own, and reads each topic's partitions.
    ///
    /// # Errors
    ///
    /// No broker answering, or a topic's partitions not read.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        test_topics(&self.cl.dial, ctx, &self.topics)
    }

    /// Lets the client go: the next run makes another.
    #[cfg(test)]
    pub(crate) fn drop_client(&self) {
        self.cl.close();
    }

    /// A message's records.
    fn decode(&self, p: &Part, m: &Message) -> Vec<Record> {
        let conf = &self.conf;
        let mut recs = Vec::new();
        match &m.payload {
            None => {
                if conf.tombstones_skip || m.key.is_none() {
                    return recs;
                }
                let mut r = Record::default();
                r.op = Some(Op::Delete);
                recs.push(r);
            }
            Some(v) => {
                if let Err(e) = self.codec.decode(v, &mut |r| recs.push(r)) {
                    recs.clear();
                    let mut r = Record::default();
                    r.op = Some(Op::Message);
                    r.after = Value::Map(vec![
                        Field::new("value", Value::Bytes(v.clone())),
                        Field::new("error", Value::String(e)),
                    ]);
                    recs.push(r);
                }
            }
        }
        let at = time_of(m.event_time).or_else(|| time_of(m.publish_time));
        let n = recs.len();
        let mut meta: Option<Vec<Field>> = None;
        for (i, r) in recs.iter_mut().enumerate() {
            "pulsar".clone_into(&mut r.source);
            r.position = None;
            // The message's own name, which a replay repeats (fit's `Origin`): the partition,
            // the message ID and the record's place among the message's.
            r.origin = Origin {
                stream: p.name.clone(),
                n: [
                    u64::from_ne_bytes(m.id.ledger.to_ne_bytes()),
                    u64::from_ne_bytes(m.id.entry.to_ne_bytes()),
                    u64::from_ne_bytes(i64::from(m.id.batch_index).to_ne_bytes()),
                    u64::try_from(i).unwrap_or(0),
                ],
            };
            if !conf.namespace.is_empty() {
                r.namespace.clone_from(&conf.namespace);
            } else if r.namespace.is_empty() {
                r.namespace.clone_from(&p.topic);
            }
            if r.key.is_null() {
                if let Some(k) = &m.key {
                    r.key = text(k);
                }
            }
            if r.commit_time.is_none() {
                r.commit_time = at;
            }
            if matches!(r.after, Value::Map(_))
                && (r.op == Some(Op::Message) || !conf.metadata_field.is_empty())
            {
                let mf = meta.get_or_insert_with(|| metadata_fields(p, m));
                let mut fs = match &r.after {
                    Value::Map(fs) => fs.clone(),
                    _ => Vec::new(),
                };
                if r.op == Some(Op::Message) {
                    fs.extend_from_slice(mf);
                } else {
                    fs.push(Field::new(&conf.metadata_field, Value::Map(mf.clone())));
                }
                r.after = Value::Map(fs);
            }
            r.tx = if n > 1 {
                Tx {
                    id: format!("{}@{}", p.name, m.id),
                    first: i == 0,
                    last: i.saturating_add(1) == n,
                }
            } else {
                Tx::default()
            };
        }
        recs
    }
}

/// A message's metadata, as records hold it.
fn metadata_fields(p: &Part, m: &Message) -> Vec<Field> {
    let props = m
        .properties
        .iter()
        .map(|kv| Field::new(&kv.key, Value::String(kv.value.clone())))
        .collect();
    let mut fs = vec![
        Field::new("topic", Value::String(p.name.clone())),
        Field::new("message_id", Value::String(m.id.to_string())),
        Field::new("properties", Value::Map(props)),
        Field::new("producer", Value::String(m.producer_name.clone())),
        Field::new(
            "publish_time",
            time_of(m.publish_time).map_or(Value::Null, Value::Time),
        ),
    ];
    if let Some(t) = time_of(m.event_time) {
        fs.push(Field::new("event_time", Value::Time(t)));
    }
    fs
}

impl Reader<'_> {
    fn all_done(&self) -> bool {
        self.parts.iter().all(|p| p.done)
    }

    /// Subscribes to the partitions of the topics the reader does not read yet: from the
    /// checkpoint's IDs, or at `start` when fresh (the pipeline has no checkpoint), or at their
    /// earliest.
    fn add_partitions(&mut self, ctx: &Ctx, fresh: bool) -> Result<(), String> {
        let topics: Vec<(String, String)> = self
            .s
            .conf
            .topics
            .iter()
            .cloned()
            .zip(self.s.topics.iter().cloned())
            .collect();
        for (written, t) in topics {
            let n = self
                .c
                .partitioned_metadata(ctx, &t)
                .map_err(|e| format!("pulsar: the partitions of {t}: {e}"))?;
            let known = self.counts.get(&t).copied();
            if n == 0 && known.is_some() {
                continue;
            }
            for j in known.unwrap_or(0)..n.max(1) {
                self.subscribe(ctx, &written, &partition_name(&t, n, j), fresh)?;
            }
            self.counts.insert(t, n.max(1));
        }
        Ok(())
    }

    fn subscribe(&mut self, ctx: &Ctx, topic: &str, name: &str, fresh: bool) -> Result<(), String> {
        let conf = &self.s.conf;
        let last = self.from.get(name).copied();
        let mut start = EARLIEST_ID;
        let mut initial = InitialPosition::Earliest;
        if fresh && conf.start_latest {
            start = LATEST_ID;
            initial = InitialPosition::Latest;
        }
        if let Some(l) = last {
            start = l.wire();
        }
        let o = if conf.mode_subscription {
            SubscribeOptions {
                subscription: conf.subscription.clone(),
                sub_type: if conf.failover {
                    SubType::Failover
                } else {
                    SubType::Exclusive
                },
                durable: true,
                initial,
                receiver_queue: conf.receiver_queue(),
                notify: Some(Arc::clone(&self.sess.notify)),
                ..SubscribeOptions::default()
            }
        } else {
            SubscribeOptions {
                subscription: reader_name("akit-reader-"),
                start: Some(start),
                receiver_queue: conf.receiver_queue(),
                notify: Some(Arc::clone(&self.sess.notify)),
                ..SubscribeOptions::default()
            }
        };
        let cs = self
            .c
            .subscribe(ctx, name, &o)
            .map_err(|e| format!("pulsar: subscribe to {name}: {e}"))?;
        let mut p = Part {
            topic: topic.to_owned(),
            name: name.to_owned(),
            cs: Arc::clone(&cs),
            last,
            mark: None,
            end: None,
            done: false,
        };
        {
            let mut a = lock(&self.sess.acks);
            a.parts.push(AckPart {
                name: name.to_owned(),
                cs: Arc::clone(&cs),
                acked: None,
            });
            if conf.mode_subscription {
                if let (Some(l), Some(ap)) = (last, a.parts.last_mut()) {
                    // What the checkpoint has is acknowledged, in case the acknowledgement was
                    // lost.
                    ack_part(ap, l)?;
                }
            }
        }
        if self.run.once {
            let end = cs
                .last_message_id(ctx)
                .map_err(|e| format!("pulsar: the last message of {name}: {e}"))?;
            // The end is the last entry, whole: the broker may name the last message of its
            // batch.
            let end = MessageId::entry(end.ledger, end.entry);
            p.done = end.entry < 0
                || p.last
                    .is_some_and(|l| l.wire().compare(&end) != Ordering::Less);
            p.end = Some(end);
        }
        self.parts.push(p);
        Ok(())
    }

    /// Marks each partition, for a fresh reader at `latest`, at its last message, and saves the
    /// position as the run's start, so that a run killed before its first acknowledgement
    /// resumes there rather than at the latest message then.
    fn save_start(&mut self, ctx: &Ctx) -> Result<(), String> {
        for p in &mut self.parts {
            let last =
                p.cs.last_message_id(ctx)
                    .map_err(|e| format!("pulsar: the last message of {}: {e}", p.name))?;
            if last.entry >= 0 {
                p.mark = Some(MsgId {
                    ledger: last.ledger,
                    entry: last.entry,
                    batch: -1,
                });
            }
        }
        self.run.save_start(&self.position())
    }

    /// Emits the messages received, a partition's at a time, and reports whether there were
    /// any.
    fn take(&mut self, ctx: &Ctx) -> Result<bool, String> {
        let mut took = false;
        for i in 0..self.parts.len() {
            for _ in 0..TAKE_AT_ONCE {
                let Some(p) = self.parts.get(i) else {
                    break;
                };
                if p.done {
                    break;
                }
                let m = match p.cs.try_receive() {
                    Ok(Some(m)) => m,
                    Ok(None) => break,
                    Err(e) => return Err(format!("pulsar: {}: {e}", p.name)),
                };
                took = true;
                self.message(i, &m)?;
            }
            if ctx.is_done() {
                return Err(akit_sync::Stopped.to_string());
            }
        }
        Ok(took)
    }

    /// Emits `m`'s records, unless the checkpoint has it.
    fn message(&mut self, i: usize, m: &Message) -> Result<(), String> {
        let Some(p) = self.parts.get_mut(i) else {
            return Ok(());
        };
        let mut id = MsgId {
            ledger: m.id.ledger,
            entry: m.id.entry,
            batch: m.id.batch_index,
        };
        if m.id.batch_size > 0 && m.id.batch_index == m.id.batch_size.saturating_sub(1) {
            id.batch = -1;
        }
        if p.last
            .is_some_and(|l| m.id.compare(&l.wire()) != Ordering::Greater)
        {
            return Ok(());
        }
        if let Some(end) = p.end {
            match MessageId::entry(m.id.ledger, m.id.entry).compare(&end) {
                Ordering::Greater => {
                    p.done = true;
                    return Ok(());
                }
                Ordering::Equal if id.batch == -1 => p.done = true,
                _ => {}
            }
        }
        p.last = Some(id);
        let Some(p) = self.parts.get(i) else {
            return Ok(());
        };
        let mut recs = self.s.decode(p, m);
        let Some(last) = recs.last_mut() else {
            // Nothing to emit: the position moves past it all the same.
            return self
                .run
                .emit_position(|| self.position())
                .map_err(|e| e.to_string());
        };
        last.position = Some(self.position());
        for r in recs {
            self.run.emit(r).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Every partition's last message emitted.
    fn position(&self) -> String {
        let ids = self
            .parts
            .iter()
            .filter_map(|p| p.last.or(p.mark).map(|l| (p.name.clone(), l)))
            .collect();
        marshal(&ids)
    }

    /// Acknowledges, in mode subscription, what the sinks have.
    fn ack(&self) -> Result<(), String> {
        if !self.s.conf.mode_subscription {
            return Ok(());
        }
        ack_all(&mut lock(&self.sess.acks))
    }

    /// Reports the subscription's backlog: the messages of its partitions not acknowledged.
    fn lag(&self, ctx: &Ctx) {
        let mut n: i64 = 0;
        for p in &self.parts {
            match p.cs.backlog(ctx) {
                Ok(b) => n = n.saturating_add(i64::try_from(b).unwrap_or(i64::MAX)),
                Err(_) => return,
            }
        }
        self.run.report_lag(n, LAG_MESSAGES);
    }

    fn read(&mut self, ctx: &Ctx, fresh: bool) -> Result<(), String> {
        let once = self.run.once;
        let sub = self.s.conf.mode_subscription;
        self.add_partitions(ctx, fresh)?;
        if fresh && !once && !sub && self.s.conf.start_latest {
            self.save_start(ctx)?;
        }
        let every = self.s.partitions_every;
        let mut next_check = Instant::now().checked_add(every);
        let mut next_lag = Some(Instant::now());
        loop {
            let seen = self.sess.notify.seen();
            self.ack()?;
            let took = self.take(ctx)?;
            if once && self.all_done() {
                return Ok(());
            }
            if sub && !once && next_lag.is_some_and(|t| Instant::now() >= t) {
                self.lag(ctx);
                next_lag = Instant::now().checked_add(LAG_EVERY);
            }
            if !once && next_check.is_some_and(|t| Instant::now() >= t) {
                self.add_partitions(ctx, false)?;
                next_check = Instant::now().checked_add(every);
            }
            if took {
                continue;
            }
            if ctx.is_done() {
                return Err(akit_sync::Stopped.to_string());
            }
            let far = Instant::now()
                .checked_add(Duration::from_secs(3600))
                .unwrap_or_else(Instant::now);
            let mut until = far;
            if !once {
                until = until.min(next_check.unwrap_or(far));
            }
            if sub && !once {
                until = until.min(next_lag.unwrap_or(far));
            }
            self.sess.notify.wait(ctx, seen, until);
        }
    }
}

impl Source for PulsarSource {
    /// Reads the topics until `ctx` ends, or, in a job, until every partition reaches the last
    /// message it had.
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        // The consumers of the run before go: a durable exclusive subscription has room for one.
        let old = lock(&self.sess).take();
        if let Some(old) = old {
            old.close(ctx);
        }
        let c = self.cl.get().map_err(|e| e.to_string())?;
        let from = match run.from.as_deref() {
            Some(f) => unmarshal(f).map_err(|e| format!("pulsar: the checkpoint {f}: {e}"))?,
            None => BTreeMap::new(),
        };
        let sess = Arc::new(Session {
            notify: Notify::new(),
            acks: Mutex::new(Acks {
                running: true,
                ..Acks::default()
            }),
        });
        *lock(&self.sess) = Some(Arc::clone(&sess));
        let mut rd = Reader {
            s: self,
            c,
            run,
            sess: Arc::clone(&sess),
            parts: Vec::new(),
            counts: BTreeMap::new(),
            from,
        };
        let res = rd.read(ctx, run.from.is_none());
        drop(rd);
        let mut a = lock(&sess.acks);
        a.running = false;
        if self.conf.mode_subscription {
            // What the sinks acknowledged meanwhile goes now; what they acknowledge later goes
            // on these consumers, kept open until the next run (fit's session).
            let _ = ack_all(&mut a);
            drop(a);
        } else {
            drop(a);
            sess.close(ctx);
        }
        res
    }

    /// Has the run's thread acknowledge, in mode subscription, what `position` says every sink
    /// has; once the run has ended, its consumers' connections send it.
    fn acknowledged(&self, position: &str) {
        if !self.conf.mode_subscription {
            return;
        }
        let Ok(at) = unmarshal(position) else {
            return;
        };
        let Some(sess) = lock(&self.sess).clone() else {
            return;
        };
        let mut a = lock(&sess.acks);
        for (k, id) in at {
            let e = a.want.entry(k).or_insert(id);
            if id.wire().compare(&e.wire()) == Ordering::Greater {
                *e = id;
            }
        }
        if a.running {
            drop(a);
            sess.notify.bump();
        } else {
            // The run has ended: queued on its consumers' connections, once.
            let _ = ack_all(&mut a);
        }
    }

    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }
}
