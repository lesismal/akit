//! A connection to a NATS server (fit's `conn.go`): the text protocol of nats-server 2.x over TCP
//! or TLS (upgraded after the server's INFO, fit's decision 10), authenticated with a token, a
//! user and password, an NKey or a JWT and its NKey; kept alive with PINGs, two unanswered
//! taking it for dead; reconnected across the cluster's servers, those INFO names among them,
//! `reconnect_wait` between rounds, its subscriptions made again; a server in lame duck mode
//! left for another.
//!
//! A [`Client`] is driven by the thread that owns it (a source's, a sink's writer: never an I/O
//! thread): every read and write is that thread's, answers to a request read in turn with the
//! other subscriptions' messages, which wait in the client, bounded, until asked for. A wait for
//! the server ends at its deadline, when a PING is due, when the caller's [`Ctx`] is done, or when
//! a [`Waker`] wakes it from another thread, all in one [`Stream::wait`]: no thread of the
//! client's own. Its connections' I/O runs under a context of the client's own, so that the end
//! of a caller's context ends that caller's wait but leaves the connection to whoever calls next
//! (a source's acknowledgements, sent after its run). Lines are bounded by [`MAX_LINE`],
//! messages by the server's `max_payload`.

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use akio::tls::{BlockingTls, ClientConfig};
use akit_config::value::{Value as J, parse};
use akit_sync::Ctx;
use akit_sync::json::append_string;
use akit_sync_net::{Dial, Io, Limits, Net, NetError, Stream, net_error};

use super::nkeys::KeyPair;

/// The default bound of connecting, of TLS and of the CONNECT's answer.
pub const DEFAULT_DIAL_TIMEOUT: Duration = Duration::from_secs(10);
/// The default interval a connection is PINGed at.
pub const DEFAULT_PING_INTERVAL: Duration = Duration::from_secs(30);
/// The default wait after trying every server in vain.
pub const DEFAULT_RECONNECT_WAIT: Duration = Duration::from_secs(1);
/// The default bound of the messages held for [`Client::next`] (fit's source's `buffer`).
pub const DEFAULT_MAX_HELD: usize = 10_000;
/// The longest protocol line: an INFO, a MSG's line, an -ERR.
pub const MAX_LINE: usize = 64 << 10;
/// How many PINGs may go unanswered before the connection is taken for dead.
const MAX_PINGS_OUT: u32 = 2;
/// The server's `max_payload` when its INFO says none.
const DEFAULT_MAX_PAYLOAD: usize = 1 << 20;
/// The largest `max_payload` taken from a server: what the inbox is sized for.
const MOST_MAX_PAYLOAD: usize = 64 << 20;
/// The client's wildcard subscription, which answers to its inbox come by.
const INBOX_SID: u64 = 1;
/// How much a read takes at once.
const READ_CHUNK: usize = 32 << 10;

/// How a [`Client`] connects.
#[derive(Clone, Default)]
pub struct Config {
    /// The servers, `host:port` each; those the servers' INFO names are added.
    pub servers: Vec<String>,
    /// TLS, upgraded to after the server's INFO, when set.
    pub tls: Option<ClientConfig>,
    /// The name the servers' certificates must have; each server's host when empty.
    pub server_name: String,
    /// The client's name, in the server's monitoring.
    pub name: String,
    /// A token to authenticate with.
    pub token: String,
    /// A user and password to authenticate with.
    pub user: String,
    /// The password.
    pub password: String,
    /// An NKey, whose key signs the server's nonce; with `jwt`, the user's.
    pub nkey: Option<KeyPair>,
    /// A user's JWT, with `nkey`.
    pub jwt: String,
    /// The bound of connecting, TLS and the CONNECT's answer, and of each request's answer:
    /// [`DEFAULT_DIAL_TIMEOUT`] when zero.
    pub dial_timeout: Duration,
    /// How often the connection is PINGed: [`DEFAULT_PING_INTERVAL`] when zero.
    pub ping_interval: Duration,
    /// The wait after trying every server in vain: [`DEFAULT_RECONNECT_WAIT`] when zero.
    pub reconnect_wait: Duration,
    /// The most messages of subscriptions held, read while waiting for something else, before
    /// [`Client::next`] takes them: past it they are dropped ([`Client::dropped`]).
    /// [`DEFAULT_MAX_HELD`] when 0.
    pub max_held: usize,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("servers", &self.servers)
            .field("tls", &self.tls.is_some())
            .field("name", &self.name)
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

/// What a server's INFO says of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    /// `server_id`.
    pub server_id: String,
    /// `version`.
    pub version: String,
    /// `headers`.
    pub headers: bool,
    /// `max_payload`.
    pub max_payload: usize,
    /// `auth_required`.
    pub auth_required: bool,
    /// `tls_required`.
    pub tls_required: bool,
    /// `nonce`.
    pub nonce: String,
    /// `connect_urls`.
    pub connect_urls: Vec<String>,
    /// `jetstream`.
    pub jetstream: bool,
    /// `ldm`: the server is shutting down.
    pub lame_duck: bool,
}

fn info_of(s: &str) -> Result<Info, String> {
    let J::Object(m) = parse(s).map_err(|e| e.to_string())? else {
        return Err("not an object".to_owned());
    };
    let mut i = Info::default();
    for (k, v) in m {
        match (k.as_str(), v) {
            ("server_id", J::String(s)) => i.server_id = s,
            ("version", J::String(s)) => i.version = s,
            ("headers", J::Bool(b)) => i.headers = b,
            ("max_payload", J::Number(n)) => i.max_payload = n.parse().unwrap_or(0),
            ("auth_required", J::Bool(b)) => i.auth_required = b,
            ("tls_required", J::Bool(b)) => i.tls_required = b,
            ("nonce", J::String(s)) => i.nonce = s,
            ("connect_urls", J::Array(a)) => {
                i.connect_urls = a
                    .into_iter()
                    .filter_map(|u| match u {
                        J::String(s) => Some(s),
                        _ => None,
                    })
                    .collect();
            }
            ("jetstream", J::Bool(b)) => i.jetstream = b,
            ("ldm", J::Bool(b)) => i.lame_duck = b,
            _ => {}
        }
    }
    Ok(i)
}

/// A message's headers, each name's values, in the order they came.
pub type Header = Vec<(String, String)>;

/// `name`'s first value in `h`, the name matched without regard to case.
#[must_use]
pub fn header_get<'a>(h: &'a Header, name: &str) -> Option<&'a str> {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// A message the client received.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Msg {
    /// Its subject.
    pub subject: String,
    /// Its reply subject.
    pub reply: String,
    /// Its headers.
    pub header: Header,
    /// Its data.
    pub data: Vec<u8>,
    /// A status message's code, as JetStream's 404 No Messages; 0 for a message.
    pub status: u16,
    /// A status's description.
    pub description: String,
}

/// What went wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The client is closed.
    Closed,
    /// The caller's context is done.
    Stopped,
    /// The connection was lost under a call (fit's `ErrDisconnected`): no answer will come.
    Disconnected,
    /// No answer, or nothing read, within the bound.
    Timeout(String),
    /// A message larger than the server's `max_payload`.
    MaxPayload(String),
    /// No one subscribes to a request's subject (a status 503).
    NoResponders(String),
    /// A subject empty or holding white space.
    BadSubject,
    /// The server refused the connection (`-ERR` while connecting).
    Refused(String),
    /// A JetStream API's error answer: its code, its error code and description.
    Api {
        /// The HTTP-like code.
        code: u16,
        /// JetStream's error code.
        err_code: u32,
        /// Its description.
        description: String,
    },
    /// A status where messages were expected, as a pull consumer's 409.
    Status(u16, String),
    /// Anything else: the connection broke, the server's -ERR, a line out of the protocol.
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Closed => f.write_str("nats: the client is closed"),
            Error::Stopped => f.write_str("nats: the pipeline is stopping"),
            Error::Disconnected => f.write_str("nats: disconnected from the server"),
            Error::Timeout(w) => write!(f, "nats: {w}: timed out"),
            Error::MaxPayload(w) => write!(
                f,
                "nats: the message is larger than the server's max_payload: {w}"
            ),
            Error::NoResponders(w) => write!(f, "nats: no responders {w}"),
            Error::BadSubject => f.write_str("nats: a subject is empty or holds white space"),
            Error::Refused(w) => write!(f, "nats: the server refused the connection: {w}"),
            Error::Api {
                code,
                err_code,
                description,
            } => write!(f, "nats: jetstream: {description} ({code}, {err_code})"),
            Error::Status(s, d) => write!(f, "nats: jetstream: status {s} {d}"),
            Error::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// Whether it is a JetStream API error of `err_code`.
    #[must_use]
    pub fn is_api(&self, err_code: u32) -> bool {
        matches!(self, Error::Api { err_code: c, .. } if *c == err_code)
    }
}

fn other(e: impl Into<String>) -> Error {
    Error::Other(e.into())
}

/// Whether `s` may be a subject: not empty, no white space.
#[must_use]
pub fn valid_subject(s: &str) -> bool {
    !s.is_empty() && !s.contains([' ', '\t', '\r', '\n'])
}

/// A connection's transport: the stream as a blocking byte stream, TLS over it after INFO.
enum Link {
    Plain(Io),
    Tls(Box<BlockingTls<Io>>),
}

impl Link {
    fn io(&self) -> &Io {
        match self {
            Link::Plain(io) => io,
            Link::Tls(t) => t.get_ref(),
        }
    }

    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Link::Plain(io) => io.read(b),
            Link::Tls(t) => t.read(b),
        }
    }

    fn write_all(&mut self, b: &[u8]) -> std::io::Result<()> {
        match self {
            Link::Plain(io) => io.write_all(b).and_then(|()| io.flush()),
            Link::Tls(t) => t.write_all(b).and_then(|()| t.flush()),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a [`Waker`] and the client share: the wake asked, and the current connection's waker.
#[derive(Default)]
struct Wake {
    asked: AtomicBool,
    stream: Mutex<Option<akit_sync_net::Waker>>,
}

/// Wakes a [`Client`]'s wait from another thread: the wait under way, or the next, returns
/// [`Event::Woken`] ([`Client::next`]) or calls its wake hook ([`Client::fetch`]). It outlives
/// reconnects.
#[derive(Clone)]
pub struct Waker(Arc<Wake>);

impl Waker {
    /// Wakes the owner's wait under way, or its next.
    pub fn wake(&self) {
        self.0.asked.store(true, Ordering::Release);
        if let Some(w) = lock(&self.0.stream).as_ref() {
            w.wake();
        }
    }
}

impl std::fmt::Debug for Waker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Waker")
    }
}

/// What a wait for the server gave.
#[derive(Debug)]
pub enum Event {
    /// A message of subscription `sid`.
    Msg(u64, Msg),
    /// The wait was woken by a [`Waker`].
    Woken,
}

/// One thing read from the server.
enum Frame {
    Line(String),
    Msg(u64, Msg),
}

/// What one read gave.
enum Got {
    Frame(Frame),
    /// A [`Waker`] woke it.
    Woken,
    /// Its deadline passed, or a PING is due.
    Due,
}

/// A subscription, made again on each new connection.
#[derive(Debug, Clone)]
struct Sub {
    subject: String,
    queue: String,
}

/// A connection to a NATS server, made again to another of the cluster's when it breaks.
pub struct Client {
    cfg: Config,
    net: Net,
    /// The context the connections' I/O runs under: the client's own, done once it closes.
    io: Ctx,
    link: Option<Link>,
    /// What was read and not yet parsed: `buf[start..]`.
    buf: Vec<u8>,
    start: usize,
    /// What a read reads into.
    chunk: Vec<u8>,
    info: Info,
    servers: Vec<String>,
    cur: usize,
    /// How many connections were made: each a generation.
    era: u64,
    subs: BTreeMap<u64, Sub>,
    sid: u64,
    inbox: String,
    token: u64,
    /// Messages of subscriptions read while waiting for something else.
    held: VecDeque<(u64, Msg)>,
    dropped: u64,
    /// The inbox tokens waited on, each with the generation of the connection its request went
    /// on (a request outlives no connection: fit's inboxes are lost with theirs).
    awaiting: BTreeMap<String, u64>,
    /// Answers come to tokens waited on.
    answers: BTreeMap<String, Msg>,
    pings_out: u32,
    pongs: u64,
    errs: u64,
    last_err: Option<String>,
    last_ping: Instant,
    /// When the last connection was made: one lost sooner than `reconnect_wait` after is
    /// made again only once that much has passed, so that a server that takes connections and
    /// breaks them is not dialled in a loop.
    connected_at: Instant,
    closed: bool,
    wake: Arc<Wake>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("servers", &self.servers)
            .field("connected", &self.link.is_some())
            .finish_non_exhaustive()
    }
}

/// `{"k":v,...}` of strings, booleans and numbers, as Go's `json.Marshal` of a map writes it:
/// keys sorted.
fn json_object(fields: &[(&str, JsonV<'_>)]) -> String {
    let mut f: Vec<&(&str, JsonV<'_>)> = fields.iter().collect();
    f.sort_by(|a, b| a.0.cmp(b.0));
    let mut b = String::from("{");
    for (i, (k, v)) in f.into_iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        append_string(&mut b, k);
        b.push(':');
        match v {
            JsonV::S(s) => append_string(&mut b, s),
            JsonV::B(x) => b.push_str(if *x { "true" } else { "false" }),
            JsonV::N(n) => b.push_str(&n.to_string()),
        }
    }
    b.push('}');
    b
}

/// A JSON value of [`json_object`].
enum JsonV<'a> {
    S(&'a str),
    B(bool),
    N(i64),
}

fn io_err(e: &std::io::Error) -> Error {
    match net_error(e) {
        Some(NetError::Timeout) => Error::Timeout("a read".to_owned()),
        _ => other(format!("nats: {e}")),
    }
}

fn after(d: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(d)
        .or_else(|| now.checked_add(Duration::from_secs(86_400 * 365)))
        .unwrap_or(now)
}

impl Client {
    /// Connects to the first of `cfg.servers` that answers, on `net`'s engine; `ctx` ends the
    /// attempt.
    ///
    /// # Errors
    ///
    /// No server answers, or every one refuses; [`Error::Stopped`] once `ctx` is done.
    pub fn dial(net: &Net, cfg: Config, ctx: &Ctx) -> Result<Client, Error> {
        if cfg.servers.is_empty() {
            return Err(other("nats: no servers"));
        }
        let mut cfg = cfg;
        if cfg.dial_timeout.is_zero() {
            cfg.dial_timeout = DEFAULT_DIAL_TIMEOUT;
        }
        if cfg.ping_interval.is_zero() {
            cfg.ping_interval = DEFAULT_PING_INTERVAL;
        }
        if cfg.reconnect_wait.is_zero() {
            cfg.reconnect_wait = DEFAULT_RECONNECT_WAIT;
        }
        if cfg.max_held == 0 {
            cfg.max_held = DEFAULT_MAX_HELD;
        }
        let mut rnd = [0u8; 12];
        akio_crypto::rand::fill_random(&mut rnd).map_err(|e| other(format!("nats: {e}")))?;
        let mut inbox = String::from("_INBOX.");
        for b in rnd {
            inbox.push_str(&format!("{b:02x}"));
        }
        inbox.push('.');
        let mut subs = BTreeMap::new();
        subs.insert(
            INBOX_SID,
            Sub {
                subject: format!("{inbox}*"),
                queue: String::new(),
            },
        );
        let mut c = Client {
            servers: cfg.servers.clone(),
            cfg,
            net: net.clone(),
            io: Ctx::new(),
            link: None,
            buf: Vec::new(),
            start: 0,
            chunk: Vec::new(),
            info: Info::default(),
            cur: 0,
            era: 0,
            subs,
            sid: INBOX_SID,
            inbox,
            token: 0,
            held: VecDeque::new(),
            dropped: 0,
            awaiting: BTreeMap::new(),
            answers: BTreeMap::new(),
            pings_out: 0,
            pongs: 0,
            errs: 0,
            last_err: None,
            last_ping: Instant::now(),
            connected_at: Instant::now(),
            closed: false,
            wake: Arc::new(Wake::default()),
        };
        let mut errs = Vec::new();
        for i in 0..c.servers.len() {
            let addr = c.servers.get(i).cloned().unwrap_or_default();
            match c.connect(ctx, &addr) {
                Ok(()) => {
                    c.cur = i;
                    return Ok(c);
                }
                Err(Error::Stopped) => return Err(Error::Stopped),
                Err(e) => errs.push(e.to_string()),
            }
            if ctx.is_done() {
                return Err(Error::Stopped);
            }
        }
        Err(other(errs.join("; ")))
    }

    /// A [`Waker`] of the client's waits.
    #[must_use]
    pub fn waker(&self) -> Waker {
        Waker(Arc::clone(&self.wake))
    }

    /// The INFO of the server the client is connected to.
    #[must_use]
    pub fn info(&self) -> &Info {
        &self.info
    }

    /// The servers the client knows: its config's and those the servers named.
    #[must_use]
    pub fn servers(&self) -> &[String] {
        &self.servers
    }

    /// Whether the client has a connection now.
    #[must_use]
    pub fn connected(&self) -> bool {
        self.link.is_some()
    }

    /// How many connections the client has made.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.era
    }

    /// How many messages of subscriptions were dropped, more than `max_held` waiting.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// The last error the connection had, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<&str> {
        self.last_err.as_deref()
    }

    /// The dial timeout, each API call's bound.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.cfg.dial_timeout
    }

    /// Dials `addr`, reads its INFO, upgrades to TLS and authenticates, waiting for the PONG
    /// after CONNECT; the connection is the client's, its subscriptions made on it.
    fn connect(&mut self, ctx: &Ctx, addr: &str) -> Result<(), Error> {
        let deadline = after(self.cfg.dial_timeout);
        // The handshake waits for its own answers, not for a PING due on the last connection.
        self.last_ping = Instant::now();
        let d = Dial {
            address: addr.to_owned(),
            tls: None,
            server_name: String::new(),
            connect_timeout: self.cfg.dial_timeout,
            limits: Limits {
                // A message of the largest max_payload, its line, and room to hold reads.
                max_inbox: MOST_MAX_PAYLOAD
                    .saturating_add(MAX_LINE)
                    .saturating_add(akit_sync_net::DEFAULT_MAX_INBOX),
                ..Limits::default()
            },
        };
        let stream = Stream::dial(&self.net, &d, ctx, deadline).map_err(|e| match e {
            NetError::Stopped => Error::Stopped,
            e => other(format!("nats: {addr}: {e}")),
        })?;
        *lock(&self.wake.stream) = Some(stream.waker());
        self.link = Some(Link::Plain(stream.into_io(&self.io, self.cfg.dial_timeout)));
        self.buf.clear();
        self.start = 0;
        if let Err(e) = self.handshake(ctx, addr, deadline) {
            self.drop_link();
            return Err(match e {
                Error::Stopped => Error::Stopped,
                Error::Refused(w) => Error::Refused(w),
                e => other(format!("nats: {addr}: {e}")),
            });
        }
        self.era = self.era.saturating_add(1);
        self.pings_out = 0;
        self.last_ping = Instant::now();
        self.connected_at = Instant::now();
        let mut b = String::new();
        for (sid, s) in &self.subs {
            sub_line(&mut b, *sid, s);
        }
        self.write(b.as_bytes())
    }

    fn handshake(&mut self, ctx: &Ctx, addr: &str, deadline: Instant) -> Result<(), Error> {
        let line = self.handshake_line(ctx, deadline)?;
        let (op, arg) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        if !op.eq_ignore_ascii_case("INFO") {
            let head: String = line.chars().take(80).collect();
            return Err(other(format!(
                "the server's first line is not INFO: {head:?}"
            )));
        }
        let mut info = info_of(arg).map_err(|e| other(format!("its INFO: {e}")))?;
        if let Some(tc) = self.cfg.tls.clone() {
            let name = if self.cfg.server_name.is_empty() {
                akit_sync_net::host_port(addr)
                    .map(|(h, _)| h)
                    .unwrap_or_default()
            } else {
                self.cfg.server_name.clone()
            };
            let Some(Link::Plain(io)) = self.link.take() else {
                return Err(other("no connection"));
            };
            if self.start < self.buf.len() {
                return Err(other("TLS: the server spoke after its INFO"));
            }
            let mut t =
                BlockingTls::client(&tc, &name, io).map_err(|e| other(format!("TLS: {e}")))?;
            let r = t.handshake();
            self.link = Some(Link::Tls(Box::new(t)));
            r.map_err(|e| {
                if ctx.is_done() {
                    Error::Stopped
                } else {
                    other(format!("TLS: {e}"))
                }
            })?;
        } else if info.tls_required {
            return Err(other("the server requires TLS, and tls is not set"));
        }
        let c = &self.cfg;
        let mut f: Vec<(&str, JsonV<'_>)> = vec![
            ("verbose", JsonV::B(false)),
            ("pedantic", JsonV::B(false)),
            ("lang", JsonV::S("rust")),
            ("version", JsonV::S("akit")),
            ("protocol", JsonV::N(1)),
            ("headers", JsonV::B(true)),
            ("no_responders", JsonV::B(true)),
            ("tls_required", JsonV::B(c.tls.is_some())),
        ];
        if !c.name.is_empty() {
            f.push(("name", JsonV::S(&c.name)));
        }
        if !c.token.is_empty() {
            f.push(("auth_token", JsonV::S(&c.token)));
        }
        if !c.user.is_empty() {
            f.push(("user", JsonV::S(&c.user)));
            f.push(("pass", JsonV::S(&c.password)));
        }
        let sig;
        let public;
        if let Some(k) = &c.nkey {
            if c.jwt.is_empty() {
                public = k.public().to_owned();
                f.push(("nkey", JsonV::S(&public)));
            } else {
                f.push(("jwt", JsonV::S(&c.jwt)));
            }
            sig = k.sign(info.nonce.as_bytes());
            f.push(("sig", JsonV::S(&sig)));
        }
        let msg = format!("CONNECT {}\r\nPING\r\n", json_object(&f));
        self.write(msg.as_bytes())?;
        loop {
            let line = self.handshake_line(ctx, deadline)?;
            let (op, arg) = line.split_once(' ').unwrap_or((line.as_str(), ""));
            match op.to_ascii_uppercase().as_str() {
                "PONG" => {
                    if info.max_payload == 0 {
                        info.max_payload = DEFAULT_MAX_PAYLOAD;
                    }
                    info.max_payload = info.max_payload.min(MOST_MAX_PAYLOAD);
                    self.learn(&info);
                    self.info = info;
                    return Ok(());
                }
                "-ERR" => {
                    return Err(Error::Refused(arg.trim_matches(['\'', ' ']).to_owned()));
                }
                "INFO" => {
                    if let Ok(i) = info_of(arg) {
                        info = i;
                    }
                }
                _ => {}
            }
        }
    }

    /// A line of the handshake, by `deadline`.
    fn handshake_line(&mut self, ctx: &Ctx, deadline: Instant) -> Result<String, Error> {
        loop {
            match self.read_once(ctx, deadline)? {
                Got::Frame(Frame::Line(l)) => return Ok(l),
                Got::Frame(Frame::Msg(..)) | Got::Woken => {}
                Got::Due => {
                    if Instant::now() >= deadline {
                        return Err(Error::Timeout("the handshake".to_owned()));
                    }
                }
            }
        }
    }

    /// Adds the servers `info` names.
    fn learn(&mut self, info: &Info) {
        for u in &info.connect_urls {
            if !self.servers.contains(u) && self.servers.len() < 1024 {
                self.servers.push(u.clone());
            }
        }
    }

    fn drop_link(&mut self) {
        if let Some(l) = self.link.take() {
            l.io().stream().close();
        }
        *lock(&self.wake.stream) = None;
        self.buf.clear();
        self.start = 0;
    }

    /// Drops a broken connection: answers waited for are lost with it.
    fn lost(&mut self, why: &str) {
        self.drop_link();
        self.last_err = Some(why.to_owned());
        self.answers.clear();
    }

    /// Connects again, to the servers from the one after the last, a round at a time,
    /// `reconnect_wait` between rounds, until one answers, `ctx` is done or the client closed.
    fn reconnect(&mut self, ctx: &Ctx) -> Result<(), Error> {
        let soon = self
            .cfg
            .reconnect_wait
            .saturating_sub(self.connected_at.elapsed());
        if !soon.is_zero() && !self.closed && !ctx.sleep(soon) {
            return Err(Error::Stopped);
        }
        loop {
            if self.closed {
                return Err(Error::Closed);
            }
            let n = self.servers.len();
            for i in 0..n {
                let k = self
                    .cur
                    .saturating_add(1)
                    .saturating_add(i)
                    .checked_rem(n)
                    .unwrap_or(0);
                let addr = self.servers.get(k).cloned().unwrap_or_default();
                match self.connect(ctx, &addr) {
                    Ok(()) => {
                        self.cur = k;
                        return Ok(());
                    }
                    Err(Error::Stopped) => return Err(Error::Stopped),
                    Err(_) if ctx.is_done() => return Err(Error::Stopped),
                    // The last error stays the connection's: why it was lost.
                    Err(_) => {}
                }
            }
            if !ctx.sleep(self.cfg.reconnect_wait) {
                return Err(Error::Stopped);
            }
        }
    }

    /// The connection, made again when it broke.
    fn ensure(&mut self, ctx: &Ctx) -> Result<(), Error> {
        if self.closed {
            return Err(Error::Closed);
        }
        // A connection the server has closed, with nothing left to read, is taken for lost
        // now, rather than at the next read, after the call was sent into it.
        if let Some(why) = self
            .link
            .as_ref()
            .filter(|l| self.start >= self.buf.len() && l.io().stream().pending() == 0)
            .and_then(|l| l.io().stream().broken())
        {
            self.lost(&format!("nats: {why}"));
        }
        if self.link.is_none() {
            self.reconnect(ctx)?;
        }
        Ok(())
    }

    fn write(&mut self, b: &[u8]) -> Result<(), Error> {
        if self.closed {
            return Err(Error::Closed);
        }
        let Some(l) = self.link.as_mut() else {
            return Err(Error::Disconnected);
        };
        match l.write_all(b) {
            Ok(()) => Ok(()),
            Err(e) => {
                let err = io_err(&e);
                self.lost(&err.to_string());
                Err(Error::Disconnected)
            }
        }
    }

    /// Reads one line or message, waiting until `until`, a PING due, a wake or `ctx` done.
    fn read_once(&mut self, ctx: &Ctx, until: Instant) -> Result<Got, Error> {
        loop {
            match self.parse_buf() {
                Ok(Some(f)) => return Ok(Got::Frame(f)),
                Ok(None) => {}
                Err(e) => {
                    self.lost(&e.to_string());
                    return Err(e);
                }
            }
            if ctx.is_done() {
                return Err(Error::Stopped);
            }
            if self.wake.asked.swap(false, Ordering::AcqRel) {
                return Ok(Got::Woken);
            }
            let Some(l) = self.link.as_mut() else {
                return Err(Error::Disconnected);
            };
            let ping = self
                .last_ping
                .checked_add(self.cfg.ping_interval)
                .unwrap_or(until);
            let wait_until = until.min(ping);
            let there = l.io().stream().pending() > 0;
            if !there && Instant::now() >= wait_until {
                return Ok(Got::Due);
            }
            if !there && !l.io().stream().wait(ctx, wait_until) {
                // A wake, or the time: both are seen above.
                continue;
            }
            if ctx.is_done() {
                return Err(Error::Stopped);
            }
            // What was parsed goes, once per read: a message's bytes are not moved again for
            // each message before it.
            if self.start > 0 {
                self.buf.drain(..self.start.min(self.buf.len()));
                self.start = 0;
            }
            let mut tmp = std::mem::take(&mut self.chunk);
            tmp.resize(READ_CHUNK, 0);
            let r = l.read(&mut tmp);
            if let Ok(n) = r {
                self.buf.extend_from_slice(tmp.get(..n).unwrap_or_default());
            }
            self.chunk = tmp;
            match r {
                Ok(0) => {
                    let e = other("nats: the server closed the connection");
                    self.lost(&e.to_string());
                    return Err(e);
                }
                Ok(_) => {}
                Err(e) => {
                    let err = io_err(&e);
                    self.lost(&err.to_string());
                    return Err(err);
                }
            }
        }
    }

    /// A line or message at the head of the buffer, taken from it.
    fn parse_buf(&mut self) -> Result<Option<Frame>, Error> {
        let b = self.buf.get(self.start..).unwrap_or_default();
        let Some(nl) = b.iter().position(|&c| c == b'\n') else {
            if b.len() > MAX_LINE {
                return Err(other(format!("nats: a line longer than {MAX_LINE} bytes")));
            }
            return Ok(None);
        };
        if nl > MAX_LINE {
            return Err(other(format!("nats: a line longer than {MAX_LINE} bytes")));
        }
        let line = String::from_utf8_lossy(b.get(..nl).unwrap_or_default())
            .trim_end_matches(['\r', '\n'])
            .to_owned();
        let (op, arg) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        let up = op.to_ascii_uppercase();
        if up != "MSG" && up != "HMSG" {
            self.start = self.start.saturating_add(nl).saturating_add(1);
            return Ok(Some(Frame::Line(line)));
        }
        let headers = up == "HMSG";
        let f: Vec<&str> = arg.split_whitespace().collect();
        let want: usize = if headers { 4 } else { 3 };
        let bad = || {
            let head: String = arg.chars().take(80).collect();
            other(format!(
                "nats: a malformed or oversized message line: {head:?}"
            ))
        };
        if f.len() != want && f.len() != want.saturating_add(1) {
            return Err(bad());
        }
        let sid: u64 = f.get(1).and_then(|s| s.parse().ok()).ok_or_else(bad)?;
        let total: usize = f.last().and_then(|s| s.parse().ok()).ok_or_else(bad)?;
        let hdr: usize = if headers {
            f.get(f.len().saturating_sub(2))
                .and_then(|s| s.parse().ok())
                .ok_or_else(bad)?
        } else {
            0
        };
        let most = self
            .info
            .max_payload
            .max(DEFAULT_MAX_PAYLOAD)
            .saturating_add(MAX_LINE);
        if hdr > total || total > most {
            return Err(bad());
        }
        let start = nl.saturating_add(1);
        let end = start.saturating_add(total);
        if b.len() < end.saturating_add(2) {
            return Ok(None);
        }
        if b.get(end..end.saturating_add(2)) != Some(b"\r\n") {
            return Err(other("nats: a message's payload does not end in CRLF"));
        }
        let mut m = Msg {
            subject: (*f.first().unwrap_or(&"")).to_owned(),
            reply: if f.len() == want.saturating_add(1) {
                (*f.get(2).unwrap_or(&"")).to_owned()
            } else {
                String::new()
            },
            ..Msg::default()
        };
        if headers {
            parse_header(
                b.get(start..start.saturating_add(hdr)).unwrap_or_default(),
                &mut m,
            )?;
        }
        m.data = b
            .get(start.saturating_add(hdr)..end)
            .unwrap_or_default()
            .to_vec();
        self.start = self.start.saturating_add(end).saturating_add(2);
        Ok(Some(Frame::Msg(sid, m)))
    }

    /// Takes a protocol line: PINGs answered, PONGs counted, INFO learnt, an -ERR kept (a
    /// permissions violation) or the connection's end.
    fn take_line(&mut self, line: &str) -> Result<(), Error> {
        let (op, arg) = line.split_once(' ').unwrap_or((line, ""));
        match op.to_ascii_uppercase().as_str() {
            "PING" => self.write(b"PONG\r\n"),
            "PONG" => {
                self.pings_out = 0;
                self.pongs = self.pongs.saturating_add(1);
                Ok(())
            }
            "-ERR" => {
                let msg = arg.trim_matches(['\'', ' ']).to_owned();
                self.errs = self.errs.saturating_add(1);
                let e = format!("nats: the server: {msg}");
                self.last_err = Some(e.clone());
                if msg.to_ascii_lowercase().contains("permissions violation") {
                    return Ok(());
                }
                self.lost(&e);
                Err(other(e))
            }
            "INFO" => {
                if let Ok(info) = info_of(arg) {
                    self.learn(&info);
                    if info.lame_duck {
                        let e = "nats: the server is shutting down (lame duck mode)";
                        self.lost(e);
                        return Err(other(e));
                    }
                }
                Ok(())
            }
            "+OK" => Ok(()),
            _ => {
                let head: String = line.chars().take(80).collect();
                let e = format!("nats: an unknown line from the server: {head:?}");
                self.lost(&e);
                Err(other(e))
            }
        }
    }

    /// PINGs the server when the interval passed; a server that left [`MAX_PINGS_OUT`]
    /// unanswered is taken for dead.
    fn keep_alive(&mut self) -> Result<(), Error> {
        if self.link.is_none() || self.last_ping.elapsed() < self.cfg.ping_interval {
            return Ok(());
        }
        if self.pings_out >= MAX_PINGS_OUT {
            let e = "nats: the server answered no PING";
            self.lost(e);
            return Err(other(e));
        }
        self.pings_out = self.pings_out.saturating_add(1);
        self.last_ping = Instant::now();
        self.write(b"PING\r\n")
    }

    /// Takes a message read while waiting for something else: an answer to a token waited on is
    /// kept for it, another subscription's message held for [`next`](Self::next) (`max_held` at
    /// most), one of no subscription (unsubscribed since) dropped.
    fn keep(&mut self, sid: u64, m: Msg) {
        if sid == INBOX_SID {
            if let Some(tok) = m.subject.strip_prefix(&self.inbox)
                && self.awaiting.contains_key(tok)
                && !self.answers.contains_key(tok)
            {
                self.answers.insert(tok.to_owned(), m);
            }
            return;
        }
        if !self.subs.contains_key(&sid) {
            return;
        }
        if self.held.len() >= self.cfg.max_held {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        self.held.push_back((sid, m));
    }

    /// The next message of a subscription, or a wake. A connection lost is made again (its
    /// subscriptions with it), `reconnect_wait` between rounds of the servers, until `ctx` is
    /// done.
    ///
    /// # Errors
    ///
    /// The client closed, or `ctx` done.
    pub fn next(&mut self, ctx: &Ctx) -> Result<Event, Error> {
        loop {
            if let Some((sid, m)) = self.held.pop_front() {
                return Ok(Event::Msg(sid, m));
            }
            if ctx.is_done() {
                return Err(Error::Stopped);
            }
            self.ensure(ctx)?;
            if self.keep_alive().is_err() {
                continue;
            }
            match self.read_once(ctx, after(self.cfg.ping_interval)) {
                Ok(Got::Woken) => return Ok(Event::Woken),
                Ok(Got::Due) => {}
                Ok(Got::Frame(Frame::Line(l))) => {
                    let _ = self.take_line(&l);
                }
                Ok(Got::Frame(Frame::Msg(sid, m))) => {
                    // An answer of a request no one waits for any more, or a subscription
                    // ended.
                    if sid != INBOX_SID && self.subs.contains_key(&sid) {
                        return Ok(Event::Msg(sid, m));
                    }
                }
                Err(Error::Stopped) => return Err(Error::Stopped),
                Err(_) => {}
            }
        }
    }

    /// Reads, through the connection (no reconnect), until `done` holds of the client:
    /// lines taken, other messages kept. `deadline` bounds it. A wake seen is kept for the
    /// caller's next wait.
    fn pump(
        &mut self,
        ctx: &Ctx,
        deadline: Instant,
        what: &str,
        mut done: impl FnMut(&Client) -> bool,
    ) -> Result<(), Error> {
        let mut woken = false;
        let r = loop {
            if done(self) {
                break Ok(());
            }
            if Instant::now() >= deadline {
                break Err(Error::Timeout(what.to_owned()));
            }
            if let Err(e) = self.keep_alive() {
                break Err(e);
            }
            match self.read_once(ctx, deadline) {
                Ok(Got::Woken) => woken = true,
                Ok(Got::Due) => {}
                Ok(Got::Frame(Frame::Line(l))) => {
                    if let Err(e) = self.take_line(&l) {
                        break Err(e);
                    }
                }
                Ok(Got::Frame(Frame::Msg(sid, m))) => self.keep(sid, m),
                Err(e) => break Err(e),
            }
        };
        if woken {
            self.wake.asked.store(true, Ordering::Release);
        }
        r
    }

    /// Sends `data` to `subject`, with `reply` as the subject answers go to and `hdr` when it is
    /// not `None`; connecting again first when the connection was lost.
    ///
    /// # Errors
    ///
    /// A bad subject, a message past `max_payload`, or the connection lost.
    pub fn publish(
        &mut self,
        ctx: &Ctx,
        subject: &str,
        reply: &str,
        hdr: Option<&Header>,
        data: &[u8],
    ) -> Result<(), Error> {
        if !valid_subject(subject) || (!reply.is_empty() && !valid_subject(reply)) {
            return Err(Error::BadSubject);
        }
        self.ensure(ctx)?;
        self.publish_now(subject, reply, hdr, data)
    }

    /// Sends `data` to `subject` on the connection there is, without connecting again: what a
    /// source's acknowledgements, sent when its run has ended, go by.
    ///
    /// # Errors
    ///
    /// A bad subject, a message past `max_payload`, or no connection.
    pub fn publish_now(
        &mut self,
        subject: &str,
        reply: &str,
        hdr: Option<&Header>,
        data: &[u8],
    ) -> Result<(), Error> {
        if !valid_subject(subject) || (!reply.is_empty() && !valid_subject(reply)) {
            return Err(Error::BadSubject);
        }
        let h = hdr.map(append_header);
        let hl = h.as_ref().map_or(0, Vec::len);
        let total = hl.saturating_add(data.len());
        if total > self.info.max_payload {
            return Err(Error::MaxPayload(format!(
                "{total} bytes, the server takes {}",
                self.info.max_payload
            )));
        }
        let mut b = Vec::with_capacity(
            total
                .saturating_add(subject.len())
                .saturating_add(reply.len())
                .saturating_add(48),
        );
        b.extend_from_slice(if h.is_some() { b"HPUB " } else { b"PUB " });
        b.extend_from_slice(subject.as_bytes());
        if !reply.is_empty() {
            b.push(b' ');
            b.extend_from_slice(reply.as_bytes());
        }
        if h.is_some() {
            b.extend_from_slice(format!(" {hl}").as_bytes());
        }
        b.extend_from_slice(format!(" {total}\r\n").as_bytes());
        if let Some(h) = &h {
            b.extend_from_slice(h);
        }
        b.extend_from_slice(data);
        b.extend_from_slice(b"\r\n");
        self.write(&b)
    }

    /// Waits for the server's PONG to a PING: the server has read everything before. An -ERR
    /// the server sent meanwhile is its error.
    ///
    /// # Errors
    ///
    /// No PONG within the dial timeout, the server's -ERR, or the connection lost.
    pub fn flush(&mut self, ctx: &Ctx) -> Result<(), Error> {
        self.ensure(ctx)?;
        let errs = self.errs;
        let want = self.pongs.saturating_add(1);
        let era = self.era;
        self.write(b"PING\r\n")?;
        self.pump(ctx, after(self.cfg.dial_timeout), "PING", |c| {
            c.pongs >= want || c.era != era
        })?;
        if self.era != era {
            return Err(Error::Disconnected);
        }
        if self.errs != errs {
            return Err(other(self.last_err.clone().unwrap_or_default()));
        }
        Ok(())
    }

    /// Subscribes to `subject`, in `queue`'s group when it is not empty; made again on each new
    /// connection. It returns the subscription's ID, which [`Event::Msg`] carries.
    ///
    /// # Errors
    ///
    /// A bad subject or queue, or the client closed.
    pub fn subscribe(&mut self, ctx: &Ctx, subject: &str, queue: &str) -> Result<u64, Error> {
        if !valid_subject(subject) || (!queue.is_empty() && !valid_subject(queue)) {
            return Err(Error::BadSubject);
        }
        self.ensure(ctx)?;
        self.sid = self.sid.saturating_add(1);
        let sid = self.sid;
        let s = Sub {
            subject: subject.to_owned(),
            queue: queue.to_owned(),
        };
        let mut b = String::new();
        sub_line(&mut b, sid, &s);
        self.subs.insert(sid, s);
        self.write(b.as_bytes())?;
        Ok(sid)
    }

    /// Ends subscription `sid`; its messages held are dropped.
    pub fn unsubscribe(&mut self, sid: u64) {
        if self.subs.remove(&sid).is_some() && self.link.is_some() {
            let _ = self.write(format!("UNSUB {sid}\r\n").as_bytes());
        }
        self.held.retain(|(s, _)| *s != sid);
    }

    /// A new subject of the client's inbox, and its token, waited on until
    /// [`forget`](Self::forget).
    pub(crate) fn new_inbox(&mut self) -> (String, String) {
        self.token = self.token.saturating_add(1);
        let tok = radix36(self.token);
        self.awaiting.insert(tok.clone(), self.era);
        (format!("{}{tok}", self.inbox), tok)
    }

    /// A new subject of the client's own for a pull's messages, which its subscription of its
    /// own takes: a token deeper than the inbox's wildcard, which would take them twice.
    pub(crate) fn pull_inbox(&mut self) -> String {
        self.token = self.token.saturating_add(1);
        format!("{}p.{}", self.inbox, radix36(self.token))
    }

    /// Waits for the answer to inbox `tok`, `timeout` at most.
    pub(crate) fn answer(
        &mut self,
        ctx: &Ctx,
        tok: &str,
        timeout: Duration,
        what: &str,
    ) -> Result<Msg, Error> {
        let era = self.awaiting.get(tok).copied();
        if era != Some(self.era) {
            return Err(Error::Disconnected);
        }
        let r = self.pump(ctx, after(timeout), what, |c| {
            c.answers.contains_key(tok) || c.era != era.unwrap_or(0) || c.link.is_none()
        });
        if let Some(m) = self.answers.remove(tok) {
            return Ok(m);
        }
        r?;
        Err(Error::Disconnected)
    }

    /// Stops waiting for the answer to inbox `tok`.
    pub(crate) fn forget(&mut self, tok: &str) {
        self.awaiting.remove(tok);
        self.answers.remove(tok);
    }

    /// Publishes `data` to `subject` and returns its first answer within `timeout`: a status 503
    /// is [`Error::NoResponders`].
    ///
    /// # Errors
    ///
    /// No answer, no responders, or the connection lost.
    pub fn request(
        &mut self,
        ctx: &Ctx,
        subject: &str,
        hdr: Option<&Header>,
        data: &[u8],
        timeout: Duration,
    ) -> Result<Msg, Error> {
        if ctx.is_done() {
            return Err(Error::Stopped);
        }
        self.ensure(ctx)?;
        let (inbox, tok) = self.new_inbox();
        let m = self
            .publish(ctx, subject, &inbox, hdr, data)
            .and_then(|()| self.answer(ctx, &tok, timeout, subject));
        self.forget(&tok);
        let m = m?;
        if m.status == 503 {
            return Err(Error::NoResponders(format!("on {subject}")));
        }
        Ok(m)
    }

    /// Reads until `done` holds of the messages of `sid` (a pull's inbox), in order, or
    /// `deadline` passes: other subscriptions' messages held, answers kept, `on_wake` called at
    /// each wake.
    pub(crate) fn collect(
        &mut self,
        ctx: &Ctx,
        sid: u64,
        deadline: Instant,
        out: &mut Vec<Msg>,
        on_wake: &mut dyn FnMut(&mut Client),
        mut done: impl FnMut(&[Msg]) -> bool,
    ) -> Result<(), Error> {
        loop {
            // Messages of sid held from before (read by a request of on_wake's).
            let mut i = 0;
            while i < self.held.len() {
                if self.held.get(i).is_some_and(|(s, _)| *s == sid) {
                    if let Some((_, m)) = self.held.remove(i) {
                        out.push(m);
                    }
                } else {
                    i = i.saturating_add(1);
                }
            }
            if done(out) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout("a pull".to_owned()));
            }
            self.keep_alive()?;
            match self.read_once(ctx, deadline)? {
                Got::Woken => on_wake(self),
                Got::Due => {}
                Got::Frame(Frame::Line(l)) => self.take_line(&l)?,
                Got::Frame(Frame::Msg(s, m)) if s == sid => out.push(m),
                Got::Frame(Frame::Msg(s, m)) => self.keep(s, m),
            }
        }
    }

    /// Closes the connection and stops connecting again.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.drop_link();
        self.io.cancel();
    }

    /// Breaks the connection, as a network failure would (the tests').
    #[doc(hidden)]
    pub fn break_connection(&mut self) {
        self.lost("broken by the caller");
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.close();
    }
}

fn sub_line(b: &mut String, sid: u64, s: &Sub) {
    b.push_str("SUB ");
    b.push_str(&s.subject);
    if !s.queue.is_empty() {
        b.push(' ');
        b.push_str(&s.queue);
    }
    b.push(' ');
    b.push_str(&sid.to_string());
    b.push_str("\r\n");
}

fn radix36(mut n: u64) -> String {
    const D: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    loop {
        out.push(*D.get(usize::try_from(n % 36).unwrap_or(0)).unwrap_or(&b'0'));
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// `NATS/1.0` headers, and a status after the version.
fn parse_header(b: &[u8], m: &mut Msg) -> Result<(), Error> {
    let s = String::from_utf8_lossy(b);
    let mut lines = s.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let Some(rest) = first.strip_prefix("NATS/1.0") else {
        let head: String = first.chars().take(80).collect();
        return Err(other(format!("nats: headers without NATS/1.0: {head:?}")));
    };
    let st = rest.trim();
    if !st.is_empty() {
        let (code, desc) = st.split_once(' ').unwrap_or((st, ""));
        m.status = code
            .parse()
            .map_err(|_| other(format!("nats: a status {st:?}")))?;
        desc.clone_into(&mut m.description);
    }
    for l in lines {
        if l.is_empty() {
            continue;
        }
        let Some((k, v)) = l.split_once(':') else {
            let head: String = l.chars().take(80).collect();
            return Err(other(format!("nats: a header line {head:?}")));
        };
        m.header.push((k.trim().to_owned(), v.trim().to_owned()));
    }
    Ok(())
}

/// `h` as `NATS/1.0` headers.
pub(crate) fn append_header(h: &Header) -> Vec<u8> {
    let mut b = b"NATS/1.0\r\n".to_vec();
    for (k, v) in h {
        b.extend_from_slice(k.as_bytes());
        b.extend_from_slice(b": ");
        b.extend_from_slice(v.as_bytes());
        b.extend_from_slice(b"\r\n");
    }
    b.extend_from_slice(b"\r\n");
    b
}
