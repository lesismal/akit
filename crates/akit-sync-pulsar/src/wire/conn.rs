//! A connection to a broker, or to a proxy for one (fit's `conn.go`): `akit-sync-net`'s stream
//! on the role's engine, TCP or TLS, `CONNECT`ed (a token, a challenge answered) when it opens.
//!
//! Pulsar's connections are multiplexed and the broker speaks unasked (messages pushed within
//! the flow permits, pings, receipts, a consumer closed), so, as fit reads each connection on a
//! goroutine of its own, each connection has a reader thread of its own (a plain thread, never an
//! I/O thread): it reads the frames, hands each to the request, producer or consumer it is for,
//! answers pings, pings the broker every `keep_alive` and closes the connection once nothing came
//! from it for two of them, and sends what other threads queued for it (acknowledgements). The
//! callers' threads write their own requests and wait, on the client's [`Notify`], for what the
//! reader hands them. The reader's I/O runs under the client's own `Ctx`, never a caller's, so a
//! pipeline that stops does not close its connections: a source's acknowledgements that come
//! after its run still go out on them.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use akit_sync::Ctx;
use akit_sync_net::{DEFAULT_MAX_INBOX, Dial, Limits, Net, NetError, Stream, Waker};

use super::commands::{
    Command, MessageId, T_AUTH_CHALLENGE, T_CLOSE_CONSUMER, T_CLOSE_PRODUCER, T_CONNECTED, T_ERROR,
    T_MESSAGE, T_PING, T_PONG, T_PRODUCER_SUCCESS, T_REACHED_END_OF_TOPIC, T_SEND_ERROR,
    T_SEND_RECEIPT, auth_response_cmd, connect_cmd, ping_cmd, pong_cmd,
};
use super::errors::{Error, Kind};
use super::frame::{
    DEFAULT_MAX_MESSAGE, FRAME_OVERHEAD, Message, Metadata, decompress, frame, parse_frame,
    split_payload, unbatch,
};

/// The largest frame the client reads, whatever the broker's `maxMessageSize` says.
pub(crate) const MAX_FRAME: usize = 128 << 20;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn after(d: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(d)
        .or_else(|| now.checked_add(Duration::from_secs(86_400 * 365)))
        .unwrap_or(now)
}

/// Wakes the threads that wait for what a client's connections receive: a generation bumped at
/// each change, waited on with a `Ctx` whose end wakes the wait too. A source waits on one of its
/// own for every partition's messages and for its acknowledgements at once.
#[derive(Debug, Default)]
pub struct Notify {
    generation: Mutex<u64>,
    cv: Condvar,
}

impl Notify {
    /// A notifier.
    #[must_use]
    pub fn new() -> Arc<Notify> {
        Arc::new(Notify::default())
    }

    /// Wakes the waits.
    pub fn bump(&self) {
        let mut g = lock(&self.generation);
        *g = g.wrapping_add(1);
        drop(g);
        self.cv.notify_all();
    }

    /// The generation now: what [`wait`](Notify::wait) waits past.
    #[must_use]
    pub fn seen(&self) -> u64 {
        *lock(&self.generation)
    }

    /// Waits until the generation is past `seen`, `until` passes or `ctx` is done, and returns
    /// the generation.
    pub fn wait(self: &Arc<Self>, ctx: &Ctx, seen: u64, until: Instant) -> u64 {
        let weak: Weak<Notify> = Arc::downgrade(self);
        let key = ctx.on_cancel(move || {
            if let Some(n) = weak.upgrade() {
                n.bump();
            }
        });
        let mut g = lock(&self.generation);
        while *g == seen && !ctx.is_done() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            g = self
                .cv
                .wait_timeout(g, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let now = *g;
        drop(g);
        if let Some(k) = key {
            ctx.forget(k);
        }
        now
    }
}

/// Why a wait ended without what it waited for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    Stopped,
    Timeout,
}

/// Waits on `n` until `check` gives something, `deadline` passes or `ctx` is done.
pub(crate) fn wait_for<T>(
    n: &Arc<Notify>,
    ctx: &Ctx,
    deadline: Instant,
    mut check: impl FnMut() -> Option<T>,
) -> Result<T, Ended> {
    loop {
        let seen = n.seen();
        if let Some(v) = check() {
            return Ok(v);
        }
        if ctx.is_done() {
            return Err(Ended::Stopped);
        }
        if Instant::now() >= deadline {
            return Err(Ended::Timeout);
        }
        n.wait(ctx, seen, deadline);
    }
}

pub(crate) fn stopped() -> Error {
    Error::new(Kind::Stopped, "pulsar: the pipeline is stopping")
}

/// A producer's sends awaiting their receipts, by their first sequence ID.
#[derive(Debug, Default)]
pub(crate) struct ProducerState {
    pub(crate) topic: String,
    pub(crate) sends: BTreeMap<u64, Option<Result<MessageId, Error>>>,
    pub(crate) err: Option<Error>,
}

impl ProducerState {
    pub(crate) fn fail(&mut self, e: &Error) {
        if self.err.is_none() {
            self.err = Some(e.clone());
        }
        for r in self.sends.values_mut() {
            if r.is_none() {
                *r = Some(Err(e.clone()));
            }
        }
    }
}

/// A consumer's messages received and not taken, and the permits it owes the broker.
#[derive(Debug)]
pub(crate) struct ConsumerState {
    pub(crate) topic: String,
    pub(crate) queue: VecDeque<Message>,
    pub(crate) queue_size: usize,
    pub(crate) taken: usize,
    pub(crate) err: Option<Error>,
    pub(crate) ended: bool,
    pub(crate) notify: Option<Arc<Notify>>,
}

impl ConsumerState {
    pub(crate) fn fail(&mut self, e: &Error) {
        if self.err.is_none() {
            self.err = Some(e.clone());
        }
        if let Some(n) = &self.notify {
            n.bump();
        }
    }
}

/// What the connection's threads share.
#[derive(Debug)]
pub(crate) struct State {
    /// Why it closed, once it has.
    pub(crate) err: Option<Error>,
    /// Requests written, by their IDs, and their answers once in.
    pending: HashMap<u64, Option<Command>>,
    pub(crate) producers: HashMap<u64, ProducerState>,
    pub(crate) consumers: HashMap<u64, ConsumerState>,
    /// Frames queued by other threads, which the reader sends.
    outbox: Vec<Vec<u8>>,
    /// The most bytes of a message the broker takes, from `CONNECTED`.
    pub(crate) max_message: usize,
    /// The most bytes a frame may take.
    max_frame: usize,
}

/// What a connection is made with.
#[derive(Clone)]
pub(crate) struct ConnConfig {
    pub(crate) net: Net,
    pub(crate) tls: Option<akio::tls::ClientConfig>,
    pub(crate) server_name: String,
    pub(crate) token: String,
    pub(crate) client_version: String,
    pub(crate) dial_timeout: Duration,
    pub(crate) request_timeout: Duration,
    pub(crate) keep_alive: Duration,
    pub(crate) max_decompressed: usize,
}

impl std::fmt::Debug for ConnConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnConfig")
            .field("tls", &self.tls.is_some())
            .field("server_name", &self.server_name)
            .field("token", &!self.token.is_empty())
            .finish_non_exhaustive()
    }
}

/// A connection.
pub(crate) struct Conn {
    pub(crate) addr: String,
    stream: Stream,
    waker: Waker,
    pub(crate) st: Mutex<State>,
    /// Held while the outbox is sent, and while a write sends what the outbox holds and then
    /// its own frame: a frame written after a queued one (a consumer's close after its
    /// acknowledgements) reaches the broker after it.
    send_order: Mutex<()>,
    /// The client's: bumped at each answer, receipt, message and failure.
    pub(crate) notify: Arc<Notify>,
    /// The client's own context, which the reader's I/O and the writes' waits run under.
    io: Ctx,
    pub(crate) cfg: Arc<ConnConfig>,
}

impl std::fmt::Debug for Conn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Conn")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

fn net_err(addr: &str, e: NetError) -> Error {
    match e {
        NetError::Stopped => stopped(),
        NetError::Timeout => Error::new(Kind::Timeout, format!("pulsar: {addr}: i/o timeout")),
        NetError::Broken(why) => Error::closed(&format!("the connection to {addr}: {why}")),
        NetError::Interrupted => Error::other(format!("pulsar: {addr}: the wait was interrupted")),
    }
}

impl Conn {
    /// Connects to `addr` (TLS when the config has it) and sends CONNECT, through a proxy to
    /// `proxy_to` when it is set, within the dial timeout; then starts the reader.
    pub(crate) fn dial(
        cfg: &Arc<ConnConfig>,
        addr: &str,
        proxy_to: &str,
        ctx: &Ctx,
        io: &Ctx,
        notify: &Arc<Notify>,
    ) -> Result<Arc<Conn>, Error> {
        let deadline = after(cfg.dial_timeout);
        let d = Dial {
            address: addr.to_owned(),
            tls: cfg.tls.clone(),
            server_name: cfg.server_name.clone(),
            connect_timeout: cfg.dial_timeout,
            limits: Limits {
                max_inbox: MAX_FRAME.saturating_add(DEFAULT_MAX_INBOX),
                ..Limits::default()
            },
        };
        let stream = Stream::dial(&cfg.net, &d, ctx, deadline)
            .map_err(|e| net_err(addr, e).context(format!("pulsar: connect to {addr}")))?;
        let c = Arc::new(Conn {
            addr: addr.to_owned(),
            waker: stream.waker(),
            stream,
            st: Mutex::new(State {
                err: None,
                pending: HashMap::new(),
                producers: HashMap::new(),
                consumers: HashMap::new(),
                outbox: Vec::new(),
                max_message: DEFAULT_MAX_MESSAGE,
                max_frame: DEFAULT_MAX_MESSAGE.saturating_add(FRAME_OVERHEAD),
            }),
            send_order: Mutex::new(()),
            notify: Arc::clone(notify),
            io: io.clone(),
            cfg: Arc::clone(cfg),
        });
        if let Err(e) = c.handshake(ctx, deadline, proxy_to) {
            c.stream.close();
            return Err(e.context(format!("pulsar: connect to {addr}")));
        }
        let r = Arc::clone(&c);
        std::thread::Builder::new()
            .name("akit-pulsar-reader".to_owned())
            .spawn(move || r.read_loop())
            .map_err(|e| Error::other(format!("pulsar: the connection's reader: {e}")))?;
        Ok(c)
    }

    /// Sends CONNECT and reads frames until CONNECTED, answering an authentication challenge on
    /// the way.
    fn handshake(&self, ctx: &Ctx, deadline: Instant, proxy_to: &str) -> Result<(), Error> {
        let cfg = &self.cfg;
        let send = |b: Vec<u8>| {
            self.stream
                .send_owned(frame(&b))
                .map_err(|e| net_err(&self.addr, e))
        };
        send(connect_cmd(&cfg.client_version, &cfg.token, proxy_to))?;
        let max = DEFAULT_MAX_MESSAGE.saturating_add(FRAME_OVERHEAD);
        loop {
            let (cmd, _) = self
                .stream
                .read(ctx, deadline, |b| parse_frame(b, max))
                .map_err(|e| net_err(&self.addr, e))?;
            let cmd = Command::decode(&cmd)?;
            match cmd.typ {
                T_CONNECTED => {
                    if let Ok(m) = usize::try_from(cmd.max_message_size) {
                        if m > 0 {
                            let mut st = lock(&self.st);
                            st.max_message = m;
                            st.max_frame = m.saturating_add(FRAME_OVERHEAD).min(MAX_FRAME);
                        }
                    }
                    return Ok(());
                }
                T_AUTH_CHALLENGE => send(auth_response_cmd(
                    &cfg.client_version,
                    &cmd.auth_method,
                    &cfg.token,
                ))?,
                T_ERROR => return Err(Error::server(cmd.server_error, &cmd.message)),
                t => return Err(Error::frame(format!("command {t} before CONNECTED"))),
            }
        }
    }

    /// Why the connection is closed, `None` while it is open.
    pub(crate) fn failure(&self) -> Option<Error> {
        lock(&self.st).err.clone()
    }

    /// Closes the connection with `e`, failing what waits on it.
    pub(crate) fn fail(&self, e: &Error) {
        let mut st = lock(&self.st);
        if st.err.is_some() {
            return;
        }
        st.err = Some(e.clone());
        for p in st.producers.values_mut() {
            p.fail(e);
        }
        for c in st.consumers.values_mut() {
            c.fail(e);
        }
        st.outbox.clear();
        drop(st);
        self.stream.close();
        self.notify.bump();
    }

    /// Sends what the outbox holds, in order, under `send_order`.
    fn send_outbox(&self) -> Result<(), NetError> {
        let out = std::mem::take(&mut lock(&self.st).outbox);
        for f in out {
            self.stream.send_owned(f)?;
        }
        Ok(())
    }

    /// Writes a frame, after the frames queued before it (so that the broker has, say, a
    /// consumer's acknowledgements before its close), waiting while more than the stream's
    /// bound is queued (rule 8), within the request timeout.
    pub(crate) fn write(&self, f: Vec<u8>) -> Result<(), Error> {
        if let Some(e) = self.failure() {
            return Err(e);
        }
        let sent = {
            let _order = lock(&self.send_order);
            self.send_outbox().and_then(|()| self.stream.send_owned(f))
        };
        let res = sent.and_then(|()| self.stream.flush(&self.io, after(self.cfg.request_timeout)));
        res.map_err(|e| {
            let e = net_err(&self.addr, e).context("pulsar: write");
            self.fail(&e);
            e
        })
    }

    /// Queues a frame for the reader to send: for a thread that must not write (the pipeline's,
    /// acknowledging).
    pub(crate) fn queue(&self, f: Vec<u8>) -> Result<(), Error> {
        let mut st = lock(&self.st);
        if let Some(e) = &st.err {
            return Err(e.clone());
        }
        st.outbox.push(f);
        drop(st);
        self.waker.wake();
        Ok(())
    }

    /// Runs `f` on the state, unless the connection is closed.
    pub(crate) fn add(&self, f: impl FnOnce(&mut State)) -> Result<(), Error> {
        let mut st = lock(&self.st);
        if let Some(e) = &st.err {
            return Err(e.clone());
        }
        f(&mut st);
        Ok(())
    }

    /// Sends the command `build` makes of a new request ID and waits for its answer, within
    /// the request timeout: an ERROR, or a response that failed, is the broker's error.
    pub(crate) fn request(
        &self,
        ctx: &Ctx,
        req: u64,
        what: &str,
        build: impl FnOnce(u64) -> Vec<u8>,
    ) -> Result<Command, Error> {
        self.add(|st| {
            st.pending.insert(req, None);
        })?;
        let res = self.write(frame(&build(req))).and_then(|()| {
            wait_for(&self.notify, ctx, after(self.cfg.request_timeout), || {
                let mut st = lock(&self.st);
                if let Some(Some(c)) = st.pending.get_mut(&req).map(Option::take) {
                    return Some(Ok(c));
                }
                st.err.clone().map(Err)
            })
            .unwrap_or_else(|e| match e {
                Ended::Stopped => Err(stopped()),
                Ended::Timeout => Err(Error::new(
                    Kind::Timeout,
                    format!(
                        "pulsar: {what}: no answer within {:?}",
                        self.cfg.request_timeout
                    ),
                )),
            })
        });
        lock(&self.st).pending.remove(&req);
        let cmd = res?;
        if cmd.typ == T_ERROR || cmd.failed {
            return Err(Error::server(cmd.server_error, &cmd.message).context(what));
        }
        Ok(cmd)
    }

    /// The reader: frames read and handed on until the connection fails or the client closes.
    fn read_loop(&self) {
        let ka = self.cfg.keep_alive;
        let mut last_recv = Instant::now();
        let mut last_ping = Instant::now();
        let mut pinged = false;
        loop {
            let sent = {
                let _order = lock(&self.send_order);
                self.send_outbox()
            };
            if let Err(e) = sent {
                self.fail(&net_err(&self.addr, e));
                return;
            }
            if self.io.is_done() {
                self.fail(&Error::closed(""));
                return;
            }
            let next_ping = last_ping.checked_add(ka).unwrap_or_else(|| after(ka));
            if !self.stream.wait(&self.io, next_ping) {
                // Woken for the outbox, or the keep-alive's time.
                let now = Instant::now();
                if now >= next_ping {
                    if pinged && now.saturating_duration_since(last_recv) > ka.saturating_mul(2) {
                        self.fail(&Error::closed(&format!(
                            "nothing from the broker {} for {:?}",
                            self.addr,
                            ka.saturating_mul(2)
                        )));
                        return;
                    }
                    if let Err(e) = self.stream.send_owned(frame(&ping_cmd())) {
                        self.fail(&net_err(&self.addr, e));
                        return;
                    }
                    last_ping = now;
                    pinged = true;
                }
                continue;
            }
            let max = lock(&self.st).max_frame;
            let res = self
                .stream
                .read(&self.io, after(self.cfg.request_timeout), |b| {
                    parse_frame(b, max)
                });
            let (cmd, rest) = match res {
                Ok(f) => f,
                Err(e) => {
                    let e = match e {
                        NetError::Broken(why) if why.starts_with("pulsar: ") => {
                            Error::frame(why.trim_start_matches("pulsar: a malformed frame: "))
                        }
                        e => net_err(&self.addr, e),
                    };
                    self.fail(&e.context("pulsar: the connection"));
                    return;
                }
            };
            last_recv = Instant::now();
            pinged = false;
            let res = Command::decode(&cmd).and_then(|c| self.dispatch(c, &rest));
            if let Err(e) = res {
                self.fail(&e.context("pulsar: the connection"));
                return;
            }
        }
    }

    /// Hands a command to what it is for.
    fn dispatch(&self, cmd: Command, rest: &[u8]) -> Result<(), Error> {
        match cmd.typ {
            T_PING => {
                let _ = self.stream.send_owned(frame(&pong_cmd()));
            }
            T_PONG => {}
            T_AUTH_CHALLENGE => {
                let cfg = &self.cfg;
                let _ = self.stream.send_owned(frame(&auth_response_cmd(
                    &cfg.client_version,
                    &cmd.auth_method,
                    &cfg.token,
                )));
            }
            T_SEND_RECEIPT | T_SEND_ERROR | T_CLOSE_PRODUCER => {
                let mut st = lock(&self.st);
                if let Some(p) = st.producers.get_mut(&cmd.producer_id) {
                    match cmd.typ {
                        T_SEND_RECEIPT => {
                            if let Some(r) = p.sends.get_mut(&cmd.sequence_id) {
                                *r = Some(Ok(cmd.message_id));
                            }
                        }
                        T_SEND_ERROR => {
                            // The producer's sends after the one that failed cannot be told
                            // apart: it is done with.
                            let e = Error::server(cmd.server_error, &cmd.message)
                                .context(format!("pulsar: send to {}", p.topic));
                            p.fail(&e);
                        }
                        _ => {
                            let e = Error::closed(&format!(
                                "the broker closed the producer of {}",
                                p.topic
                            ));
                            p.fail(&e);
                        }
                    }
                }
            }
            T_MESSAGE | T_CLOSE_CONSUMER | T_REACHED_END_OF_TOPIC => {
                self.consumer_command(&cmd, rest)?;
            }
            T_PRODUCER_SUCCESS if !cmd.producer_ready => {
                // The producer waits for its turn at an exclusive topic: the answer comes later.
                return Ok(());
            }
            _ => {
                let mut st = lock(&self.st);
                if let Some(slot) = st.pending.get_mut(&cmd.request_id) {
                    if slot.is_none() {
                        *slot = Some(cmd);
                    }
                }
            }
        }
        self.notify.bump();
        Ok(())
    }

    /// A consumer's command: a message, the consumer closed, its topic's end.
    fn consumer_command(&self, cmd: &Command, rest: &[u8]) -> Result<(), Error> {
        let id = cmd.consumer_id;
        let topic = {
            let mut st = lock(&self.st);
            let Some(cs) = st.consumers.get_mut(&id) else {
                return Ok(());
            };
            match cmd.typ {
                T_CLOSE_CONSUMER => {
                    let e =
                        Error::closed(&format!("the broker closed the consumer of {}", cs.topic));
                    cs.fail(&e);
                    return Ok(());
                }
                T_REACHED_END_OF_TOPIC => {
                    cs.ended = true;
                    if let Some(n) = &cs.notify {
                        n.bump();
                    }
                    return Ok(());
                }
                _ => cs.topic.clone(),
            }
        };
        let (meta, data) = split_payload(rest)?;
        let m = Metadata::decode(meta, false)?;
        let mut msgs = Vec::new();
        let mut failure = None;
        if m.encrypted || m.chunks > 1 {
            failure = Some(Error::new(
                Kind::Unsupported,
                format!(
                    "pulsar: unsupported message in {topic} at {}: encrypted or chunked",
                    cmd.message_id
                ),
            ));
        } else if !m.marker {
            let size = usize::try_from(m.uncompressed_size).unwrap_or(usize::MAX);
            match decompress(m.compression, data, size, self.cfg.max_decompressed) {
                Ok(d) => msgs = unbatch(cmd.message_id, &m, &d)?,
                Err(e) => {
                    failure = Some(e.context(format!("pulsar: {topic} at {}", cmd.message_id)));
                }
            }
        }
        for msg in &mut msgs {
            msg.redelivery = cmd.redelivery;
        }
        let mut st = lock(&self.st);
        let Some(cs) = st.consumers.get_mut(&id) else {
            return Ok(());
        };
        if let Some(e) = failure {
            cs.fail(&e);
            return Ok(());
        }
        // The permits the broker counted that are not received: a marker's, and the
        // compacted-out messages of a batch.
        let counted = usize::try_from(m.num_messages).unwrap_or(0);
        cs.taken = cs.taken.saturating_add(counted.saturating_sub(msgs.len()));
        cs.queue.extend(msgs);
        let over = cs.queue.len() > cs.queue_size.saturating_mul(2).saturating_add(10_000);
        if let Some(n) = &cs.notify {
            n.bump();
        }
        drop(st);
        if over {
            return Err(Error::frame(format!(
                "the broker sent {topic}'s consumer more messages than it was let"
            )));
        }
        Ok(())
    }
}
