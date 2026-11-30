//! The source `mqtt` (fit's `syncmqtt.Source`): topic filters subscribed in a persistent session
//! of the client ID, which the broker keeps while the pipeline is away, with the messages of
//! QoS 1 and 2 sent to it. A message of QoS 1 or 2 is acknowledged (PUBACK, PUBREC) only once
//! every sink has its records, in the order the messages came: the pipeline raises what the
//! sinks have ([`Source::acknowledged`]) and wakes the run's thread, which sends the
//! acknowledgements; once the run has ended its connection stays, parked, for the
//! acknowledgements that come late, until the next run or the source goes. Each message is a
//! record whose namespace is its topic, unless `namespace` sets one, and whose key is the topic,
//! unless the codec sets one. The checkpoint holds nothing to resume from, the session being the
//! position, but the topic filters subscribed (and their subscription identifiers): a filter
//! dropped from `topics` is unsubscribed at the next run, and its messages queued before are
//! acknowledged and not emitted. In a job it reads until no message comes for `idle`, then ends
//! once the sinks have what it read.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use akit_config::sync::MqttSource as Conf;
use akit_config::value::{Value as J, parse};
use akit_sync::json::append_string;
use akit_sync::{Codec, Ctx, Field, Op, Record, Run, Source, Time, Tx, Value};
use akit_sync_net::{Net, Waker};

use crate::wire::{Client, Error, Message, Subscription, match_topic};

/// How often a run whose filter set changed offers the pipeline a position-only record of it,
/// until one is taken: the pipeline takes one once no record came for its checkpoint interval.
pub(crate) const POSITION_RETRY: Duration = Duration::from_millis(200);

/// A wait with nothing to wait for.
const FAR: Duration = Duration::from_secs(3600);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn after(d: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(d).unwrap_or(now)
}

/// A message emitted (or not, `free`: it made no record) and not yet acknowledged.
#[derive(Debug, Clone, Copy)]
struct Pending {
    seq: u64,
    qos: u8,
    id: u16,
    free: bool,
}

/// A run's connection once the run has ended, and its messages not yet acknowledged.
#[derive(Debug)]
struct Parked {
    client: Client,
    waiting: VecDeque<Pending>,
}

/// A run: what the sinks have, which the pipeline raises, and the run's connection once the
/// run has ended.
#[derive(Debug)]
struct Session {
    run: String,
    /// The last message, by its number in the run, every sink has.
    want: AtomicU64,
    waker: Waker,
    parked: Mutex<Option<Parked>>,
}

impl Session {
    fn close(&self) {
        if let Some(mut p) = lock(&self.parked).take() {
            let want = self.want.load(Ordering::Acquire);
            let _ = release(&mut p.client, &mut p.waiting, want, false);
            p.client.close();
        }
    }
}

/// Acknowledges, in order, the messages up to `want` and the free ones after them.
fn release(
    c: &mut Client,
    waiting: &mut VecDeque<Pending>,
    want: u64,
    flush: bool,
) -> Result<(), Error> {
    while let Some(p) = waiting.front().copied() {
        if p.seq > want && !p.free {
            break;
        }
        c.ack_id(p.qos, p.id, flush)?;
        waiting.pop_front();
    }
    Ok(())
}

/// The source's position: a run and a message's number in it, and the topic filters the session
/// may hold. It is not resumed from: the broker's session is; its filters say what to
/// unsubscribe from, and their identifiers which messages are theirs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Position {
    pub(crate) run: String,
    pub(crate) seq: u64,
    pub(crate) filters: Vec<String>,
    /// The subscription identifiers (MQTT 5) of those of `filters` subscribed with one.
    pub(crate) ids: BTreeMap<String, u32>,
    /// The next identifier given, never one given before.
    pub(crate) next_id: u32,
}

impl Position {
    /// As Go's `json.Marshal` writes fit's: `filters`, `ids` and `next_id` left out when empty.
    pub(crate) fn marshal(&self) -> String {
        let mut b = String::from("{\"run\":");
        append_string(&mut b, &self.run);
        b.push_str(",\"seq\":");
        b.push_str(&self.seq.to_string());
        if !self.filters.is_empty() {
            b.push_str(",\"filters\":[");
            for (i, f) in self.filters.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                append_string(&mut b, f);
            }
            b.push(']');
        }
        if !self.ids.is_empty() {
            b.push_str(",\"ids\":{");
            for (i, (f, id)) in self.ids.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                append_string(&mut b, f);
                b.push(':');
                b.push_str(&id.to_string());
            }
            b.push('}');
        }
        if self.next_id != 0 {
            b.push_str(",\"next_id\":");
            b.push_str(&self.next_id.to_string());
        }
        b.push('}');
        b
    }

    /// As Go reads fit's: names in any case, other members ignored.
    pub(crate) fn unmarshal(s: &str) -> Result<Position, String> {
        let J::Object(m) = parse(s).map_err(|e| e.to_string())? else {
            return Err("not an object".to_owned());
        };
        let num = |n: &str| -> Result<u64, String> { n.parse().map_err(|_| n.to_owned()) };
        let mut p = Position::default();
        for (k, v) in m {
            match (k.to_ascii_lowercase().as_str(), v) {
                ("run", J::String(r)) => p.run = r,
                ("seq", J::Number(n)) => p.seq = num(&n)?,
                ("next_id", J::Number(n)) => {
                    p.next_id = u32::try_from(num(&n)?).map_err(|e| e.to_string())?;
                }
                ("filters", J::Array(fs)) => {
                    for f in fs {
                        let J::String(f) = f else {
                            return Err("a filter that is not a string".to_owned());
                        };
                        p.filters.push(f);
                    }
                }
                ("ids", J::Object(ids)) => {
                    for (f, id) in ids {
                        let J::Number(n) = id else {
                            return Err(format!("the identifier of {f}"));
                        };
                        p.ids
                            .insert(f, u32::try_from(num(&n)?).map_err(|e| e.to_string())?);
                    }
                }
                ("filters" | "ids", J::Null) => {}
                ("run" | "seq" | "next_id" | "filters" | "ids", other) => {
                    return Err(format!("{k}: {other:?}"));
                }
                _ => {}
            }
        }
        Ok(p)
    }
}

/// The source `mqtt`.
pub struct MqttSource {
    conf: Conf,
    cfg: crate::wire::Config,
    net: Net,
    codec: Option<Arc<dyn Codec>>,
    sess: Mutex<Option<Arc<Session>>>,
    /// The records' commit time, in the tests; now otherwise.
    #[cfg(test)]
    pub(crate) now: Option<Time>,
}

impl std::fmt::Debug for MqttSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MqttSource")
            .field("topics", &self.conf.topics)
            .finish_non_exhaustive()
    }
}

/// What a run tracks of its subscriptions (fit's `session`).
#[derive(Debug, Default)]
struct Subs {
    /// The filters the session may hold, which positions carry: `topics`, and the filters
    /// dropped until their UNSUBACK.
    filters: Vec<String>,
    /// The filters this run unsubscribes from, whose messages queued before are acknowledged
    /// and not emitted.
    dropped: Vec<String>,
    /// The subscription identifiers of `filters` subscribed with one.
    ids: BTreeMap<String, u32>,
    next_id: u32,
    /// Below it, identifiers the runs before gave.
    given: u32,
    /// The identifiers of `topics`', when the run subscribes with them.
    current: Vec<u32>,
    use_ids: bool,
}

/// How a run's reading ended.
enum End {
    /// The pipeline stops, or emit failed: the connection is kept for late acknowledgements.
    Kept(String),
    /// The connection is lost, or a request refused: it is closed.
    Closed(String),
    /// A job read until idle and every message is acknowledged.
    Done,
}

/// A request of the run's to the broker: UNSUBSCRIBE of the filters dropped, or a SUBSCRIBE.
#[derive(Debug)]
enum Req {
    Unsub(Vec<String>),
    Sub(Vec<Subscription>),
}

/// A run of the source.
struct Reader<'a> {
    s: &'a MqttSource,
    run: &'a Run<'a>,
    sess: Arc<Session>,
    c: Client,
    subs: Subs,
    seq: u64,
    waiting: VecDeque<Pending>,
    from: Position,
}

impl MqttSource {
    pub(crate) fn new(
        conf: Conf,
        mut cfg: crate::wire::Config,
        net: Net,
        codec: Option<Arc<dyn Codec>>,
    ) -> MqttSource {
        cfg.session_expiry = conf.session_expiry();
        cfg.receive_maximum = conf.receive_maximum();
        MqttSource {
            conf,
            cfg,
            net,
            codec,
            sess: Mutex::new(None),
            #[cfg(test)]
            now: None,
        }
    }

    /// The client's config.
    #[must_use]
    pub fn wire_config(&self) -> &crate::wire::Config {
        &self.cfg
    }

    /// Connects with a client ID of its own and a clean session, and subscribes to the topics,
    /// each of which must be granted (fit's `Test`).
    ///
    /// # Errors
    ///
    /// No broker taking the connection, or a subscription refused.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut cfg = self.cfg.clone();
        cfg.client_id = crate::test_id(&self.conf.conn.client_id);
        cfg.clean_start = true;
        cfg.session_expiry = Duration::ZERO;
        let mut c = crate::connect(&self.net, &cfg, &self.conf.conn.servers, ctx)
            .map_err(|e| e.to_string())?;
        let res = c.subscribe(ctx, &self.subscriptions());
        c.close();
        res.map(|_| ()).map_err(|e| e.to_string())
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        // Retained messages only when the subscription is new: not again at each restart of a
        // session.
        self.conf
            .topics
            .iter()
            .map(|t| Subscription {
                filter: t.clone(),
                qos: self.conf.qos(),
                retain_handling: 1,
                ..Subscription::default()
            })
            .collect()
    }

    /// Closes the current run's connection, if any, after answering what was acknowledged.
    fn stop(&self) {
        let old = lock(&self.sess).take();
        if let Some(old) = old {
            old.close();
        }
    }

    fn now(&self) -> Time {
        #[cfg(test)]
        if let Some(t) = self.now {
            return t;
        }
        Time::now()
    }

    /// A message's records.
    fn records(&self, m: &Message) -> Vec<Record> {
        let mut recs = Vec::new();
        match &self.codec {
            None => {
                let mut r = Record::default();
                r.op = Some(Op::Message);
                r.after = plain_row(m);
                recs.push(r);
            }
            Some(c) => {
                if let Err(e) = c.decode(&m.payload, &mut |r| recs.push(r)) {
                    recs.clear();
                    let mut r = Record::default();
                    r.op = Some(Op::Message);
                    r.after = Value::Map(vec![
                        Field::new("topic", Value::String(m.topic.clone())),
                        Field::new("payload", Value::Bytes(m.payload.clone())),
                        Field::new("error", Value::String(e)),
                    ]);
                    recs.push(r);
                }
            }
        }
        let at = self.now();
        for r in &mut recs {
            "mqtt".clone_into(&mut r.source);
            if !self.conf.namespace.is_empty() {
                r.namespace.clone_from(&self.conf.namespace);
            } else if r.namespace.is_empty() {
                r.namespace.clone_from(&m.topic);
            }
            if r.key.is_null() {
                r.key = Value::String(m.topic.clone());
            }
            if r.commit_time.is_none() {
                r.commit_time = Some(at);
            }
        }
        recs
    }
}

/// A message as the source's own form holds it: topic, payload, qos, retain, and those of
/// version 5's properties it has, user properties a map whose name sent more than once holds
/// an array of its values.
pub(crate) fn plain_row(m: &Message) -> Value {
    let mut fields = vec![
        Field::new("topic", Value::String(m.topic.clone())),
        Field::new("payload", Value::Bytes(m.payload.clone())),
        Field::new("qos", Value::Int(i64::from(m.qos))),
        Field::new("retain", Value::Bool(m.retain)),
    ];
    if !m.content_type.is_empty() {
        fields.push(Field::new(
            "content_type",
            Value::String(m.content_type.clone()),
        ));
    }
    if !m.response_topic.is_empty() {
        fields.push(Field::new(
            "response_topic",
            Value::String(m.response_topic.clone()),
        ));
    }
    if let Some(c) = &m.correlation_data {
        fields.push(Field::new("correlation_data", Value::Bytes(c.clone())));
    }
    if !m.user_properties.is_empty() {
        let mut ups: Vec<Field> = Vec::new();
        for u in &m.user_properties {
            let v = Value::String(u.value.clone());
            match ups.iter_mut().find(|f| f.name == u.key) {
                None => ups.push(Field::new(u.key.clone(), v)),
                Some(f) => match &mut f.value {
                    Value::Array(a) => a.push(v),
                    other => {
                        let first = std::mem::take(other);
                        *other = Value::Array(vec![first, v]);
                    }
                },
            }
        }
        fields.push(Field::new("user_properties", Value::Map(ups)));
    }
    Value::Map(fields)
}

impl Reader<'_> {
    fn position(&self, seq: u64) -> String {
        Position {
            run: self.sess.run.clone(),
            seq,
            filters: self.subs.filters.clone(),
            ids: self.subs.ids.clone(),
            next_id: self.subs.next_id,
        }
        .marshal()
    }

    /// Gives the run's subscriptions their identifiers, in version 5 with a broker that takes
    /// them: a filter of `topics` keeps the one the checkpoint gave it, since the messages the
    /// session kept carry it, and a new filter takes a new one. A dropped filter keeps its own
    /// until its UNSUBACK. Otherwise none, the messages told apart by their topics.
    fn identify(&mut self) {
        let from = &self.from;
        let topics = &self.s.conf.topics;
        let st = &mut self.subs;
        st.next_id = from.next_id.max(1);
        for id in from.ids.values() {
            st.next_id = st.next_id.max(id.saturating_add(1));
        }
        st.given = st.next_id;
        if !self.c.subscription_ids_available() {
            return;
        }
        st.use_ids = true;
        for f in &st.filters {
            let mut id = from.ids.get(f).copied().unwrap_or(0);
            if id == 0 && topics.contains(f) {
                id = st.next_id;
                st.next_id = st.next_id.saturating_add(1);
            }
            if id > 0 {
                st.ids.insert(f.clone(), id);
            }
        }
        st.current = topics
            .iter()
            .map(|f| st.ids.get(f).copied().unwrap_or(0))
            .collect();
    }

    /// The requests of the run: the filters dropped unsubscribed, then `topics` subscribed,
    /// each in a SUBSCRIBE of its own, of its identifier, when the run uses them.
    fn requests(&self) -> VecDeque<Req> {
        let mut q = VecDeque::new();
        if !self.subs.dropped.is_empty() {
            q.push_back(Req::Unsub(self.subs.dropped.clone()));
        }
        let subs = self.s.subscriptions();
        if self.subs.use_ids {
            for mut sub in subs {
                sub.id = self.subs.ids.get(&sub.filter).copied().unwrap_or(0);
                q.push_back(Req::Sub(vec![sub]));
            }
        } else {
            q.push_back(Req::Sub(subs));
        }
        q
    }

    /// Whether a message is of the filters dropped alone, queued before their UNSUBSCRIBE: it
    /// is acknowledged and not emitted. When it carries subscription identifiers, it is when
    /// none of them is a filter's of `topics` and each was given before: a dropped filter's,
    /// since none is given twice. Its topic is checked only when it carries none, or one akit
    /// did not give: then it is when it matches a filter dropped and none of `topics`.
    fn unwanted(&self, m: &Message) -> bool {
        let st = &self.subs;
        if st.use_ids && !m.subscription_ids.is_empty() {
            let mut ours = true;
            for id in &m.subscription_ids {
                if st.current.contains(id) {
                    return false;
                }
                ours = ours && *id < st.given;
            }
            if ours {
                return true;
            }
        }
        let matches = |fs: &[String]| fs.iter().any(|f| match_topic(f, &m.topic));
        !st.dropped.is_empty() && matches(&st.dropped) && !matches(&self.s.conf.topics)
    }

    /// Emits a message's records, the last carrying the position its acknowledgement waits for.
    fn emit(&mut self, m: &Message) -> Result<(), String> {
        let recs = if self.unwanted(m) {
            Vec::new()
        } else {
            self.s.records(m)
        };
        self.seq = self.seq.saturating_add(1);
        let free = recs.is_empty();
        self.waiting.push_back(Pending {
            seq: self.seq,
            qos: m.qos,
            id: m.id,
            free,
        });
        if free {
            return Ok(());
        }
        let pos = self.position(self.seq);
        let n = recs.len();
        let tx = if n > 1 {
            format!("mqtt-{}-{}", self.sess.run, self.seq)
        } else {
            String::new()
        };
        for (i, mut r) in recs.into_iter().enumerate() {
            let last = i.saturating_add(1) == n;
            r.tx = Tx {
                id: tx.clone(),
                first: !tx.is_empty() && i == 0,
                last: !tx.is_empty() && last,
            };
            r.position = last.then(|| pos.clone());
            self.run.emit(r).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn release(&mut self) -> Result<(), Error> {
        let want = self.sess.want.load(Ordering::Acquire);
        release(&mut self.c, &mut self.waiting, want, true)
    }

    /// Reads until `ctx` is done, the connection is lost, or, in a job, no message came for
    /// `idle` and every one read is acknowledged.
    fn read(&mut self, ctx: &Ctx, io: &Ctx) -> End {
        let mut reqs = self.requests();
        let mut cur: Option<(u16, bool, Instant)> = None;
        let mut subscribed = false;
        let mut idle_at: Option<Instant> = None;
        let mut pos_at: Option<Instant> = None;
        let idle = self.s.conf.idle();
        let timeout = self.s.cfg.timeout;
        loop {
            if ctx.is_done() {
                return End::Kept(akit_sync::Stopped.to_string());
            }
            if let Err(e) = self.release() {
                return End::Closed(e.to_string());
            }
            if cur.is_none() && !subscribed {
                match reqs.pop_front() {
                    Some(r) => {
                        let (sent, unsub) = match &r {
                            Req::Unsub(fs) => (self.c.send_unsubscribe(fs), true),
                            Req::Sub(subs) => (self.c.send_subscribe(subs), false),
                        };
                        match sent {
                            Ok(id) => cur = Some((id, unsub, after(timeout))),
                            Err(e) => return End::Closed(e.to_string()),
                        }
                    }
                    None => {
                        subscribed = true;
                        if self.run.once {
                            idle_at = Some(after(idle));
                        }
                        // A filter set, or identifiers, the checkpoint does not hold yet are
                        // handed on in a position-only record, which the pipeline takes once
                        // nothing was emitted for its checkpoint interval. A message's record
                        // carries them too.
                        if self.from.filters != self.s.conf.topics
                            || self.from.ids != self.subs.ids
                            || self.from.next_id != self.subs.next_id
                        {
                            pos_at = Some(Instant::now());
                        }
                    }
                }
            }
            let mut until = after(FAR);
            for t in [cur.map(|c| c.2), idle_at, pos_at].into_iter().flatten() {
                until = until.min(t);
            }
            match self.c.poll(io, until) {
                Ok(Some(m)) => {
                    if let Err(e) = self.emit(&m) {
                        return End::Kept(e);
                    }
                    pos_at = None;
                    if idle_at.is_some() {
                        idle_at = Some(after(idle));
                    }
                }
                Ok(None) => {}
                Err(Error::Stopped) => return End::Kept(akit_sync::Stopped.to_string()),
                Err(e) => return End::Closed(e.to_string()),
            }
            if let Some((id, unsub, deadline)) = cur {
                match self.c.answer(id) {
                    Some(Ok(_)) => {
                        cur = None;
                        if unsub {
                            self.subs.filters.clone_from(&self.s.conf.topics);
                            for f in &self.subs.dropped {
                                self.subs.ids.remove(f);
                            }
                        }
                    }
                    Some(Err(e)) => return End::Closed(e.to_string()),
                    None if Instant::now() >= deadline => {
                        return End::Closed(format!(
                            "mqtt: no answer to {} in time",
                            if unsub { "UNSUBSCRIBE" } else { "SUBSCRIBE" }
                        ));
                    }
                    None => {}
                }
            }
            if pos_at.is_some_and(|t| Instant::now() >= t) {
                let mut taken = false;
                let pos = self.position(self.seq);
                if let Err(e) = self.run.emit_position(|| {
                    taken = true;
                    pos
                }) {
                    return End::Kept(e.to_string());
                }
                pos_at = if taken {
                    None
                } else {
                    Some(after(POSITION_RETRY))
                };
            }
            if idle_at.is_some_and(|t| Instant::now() >= t) {
                return self.finish(ctx, io);
            }
        }
    }

    /// Waits, in a job, until every message emitted is acknowledged. Messages that come
    /// meanwhile are not emitted, nor acknowledged: the session keeps them for the next run.
    fn finish(&mut self, ctx: &Ctx, io: &Ctx) -> End {
        loop {
            if ctx.is_done() {
                return End::Kept(akit_sync::Stopped.to_string());
            }
            if let Err(e) = self.release() {
                return End::Closed(e.to_string());
            }
            if self.waiting.is_empty() {
                return End::Done;
            }
            match self.c.poll(io, after(FAR)) {
                Ok(_) => {}
                Err(Error::Stopped) => return End::Kept(akit_sync::Stopped.to_string()),
                Err(e) => return End::Closed(e.to_string()),
            }
        }
    }
}

impl Drop for MqttSource {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Source for MqttSource {
    /// Connects, resuming the session, unsubscribes from the filters the checkpoint names and
    /// `topics` no longer does, subscribes, and emits the messages as they come, until `ctx` is
    /// done or the connection is lost. Its connection stays up after `ctx` is done, so that the
    /// records the sinks write then are acknowledged still, until the next run or the source
    /// goes.
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        self.stop();
        let from = run
            .from
            .as_deref()
            .and_then(|f| Position::unmarshal(f).ok())
            .unwrap_or_default();
        let c = crate::connect(&self.net, &self.cfg, &self.conf.conn.servers, ctx)
            .map_err(|e| e.to_string())?;
        let mut subs = Subs {
            filters: self.conf.topics.clone(),
            ..Subs::default()
        };
        if c.session_present() {
            for f in &from.filters {
                if !self.conf.topics.contains(f) {
                    subs.dropped.push(f.clone());
                }
            }
            subs.filters.extend(subs.dropped.iter().cloned());
        }
        let sess = Arc::new(Session {
            run: crate::random_hex(6),
            want: AtomicU64::new(0),
            waker: c.waker(),
            parked: Mutex::new(None),
        });
        *lock(&self.sess) = Some(Arc::clone(&sess));
        let mut rd = Reader {
            s: self,
            run,
            sess,
            c,
            subs,
            seq: 0,
            waiting: VecDeque::new(),
            from,
        };
        rd.identify();
        // The filters subscribed are the checkpoint from the start: a run killed before its
        // first message is acknowledged still knows them.
        if let Err(e) = run.save_start(&rd.position(0)) {
            rd.c.close();
            *lock(&self.sess) = None;
            return Err(e);
        }
        // Past the start, the connection's I/O is not stopped by the pipeline's end, which
        // wakes the run instead: the run ends and the connection stays for acknowledgements
        // that come late.
        let io = Ctx::new();
        let waker = rd.sess.waker.clone();
        let key = ctx.on_cancel(move || waker.wake());
        let end = rd.read(ctx, &io);
        if let Some(k) = key {
            ctx.forget(k);
        }
        let Reader {
            mut c,
            sess,
            mut waiting,
            ..
        } = rd;
        match end {
            End::Kept(e) => {
                let mut parked = lock(&sess.parked);
                let want = sess.want.load(Ordering::Acquire);
                let _ = release(&mut c, &mut waiting, want, false);
                *parked = Some(Parked { client: c, waiting });
                Err(e)
            }
            End::Closed(e) => {
                c.close();
                self.forget(&sess);
                Err(e)
            }
            End::Done => {
                c.close();
                self.forget(&sess);
                Ok(())
            }
        }
    }

    /// Has the run's thread acknowledge every message up to `position`'s; once the run has
    /// ended, they are queued on its connection here, without waiting.
    fn acknowledged(&self, position: &str) {
        let Ok(at) = Position::unmarshal(position) else {
            return;
        };
        let Some(sess) = lock(&self.sess).clone() else {
            return;
        };
        if sess.run != at.run || sess.want.fetch_max(at.seq, Ordering::AcqRel) >= at.seq {
            return;
        }
        let mut parked = lock(&sess.parked);
        match parked.as_mut() {
            Some(p) => {
                let _ = release(&mut p.client, &mut p.waiting, at.seq, false);
            }
            None => sess.waker.wake(),
        }
    }

    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }
}

impl MqttSource {
    /// Lets the session go, if it is still the source's.
    fn forget(&self, sess: &Arc<Session>) {
        let mut g = lock(&self.sess);
        if g.as_ref().is_some_and(|s| Arc::ptr_eq(s, sess)) {
            *g = None;
        }
    }
}
