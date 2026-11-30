//! An in-memory Pulsar (fit's `sync/pulsar/fake_test.go`): topics of partitions, each a log of
//! entries of messages, behind the connectors' [`Api`]; its errors set by the tests.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::type_complexity
)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use akit_sync::Ctx;

use crate::wire::{
    Compression, Error, InitialPosition, Kind, LATEST_ID, Message, MessageId, ProducerMessage,
    SubscribeOptions,
};
use crate::{Api, ConsumerApi, Dialer, ProducerApi};

pub(crate) type SendErr = Arc<dyn Fn(&str, bool) -> Option<Error> + Send + Sync>;
pub(crate) type OnSubscribe = Arc<dyn Fn(&str, &SubscribeOptions) -> Option<Error> + Send + Sync>;
pub(crate) type OnLast = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
pub(crate) struct FState {
    /// By the topic's full name; 0 not partitioned.
    pub(crate) partitions: HashMap<String, u32>,
    /// By the partition's name.
    pub(crate) logs: HashMap<String, Vec<Message>>,
    pub(crate) entries: HashMap<String, i64>,
    /// Durable subscriptions' entries, by partition and name.
    pub(crate) acked: HashMap<String, i64>,
    pub(crate) acks: Vec<MessageId>,
    notifies: Vec<Arc<crate::wire::Notify>>,
    pub(crate) dial_err: Option<Error>,
    pub(crate) meta_err: Option<Error>,
    pub(crate) producer_err: Option<Error>,
    pub(crate) sub_err: Option<Error>,
    pub(crate) last_err: Option<Error>,
    pub(crate) recv_err: Option<Error>,
    pub(crate) ack_err: Option<Error>,
    /// A send's error, at once (`true`) or as its result.
    pub(crate) send_err: Option<SendErr>,
    /// Runs before each subscription.
    pub(crate) on_subscribe: Option<OnSubscribe>,
    /// Runs after each `last_message_id` has read its partition's end.
    pub(crate) on_last: Option<OnLast>,
    pub(crate) produced: Vec<Vec<ProducerMessage>>,
    pub(crate) stats: usize,
}

/// The in-memory Pulsar.
#[derive(Default)]
pub(crate) struct Fake {
    st: Mutex<FState>,
    pub(crate) closed: AtomicUsize,
}

pub(crate) fn err(s: &str) -> Error {
    Error::other(s)
}

impl Fake {
    pub(crate) fn new() -> Arc<Fake> {
        Arc::new(Fake::default())
    }

    pub(crate) fn st(&self) -> MutexGuard<'_, FState> {
        self.st.lock().unwrap()
    }

    /// Its dialer: the fake itself, unless `dial_err` is set.
    pub(crate) fn dialer(self: &Arc<Self>) -> Dialer {
        let f = Arc::clone(self);
        Arc::new(move || {
            if let Some(e) = f.st().dial_err.clone() {
                return Err(e);
            }
            let c: Arc<dyn Api> = Arc::new(FakeApi(Arc::clone(&f)));
            Ok(c)
        })
    }

    /// Appends an entry of `msgs` to `part`, as `name` sent them.
    pub(crate) fn add(&self, part: &str, name: &str, msgs: &[ProducerMessage]) -> MessageId {
        let mut st = self.st();
        let e = *st.entries.get(part).unwrap_or(&0);
        st.entries.insert(part.to_owned(), e + 1);
        let n = msgs.len() as i32;
        for (i, m) in msgs.iter().enumerate() {
            let mut id = MessageId {
                ledger: 1,
                entry: e,
                partition: -1,
                batch_index: i as i32,
                batch_size: n,
            };
            if n == 1 {
                id.batch_index = -1;
                id.batch_size = 0;
            }
            let pm = Message {
                id,
                key: m.key.clone(),
                payload: (!m.null).then(|| m.payload.clone()),
                properties: m.properties.clone(),
                producer_name: name.to_owned(),
                event_time: m.event_time,
                publish_time: 1_700_000_000_000,
                ..Message::default()
            };
            st.logs.entry(part.to_owned()).or_default().push(pm);
        }
        st.produced.push(msgs.to_vec());
        let notifies = st.notifies.clone();
        drop(st);
        for n in notifies {
            n.bump();
        }
        MessageId::entry(1, e)
    }

    pub(crate) fn count(&self, part: &str) -> usize {
        self.st().logs.get(part).map_or(0, Vec::len)
    }
}

/// The fake as a client.
pub(crate) struct FakeApi(pub(crate) Arc<Fake>);

impl Api for FakeApi {
    fn partitioned_metadata(&self, _: &Ctx, topic: &str) -> Result<u32, Error> {
        let st = self.0.st();
        if let Some(e) = &st.meta_err {
            return Err(e.clone());
        }
        Ok(st.partitions.get(topic).copied().unwrap_or(0))
    }

    fn create_producer(
        &self,
        _: &Ctx,
        topic: &str,
        name: &str,
        _: Compression,
    ) -> Result<Box<dyn ProducerApi>, Error> {
        if let Some(e) = self.0.st().producer_err.clone() {
            return Err(e);
        }
        Ok(Box::new(FakeProducer {
            fake: Arc::clone(&self.0),
            part: topic.to_owned(),
            name: name.to_owned(),
            closed: false,
            results: HashMap::new(),
            seq: 0,
        }))
    }

    fn subscribe(
        &self,
        _: &Ctx,
        topic: &str,
        o: &SubscribeOptions,
    ) -> Result<Arc<dyn ConsumerApi>, Error> {
        let (sub_err, on_sub) = {
            let st = self.0.st();
            (st.sub_err.clone(), st.on_subscribe.clone())
        };
        if let Some(e) = sub_err {
            return Err(e);
        }
        if let Some(h) = on_sub {
            if let Some(e) = h(topic, o) {
                return Err(e);
            }
        }
        let mut st = self.0.st();
        let log = st.logs.get(topic).cloned().unwrap_or_default();
        let first_after = |e: i64| log.iter().position(|m| m.id.entry > e).unwrap_or(log.len());
        let mut next = 0;
        if o.durable {
            if let Some(&e) = st.acked.get(&format!("{topic}|{}", o.subscription)) {
                next = first_after(e);
            } else if o.initial == InitialPosition::Latest {
                next = log.len();
            }
        } else if let Some(s) = o.start {
            if s.ledger < 0 {
            } else if s.ledger == LATEST_ID.ledger {
                next = log.len();
            } else if s.batch_index >= 0 {
                next = first_after(s.entry - 1);
            } else {
                next = first_after(s.entry);
            }
        }
        if let Some(n) = &o.notify {
            st.notifies.push(Arc::clone(n));
        }
        drop(st);
        Ok(Arc::new(FakeConsumer {
            fake: Arc::clone(&self.0),
            part: topic.to_owned(),
            sub: o.subscription.clone(),
            next: Mutex::new(next),
            closed: AtomicBool::new(false),
        }))
    }

    fn close(&self) {
        self.0.closed.fetch_add(1, Ordering::AcqRel);
    }
}

pub(crate) struct FakeProducer {
    fake: Arc<Fake>,
    part: String,
    name: String,
    closed: bool,
    results: HashMap<u64, Result<MessageId, Error>>,
    seq: u64,
}

impl ProducerApi for FakeProducer {
    fn name(&self) -> &str {
        &self.name
    }

    fn send(&mut self, msgs: &[ProducerMessage]) -> Result<u64, Error> {
        if self.closed {
            return Err(Error::closed(""));
        }
        let send_err = self.fake.st().send_err.clone();
        if let Some(se) = &send_err {
            if let Some(e) = se(&self.part, true) {
                return Err(e);
            }
        }
        let seq = self.seq;
        self.seq += msgs.len() as u64;
        if let Some(se) = &send_err {
            if let Some(e) = se(&self.part, false) {
                self.results.insert(seq, Err(e));
                return Ok(seq);
            }
        }
        let id = self.fake.add(&self.part, &self.name, msgs);
        self.results.insert(seq, Ok(id));
        Ok(seq)
    }

    fn receipt(&mut self, ctx: &Ctx, seq: u64) -> Result<MessageId, Error> {
        if ctx.is_done() {
            return Err(Error::new(
                Kind::Stopped,
                "pulsar: the pipeline is stopping",
            ));
        }
        self.results
            .remove(&seq)
            .unwrap_or_else(|| Err(err("no such send")))
    }

    fn close(&mut self, _: &Ctx) {
        self.closed = true;
    }
}

pub(crate) struct FakeConsumer {
    fake: Arc<Fake>,
    part: String,
    sub: String,
    next: Mutex<usize>,
    pub(crate) closed: AtomicBool,
}

impl FakeConsumer {
    pub(crate) fn of(fake: &Arc<Fake>) -> FakeConsumer {
        FakeConsumer {
            fake: Arc::clone(fake),
            part: String::new(),
            sub: String::new(),
            next: Mutex::new(0),
            closed: AtomicBool::new(false),
        }
    }
}

impl ConsumerApi for FakeConsumer {
    fn try_receive(&self) -> Result<Option<Message>, Error> {
        let st = self.fake.st();
        if let Some(e) = &st.recv_err {
            return Err(e.clone());
        }
        let mut next = self.next.lock().unwrap();
        let Some(m) = st.logs.get(&self.part).and_then(|l| l.get(*next)) else {
            return Ok(None);
        };
        *next += 1;
        Ok(Some(m.clone()))
    }

    fn receive(&self, ctx: &Ctx, deadline: Option<Instant>) -> Result<Message, Error> {
        loop {
            if let Some(m) = self.try_receive()? {
                return Ok(m);
            }
            if ctx.is_done() {
                return Err(Error::new(
                    Kind::Stopped,
                    "pulsar: the pipeline is stopping",
                ));
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(Error::new(Kind::Timeout, "no message in time"));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn ack_cumulative(&self, id: &MessageId) -> Result<(), Error> {
        let mut st = self.fake.st();
        if let Some(e) = &st.ack_err {
            return Err(e.clone());
        }
        st.acks.push(*id);
        st.acked
            .insert(format!("{}|{}", self.part, self.sub), id.entry);
        Ok(())
    }

    fn last_message_id(&self, _: &Ctx) -> Result<MessageId, Error> {
        let (id, on_last) = {
            let st = self.fake.st();
            if let Some(e) = &st.last_err {
                return Err(e.clone());
            }
            // As a broker does, the last message of a batch, by its index.
            let id = st
                .logs
                .get(&self.part)
                .and_then(|l| l.last())
                .map_or(MessageId::entry(1, -1), |m| m.id);
            (id, st.on_last.clone())
        };
        if let Some(h) = on_last {
            h(&self.part);
        }
        Ok(id)
    }

    fn backlog(&self, _: &Ctx) -> Result<u64, Error> {
        let mut st = self.fake.st();
        st.stats += 1;
        let n = st.logs.get(&self.part).map_or(0, Vec::len);
        Ok((n - (*self.next.lock().unwrap()).min(n)) as u64)
    }

    fn close(&self, _: &Ctx) {
        self.closed.store(true, Ordering::Release);
    }
}
