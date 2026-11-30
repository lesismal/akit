//! A connection with its one channel open (fit's `conn.go`), driven by the thread that owns it:
//! each call writes its method and reads frames until its answer, taking on the way what the
//! broker says unasked (deliveries, confirms, flow control, a close). A ticker thread of the
//! connection's own sends heartbeats while nothing else is written, and wakes the owner's wait
//! at its tick; [`Waker`] wakes it from another thread.

use std::collections::{BTreeSet, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use akio::tls::ClientConfig;
use akit_sync::Ctx;
use akit_sync_net::{Dial, Interrupter, Limits, Net, NetError, Stream};

use super::codec::{
    BASIC_ACK, BASIC_CANCEL, BASIC_CONSUME, BASIC_CONSUME_OK, BASIC_DELIVER, BASIC_NACK,
    BASIC_PUBLISH, BASIC_QOS, BASIC_QOS_OK, BASIC_RETURN, CHANNEL_CLOSE, CHANNEL_CLOSE_OK,
    CHANNEL_FLOW, CHANNEL_FLOW_OK, CHANNEL_OPEN, CHANNEL_OPEN_OK, CONFIRM_SELECT,
    CONFIRM_SELECT_OK, CONNECTION_BLOCKED, CONNECTION_CLOSE, CONNECTION_CLOSE_OK, CONNECTION_OPEN,
    CONNECTION_OPEN_OK, CONNECTION_SECURE, CONNECTION_START, CONNECTION_START_OK, CONNECTION_TUNE,
    CONNECTION_TUNE_OK, CONNECTION_UNBLOCKED, Dec, Enc, FRAME_BODY, FRAME_HEADER, FRAME_HEARTBEAT,
    FRAME_METHOD, FRAME_OVERHEAD, FieldValue, Frame, Properties, QUEUE_DECLARE, QUEUE_DECLARE_OK,
    Table, append_frame, parse_frame, read_header,
};

/// The default largest frame asked for.
pub const DEFAULT_FRAME_MAX: u32 = 128 << 10;
/// The default largest message body.
pub const DEFAULT_MAX_BODY: usize = 16 << 20;
/// The default bound of connecting, of each answer, write and wait, and of closing.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
/// The default heartbeat interval asked for.
pub const DEFAULT_HEARTBEAT: Duration = Duration::from_secs(30);
/// The least `frame_max` the protocol allows.
const MIN_FRAME_MAX: u32 = 4096;
/// The one channel a connection opens.
const CHANNEL: u16 = 1;

/// How to connect.
#[derive(Clone)]
pub struct Config {
    /// The nodes, `host:port` each, tried in order.
    pub addrs: Vec<String>,
    /// The virtual host opened; `/` when empty.
    pub vhost: String,
    /// The user, for PLAIN.
    pub username: String,
    /// The password, for PLAIN.
    pub password: String,
    /// EXTERNAL: the TLS client certificate authenticates.
    pub external: bool,
    /// TLS, when set.
    pub tls: Option<ClientConfig>,
    /// The name the nodes' certificates must have; each node's host when empty.
    pub server_name: String,
    /// The bound of connecting, of each answer and write, of a publish's wait while the broker
    /// blocks it, of a batch's confirms (from the last one), and of closing.
    pub timeout: Duration,
    /// The heartbeat interval asked for: the server's when zero, the lower of the two otherwise;
    /// `None` turns heartbeats off.
    pub heartbeat: Option<Duration>,
    /// The largest frame asked for; the server's when lower.
    pub frame_max: u32,
    /// The largest message body read or published.
    pub max_body: usize,
    /// The connection's name, shown in the broker's management.
    pub name: String,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            addrs: Vec::new(),
            vhost: String::new(),
            username: String::new(),
            password: String::new(),
            external: false,
            tls: None,
            server_name: String::new(),
            timeout: DEFAULT_TIMEOUT,
            heartbeat: Some(DEFAULT_HEARTBEAT),
            frame_max: DEFAULT_FRAME_MAX,
            max_body: DEFAULT_MAX_BODY,
            name: String::new(),
        }
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("addrs", &self.addrs)
            .field("vhost", &self.vhost)
            .field("username", &self.username)
            .field("external", &self.external)
            .field("tls", &self.tls.is_some())
            .field("timeout", &self.timeout)
            .field("heartbeat", &self.heartbeat)
            .field("frame_max", &self.frame_max)
            .field("max_body", &self.max_body)
            .finish_non_exhaustive()
    }
}

/// The reply code of a queue or exchange that is not there.
pub const CODE_NOT_FOUND: u16 = 404;
/// The reply code of a refused access.
pub const CODE_ACCESS_REFUSED: u16 = 403;
/// The reply code of a failed precondition.
pub const CODE_PRECONDITION_FAILED: u16 = 406;

/// What went wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The broker closed the channel or the connection: a reply code (404 not found, 403 access
    /// refused, 406 precondition failed, 320 connection forced...), its text, and the method it
    /// refused (`class << 16 | method`, 0 for none).
    Broker {
        /// The reply code.
        code: u16,
        /// Its text.
        text: String,
        /// The connection, not the channel.
        connection: bool,
        /// The method refused.
        method: u32,
    },
    /// The connection was closed by [`Conn::close`].
    Closed,
    /// A publish waited past the timeout while the broker blocked publishing.
    Blocked(String),
    /// A message larger than the most allowed.
    TooLarge(String),
    /// The pipeline is stopping.
    Stopped,
    /// Anything else: the connection is lost.
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Broker {
                code,
                text,
                connection,
                ..
            } => {
                let what = if *connection { "connection" } else { "channel" };
                write!(f, "amqp: the broker closed the {what}: {code} {text}")
            }
            Error::Closed => f.write_str("amqp: the connection is closed"),
            Error::Blocked(why) => write!(f, "amqp: the broker blocks publishing: {why}"),
            Error::TooLarge(why) => {
                write!(f, "amqp: a message larger than the most allowed: {why}")
            }
            Error::Stopped => f.write_str("amqp: the pipeline is stopping"),
            Error::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for Error {}

fn other(e: impl Into<String>) -> Error {
    Error::Other(e.into())
}

/// A message a consumer was given.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Delivery {
    /// The consumer's tag.
    pub consumer_tag: String,
    /// The delivery's tag, which acknowledges it.
    pub delivery_tag: u64,
    /// It was delivered before.
    pub redelivered: bool,
    /// The exchange it was published to.
    pub exchange: String,
    /// Its routing key.
    pub routing_key: String,
    /// Its properties.
    pub properties: Properties,
    /// Its body.
    pub body: Vec<u8>,
}

/// A mandatory message the broker could not route.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Return {
    /// The reply code.
    pub code: u16,
    /// Its text.
    pub text: String,
    /// The exchange.
    pub exchange: String,
    /// The routing key.
    pub routing_key: String,
    /// The message's properties.
    pub properties: Properties,
    /// Its body.
    pub body: Vec<u8>,
}

/// What `queue.declare` answers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueueInfo {
    /// The queue's name.
    pub name: String,
    /// Its messages ready.
    pub messages: u32,
    /// Its consumers.
    pub consumers: u32,
}

/// A deliver or return whose header and body are being read.
struct Content {
    deliver: Option<Delivery>,
    ret: Option<Return>,
    size: u64,
    props: Properties,
    body: Vec<u8>,
    header: bool,
}

/// What the ticker and the owner share.
struct Shared {
    /// When the owner last wrote.
    last_write: Mutex<Instant>,
    /// The ticker stops.
    stop: Mutex<bool>,
    stop_cv: Condvar,
    /// The owner's wait is woken at each tick.
    tick: Mutex<Option<Duration>>,
}

/// Wakes a [`Conn::next_delivery`] under way, or the next, from another thread.
#[derive(Clone)]
pub struct Waker(Interrupter);

impl Waker {
    /// Wakes the wait.
    pub fn wake(&self) {
        self.0.interrupt();
    }
}

impl fmt::Debug for Waker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Waker")
    }
}

/// A connection with its channel open.
pub struct Conn {
    stream: Arc<Stream>,
    shared: Arc<Shared>,
    ticker: Option<JoinHandle<()>>,
    frame_max: u32,
    heartbeat: Duration,
    timeout: Duration,
    max_body: usize,
    err: Option<Error>,
    /// Why `connection.blocked` holds publishing, while it does.
    blocked: Option<String>,
    /// `channel.flow` stopped publishing.
    flow_stopped: bool,
    confirming: bool,
    seq: u64,
    pending: BTreeSet<u64>,
    nacked: BTreeSet<u64>,
    returns: Vec<Return>,
    deliveries: VecDeque<Delivery>,
    content: Option<Content>,
    closing: Arc<AtomicBool>,
}

impl fmt::Debug for Conn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conn")
            .field("frame_max", &self.frame_max)
            .field("heartbeat", &self.heartbeat)
            .field("err", &self.err)
            .finish_non_exhaustive()
    }
}

/// A method answering a call: its ID and its payload after the ID.
type Reply = (u32, Vec<u8>);

fn net_err(e: NetError) -> Error {
    match e {
        NetError::Stopped => Error::Stopped,
        NetError::Timeout => other("amqp: i/o timeout"),
        NetError::Broken(why) => other(format!("amqp: {why}")),
        NetError::Interrupted => other("amqp: the wait was interrupted"),
    }
}

fn close_error(d: &mut Dec<'_>, connection: bool) -> Error {
    Error::Broker {
        code: d.u16(),
        text: d.short(),
        connection,
        method: d.u32(),
    }
}

fn method_frame(channel: u16, m: &Enc) -> Vec<u8> {
    let mut b = Vec::with_capacity(m.0.len().saturating_add(FRAME_OVERHEAD));
    append_frame(&mut b, FRAME_METHOD, channel, &m.0);
    b
}

impl Conn {
    /// Connects to the first of `cfg.addrs` that answers, on `net`'s engine, and opens a
    /// channel.
    ///
    /// # Errors
    ///
    /// No node answers, or the broker refuses (which another node would too).
    pub fn dial(net: &Net, cfg: &Config, ctx: &Ctx) -> Result<Conn, Error> {
        if cfg.addrs.is_empty() {
            return Err(other("amqp: no addresses"));
        }
        let mut errs = Vec::new();
        for addr in &cfg.addrs {
            match Conn::dial_one(net, cfg, addr, ctx) {
                Ok(c) => return Ok(c),
                Err(e) => {
                    let refused = matches!(e, Error::Broker { .. } | Error::Stopped);
                    errs.push(format!("{addr}: {e}"));
                    if refused || ctx.is_done() {
                        if matches!(e, Error::Stopped) {
                            return Err(e);
                        }
                        if let Error::Broker { .. } = e {
                            return Err(e);
                        }
                        break;
                    }
                }
            }
        }
        Err(other(errs.join("; ")))
    }

    fn dial_one(net: &Net, cfg: &Config, addr: &str, ctx: &Ctx) -> Result<Conn, Error> {
        let timeout = if cfg.timeout.is_zero() {
            DEFAULT_TIMEOUT
        } else {
            cfg.timeout
        };
        let frame_max = if cfg.frame_max == 0 {
            DEFAULT_FRAME_MAX
        } else {
            cfg.frame_max
        }
        .max(MIN_FRAME_MAX);
        let max_body = if cfg.max_body == 0 {
            DEFAULT_MAX_BODY
        } else {
            cfg.max_body
        };
        let deadline = Instant::now()
            .checked_add(timeout)
            .unwrap_or_else(Instant::now);
        let d = Dial {
            address: addr.to_owned(),
            tls: cfg.tls.clone(),
            server_name: cfg.server_name.clone(),
            connect_timeout: timeout,
            limits: Limits {
                // A frame at most, and what arrives behind it.
                max_inbox: usize::try_from(frame_max)
                    .unwrap_or(usize::MAX)
                    .saturating_add(akit_sync_net::DEFAULT_MAX_INBOX),
                ..Limits::default()
            },
        };
        let stream = Stream::dial(net, &d, ctx, deadline).map_err(net_err)?;
        let mut c = Conn {
            stream: Arc::new(stream),
            shared: Arc::new(Shared {
                last_write: Mutex::new(Instant::now()),
                stop: Mutex::new(false),
                stop_cv: Condvar::new(),
                tick: Mutex::new(None),
            }),
            ticker: None,
            frame_max,
            heartbeat: Duration::ZERO,
            timeout,
            max_body,
            err: None,
            blocked: None,
            flow_stopped: false,
            confirming: false,
            seq: 0,
            pending: BTreeSet::new(),
            nacked: BTreeSet::new(),
            returns: Vec::new(),
            deliveries: VecDeque::new(),
            content: None,
            closing: Arc::new(AtomicBool::new(false)),
        };
        if let Err(e) = c.open(cfg, ctx, deadline) {
            c.stream.close();
            return Err(e);
        }
        c.start_ticker();
        Ok(c)
    }

    /// Negotiates the connection and opens the channel.
    fn open(&mut self, cfg: &Config, ctx: &Ctx, deadline: Instant) -> Result<(), Error> {
        self.write(ctx, b"AMQP\x00\x00\x09\x01".to_vec())?;
        let p = self.expect(ctx, deadline, 0, CONNECTION_START)?;
        let mut d = Dec::new(&p);
        d.u8();
        d.u8();
        d.table(0);
        let mechs = d.long();
        if let Some(e) = d.err {
            return Err(other(e));
        }
        let (mech, resp) = if cfg.external {
            ("EXTERNAL", Vec::new())
        } else {
            let mut r = vec![0u8];
            r.extend_from_slice(cfg.username.as_bytes());
            r.push(0);
            r.extend_from_slice(cfg.password.as_bytes());
            ("PLAIN", r)
        };
        if !mechs.split_whitespace().any(|m| m == mech) {
            return Err(other(format!(
                "amqp: the broker does not take {mech}, only {}",
                mechs.split_whitespace().collect::<Vec<_>>().join(" ")
            )));
        }
        let mut caps = Table::new();
        for c in [
            "publisher_confirms",
            "consumer_cancel_notify",
            "connection.blocked",
            "basic.nack",
            "authentication_failure_close",
        ] {
            caps.insert(c.to_owned(), FieldValue::Bool(true));
        }
        let mut props = Table::new();
        props.insert("product".to_owned(), FieldValue::Str("akit".to_owned()));
        props.insert("platform".to_owned(), FieldValue::Str("Rust".to_owned()));
        props.insert("capabilities".to_owned(), FieldValue::Table(caps));
        if !cfg.name.is_empty() {
            props.insert(
                "connection_name".to_owned(),
                FieldValue::Str(cfg.name.clone()),
            );
        }
        let m = Enc::method(CONNECTION_START_OK)
            .table(&props)
            .short(mech)
            .long(&resp)
            .short("en_US");
        self.write(ctx, method_frame(0, &m))?;
        let p = self.expect(ctx, deadline, 0, CONNECTION_TUNE)?;
        let mut d = Dec::new(&p);
        let (ch_max, frame_max, hb) = (d.u16(), d.u32(), d.u16());
        if frame_max != 0 && frame_max < self.frame_max {
            self.frame_max = frame_max.max(MIN_FRAME_MAX);
        }
        let server = Duration::from_secs(u64::from(hb));
        self.heartbeat = match cfg.heartbeat {
            None => Duration::ZERO,
            Some(want) if want.is_zero() || (!server.is_zero() && server < want) => server,
            Some(want) => want,
        };
        let secs = u16::try_from(self.heartbeat.as_secs()).unwrap_or(u16::MAX);
        let m = Enc::method(CONNECTION_TUNE_OK)
            .u16(ch_max)
            .u32(self.frame_max)
            .u16(secs);
        self.write(ctx, method_frame(0, &m))?;
        let vhost = if cfg.vhost.is_empty() {
            "/"
        } else {
            &cfg.vhost
        };
        let m = Enc::method(CONNECTION_OPEN)
            .short(vhost)
            .short("")
            .bits(&[false]);
        self.write(ctx, method_frame(0, &m))?;
        self.expect(ctx, deadline, 0, CONNECTION_OPEN_OK)?;
        self.write(
            ctx,
            method_frame(CHANNEL, &Enc::method(CHANNEL_OPEN).short("")),
        )?;
        self.expect(ctx, deadline, CHANNEL, CHANNEL_OPEN_OK)?;
        Ok(())
    }

    /// Reads method `id` on `ch` while the connection opens; a close is the broker's refusal.
    fn expect(&mut self, ctx: &Ctx, deadline: Instant, ch: u16, id: u32) -> Result<Vec<u8>, Error> {
        loop {
            let f = self.read_frame(ctx, deadline)?;
            if f.typ == FRAME_HEARTBEAT {
                continue;
            }
            let mut d = Dec::new(&f.payload);
            let got = d.u32();
            if f.typ != FRAME_METHOD || d.err.is_some() {
                return Err(other(super::codec::BAD_FRAME));
            }
            if got == CONNECTION_CLOSE || got == CHANNEL_CLOSE {
                return Err(close_error(&mut d, got == CONNECTION_CLOSE));
            }
            if got == CONNECTION_SECURE {
                return Err(other(
                    "amqp: the broker asks a challenge of the mechanism, which neither PLAIN nor EXTERNAL answers",
                ));
            }
            if got != id || f.channel != ch {
                return Err(other(format!(
                    "amqp: method {}.{} where {}.{} was expected",
                    got >> 16,
                    got & 0xffff,
                    id >> 16,
                    id & 0xffff
                )));
            }
            return Ok(f.payload.get(4..).unwrap_or_default().to_vec());
        }
    }

    fn start_ticker(&mut self) {
        let shared = Arc::clone(&self.shared);
        let stream = Arc::clone(&self.stream);
        let wake = self.stream.interrupter();
        let hb = self.heartbeat;
        let spawned = std::thread::Builder::new()
            .name("akit-amqp-ticker".to_owned())
            .spawn(move || ticker(&shared, &stream, &wake, hb));
        self.ticker = spawned.ok();
    }

    /// The `frame_max` agreed.
    #[must_use]
    pub fn frame_max(&self) -> u32 {
        self.frame_max
    }

    /// The heartbeat interval agreed; zero when off.
    #[must_use]
    pub fn heartbeat(&self) -> Duration {
        self.heartbeat
    }

    /// A [`Waker`] of this connection's waits.
    #[must_use]
    pub fn waker(&self) -> Waker {
        Waker(self.stream.interrupter())
    }

    /// Has [`next_delivery`](Self::next_delivery) return at each `tick` too (the owner's own
    /// clock: a job's idle end); `None` for no tick.
    pub fn set_tick(&self, tick: Option<Duration>) {
        *self
            .shared
            .tick
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = tick;
        self.shared.stop_cv.notify_all();
    }

    /// Why the connection ended; `None` while it works.
    #[must_use]
    pub fn err(&self) -> Option<&Error> {
        self.err.as_ref()
    }

    /// Changes the bound of answers and waits (the tests').
    pub fn set_timeout(&mut self, t: Duration) {
        self.timeout = t;
    }

    fn fail(&mut self, e: Error) -> Error {
        if self.err.is_none() {
            self.err = Some(e.clone());
            self.stream.close();
        }
        e
    }

    fn write(&mut self, ctx: &Ctx, b: Vec<u8>) -> Result<(), Error> {
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        let deadline = Instant::now()
            .checked_add(self.timeout)
            .unwrap_or_else(Instant::now);
        let res = self
            .stream
            .send_owned(b)
            .and_then(|()| self.stream.flush(ctx, deadline));
        *self
            .shared
            .last_write
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
        res.map_err(|e| {
            let e = net_err(e);
            self.fail(e)
        })
    }

    /// Reads a frame by `deadline`, an interrupt read as a heartbeat frame (so callers go on
    /// waiting); the broker silent for two heartbeats fails the connection.
    fn read_frame(&mut self, ctx: &Ctx, deadline: Instant) -> Result<Frame, Error> {
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        let beat = (!self.heartbeat.is_zero())
            .then(|| {
                Instant::now().checked_add(
                    self.heartbeat
                        .saturating_mul(2)
                        .saturating_add(Duration::from_secs(1)),
                )
            })
            .flatten();
        let until = beat.map_or(deadline, |b| b.min(deadline));
        let max = usize::try_from(self.frame_max).unwrap_or(usize::MAX);
        match self.stream.read(ctx, until, |b| parse_frame(b, max)) {
            Ok(f) => Ok(f),
            Err(NetError::Interrupted) => Ok(Frame {
                typ: FRAME_HEARTBEAT,
                channel: 0,
                payload: Vec::new(),
            }),
            Err(NetError::Timeout) if beat.is_some_and(|b| b <= deadline) => {
                let e = other(format!(
                    "amqp: no heartbeat from the broker in {:?}",
                    self.heartbeat.saturating_mul(2)
                ));
                Err(self.fail(e))
            }
            Err(e) => {
                let e = net_err(e);
                Err(self.fail(e))
            }
        }
    }

    /// Takes a frame: content into the message being read, the broker's unasked methods into the
    /// connection's state; a method answering a call comes back.
    fn handle(&mut self, ctx: &Ctx, f: Frame) -> Result<Option<Reply>, Error> {
        match f.typ {
            FRAME_HEARTBEAT => return Ok(None),
            FRAME_HEADER | FRAME_BODY => {
                let Some(cur) = self.content.as_mut() else {
                    return Err(other(super::codec::BAD_FRAME));
                };
                if f.channel != CHANNEL || (f.typ == FRAME_BODY) != cur.header {
                    return Err(other(super::codec::BAD_FRAME));
                }
                if f.typ == FRAME_HEADER {
                    let (size, props) = read_header(&f.payload).map_err(other)?;
                    if size > u64::try_from(self.max_body).unwrap_or(u64::MAX) {
                        return Err(Error::TooLarge(format!(
                            "{size} bytes, more than {}",
                            self.max_body
                        )));
                    }
                    cur.size = size;
                    cur.props = props;
                    cur.header = true;
                    cur.body = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
                } else {
                    let n = cur.body.len().saturating_add(f.payload.len());
                    if u64::try_from(n).unwrap_or(u64::MAX) > cur.size {
                        return Err(other(super::codec::BAD_FRAME));
                    }
                    cur.body.extend_from_slice(&f.payload);
                }
                if !cur.header || u64::try_from(cur.body.len()).unwrap_or(0) < cur.size {
                    return Ok(None);
                }
                if let Some(c) = self.content.take() {
                    self.complete(c);
                }
                return Ok(None);
            }
            FRAME_METHOD => {}
            _ => return Err(other(super::codec::BAD_FRAME)),
        }
        if self.content.is_some() {
            return Err(other(super::codec::BAD_FRAME));
        }
        let mut d = Dec::new(&f.payload);
        let id = d.u32();
        if d.err.is_some() {
            return Err(other(super::codec::BAD_FRAME));
        }
        if f.channel == 0 {
            return self.conn_method(ctx, id, &mut d).map(|()| None);
        }
        if f.channel != CHANNEL {
            return Err(other(super::codec::BAD_FRAME));
        }
        match id {
            BASIC_DELIVER => {
                let mut dl = Delivery {
                    consumer_tag: d.short(),
                    delivery_tag: d.u64(),
                    ..Delivery::default()
                };
                dl.redelivered = d.u8() & 1 != 0;
                dl.exchange = d.short();
                dl.routing_key = d.short();
                if let Some(e) = d.err {
                    return Err(other(e));
                }
                self.content = Some(Content {
                    deliver: Some(dl),
                    ret: None,
                    size: 0,
                    props: Properties::default(),
                    body: Vec::new(),
                    header: false,
                });
                Ok(None)
            }
            BASIC_RETURN => {
                let r = Return {
                    code: d.u16(),
                    text: d.short(),
                    exchange: d.short(),
                    routing_key: d.short(),
                    ..Return::default()
                };
                if let Some(e) = d.err {
                    return Err(other(e));
                }
                self.content = Some(Content {
                    deliver: None,
                    ret: Some(r),
                    size: 0,
                    props: Properties::default(),
                    body: Vec::new(),
                    header: false,
                });
                Ok(None)
            }
            BASIC_ACK | BASIC_NACK => {
                let tag = d.u64();
                let multiple = d.u8() & 1 != 0;
                if let Some(e) = d.err {
                    return Err(other(e));
                }
                self.confirm(tag, multiple, id == BASIC_NACK);
                Ok(None)
            }
            CHANNEL_FLOW => {
                let active = d.u8() & 1 != 0;
                self.flow_stopped = !active;
                let m = Enc::method(CHANNEL_FLOW_OK).bits(&[active]);
                self.write(ctx, method_frame(CHANNEL, &m))?;
                Ok(None)
            }
            CHANNEL_CLOSE => {
                let e = close_error(&mut d, false);
                let _ = self.write(ctx, method_frame(CHANNEL, &Enc::method(CHANNEL_CLOSE_OK)));
                Err(e)
            }
            BASIC_CANCEL => Err(other(format!(
                "amqp: the broker cancelled the consumer {}: its queue was deleted, or its node lost",
                d.short()
            ))),
            _ => Ok(Some((id, f.payload.get(4..).unwrap_or_default().to_vec()))),
        }
    }

    /// Takes a method of channel 0.
    fn conn_method(&mut self, ctx: &Ctx, id: u32, d: &mut Dec<'_>) -> Result<(), Error> {
        match id {
            CONNECTION_CLOSE => {
                let e = close_error(d, true);
                let _ = self.write(ctx, method_frame(0, &Enc::method(CONNECTION_CLOSE_OK)));
                Err(e)
            }
            CONNECTION_CLOSE_OK => Err(Error::Closed),
            CONNECTION_BLOCKED => {
                let reason = d.short();
                self.blocked = Some(reason);
                Ok(())
            }
            CONNECTION_UNBLOCKED => {
                self.blocked = None;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn complete(&mut self, m: Content) {
        if let Some(mut r) = m.ret {
            r.properties = m.props;
            r.body = m.body;
            if self.returns.len() < 65536 {
                self.returns.push(r);
            }
            return;
        }
        if let Some(mut d) = m.deliver {
            d.properties = m.props;
            d.body = m.body;
            self.deliveries.push_back(d);
        }
    }

    fn confirm(&mut self, tag: u64, multiple: bool, nack: bool) {
        let done: Vec<u64> = if multiple {
            self.pending.range(..=tag).copied().collect()
        } else {
            self.pending.get(&tag).copied().into_iter().collect()
        };
        for s in done {
            self.pending.remove(&s);
            if nack {
                self.nacked.insert(s);
            }
        }
    }

    /// Takes frames until `stop` holds or `deadline` passes; a frame's error fails the
    /// connection.
    fn pump(
        &mut self,
        ctx: &Ctx,
        deadline: Instant,
        mut stop: impl FnMut(&Conn, Option<&Reply>) -> bool,
    ) -> Result<Option<Reply>, Error> {
        loop {
            if stop(self, None) {
                return Ok(None);
            }
            if Instant::now() >= deadline {
                return Err(other("amqp: i/o timeout"));
            }
            let f = self.read_frame(ctx, deadline)?;
            match self.handle(ctx, f) {
                Ok(Some(r)) => {
                    if stop(self, Some(&r)) {
                        return Ok(Some(r));
                    }
                }
                Ok(None) => {}
                Err(e) => return Err(self.fail(e)),
            }
        }
    }

    /// Sends a method on the channel and waits for its answer, `want`.
    fn call(&mut self, ctx: &Ctx, m: &Enc, want: u32) -> Result<Vec<u8>, Error> {
        self.write(ctx, method_frame(CHANNEL, m))?;
        let deadline = Instant::now()
            .checked_add(self.timeout)
            .unwrap_or_else(Instant::now);
        let timeout = self.timeout;
        match self.pump(ctx, deadline, |_, r| r.is_some()) {
            Ok(Some((id, p))) if id == want => Ok(p),
            Ok(Some((id, _))) => {
                let e = other(format!(
                    "amqp: method {}.{} where {}.{} was expected",
                    id >> 16,
                    id & 0xffff,
                    want >> 16,
                    want & 0xffff
                ));
                Err(self.fail(e))
            }
            Ok(None) => Err(other("amqp: no answer")),
            Err(Error::Other(e)) if e == "amqp: i/o timeout" => Err(self.fail(other(format!(
                "amqp: no answer {}.{} in {timeout:?}",
                want >> 16,
                want & 0xffff
            )))),
            Err(e) => Err(e),
        }
    }

    /// Sets how many deliveries each consumer of the channel may have unacknowledged.
    ///
    /// # Errors
    ///
    /// The broker's refusal, or the connection lost.
    pub fn qos(&mut self, ctx: &Ctx, prefetch: u16) -> Result<(), Error> {
        let m = Enc::method(BASIC_QOS).u32(0).u16(prefetch).bits(&[false]);
        self.call(ctx, &m, BASIC_QOS_OK).map(|_| ())
    }

    /// Starts a consumer of `queue`, its deliveries acknowledged by hand, with `args`
    /// (`x-stream-offset` for a stream queue); the tag is the broker's when empty. It returns
    /// the consumer's tag.
    ///
    /// # Errors
    ///
    /// The broker's refusal, or the connection lost.
    pub fn consume(
        &mut self,
        ctx: &Ctx,
        queue: &str,
        tag: &str,
        args: &Table,
    ) -> Result<String, Error> {
        let m = Enc::method(BASIC_CONSUME)
            .u16(0)
            .short(queue)
            .short(tag)
            .bits(&[false, false, false, false])
            .table(args);
        let p = self.call(ctx, &m, BASIC_CONSUME_OK)?;
        let mut d = Dec::new(&p);
        let t = d.short();
        d.err.map_or(Ok(t), |e| Err(other(e)))
    }

    /// The next delivery: one already read, or the next to come; `None` when the wait was woken
    /// (by a [`Waker`] or a tick) before one came.
    ///
    /// # Errors
    ///
    /// The connection lost, or the broker's close.
    pub fn next_delivery(&mut self, ctx: &Ctx) -> Result<Option<Delivery>, Error> {
        if let Some(d) = self.deliveries.pop_front() {
            return Ok(Some(d));
        }
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        let far = Instant::now()
            .checked_add(Duration::from_secs(365 * 86_400))
            .unwrap_or_else(Instant::now);
        loop {
            let max = usize::try_from(self.frame_max).unwrap_or(usize::MAX);
            let beat = (!self.heartbeat.is_zero())
                .then(|| {
                    Instant::now().checked_add(
                        self.heartbeat
                            .saturating_mul(2)
                            .saturating_add(Duration::from_secs(1)),
                    )
                })
                .flatten();
            let f = match self
                .stream
                .read(ctx, beat.unwrap_or(far), |b| parse_frame(b, max))
            {
                Ok(f) => f,
                Err(NetError::Interrupted) => return Ok(None),
                Err(NetError::Timeout) if beat.is_some() => {
                    let e = other(format!(
                        "amqp: no heartbeat from the broker in {:?}",
                        self.heartbeat.saturating_mul(2)
                    ));
                    return Err(self.fail(e));
                }
                Err(e) => {
                    let e = net_err(e);
                    return Err(self.fail(e));
                }
            };
            match self.handle(ctx, f) {
                Ok(_) => {}
                Err(e) => return Err(self.fail(e)),
            }
            if let Some(d) = self.deliveries.pop_front() {
                return Ok(Some(d));
            }
        }
    }

    /// Acknowledges delivery `tag`, and every one before it when `multiple`.
    ///
    /// # Errors
    ///
    /// The connection lost.
    pub fn ack(&mut self, ctx: &Ctx, tag: u64, multiple: bool) -> Result<(), Error> {
        let m = Enc::method(BASIC_ACK).u64(tag).bits(&[multiple]);
        self.write(ctx, method_frame(CHANNEL, &m))
    }

    /// Queues an acknowledgement of delivery `tag` (and every one before it when `multiple`)
    /// without waiting for it to be written: for a thread that must not block, while no other
    /// uses the connection.
    ///
    /// # Errors
    ///
    /// The connection lost.
    pub fn ack_queued(&self, tag: u64, multiple: bool) -> Result<(), Error> {
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        let m = Enc::method(BASIC_ACK).u64(tag).bits(&[multiple]);
        self.stream
            .send_owned(method_frame(CHANNEL, &m))
            .map_err(net_err)
    }

    /// Refuses delivery `tag`, and every one before it when `multiple`, the broker requeueing
    /// them when `requeue`.
    ///
    /// # Errors
    ///
    /// The connection lost.
    pub fn nack(
        &mut self,
        ctx: &Ctx,
        tag: u64,
        multiple: bool,
        requeue: bool,
    ) -> Result<(), Error> {
        let m = Enc::method(BASIC_NACK).u64(tag).bits(&[multiple, requeue]);
        self.write(ctx, method_frame(CHANNEL, &m))
    }

    /// Declares a queue, or with `passive` checks that it is there, and returns its counts.
    ///
    /// # Errors
    ///
    /// The broker's refusal (404 for a passive declare of a queue not there), or the connection
    /// lost.
    pub fn queue_declare(
        &mut self,
        ctx: &Ctx,
        name: &str,
        passive: bool,
        durable: bool,
        args: &Table,
    ) -> Result<QueueInfo, Error> {
        let m = Enc::method(QUEUE_DECLARE)
            .u16(0)
            .short(name)
            .bits(&[passive, durable, false, false, false])
            .table(args);
        let p = self.call(ctx, &m, QUEUE_DECLARE_OK)?;
        let mut d = Dec::new(&p);
        let q = QueueInfo {
            name: d.short(),
            messages: d.u32(),
            consumers: d.u32(),
        };
        d.err.map_or(Ok(q), |e| Err(other(e)))
    }

    /// Puts the channel in confirm mode: [`publish`](Self::publish) then returns sequence
    /// numbers [`wait_confirms`](Self::wait_confirms) waits on.
    ///
    /// # Errors
    ///
    /// The broker's refusal, or the connection lost.
    pub fn confirm_select(&mut self, ctx: &Ctx) -> Result<(), Error> {
        self.call(
            ctx,
            &Enc::method(CONFIRM_SELECT).bits(&[false]),
            CONFIRM_SELECT_OK,
        )?;
        self.confirming = true;
        Ok(())
    }

    /// Sends a message, waiting while the broker blocks publishing, up to the timeout. In
    /// confirm mode it returns the message's sequence number, 0 otherwise.
    ///
    /// # Errors
    ///
    /// A body past `max_body` ([`Error::TooLarge`]), a name past 255 bytes, the broker blocking
    /// past the timeout ([`Error::Blocked`]), or the connection lost.
    pub fn publish(
        &mut self,
        ctx: &Ctx,
        exchange: &str,
        key: &str,
        mandatory: bool,
        p: &Properties,
        body: &[u8],
    ) -> Result<u64, Error> {
        if body.len() > self.max_body {
            return Err(Error::TooLarge(format!(
                "{} bytes, more than {}",
                body.len(),
                self.max_body
            )));
        }
        if exchange.len() > 255 || key.len() > 255 {
            return Err(other(
                "amqp: an exchange or routing key longer than 255 bytes",
            ));
        }
        self.wait_unblocked(ctx)?;
        let mut seq = 0;
        if self.confirming {
            self.seq = self.seq.saturating_add(1);
            seq = self.seq;
            self.pending.insert(seq);
        }
        let most = usize::try_from(self.frame_max)
            .unwrap_or(usize::MAX)
            .saturating_sub(FRAME_OVERHEAD)
            .max(1);
        let m = Enc::method(BASIC_PUBLISH)
            .u16(0)
            .short(exchange)
            .short(key)
            .bits(&[mandatory, false]);
        let mut b = Vec::with_capacity(body.len().saturating_add(256));
        append_frame(&mut b, FRAME_METHOD, CHANNEL, &m.0);
        append_frame(
            &mut b,
            FRAME_HEADER,
            CHANNEL,
            &p.header(u64::try_from(body.len()).unwrap_or(u64::MAX)),
        );
        for chunk in body.chunks(most) {
            append_frame(&mut b, FRAME_BODY, CHANNEL, chunk);
        }
        self.write(ctx, b)?;
        Ok(seq)
    }

    /// Waits, up to the timeout, while the broker blocks publishing, taking frames meanwhile.
    fn wait_unblocked(&mut self, ctx: &Ctx) -> Result<(), Error> {
        if self.blocked.is_none() && !self.flow_stopped {
            return Ok(());
        }
        let deadline = Instant::now()
            .checked_add(self.timeout)
            .unwrap_or_else(Instant::now);
        let timeout = self.timeout;
        match self.pump(ctx, deadline, |c, _| c.blocked.is_none() && !c.flow_stopped) {
            Ok(_) => Ok(()),
            Err(Error::Other(e)) if e == "amqp: i/o timeout" => {
                let why = self
                    .blocked
                    .clone()
                    .unwrap_or_else(|| "channel.flow".to_owned());
                Err(Error::Blocked(format!("{why} for {timeout:?}")))
            }
            Err(e) => Err(e),
        }
    }

    /// Waits until the broker has confirmed every message from sequence number `from` to `to`,
    /// each confirm giving the timeout again, and returns those it nacked.
    ///
    /// # Errors
    ///
    /// No confirm within the timeout, or the connection lost.
    pub fn wait_confirms(&mut self, ctx: &Ctx, from: u64, to: u64) -> Result<Vec<u64>, Error> {
        let timeout = self.timeout;
        loop {
            if self.pending.range(from..=to).next().is_none() {
                let nacked: Vec<u64> = self.nacked.range(from..=to).copied().collect();
                for n in &nacked {
                    self.nacked.remove(n);
                }
                return Ok(nacked);
            }
            let left = self.pending.range(from..=to).count();
            let deadline = Instant::now()
                .checked_add(timeout)
                .unwrap_or_else(Instant::now);
            match self.pump(ctx, deadline, |c, _| {
                c.pending.range(from..=to).count() < left
            }) {
                Ok(_) => {}
                Err(Error::Other(e)) if e == "amqp: i/o timeout" => {
                    return Err(self.fail(other(format!(
                        "amqp: the broker confirmed none of the messages left in {timeout:?}"
                    ))));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// The mandatory messages the broker returned since the last call.
    pub fn take_returns(&mut self) -> Vec<Return> {
        std::mem::take(&mut self.returns)
    }

    /// Closes the connection, telling the broker, within the timeout.
    pub fn close(&mut self) {
        if self.closing.swap(true, Ordering::AcqRel) {
            return;
        }
        if self.err.is_none() {
            let ctx = Ctx::new();
            let m = Enc::method(CONNECTION_CLOSE).u16(200).short("bye").u32(0);
            if self.write(&ctx, method_frame(0, &m)).is_ok() {
                let deadline = Instant::now()
                    .checked_add(self.timeout)
                    .unwrap_or_else(Instant::now);
                let _ = self.pump(&ctx, deadline, |_, _| false);
            }
        }
        // Closed, whether or not the broker answered in time.
        self.err = Some(Error::Closed);
        self.stream.close();
        self.stop_ticker();
    }

    fn stop_ticker(&mut self) {
        *self
            .shared
            .stop
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        self.shared.stop_cv.notify_all();
        if let Some(h) = self.ticker.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.stream.close();
        self.stop_ticker();
    }
}

/// The ticker: a heartbeat once nothing was written for half the interval, and the owner's
/// wait woken at its tick, until the connection stops. Its waits are about time: heartbeats
/// and the owner's own clock.
fn ticker(shared: &Shared, stream: &Stream, wake: &Interrupter, hb: Duration) {
    let mut hb_frame = Vec::new();
    append_frame(&mut hb_frame, FRAME_HEARTBEAT, 0, &[]);
    let half = hb.checked_div(2).unwrap_or_default();
    let mut next_tick: Option<Instant> = None;
    let mut stop = shared.stop.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if *stop {
            return;
        }
        let now = Instant::now();
        let tick = *shared.tick.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(t) = tick {
            let at = *next_tick.get_or_insert_with(|| now.checked_add(t).unwrap_or(now));
            if now >= at {
                wake.interrupt();
                next_tick = now.checked_add(t);
            }
        } else {
            next_tick = None;
        }
        let mut wait = Duration::from_secs(3600);
        if !half.is_zero() {
            let last = *shared
                .last_write
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let due = last.checked_add(half).unwrap_or(now);
            if now >= due {
                if stream.send(&hb_frame).is_err() {
                    return;
                }
                *shared
                    .last_write
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = now;
                wait = half;
            } else {
                wait = due.saturating_duration_since(now);
            }
        }
        if let Some(at) = next_tick {
            wait = wait.min(at.saturating_duration_since(now));
        }
        stop = shared
            .stop_cv
            .wait_timeout(stop, wait.max(Duration::from_millis(1)))
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}
