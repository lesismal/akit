//! The source `nats` (fit's `source.go`): a JetStream stream read through a durable pull
//! consumer, each message acknowledged once every sink has it (the pipeline tells the source,
//! [`Source::acknowledged`], and the source's thread sends the acknowledgement, woken in its
//! wait), the stream sequence in the record's position and the checkpoint; or core subjects, at
//! most once.
//!
//! The client is the source's, kept between runs (fit's holder): the run's thread owns it while
//! it runs, and it waits in the source once the run has ended, an acknowledgement that comes then
//! sent on it at once.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use akit_config::sync::NatsSource as Conf;
use akit_config::value::{Value as J, parse};
use akit_sync::json::append_string;
use akit_sync::{
    Codec, Ctx, Field, LAG_MESSAGES, Op, Origin, Record, Run, Source, Stopped, Tx, Value,
};

use crate::wire::{
    self, Client, ConsumerConfig, ConsumerInfo, ERR_CONSUMER_NOT_FOUND, Error, Event, FetchRequest,
    Meta, Msg, StreamInfo, parse_meta,
};
use crate::{Engine, KEY_HEADER};

/// Where a message emitted is in its acknowledgement (fit's `ackState`). It is kept after its
/// acknowledgement is sent, so that a delivery of it again, which the server sent before it took
/// the acknowledgement, is known and not emitted twice: until the server answers the
/// acknowledgement (confirmed), and then until the pull asked for after the answer is taken
/// whole, as a pull asked for after the server took it cannot bring it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AckState {
    /// The sinks do not have it yet, or its acknowledgement failed.
    Waiting,
    /// Its acknowledgement sent.
    Sent,
    /// The server answered its acknowledgement.
    Confirmed,
    /// Confirmed before a pull was asked for: let go at the next.
    Settled,
}

/// A message emitted, to acknowledge once the sinks have its sequence.
#[derive(Debug, Clone)]
struct PendingAck {
    seq: u64,
    reply: String,
    state: AckState,
}

/// The messages emitted until their acknowledgement is settled, and the stream sequence every
/// sink has, which [`Source::acknowledged`] raises.
#[derive(Debug, Default)]
struct Acks {
    pending: Vec<PendingAck>,
    acked: u64,
    policy: String,
}

/// What the source shares with the pipeline's thread: the acknowledgements, and the client, the
/// run's while one runs (`running`, its waker) and the source's between runs.
#[derive(Default)]
struct Shared {
    acks: Mutex<Acks>,
    idle: Mutex<Idle>,
}

#[derive(Default)]
struct Idle {
    /// The client between runs.
    client: Option<Client>,
    /// The run's waker, while a run owns the client.
    running: Option<wire::Waker>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The source `nats`.
pub struct NatsSource {
    conf: Conf,
    cfg: wire::Config,
    engine: Engine,
    codec: Arc<dyn Codec>,
    sh: Shared,
}

impl std::fmt::Debug for NatsSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NatsSource")
            .field("stream", &self.conf.stream)
            .field("consumer", &self.conf.consumer)
            .field("core", &self.conf.core)
            .finish_non_exhaustive()
    }
}

/// The source's position: the stream sequence of the last message read (fit's `position`).
#[derive(Debug, Default, PartialEq, Eq)]
struct Position {
    stream: String,
    seq: u64,
}

impl Position {
    /// As Go's `json.Marshal` writes fit's struct.
    fn marshal(&self) -> String {
        let mut b = String::from("{\"stream\":");
        append_string(&mut b, &self.stream);
        b.push_str(",\"seq\":");
        b.push_str(&self.seq.to_string());
        b.push('}');
        b
    }

    /// As Go reads fit's: names in any case, other members ignored.
    fn unmarshal(s: &str) -> Result<Position, String> {
        let J::Object(m) = parse(s).map_err(|e| e.to_string())? else {
            return Err("not an object".to_owned());
        };
        let mut p = Position::default();
        for (k, v) in m {
            match (k.to_ascii_lowercase().as_str(), v) {
                ("stream", J::String(s)) => p.stream = s,
                ("seq", J::Number(n)) => p.seq = n.parse().map_err(|_| format!("seq {n}"))?,
                ("stream" | "seq", J::Null) => {}
                ("stream" | "seq", other) => return Err(format!("{k}: {other:?}")),
                _ => {}
            }
        }
        Ok(p)
    }
}

/// Why `take` stops a pull's messages: a delivery of a consumer the source made is not the one
/// after the last taken (fit's `errLost`).
struct Lost;

impl NatsSource {
    /// The source of `conf`, its connection by `cfg` on `engine`, its messages made records by
    /// `codec`.
    #[must_use]
    pub fn new(conf: Conf, cfg: wire::Config, engine: Engine, codec: Arc<dyn Codec>) -> NatsSource {
        NatsSource {
            conf,
            cfg,
            engine,
            codec,
            sh: Shared::default(),
        }
    }

    fn wire_config(&self) -> wire::Config {
        let mut cfg = self.cfg.clone();
        if self.conf.core {
            cfg.max_held = self.conf.buffer();
        } else {
            // A pull's messages wait in the client while an acknowledgement's answer is read.
            cfg.max_held = cfg.max_held.max(self.conf.batch().saturating_add(1));
        }
        cfg
    }

    fn timeout(&self) -> Duration {
        self.conf.conn.timeout()
    }

    /// Connects, and, with JetStream, reads the stream's info and the consumer's, unless it is
    /// to be made (fit's `Test`).
    ///
    /// # Errors
    ///
    /// The connection's, or the stream or consumer not there.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c =
            Client::dial(self.engine.net()?, self.wire_config(), ctx).map_err(|e| e.to_string())?;
        let s = &self.conf;
        let r = (|| {
            if s.core {
                return c.flush(ctx).map_err(|e| e.to_string());
            }
            c.stream_info(ctx, &s.stream)
                .map_err(|e| format!("nats: stream {}: {e}", s.stream))?;
            match c.consumer_info(ctx, &s.stream, &s.consumer) {
                Ok(_) => Ok(()),
                Err(e) if s.create_consumer && e.is_api(ERR_CONSUMER_NOT_FOUND) => Ok(()),
                Err(e) => Err(format!(
                    "nats: consumer {} of {}: {e}",
                    s.consumer, s.stream
                )),
            }
        })();
        c.close();
        r
    }

    /// The client: the one kept from the last run, or a new one.
    fn client(&self, ctx: &Ctx) -> Result<Client, String> {
        if let Some(c) = lock(&self.sh.idle).client.take() {
            return Ok(c);
        }
        Client::dial(self.engine.net()?, self.wire_config(), ctx).map_err(|e| e.to_string())
    }

    /// A consumer made's config, after sequence `after` when it is not 0 (fit's
    /// `consumerConfig`).
    fn consumer_config(&self, after: u64) -> ConsumerConfig {
        let s = &self.conf;
        let mut cc = ConsumerConfig {
            durable: s.consumer.clone(),
            ack_policy: "all".to_owned(),
            ack_wait: i64::try_from(s.ack_wait().as_nanos()).unwrap_or(i64::MAX),
            max_ack_pending: i64::try_from(s.max_ack_pending()).unwrap_or(i64::MAX),
            replay_policy: "instant".to_owned(),
            deliver_policy: "all".to_owned(),
            ..ConsumerConfig::default()
        };
        if after > 0 {
            "by_start_sequence".clone_into(&mut cc.deliver_policy);
            cc.opt_start_seq = after.saturating_add(1);
        } else if s.start_new {
            "new".clone_into(&mut cc.deliver_policy);
        }
        match s.subjects.as_slice() {
            [] => {}
            [one] => cc.filter_subject.clone_from(one),
            many => cc.filter_subjects = many.to_vec(),
        }
        cc
    }

    fn acked_seq(&self) -> u64 {
        lock(&self.sh.acks).acked
    }

    /// Keeps a message to acknowledge, in sequence order, and reports whether it was kept
    /// already (emitted, and delivered again, its new reply kept in place of the old), and
    /// whether its acknowledgement was sent already, before this delivery (fit's `addPending`).
    fn add_pending(&self, seq: u64, reply: &str) -> (bool, bool) {
        let mut a = lock(&self.sh.acks);
        let i = a.pending.partition_point(|p| p.seq < seq);
        if let Some(p) = a.pending.get_mut(i)
            && p.seq == seq
        {
            reply.clone_into(&mut p.reply);
            return (true, p.state != AckState::Waiting);
        }
        a.pending.insert(
            i,
            PendingAck {
                seq,
                reply: reply.to_owned(),
                state: AckState::Waiting,
            },
        );
        (false, false)
    }

    /// Lets go of the messages whose acknowledgement the server answered before the last pull was
    /// asked for, that pull taken whole, and marks those answered since (fit's `settle`).
    fn settle(&self) {
        let mut a = lock(&self.sh.acks);
        a.pending.retain_mut(|p| match p.state {
            AckState::Settled => false,
            AckState::Confirmed => {
                p.state = AckState::Settled;
                true
            }
            _ => true,
        });
    }

    /// Acknowledges what the sinks have (fit's `acker`): under ack policy all, the last message
    /// alone, which covers those before it; under explicit, each. With `sync`, the last asks for
    /// the server's answer, which comes once the server took it and those before it; until then,
    /// and until a pull asked for after it is taken whole, the messages are kept. Without (the
    /// run has ended), it is sent and not waited for. Under ack policy none, nothing is
    /// delivered again.
    fn send_acks(&self, c: &mut Client, ctx: &Ctx, sync: bool) {
        let (mut due, policy) = {
            let mut a = lock(&self.sh.acks);
            let acked = a.acked;
            let n = a.pending.partition_point(|p| p.seq <= acked);
            if a.policy == "none" {
                a.pending.drain(..n);
                return;
            }
            let mut due = Vec::new();
            for p in a.pending.iter_mut().take(n) {
                if p.state == AckState::Waiting {
                    p.state = AckState::Sent;
                    due.push(p.reply.clone());
                }
            }
            (due, a.policy.clone())
        };
        let Some(last) = due.pop() else {
            return;
        };
        if policy != "all" {
            for r in &due {
                let _ = c.publish_now(r, "", None, b"+ACK");
            }
        }
        let ok = if sync {
            c.ack_sync(ctx, &last).is_ok()
        } else {
            c.publish_now(&last, "", None, b"+ACK").is_ok()
        };
        let state = match (ok, sync) {
            (true, true) => AckState::Confirmed,
            (true, false) => AckState::Sent,
            // Sent again at the next wake, or delivered again.
            (false, _) => AckState::Waiting,
        };
        let mut a = lock(&self.sh.acks);
        for p in &mut a.pending {
            if p.state == AckState::Sent {
                p.state = state;
            }
        }
    }

    /// Reads core subjects until `ctx` is done (fit's `runCore`).
    fn run_core(&self, ctx: &Ctx, c: &mut Client, run: &Run<'_>) -> Result<(), String> {
        if run.once {
            return Err(
                "nats: core subjects have no end to read to: a job needs mode jetstream".to_owned(),
            );
        }
        let mut sids = Vec::new();
        let res = (|| {
            for subj in &self.conf.subjects {
                sids.push(
                    c.subscribe(ctx, subj, &self.conf.queue)
                        .map_err(|e| e.to_string())?,
                );
            }
            loop {
                match c.next(ctx) {
                    Ok(Event::Msg(_, m)) => {
                        for r in self.records(&m, None) {
                            run.emit(r).map_err(|e| e.to_string())?;
                        }
                    }
                    Ok(Event::Woken) => {}
                    Err(Error::Stopped) => return Err(Stopped.to_string()),
                    Err(e) => return Err(e.to_string()),
                }
            }
        })();
        for sid in sids {
            c.unsubscribe(sid);
        }
        res
    }

    /// A message's records, at least one: a message record of a codec's error (fit's
    /// `records`).
    fn records(&self, m: &Msg, meta: Option<&Meta>) -> Vec<Record> {
        let s = &self.conf;
        let mut recs = Vec::new();
        let res = self.codec.decode(&m.data, &mut |r| recs.push(r));
        if res.is_err() || recs.is_empty() {
            let why = res
                .err()
                .unwrap_or_else(|| "the codec made no record of it".to_owned());
            recs.clear();
            let mut r = Record::default();
            r.op = Some(Op::Message);
            r.after = Value::Map(vec![
                Field::new("value", Value::Bytes(m.data.clone())),
                Field::new("error", Value::String(why)),
            ]);
            recs.push(r);
        }
        let md = metadata(m, meta);
        let n = recs.len();
        let tx_id = if n > 1 {
            match meta {
                Some(meta) => format!("{}@{}", s.stream, meta.stream_seq),
                None => m.subject.clone(),
            }
        } else {
            String::new()
        };
        let key = m
            .header
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(KEY_HEADER))
            .map(|(_, v)| v.clone());
        for (i, r) in recs.iter_mut().enumerate() {
            "nats".clone_into(&mut r.source);
            r.position = None;
            r.origin = match meta {
                Some(meta) => Origin {
                    stream: s.stream.clone(),
                    n: [meta.stream_seq, u64::try_from(i).unwrap_or(u64::MAX), 0, 0],
                },
                None => Origin::default(),
            };
            if !s.namespace.is_empty() || r.namespace.is_empty() {
                r.namespace = if s.namespace.is_empty() {
                    m.subject.clone()
                } else {
                    s.namespace.clone()
                };
            }
            if r.key.is_null()
                && let Some(k) = &key
            {
                r.key = Value::String(k.clone());
            }
            if r.commit_time.is_none()
                && let Some(meta) = meta
            {
                r.commit_time = Some(meta.timestamp);
            }
            r.tx = if tx_id.is_empty() {
                Tx::default()
            } else {
                Tx {
                    id: if r.tx.id.is_empty() {
                        tx_id.clone()
                    } else {
                        r.tx.id.clone()
                    },
                    first: i == 0,
                    last: i.saturating_add(1) == n,
                }
            };
            match &r.after {
                Value::Map(_) | Value::Null => {
                    if !s.metadata_field.is_empty() {
                        r.after = with_fields(
                            &r.after,
                            &[Field::new(&s.metadata_field, Value::Map(md.clone()))],
                        );
                    } else if r.op == Some(Op::Message) {
                        r.after = with_fields(&r.after, &md);
                    }
                }
                _ => {}
            }
        }
        recs
    }
}

/// What a message's record says of it (fit's `metadata`): its subject, headers (by name, sorted,
/// several values an array), and, from JetStream, its stream, sequence and time.
fn metadata(m: &Msg, meta: Option<&Meta>) -> Vec<Field> {
    let mut md = vec![Field::new("subject", Value::String(m.subject.clone()))];
    if !m.header.is_empty() {
        let mut names: Vec<&str> = m.header.iter().map(|(k, _)| k.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        let hs = names
            .into_iter()
            .map(|k| {
                let vs: Vec<Value> = m
                    .header
                    .iter()
                    .filter(|(n, _)| n == k)
                    .map(|(_, v)| Value::String(v.clone()))
                    .collect();
                let v = match <[Value; 1]>::try_from(vs) {
                    Ok([one]) => one,
                    Err(vs) => Value::Array(vs),
                };
                Field::new(k, v)
            })
            .collect();
        md.push(Field::new("headers", Value::Map(hs)));
    }
    if let Some(meta) = meta {
        md.push(Field::new("stream", Value::String(meta.stream.clone())));
        md.push(Field::new("sequence", Value::Uint(meta.stream_seq)));
        md.push(Field::new("time", Value::Time(meta.timestamp)));
    }
    md
}

/// `row`, a map or null, with `fields` added after its own, but those it has already (fit's
/// `withFields`).
fn with_fields(row: &Value, fields: &[Field]) -> Value {
    let mut out = row.fields().to_vec();
    for f in fields {
        if row.get(&f.name).is_none() {
            out.push(f.clone());
        }
    }
    Value::Map(out)
}

/// A run of the source on a stream (fit's `reader`).
struct Reader<'a> {
    s: &'a NatsSource,
    run: &'a Run<'a>,
    /// The sequence up to which the sinks have every message, as the checkpoint says.
    done: u64,
    /// The last sequence emitted.
    emitted: u64,
    /// A job's last sequence; 0 in a stream.
    end: u64,
    /// The consumer sequence of the last delivery taken from a consumer the source made;
    /// `check`, whether the next must follow it.
    dseq: u64,
    check: bool,
}

impl Reader<'_> {
    /// Finds the consumer, or makes it, when the run starts (`start`) and when a pull says it is
    /// gone (fit's `consumer`; its decisions 2, 3 and 13). A consumer the source makes delivers
    /// in order from the floor, the sequence up to which the sinks have every message: the
    /// checkpoint's, or the consumer's acknowledgement floor, whichever is later. One that
    /// delivered past its floor messages nobody acknowledged, as a run killed leaves it, is
    /// made again from the floor when a run starts, so that those come again first and in
    /// order. A consumer of the user's own is read as it is, from its acknowledgement floor,
    /// its ack policy explicit (or none). A consumer the source makes is made again too when it
    /// delivered messages this run never read: a gap in its consumer sequence (`fresh`), or,
    /// found again after a pull failed (409), a delivered sequence not the last taken.
    fn consumer(
        &mut self,
        c: &mut Client,
        ctx: &Ctx,
        start: bool,
        fresh: bool,
    ) -> Result<(), String> {
        let s = &self.s.conf;
        let what = || format!("nats: consumer {} of {}", s.consumer, s.stream);
        let got = c.consumer_info(ctx, &s.stream, &s.consumer);
        let mut ci = match got {
            Ok(ci) => Some(ci),
            Err(e) if e.is_api(ERR_CONSUMER_NOT_FOUND) => None,
            Err(e) => return Err(format!("{}: {e}", what())),
        };
        let policy = if !s.create_consumer {
            let Some(ci) = ci else {
                return Err(format!(
                    "nats: no consumer {} of stream {}, and create_consumer is not set",
                    s.consumer, s.stream
                ));
            };
            if ci.ack_policy == "all" {
                return Err(format!(
                    "{}: has ack policy all: one akit does not make needs explicit, or none",
                    what()
                ));
            }
            if start {
                self.done = ci.ack_floor.stream;
            }
            ci.ack_policy
        } else {
            let mut floor = self.done.max(self.s.acked_seq());
            if let Some(ci) = &ci {
                floor = floor.max(ci.ack_floor.stream);
            }
            let stale = |ci: &ConsumerInfo| {
                fresh
                    || (!start && ci.delivered.consumer != self.dseq)
                    || (start && (ci.num_ack_pending > 0 || ci.delivered.stream > floor))
            };
            if ci.as_ref().is_some_and(stale) {
                match c.delete_consumer(ctx, &s.stream, &s.consumer) {
                    Ok(()) => {}
                    Err(e) if e.is_api(ERR_CONSUMER_NOT_FOUND) => {}
                    Err(e) => return Err(format!("{}: {e}", what())),
                }
                ci = None;
            }
            let ci = match ci {
                Some(ci) => ci,
                None => c
                    .create_consumer(ctx, &s.stream, &self.s.consumer_config(floor))
                    .map_err(|e| format!("{}: {e}", what()))?,
            };
            if start {
                self.done = floor.max(ci.ack_floor.stream);
            }
            self.dseq = ci.delivered.consumer;
            self.check = true;
            ci.ack_policy
        };
        if start {
            self.emitted = self.done;
        }
        lock(&self.s.sh.acks).policy = policy;
        Ok(())
    }

    /// Pulls messages until `ctx` is done, or a job's end (fit's `loop`, its decision 4): a pull
    /// takes what the consumer has now (`no_wait`); when it has nothing, a pull of one waits up
    /// to `max_wait`.
    fn pull(&mut self, c: &mut Client, ctx: &Ctx) -> Result<(), String> {
        let s = &self.s.conf;
        let now = FetchRequest {
            batch: s.batch(),
            expires: Duration::ZERO,
            no_wait: true,
        };
        let wait = FetchRequest {
            batch: 1,
            expires: s.max_wait(),
            no_wait: false,
        };
        let bound = s.max_wait().saturating_add(self.s.timeout());
        let mut idle = false;
        loop {
            if ctx.is_done() {
                return Err(Stopped.to_string());
            }
            let req = if idle { wait } else { now };
            self.s.send_acks(c, ctx, true);
            self.s.settle();
            let src = self.s;
            let (msgs, res) = c.fetch(ctx, &s.stream, &s.consumer, req, bound, &mut |c| {
                src.send_acks(c, ctx, true);
            });
            let got = msgs.len();
            idle = got == 0 && !idle;
            if ctx.is_done() {
                return Err(Stopped.to_string());
            }
            let mut lost = false;
            for m in msgs {
                match self.take(c, ctx, &m) {
                    Ok(Ok(())) => {}
                    Ok(Err(Lost)) => {
                        // Those after it come again from the consumer made again.
                        lost = true;
                        break;
                    }
                    Err(e) => return Err(e),
                }
                if self.end > 0 && self.emitted >= self.end {
                    return Ok(());
                }
            }
            if lost {
                self.consumer(c, ctx, false, true)?;
                idle = false;
                continue;
            }
            match res {
                // The consumer was deleted, or its leader moved: found again, or made again
                // after what the sinks have.
                Err(Error::Status(409, _)) => self.consumer(c, ctx, false, false)?,
                Err(Error::Stopped) => return Err(Stopped.to_string()),
                Err(Error::Timeout(_)) => {}
                Err(e) => {
                    return Err(format!(
                        "nats: pull from {} of {}: {e}",
                        s.consumer, s.stream
                    ));
                }
                Ok(()) => {
                    if got == 0 && self.end > 0 && self.finished(c, ctx)? {
                        return Ok(());
                    }
                }
            }
        }
    }

    /// Whether, in a job, the consumer has nothing left to deliver short of the end: no
    /// messages pending, none waiting for an acknowledgement but those emitted (fit's
    /// `finished`). Asked only after a pull that brought nothing.
    fn finished(&mut self, c: &mut Client, ctx: &Ctx) -> Result<bool, String> {
        let s = &self.s.conf;
        let ci = c
            .consumer_info(ctx, &s.stream, &s.consumer)
            .map_err(|e| format!("nats: consumer {} of {}: {e}", s.consumer, s.stream))?;
        let ours = lock(&self.s.sh.acks)
            .pending
            .iter()
            .filter(|p| p.state == AckState::Waiting)
            .count();
        Ok(ci.num_pending == 0 && ci.num_ack_pending <= u64::try_from(ours).unwrap_or(u64::MAX))
    }

    /// Emits a message's records, or, for a message the sinks have, only acknowledges it, and
    /// for one emitted already (delivered again), only keeps its reply to acknowledge it by, or
    /// acknowledges it again when its acknowledgement went before this delivery (fit's `take`).
    fn take(&mut self, c: &mut Client, ctx: &Ctx, m: &Msg) -> Result<Result<(), Lost>, String> {
        let meta = parse_meta(&m.reply).map_err(|e| e.to_string())?;
        if self.check {
            if meta.consumer_seq != self.dseq.saturating_add(1) {
                return Ok(Err(Lost));
            }
            self.dseq = meta.consumer_seq;
        }
        if meta.stream_seq <= self.done {
            c.ack(ctx, &m.reply).map_err(|e| e.to_string())?;
            return Ok(Ok(()));
        }
        let (kept, sent) = self.s.add_pending(meta.stream_seq, &m.reply);
        if sent {
            c.ack(ctx, &m.reply).map_err(|e| e.to_string())?;
            return Ok(Ok(()));
        }
        if kept {
            // Its acknowledgement, once the sinks have it, goes by the new reply.
            return Ok(Ok(()));
        }
        let mut recs = self.s.records(m, Some(&meta));
        self.emitted = self.emitted.max(meta.stream_seq);
        if let Some(r) = recs.last_mut() {
            r.position = Some(
                Position {
                    stream: self.s.conf.stream.clone(),
                    seq: meta.stream_seq,
                }
                .marshal(),
            );
        }
        for r in recs {
            self.run.emit(r).map_err(|e| e.to_string())?;
        }
        self.run.report_lag(
            i64::try_from(meta.pending).unwrap_or(i64::MAX),
            LAG_MESSAGES,
        );
        Ok(Ok(()))
    }
}

impl NatsSource {
    fn read(&self, ctx: &Ctx, c: &mut Client, run: &Run<'_>) -> Result<(), String> {
        if self.conf.core {
            return self.run_core(ctx, c, run);
        }
        let s = &self.conf;
        let from = match run.from.as_deref() {
            Some(f) => {
                let p =
                    Position::unmarshal(f).map_err(|e| format!("nats: the checkpoint {f}: {e}"))?;
                if p.stream != s.stream {
                    return Err(format!(
                        "nats: the checkpoint is of stream {}, not {}",
                        p.stream, s.stream
                    ));
                }
                p
            }
            None => Position::default(),
        };
        {
            let mut a = lock(&self.sh.acks);
            a.pending.clear();
            a.acked = from.seq;
        }
        let mut rd = Reader {
            s: self,
            run,
            done: from.seq,
            emitted: 0,
            end: 0,
            dseq: 0,
            check: false,
        };
        rd.consumer(c, ctx, true, false)?;
        if run.from.is_none() {
            run.save_start(
                &Position {
                    stream: s.stream.clone(),
                    seq: rd.done,
                }
                .marshal(),
            )?;
        }
        if run.once {
            let si: StreamInfo = c
                .stream_info(ctx, &s.stream)
                .map_err(|e| format!("nats: stream {}: {e}", s.stream))?;
            rd.end = si.state.last_seq;
            if rd.end <= rd.emitted {
                return Ok(());
            }
        }
        rd.pull(c, ctx)
    }
}

impl Source for NatsSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Reads the stream from its consumer, or the subjects, until `ctx` is done, or, in a job,
    /// until the stream's last message as it was when the job started.
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut c = self.client(ctx)?;
        lock(&self.sh.idle).running = Some(c.waker());
        // The pipeline's end wakes the client's wait under way (its context is the client's
        // own, so the connection stays for the acknowledgements that come after the run).
        let waker = c.waker();
        let key = ctx.on_cancel(move || waker.wake());
        let res = self.read(ctx, &mut c, run);
        if let Some(k) = key {
            ctx.forget(k);
        }
        // What the sinks acknowledged meanwhile is sent now; what they acknowledge later, as
        // it comes, on the client kept.
        let mut idle = lock(&self.sh.idle);
        self.send_acks(&mut c, &Ctx::new(), false);
        idle.running = None;
        idle.client = Some(c);
        res
    }

    /// Has the messages up to `position`'s sequence acknowledged to the server: by the run's
    /// thread, woken, or, once the run has ended, at once on the client kept.
    fn acknowledged(&self, position: &str) {
        let Ok(p) = Position::unmarshal(position) else {
            return;
        };
        if p.stream != self.conf.stream || self.conf.core {
            return;
        }
        {
            let mut a = lock(&self.sh.acks);
            a.acked = a.acked.max(p.seq);
        }
        let mut idle = lock(&self.sh.idle);
        if let Some(w) = &idle.running {
            w.wake();
        } else if let Some(c) = idle.client.as_mut() {
            self.send_acks(c, &Ctx::new(), false);
        }
    }
}

impl Drop for NatsSource {
    fn drop(&mut self) {
        if let Some(mut c) = lock(&self.sh.idle).client.take() {
            c.close();
        }
    }
}

#[cfg(test)]
impl NatsSource {
    pub(crate) fn conf(&self) -> &Conf {
        &self.conf
    }

    pub(crate) fn acked(&self) -> u64 {
        self.acked_seq()
    }

    pub(crate) fn consumer_config_of(&self, after: u64) -> ConsumerConfig {
        self.consumer_config(after)
    }

    pub(crate) fn add_pending_of(&self, seq: u64, reply: &str) {
        let _ = self.add_pending(seq, reply);
    }

    pub(crate) fn pending_seqs(&self) -> Vec<u64> {
        lock(&self.sh.acks).pending.iter().map(|p| p.seq).collect()
    }

    pub(crate) fn set_policy(&self, p: &str) {
        p.clone_into(&mut lock(&self.sh.acks).policy);
    }

    pub(crate) fn send_acks_with(&self, c: &mut Client) {
        self.send_acks(c, &Ctx::new(), true);
    }

    pub(crate) fn records_of(&self, m: &Msg) -> Vec<Record> {
        self.records(m, None)
    }
}

#[cfg(test)]
pub(crate) fn position_of(stream: &str, seq: u64) -> String {
    Position {
        stream: stream.to_owned(),
        seq,
    }
    .marshal()
}
