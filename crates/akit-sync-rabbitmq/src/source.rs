//! The source `rabbitmq` (fit's `source.go`): queues consumed with a prefetch, each delivery
//! acknowledged once every sink has its records (the pipeline tells the source, and its thread
//! sends the acknowledgement), stream queues from the checkpoint's offsets.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use akit_config::sync::RabbitSource as Conf;
use akit_config::value::{Value as J, parse};
use akit_sync::json::append_string;
use akit_sync::{Codec, Ctx, Field, LAG_MESSAGES, Op, Origin, Record, Run, Source, Tx, Value};

use crate::wire::{self, Conn, Delivery, FieldValue, Table, Waker};
use crate::{Engine, KEY_HEADER, table};

/// The header a stream's delivery has its offset in.
const OFFSET_HEADER: &str = "x-stream-offset";
/// How often the source asks how many messages its queues hold ready, as its lag.
const LAG_EVERY: Duration = Duration::from_secs(10);

/// A run's connection, and what its deliveries are acknowledged up to: the pipeline's thread
/// raises `want` and wakes the source's, which sends the acknowledgement. Once the run has
/// ended, its connection is kept here (`parked`) until the next run or the source goes, and an
/// acknowledgement that comes late is queued on it at once (fit's session, kept for late
/// acknowledgements).
struct Session {
    run: String,
    want: AtomicU64,
    waker: Waker,
    /// The run's connection once it has ended, and the last tag acknowledged on it.
    parked: Mutex<(Option<Conn>, u64)>,
}

impl Session {
    fn close(&self) {
        if let Some(mut c) = lock(&self.parked).0.take() {
            c.close();
        }
    }
}

/// The source `rabbitmq`.
pub struct RabbitSource {
    conf: Conf,
    cfg: wire::Config,
    engine: Engine,
    codec: Arc<dyn Codec>,
    sess: Mutex<Option<Arc<Session>>>,
}

impl std::fmt::Debug for RabbitSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RabbitSource")
            .field("queues", &self.conf.queues)
            .field("streams", &self.conf.streams)
            .finish_non_exhaustive()
    }
}

/// The source's position: the session the deliveries came in and the last delivery tag of the
/// records it covers, which only that session can acknowledge, and each stream's next offset.
#[derive(Debug, Default, PartialEq, Eq)]
struct Position {
    run: String,
    tag: u64,
    streams: BTreeMap<String, i64>,
}

impl Position {
    /// As Go's `json.Marshal` writes fit's struct: `run`, `tag`, `streams` (left out when
    /// empty, its keys sorted).
    fn marshal(&self) -> String {
        let mut b = String::from("{\"run\":");
        append_string(&mut b, &self.run);
        b.push_str(",\"tag\":");
        b.push_str(&self.tag.to_string());
        if !self.streams.is_empty() {
            b.push_str(",\"streams\":{");
            for (i, (k, v)) in self.streams.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                append_string(&mut b, k);
                b.push(':');
                b.push_str(&v.to_string());
            }
            b.push('}');
        }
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
                ("run", J::String(r)) => p.run = r,
                ("tag", J::Number(n)) => {
                    p.tag = n.parse().map_err(|_| format!("tag {n}"))?;
                }
                ("streams", J::Object(st)) => {
                    for (q, off) in st {
                        let J::Number(n) = off else {
                            return Err(format!("the offset of {q}"));
                        };
                        p.streams
                            .insert(q, n.parse().map_err(|_| format!("the offset of {n}"))?);
                    }
                }
                ("streams", J::Null) => {}
                ("run" | "tag" | "streams", other) => {
                    return Err(format!("{k}: {other:?}"));
                }
                _ => {}
            }
        }
        Ok(p)
    }
}

fn session_id() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let t = akit_sync::Time::now();
    format!(
        "{:x}{:08x}{:x}",
        t.secs,
        t.nanos,
        N.fetch_add(1, Ordering::Relaxed)
    )
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A run of the source.
struct Reader<'a> {
    s: &'a RabbitSource,
    run: &'a Run<'a>,
    sess: Arc<Session>,
    c: Conn,
    /// Consumer tag to queue.
    queues: HashMap<String, String>,
    streams: Vec<String>,
    offsets: BTreeMap<String, i64>,
    /// The last tag records were emitted for, and the last acknowledged.
    last: u64,
    sent: u64,
}

impl RabbitSource {
    /// The source of `conf`, its connections by `cfg` on `engine`, its messages made records by
    /// `codec`.
    #[must_use]
    pub fn new(
        conf: Conf,
        cfg: wire::Config,
        engine: Engine,
        codec: Arc<dyn Codec>,
    ) -> RabbitSource {
        RabbitSource {
            conf,
            cfg,
            engine,
            codec,
            sess: Mutex::new(None),
        }
    }

    fn wire_config(&self) -> wire::Config {
        let mut cfg = self.cfg.clone();
        cfg.max_body = cfg.max_body.max(1);
        cfg
    }

    /// Connects and checks that each queue and stream is there (fit's `Test`).
    ///
    /// # Errors
    ///
    /// The connection, or a queue that is not there.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c = Conn::dial(self.engine.net()?, &self.wire_config(), ctx)
            .map_err(|e| format!("rabbitmq: {e}"))?;
        let res = (|| {
            for q in self.conf.queues.iter().chain(&self.conf.streams) {
                c.queue_declare(ctx, q, true, false, &Table::new())
                    .map_err(|e| format!("rabbitmq: queue {q}: {e}"))?;
            }
            Ok(())
        })();
        c.close();
        res
    }
}

impl Reader<'_> {
    /// Sets the prefetch and starts a consumer of each queue and stream.
    fn consume(&mut self, ctx: &Ctx, from: &Position) -> Result<(), String> {
        let prefetch = u16::try_from(self.s.conf.prefetch()).unwrap_or(u16::MAX);
        self.c
            .qos(ctx, prefetch)
            .map_err(|e| format!("rabbitmq: basic.qos: {e}"))?;
        for q in &self.s.conf.queues {
            let tag = self
                .c
                .consume(ctx, q, "", &Table::new())
                .map_err(|e| format!("rabbitmq: consume {q}: {e}"))?;
            self.queues.insert(tag, q.clone());
        }
        for q in &self.s.conf.streams {
            let at = match from.streams.get(q) {
                Some(&off) => {
                    self.offsets.insert(q.clone(), off);
                    FieldValue::I64(off)
                }
                None => FieldValue::Str(self.s.conf.stream_start.name().to_owned()),
            };
            let mut args = Table::new();
            args.insert(OFFSET_HEADER.to_owned(), at);
            let tag = self
                .c
                .consume(ctx, q, "", &args)
                .map_err(|e| format!("rabbitmq: consume stream {q}: {e}"))?;
            self.queues.insert(tag, q.clone());
            self.streams.push(q.clone());
        }
        Ok(())
    }

    /// Acknowledges, in one go, every delivery up to what the pipeline said the sinks have.
    fn send_acks(&mut self, ctx: &Ctx) -> Result<(), String> {
        let want = self.sess.want.load(Ordering::Acquire);
        if want > self.sent {
            self.c
                .ack(ctx, want, true)
                .map_err(|e| format!("rabbitmq: {e}"))?;
            self.sent = want;
        }
        Ok(())
    }

    /// Reports how many messages the queues hold ready (`queue.declare` passive): what the
    /// broker has not sent yet, the unacknowledged ones not counted. Stream queues have no such
    /// count.
    fn lag(&mut self, ctx: &Ctx) -> Result<(), String> {
        let mut n: i64 = 0;
        for q in &self.s.conf.queues {
            let info = self
                .c
                .queue_declare(ctx, q, true, false, &Table::new())
                .map_err(|e| format!("rabbitmq: queue {q}: {e}"))?;
            n = n.saturating_add(i64::from(info.messages));
        }
        self.run.report_lag(n, LAG_MESSAGES);
        Ok(())
    }

    /// Emits a delivery's records, the position on the last of them; a delivery that makes
    /// none is acknowledged at once.
    fn take(&mut self, ctx: &Ctx, d: Delivery) -> Result<(), String> {
        let q = self
            .queues
            .get(&d.consumer_tag)
            .cloned()
            .unwrap_or_default();
        let mut off = None;
        if self.streams.contains(&q) {
            let o = match d
                .properties
                .headers
                .as_ref()
                .and_then(|h| h.get(OFFSET_HEADER))
            {
                Some(FieldValue::I64(o)) => Some(*o),
                _ => None,
            };
            if let Some(o) = o {
                if o < self.offsets.get(&q).copied().unwrap_or(0) {
                    // Before the offset asked: a stream starts at its chunk's first message.
                    return self
                        .c
                        .ack(ctx, d.delivery_tag, false)
                        .map_err(|e| format!("rabbitmq: {e}"));
                }
                self.offsets.insert(q.clone(), o.saturating_add(1));
                off = Some(o);
            }
        }
        let mut recs = self.decode(&q, &d);
        if recs.is_empty() {
            return self
                .c
                .ack(ctx, d.delivery_tag, false)
                .map_err(|e| format!("rabbitmq: {e}"));
        }
        if let Some(o) = off {
            // A stream's message keeps its offset; a queue's has no such name: a message
            // delivered again may come with another tag.
            for (i, r) in recs.iter_mut().enumerate() {
                r.origin = Origin {
                    stream: q.clone(),
                    n: [
                        u64::try_from(o).unwrap_or(0),
                        u64::try_from(i).unwrap_or(0),
                        0,
                        0,
                    ],
                };
            }
        }
        self.last = d.delivery_tag;
        let pos = Position {
            run: self.sess.run.clone(),
            tag: d.delivery_tag,
            streams: self.offsets.clone(),
        };
        if let Some(r) = recs.last_mut() {
            r.position = Some(pos.marshal());
        }
        for r in recs {
            self.run.emit(r).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// A delivery's records (fit's `decode`).
    fn decode(&self, q: &str, d: &Delivery) -> Vec<Record> {
        let s = self.s;
        let mut recs = Vec::new();
        if let Err(e) = s.codec.decode(&d.body, &mut |r| recs.push(r)) {
            recs.clear();
            let mut r = Record::default();
            r.op = Some(Op::Message);
            r.after = Value::Map(vec![
                Field::new("value", Value::Bytes(d.body.clone())),
                Field::new("error", Value::String(e)),
            ]);
            recs.push(r);
        }
        let n = recs.len();
        let tx_id = format!("{q}@{}", d.delivery_tag);
        let mut meta: Option<Vec<Field>> = None;
        let key = match d
            .properties
            .headers
            .as_ref()
            .and_then(|h| h.get(KEY_HEADER))
        {
            Some(FieldValue::Str(k)) => Some(Value::String(k.clone())),
            Some(FieldValue::Bytes(k)) => Some(match String::from_utf8(k.clone()) {
                Ok(s) => Value::String(s),
                Err(_) => Value::Bytes(k.clone()),
            }),
            _ => None,
        };
        for (i, r) in recs.iter_mut().enumerate() {
            "rabbitmq".clone_into(&mut r.source);
            r.position = None;
            if !s.conf.namespace.is_empty() || r.namespace.is_empty() {
                r.namespace = if s.conf.namespace.is_empty() {
                    q.to_owned()
                } else {
                    s.conf.namespace.clone()
                };
            }
            if matches!(r.key, Value::Null)
                && let Some(k) = &key
            {
                r.key = k.clone();
            }
            if r.commit_time.is_none() {
                r.commit_time = d.properties.time();
            }
            if r.op == Some(Op::Message) || !s.conf.metadata_field.is_empty() {
                let m = meta.get_or_insert_with(|| metadata(q, d));
                r.after = with_metadata(r, m, &s.conf.metadata_field);
            }
            r.tx = if n > 1 {
                Tx {
                    id: if r.tx.id.is_empty() {
                        tx_id.clone()
                    } else {
                        r.tx.id.clone()
                    },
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

/// `r`'s after with the metadata: under `field` when it names one, beside a message record's
/// fields otherwise.
fn with_metadata(r: &Record, meta: &[Field], field: &str) -> Value {
    let mut fs = match &r.after {
        Value::Map(fs) => fs.clone(),
        _ => Vec::new(),
    };
    if field.is_empty() {
        fs.extend_from_slice(meta);
    } else {
        fs.push(Field::new(field, Value::Map(meta.to_vec())));
    }
    Value::Map(fs)
}

/// A delivery's exchange, routing key, queue and the properties set (fit's `metadata`).
fn metadata(q: &str, d: &Delivery) -> Vec<Field> {
    let p = &d.properties;
    let mut fs = vec![
        Field::new("exchange", Value::String(d.exchange.clone())),
        Field::new("routing_key", Value::String(d.routing_key.clone())),
        Field::new("queue", Value::String(q.to_owned())),
        Field::new("redelivered", Value::Bool(d.redelivered)),
    ];
    if let Some(h) = &p.headers {
        fs.push(Field::new("headers", table(h)));
    }
    for (name, v) in [
        ("content_type", &p.content_type),
        ("content_encoding", &p.content_encoding),
        ("correlation_id", &p.correlation_id),
        ("reply_to", &p.reply_to),
        ("expiration", &p.expiration),
        ("message_id", &p.message_id),
        ("type", &p.typ),
        ("user_id", &p.user_id),
        ("app_id", &p.app_id),
    ] {
        if !v.is_empty() {
            fs.push(Field::new(name, Value::String(v.clone())));
        }
    }
    if p.priority != 0 {
        fs.push(Field::new("priority", Value::Int(i64::from(p.priority))));
    }
    if let Some(t) = p.time() {
        fs.push(Field::new("timestamp", Value::Time(t)));
    }
    fs
}

impl Drop for RabbitSource {
    fn drop(&mut self) {
        if let Some(sess) = lock(&self.sess).take() {
            sess.close();
        }
    }
}

impl Source for RabbitSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Consumes the queues and streams until `ctx` ends or the connection is lost, or, in a job,
    /// until none has had a message for `idle_end`, every record acknowledged.
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let old = lock(&self.sess).take();
        if let Some(old) = old {
            old.close();
        }
        let from = match run.from.as_deref() {
            Some(f) => {
                Position::unmarshal(f).map_err(|e| format!("rabbitmq: the checkpoint {f}: {e}"))?
            }
            None => Position::default(),
        };
        let c = Conn::dial(self.engine.net()?, &self.wire_config(), ctx)
            .map_err(|e| format!("rabbitmq: {e}"))?;
        let sess = Arc::new(Session {
            run: session_id(),
            want: AtomicU64::new(0),
            waker: c.waker(),
            parked: Mutex::new((None, 0)),
        });
        *lock(&self.sess) = Some(Arc::clone(&sess));
        let mut rd = Reader {
            s: self,
            run,
            sess,
            c,
            queues: HashMap::new(),
            streams: Vec::new(),
            offsets: BTreeMap::new(),
            last: 0,
            sent: 0,
        };
        // Past the start, the connection's I/O is not stopped by the pipeline's end, which
        // wakes the run instead: the run ends and the connection stays for acknowledgements
        // that come late.
        let io = Ctx::new();
        let waker = rd.sess.waker.clone();
        let key = ctx.on_cancel(move || waker.wake());
        let res = rd.read(ctx, &io, &from);
        if let Some(k) = key {
            ctx.forget(k);
        }
        // Acknowledgements may still come for what the sinks write after the run: the
        // connection stays for them.
        let Reader { c, sess, sent, .. } = rd;
        let mut parked = lock(&sess.parked);
        let want = sess.want.load(Ordering::Acquire);
        let mut sent = sent;
        if want > sent && c.ack_queued(want, true).is_ok() {
            sent = want;
        }
        *parked = (Some(c), sent);
        drop(parked);
        res
    }

    /// Has the run's thread acknowledge every delivery up to `position`'s tag.
    fn acknowledged(&self, position: &str) {
        let Ok(at) = Position::unmarshal(position) else {
            return;
        };
        let Some(sess) = lock(&self.sess).clone() else {
            return;
        };
        if sess.run != at.run {
            return;
        }
        if sess.want.fetch_max(at.tag, Ordering::AcqRel) < at.tag {
            let mut parked = lock(&sess.parked);
            let (conn, sent) = &mut *parked;
            match conn.as_ref() {
                // The run has ended: queued on its connection now, once.
                Some(c) => {
                    if at.tag > *sent && c.ack_queued(at.tag, true).is_ok() {
                        *sent = at.tag;
                    }
                }
                None => sess.waker.wake(),
            }
        }
    }
}

impl Reader<'_> {
    fn read(&mut self, ctx: &Ctx, io: &Ctx, from: &Position) -> Result<(), String> {
        self.consume(ctx, from)?;
        let once = self.run.once;
        let idle_end = self.s.conf.idle_end();
        let lag = !self.s.conf.queues.is_empty();
        // The wait wakes at a tick: a job's idle end, and the lag's period.
        let mut tick: Option<Duration> = None;
        if once {
            tick = Some(
                idle_end
                    .checked_div(4)
                    .unwrap_or_default()
                    .max(Duration::from_millis(1)),
            );
        }
        if lag {
            tick = Some(tick.map_or(LAG_EVERY, |t| t.min(LAG_EVERY)));
        }
        self.c.set_tick(tick);
        let mut last_message = Instant::now();
        let mut next_lag = Instant::now();
        loop {
            if ctx.is_done() {
                return Err(akit_sync::Stopped.to_string());
            }
            self.send_acks(io)?;
            if lag && Instant::now() >= next_lag {
                self.lag(io)?;
                next_lag = Instant::now()
                    .checked_add(LAG_EVERY)
                    .unwrap_or_else(Instant::now);
            }
            if once && last_message.elapsed() >= idle_end {
                return self.drain(ctx, io);
            }
            match self.c.next_delivery(io) {
                Ok(Some(d)) => {
                    self.take(io, d)?;
                    last_message = Instant::now();
                }
                Ok(None) => {}
                Err(wire::Error::Stopped) => return Err(akit_sync::Stopped.to_string()),
                Err(e) => return Err(format!("rabbitmq: {e}")),
            }
        }
    }

    /// Waits, in a job, until every record emitted is acknowledged. Deliveries that come
    /// meanwhile are not emitted: the connection's close gives them back to their queues.
    fn drain(&mut self, ctx: &Ctx, io: &Ctx) -> Result<(), String> {
        loop {
            if ctx.is_done() {
                return Err(akit_sync::Stopped.to_string());
            }
            self.send_acks(io)?;
            if self.sent >= self.last {
                return Ok(());
            }
            match self.c.next_delivery(io) {
                Ok(_) => {}
                Err(wire::Error::Stopped) => return Err(akit_sync::Stopped.to_string()),
                Err(e) => return Err(format!("rabbitmq: {e}")),
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn position_of(run: &str, tag: u64, streams: &[(&str, i64)]) -> String {
    Position {
        run: run.to_owned(),
        tag,
        streams: streams.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
    }
    .marshal()
}
