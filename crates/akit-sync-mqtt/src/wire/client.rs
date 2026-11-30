//! The client (fit's `client.go`): a connection, owned by one thread at a time (a source's run,
//! a sink's writer, never an I/O thread), that thread reading the server's packets as it waits
//! for what it needs. fit reads on a goroutine of the connection's and hands messages out on a
//! channel; here [`Client::poll`] reads, and hands the next message out, until a deadline, a
//! [`Waker`] or a packet that answers something. A thread of the connection's own does only
//! what is about time: it pings the server every half of the keep-alive, and ends a connection
//! whose ping is not answered within it (unless the answer waits, unread, behind messages the
//! owner has not taken yet: the owner is busy, not the server gone).

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use akit_sync::Ctx;
use akit_sync_net::{DEFAULT_MAX_INBOX, Dial, Limits, Net, NetError, Stream, Waker};

use super::packet::ConnectError;
use super::packet::{
    Error, MAX_REMAINING, MAX_SUBSCRIPTION_ID, PROP_AUTH_DATA, PROP_AUTH_METHOD, PROP_CONTENT_TYPE,
    PROP_CORRELATION_DATA, PROP_MAXIMUM_PACKET_SIZE, PROP_MESSAGE_EXPIRY, PROP_PAYLOAD_FORMAT,
    PROP_RECEIVE_MAXIMUM, PROP_RESPONSE_TOPIC, PROP_SESSION_EXPIRY, PROP_SUBSCRIPTION_ID,
    PROP_TOPIC_ALIAS, PROP_TOPIC_ALIAS_MAXIMUM, PROP_WILL_DELAY, Props, PropsWriter, Reader,
    ReasonError, TYPE_AUTH, TYPE_CONNACK, TYPE_CONNECT, TYPE_DISCONNECT, TYPE_PINGREQ,
    TYPE_PINGRESP, TYPE_PUBACK, TYPE_PUBCOMP, TYPE_PUBLISH, TYPE_PUBREC, TYPE_PUBREL, TYPE_SUBACK,
    TYPE_SUBSCRIBE, TYPE_UNSUBACK, TYPE_UNSUBSCRIBE, UserProperty, append_binary, append_string,
    append_u16, append_varint, packet, type_name,
};
use super::scram::{AuthExchange, Authenticator};
use super::topic::{valid_topic_filter, valid_topic_name};

/// MQTT 3.1.1, as CONNECT's protocol level names it.
pub const VERSION_311: u8 = 4;
/// MQTT 5.
pub const VERSION_5: u8 = 5;

/// [`Config::timeout`]'s default.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
/// [`Config::max_packet_size`]'s default.
pub const DEFAULT_MAX_PACKET_SIZE: usize = 1 << 20;
/// [`Config::receive_maximum`]'s default.
pub const DEFAULT_RECEIVE_MAXIMUM: usize = 64;
/// [`Config::max_inflight`]'s default.
pub const DEFAULT_MAX_INFLIGHT: usize = 64;

/// How a [`Client`] connects (fit's `Config`).
#[derive(Clone, Default)]
pub struct Config {
    /// The server's `host:port`.
    pub address: String,
    /// TLS with this configuration, when set.
    pub tls: Option<akio::tls::ClientConfig>,
    /// The name the server's certificate is checked for: the address's host when empty.
    pub server_name: String,
    /// [`VERSION_311`] or [`VERSION_5`]; 5 when 0.
    pub version: u8,
    /// The client ID, which names the session; a server of version 5, or of 3.1.1 with
    /// `clean_start`, assigns one when it is empty.
    pub client_id: String,
    /// Sent when not empty.
    pub username: String,
    /// Sent when not empty.
    pub password: String,
    /// The most time between the client's packets: the client pings every half of it, and takes
    /// no answer within it as the connection lost. None when zero. A server of version 5 may set
    /// its own.
    pub keep_alive: Duration,
    /// Starts a new session, the server's of the client ID discarded; otherwise the server
    /// resumes it, and keeps it after the connection ends: `session_expiry` long in version 5.
    pub clean_start: bool,
    /// How long a version 5 server keeps the session after the connection ends.
    pub session_expiry: Duration,
    /// Bounds connecting, the CONNACK, each write, and each wait for an answer.
    /// [`DEFAULT_TIMEOUT`] when zero.
    pub timeout: Duration,
    /// The most bytes of a packet the client takes, told to a server of version 5.
    /// [`DEFAULT_MAX_PACKET_SIZE`] when 0.
    pub max_packet_size: usize,
    /// The most messages of QoS 1 and 2 a version 5 server sends before the client acknowledges
    /// them. [`DEFAULT_RECEIVE_MAXIMUM`] when 0.
    pub receive_maximum: usize,
    /// The most topic aliases a version 5 server may use in the messages it sends; none when 0.
    pub topic_alias_maximum: usize,
    /// The most publishes of QoS 1 and 2 sent and not yet acknowledged, lowered to a version 5
    /// server's receive maximum. [`DEFAULT_MAX_INFLIGHT`] when 0.
    pub max_inflight: usize,
    /// The message the server publishes once the connection ends other than by
    /// [`Client::close`].
    pub will: Option<Will>,
    /// MQTT 5's enhanced authentication by this method, named in CONNECT.
    pub auth: Option<Arc<dyn Authenticator>>,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("address", &self.address)
            .field("tls", &self.tls.is_some())
            .field("version", &self.version)
            .field("client_id", &self.client_id)
            .field("username", &self.username)
            .field("keep_alive", &self.keep_alive)
            .field("clean_start", &self.clean_start)
            .field("session_expiry", &self.session_expiry)
            .field("will", &self.will)
            .field("auth", &self.auth.as_ref().map(|a| a.method().to_owned()))
            .finish_non_exhaustive()
    }
}

/// A will message: its message, and in version 5 how long the server waits before it
/// publishes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Will {
    /// The topic, payload, QoS, retain flag and version 5's properties.
    pub message: Message,
    /// How long a version 5 server waits, once the connection ends, before it publishes the
    /// will.
    pub delay: Duration,
}

/// An application message: one the server sends, or one the client publishes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Message {
    /// The topic.
    pub topic: String,
    /// The payload.
    pub payload: Vec<u8>,
    /// 0, 1 or 2.
    pub qos: u8,
    /// The retain flag.
    pub retain: bool,
    /// The server sent it before, unacknowledged.
    pub dup: bool,
    /// Version 5: the payload is UTF-8 text.
    pub payload_utf8: bool,
    /// Version 5: how long a server keeps it for a client not connected, in seconds; none when
    /// zero.
    pub message_expiry: Duration,
    /// Version 5's content type.
    pub content_type: String,
    /// Version 5's response topic.
    pub response_topic: String,
    /// Version 5's correlation data.
    pub correlation_data: Option<Vec<u8>>,
    /// Version 5's user properties.
    pub user_properties: Vec<UserProperty>,
    /// Version 5: the identifiers of the subscriptions it matched that have one.
    pub subscription_ids: Vec<u32>,
    /// Its packet identifier, of QoS 1 and 2.
    pub id: u16,
}

/// A topic filter subscribed to, with the most QoS the server sends its messages at, and
/// MQTT 5's options.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Subscription {
    /// The topic filter.
    pub filter: String,
    /// The most QoS.
    pub qos: u8,
    /// The client's own publishes are not sent back to it.
    pub no_local: bool,
    /// Keeps the retain flag of messages forwarded.
    pub retain_as_published: bool,
    /// When the server sends the retained messages: 0 at each subscribe, 1 only when the
    /// subscription is new, 2 never.
    pub retain_handling: u8,
    /// MQTT 5's subscription identifier, 1 to [`MAX_SUBSCRIPTION_ID`]; none when 0. A
    /// SUBSCRIBE carries one, so the subscriptions of one call share it.
    pub id: u32,
}

/// A publish of QoS 1 or 2 under way.
#[derive(Debug, Clone, Copy)]
struct Out {
    token: u64,
    qos: u8,
    /// QoS 2: 1 once PUBREC is taken and PUBREL sent.
    stage: u8,
}

/// A SUBSCRIBE or UNSUBSCRIBE waiting for its answer.
#[derive(Debug)]
struct Request {
    typ: u8,
    filters: Vec<String>,
    answer: Option<(u8, Vec<u8>, String)>,
}

/// A re-authentication under way.
#[derive(Debug)]
struct Reauth {
    x: Box<dyn AuthExchange>,
    done: Option<Result<(), Error>>,
}

/// What the ticker and the owner share.
#[derive(Debug)]
struct Shared {
    base: Instant,
    /// When the ping not answered yet was sent, in nanoseconds past `base` and 1; 0 when none.
    ping_sent: AtomicU64,
    /// The ticker ended the connection: a ping went unanswered.
    late: AtomicBool,
    stop: Mutex<bool>,
    cv: Condvar,
}

impl Shared {
    fn now(&self) -> u64 {
        u64::try_from(self.base.elapsed().as_nanos())
            .unwrap_or(u64::MAX)
            .saturating_add(1)
    }
}

/// A connection to an MQTT server.
pub struct Client {
    cfg: Config,
    version: u8,
    stream: Arc<Stream>,
    shared: Arc<Shared>,
    ticker: Option<JoinHandle<()>>,
    /// Bounds the flushes of writes the owner makes while it reads.
    own: Ctx,

    session_present: bool,
    max_qos: u8,
    retain_ok: bool,
    sub_ids_ok: bool,
    /// The server's most packet bytes; 0: no bound.
    max_out: usize,
    alias_max: u16,
    aliases: HashMap<String, u16>,
    in_aliases: HashMap<u16, String>,

    err: Option<Error>,
    closing: bool,
    next_id: u16,
    pending: HashMap<u16, Out>,
    next_token: u64,
    floor: u64,
    results: HashMap<u64, Result<(), Error>>,
    requests: HashMap<u16, Request>,
    /// Messages of QoS 2 handed out: true once PUBREC is sent, until PUBREL.
    in_qos2: HashMap<u16, bool>,
    held: VecDeque<Message>,
    reauth: Option<Reauth>,
    discard: bool,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("address", &self.cfg.address)
            .field("version", &self.version)
            .field("err", &self.err)
            .finish_non_exhaustive()
    }
}

type Exchange = Box<dyn AuthExchange>;

/// A packet read: its first byte and body, or why it cannot be.
enum Frame {
    Packet(u8, Vec<u8>),
    TooLarge(usize),
    Malformed,
}

/// The packet at the start of `buf`, of at most `max` bytes with its fixed header.
fn parse(buf: &[u8], max: usize) -> Option<(Frame, usize)> {
    let first = *buf.first()?;
    let mut n = 0usize;
    let mut shift = 0u32;
    for i in 0..4usize {
        let c = *buf.get(i.saturating_add(1))?;
        n |= usize::from(c & 0x7F) << shift;
        shift = shift.saturating_add(7);
        if c & 0x80 == 0 {
            let header = i.saturating_add(2);
            let total = n.saturating_add(header);
            if total > max {
                return Some((Frame::TooLarge(total), 0));
            }
            let body = buf.get(header..total)?;
            return Some((Frame::Packet(first, body.to_vec()), total));
        }
    }
    Some((Frame::Malformed, 0))
}

fn after(d: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(d).unwrap_or(now)
}

/// Seconds of `d`, rounded up, at most `max`.
fn secs_up(d: Duration, max: u64) -> u64 {
    let s = d.as_secs().saturating_add(u64::from(d.subsec_nanos() > 0));
    s.min(max)
}

fn disconnect(version: u8, code: u8) -> Vec<u8> {
    if version == VERSION_5 && code != 0 {
        vec![TYPE_DISCONNECT << 4, 1, code]
    } else {
        vec![TYPE_DISCONNECT << 4, 0]
    }
}

pub(crate) fn pubrel(version: u8, id: u16, code: u8) -> Vec<u8> {
    let [hi, lo] = id.to_be_bytes();
    if version == VERSION_5 && code != 0 {
        vec![TYPE_PUBREL << 4 | 2, 3, hi, lo, code]
    } else {
        vec![TYPE_PUBREL << 4 | 2, 2, hi, lo]
    }
}

fn ack_packet(typ: u8, id: u16) -> Vec<u8> {
    let [hi, lo] = id.to_be_bytes();
    vec![typ << 4, 2, hi, lo]
}

/// An AUTH of a reason code, the method and its data.
pub(crate) fn auth_packet(code: u8, method: &str, data: Option<&[u8]>) -> Vec<u8> {
    let mut w = PropsWriter::default();
    w.str(PROP_AUTH_METHOD, method);
    if let Some(d) = data {
        w.bin(PROP_AUTH_DATA, d);
    }
    let mut b = vec![code];
    w.append_to(&mut b);
    packet(TYPE_AUTH << 4, &b)
}

/// An AUTH's body: its reason code and properties, none of either meaning success.
pub(crate) fn auth_of(body: &[u8]) -> Result<(u8, Props), Error> {
    let mut r = Reader::new(body);
    let mut code = 0;
    let mut p = Props::default();
    if r.left() > 0 {
        code = r.byte();
    }
    if r.left() > 0 {
        p = r.props();
    }
    if r.bad {
        return Err(Error::Malformed("AUTH".to_owned()));
    }
    Ok((code, p))
}

/// Writes `m`'s properties, of a PUBLISH or a will, with a topic alias when not 0.
fn message_props(w: &mut PropsWriter, m: &Message, alias: u16) {
    if m.payload_utf8 {
        w.byte(PROP_PAYLOAD_FORMAT, 1);
    }
    if !m.message_expiry.is_zero() {
        w.u32(
            PROP_MESSAGE_EXPIRY,
            u32::try_from(secs_up(m.message_expiry, u64::from(u32::MAX))).unwrap_or(u32::MAX),
        );
    }
    if alias != 0 {
        w.u16(PROP_TOPIC_ALIAS, alias);
    }
    if !m.response_topic.is_empty() {
        w.str(PROP_RESPONSE_TOPIC, &m.response_topic);
    }
    if let Some(c) = &m.correlation_data {
        w.bin(PROP_CORRELATION_DATA, c);
    }
    w.user(&m.user_properties);
    if !m.content_type.is_empty() {
        w.str(PROP_CONTENT_TYPE, &m.content_type);
    }
}

/// CONNECT of `cfg`, and its authentication exchange begun when `cfg.auth` is set.
fn connect_packet(cfg: &mut Config) -> Result<(Vec<u8>, Option<Exchange>), Error> {
    let v = cfg.version;
    if v != VERSION_311 && v != VERSION_5 {
        return Err(Error::other(format!(
            "mqtt: version {v} is not 4 (3.1.1) or 5"
        )));
    }
    if cfg.client_id.is_empty() && v == VERSION_311 && !cfg.clean_start {
        return Err(Error::other(
            "mqtt: a session kept in MQTT 3.1.1 needs a client ID",
        ));
    }
    if !cfg.password.is_empty() && cfg.username.is_empty() && v == VERSION_311 {
        return Err(Error::other(
            "mqtt: a password needs a user name in MQTT 3.1.1",
        ));
    }
    if cfg.auth.is_some() && v != VERSION_5 {
        return Err(Error::other("mqtt: enhanced authentication needs MQTT 5"));
    }
    for s in [&cfg.client_id, &cfg.username, &cfg.password] {
        if !akit_config::sync::valid_mqtt_string(s) {
            return Err(Error::other(
                "mqtt: a client ID, user name or password of more than 65535 bytes, not UTF-8, or with a null character",
            ));
        }
    }
    let ka = secs_up(cfg.keep_alive, u64::MAX);
    let Ok(ka16) = u16::try_from(ka) else {
        return Err(Error::other(format!(
            "mqtt: a keep-alive of {:?} is past 65535s",
            cfg.keep_alive
        )));
    };
    if let Some(w) = &cfg.will {
        valid_topic_name(&w.message.topic)
            .map_err(|e| Error::other(format!("mqtt: the will's topic: {e}")))?;
        if w.message.qos > 2 || w.message.payload.len() > 65535 {
            return Err(Error::other(format!(
                "mqtt: a will of QoS {} or of more than 65535 bytes",
                w.message.qos
            )));
        }
    }
    let mut x = None;
    let mut auth_data = None;
    if let Some(a) = &cfg.auth {
        let (ex, data) = a.start()?;
        x = Some(ex);
        auth_data = data;
    }
    cfg.keep_alive = Duration::from_secs(ka);
    let mut flags = 0u8;
    if !cfg.username.is_empty() {
        flags |= 0x80;
    }
    if !cfg.password.is_empty() {
        flags |= 0x40;
    }
    if cfg.clean_start {
        flags |= 0x02;
    }
    if let Some(w) = &cfg.will {
        flags |= 0x04 | (w.message.qos & 3) << 3;
        if w.message.retain {
            flags |= 0x20;
        }
    }
    let mut b = Vec::new();
    append_string(&mut b, "MQTT");
    b.push(v);
    b.push(flags);
    append_u16(&mut b, ka16);
    if v == VERSION_5 {
        let mut w = PropsWriter::default();
        if !cfg.session_expiry.is_zero() {
            let s = secs_up(cfg.session_expiry, u64::from(u32::MAX));
            w.u32(PROP_SESSION_EXPIRY, u32::try_from(s).unwrap_or(u32::MAX));
        }
        w.u16(
            PROP_RECEIVE_MAXIMUM,
            u16::try_from(cfg.receive_maximum).unwrap_or(u16::MAX),
        );
        w.u32(
            PROP_MAXIMUM_PACKET_SIZE,
            u32::try_from(cfg.max_packet_size).unwrap_or(u32::MAX),
        );
        if cfg.topic_alias_maximum > 0 {
            w.u16(
                PROP_TOPIC_ALIAS_MAXIMUM,
                u16::try_from(cfg.topic_alias_maximum).unwrap_or(u16::MAX),
            );
        }
        if let Some(a) = &cfg.auth {
            w.str(PROP_AUTH_METHOD, a.method());
            if let Some(d) = &auth_data {
                w.bin(PROP_AUTH_DATA, d);
            }
        }
        w.append_to(&mut b);
    }
    append_string(&mut b, &cfg.client_id);
    if let Some(will) = &cfg.will {
        if v == VERSION_5 {
            let mut w = PropsWriter::default();
            if !will.delay.is_zero() {
                let s = secs_up(will.delay, u64::from(u32::MAX));
                w.u32(PROP_WILL_DELAY, u32::try_from(s).unwrap_or(u32::MAX));
            }
            message_props(&mut w, &will.message, 0);
            w.append_to(&mut b);
        }
        append_string(&mut b, &will.message.topic);
        append_binary(&mut b, &will.message.payload);
    }
    if !cfg.username.is_empty() {
        append_string(&mut b, &cfg.username);
    }
    if !cfg.password.is_empty() {
        append_string(&mut b, &cfg.password);
    }
    Ok((packet(TYPE_CONNECT << 4, &b), x))
}

fn net_error(e: NetError) -> Error {
    match e {
        NetError::Stopped => Error::Stopped,
        other => Error::Conn(other.to_string()),
    }
}

impl Client {
    /// Connects to `cfg.address` (TLS when `cfg.tls` is set), sends CONNECT and reads the
    /// CONNACK, all within `cfg.timeout`, on `net`'s engine.
    ///
    /// # Errors
    ///
    /// A config CONNECT cannot carry, the connection refused or lost, a CONNACK's refusal
    /// ([`Error::Connect`]), an authentication that fails, or `ctx` done.
    pub fn dial(net: &Net, cfg: Config, ctx: &Ctx) -> Result<Client, Error> {
        let mut cfg = cfg;
        if cfg.version == 0 {
            cfg.version = VERSION_5;
        }
        if cfg.timeout.is_zero() {
            cfg.timeout = DEFAULT_TIMEOUT;
        }
        if cfg.max_packet_size == 0 {
            cfg.max_packet_size = DEFAULT_MAX_PACKET_SIZE;
        }
        cfg.max_packet_size = cfg.max_packet_size.min(MAX_REMAINING.saturating_add(5));
        if cfg.receive_maximum == 0 {
            cfg.receive_maximum = DEFAULT_RECEIVE_MAXIMUM;
        }
        cfg.receive_maximum = cfg.receive_maximum.min(usize::from(u16::MAX));
        cfg.topic_alias_maximum = cfg.topic_alias_maximum.min(usize::from(u16::MAX));
        if cfg.max_inflight == 0 {
            cfg.max_inflight = DEFAULT_MAX_INFLIGHT;
        }
        let (connect, x) = connect_packet(&mut cfg)?;
        let addr = cfg.address.clone();
        let deadline = after(cfg.timeout);
        let d = Dial {
            address: addr.clone(),
            tls: cfg.tls.clone(),
            server_name: cfg.server_name.clone(),
            connect_timeout: cfg.timeout,
            limits: Limits {
                max_inbox: cfg.max_packet_size.saturating_add(DEFAULT_MAX_INBOX),
                ..Limits::default()
            },
        };
        let stream = Stream::dial(net, &d, ctx, deadline).map_err(|e| match e {
            NetError::Stopped => Error::Stopped,
            e => Error::Conn(format!("mqtt: connect to {addr}: {e}")),
        })?;
        if let Err(e) = stream.send_owned(connect) {
            return Err(Error::Conn(format!("mqtt: send CONNECT to {addr}: {e}")));
        }
        let version = cfg.version;
        let mut c = Client {
            cfg,
            version,
            stream: Arc::new(stream),
            shared: Arc::new(Shared {
                base: Instant::now(),
                ping_sent: AtomicU64::new(0),
                late: AtomicBool::new(false),
                stop: Mutex::new(false),
                cv: Condvar::new(),
            }),
            ticker: None,
            own: Ctx::new(),
            session_present: false,
            max_qos: 2,
            retain_ok: true,
            sub_ids_ok: false,
            max_out: 0,
            alias_max: 0,
            aliases: HashMap::new(),
            in_aliases: HashMap::new(),
            err: None,
            closing: false,
            next_id: 0,
            pending: HashMap::new(),
            next_token: 1,
            floor: 0,
            results: HashMap::new(),
            requests: HashMap::new(),
            in_qos2: HashMap::new(),
            held: VecDeque::new(),
            reauth: None,
            discard: false,
        };
        if let Err(e) = c.handshake(ctx, deadline, x) {
            c.stream.close();
            return Err(e);
        }
        if !c.cfg.keep_alive.is_zero() {
            c.start_ticker();
        }
        Ok(c)
    }

    /// Reads the CONNACK, after the AUTH exchange when the method continues it.
    fn handshake(
        &mut self,
        ctx: &Ctx,
        deadline: Instant,
        x: Option<Box<dyn AuthExchange>>,
    ) -> Result<(), Error> {
        let addr = self.cfg.address.clone();
        let read = |c: &mut Client| -> Result<(u8, Vec<u8>), Error> {
            match c.read_frame(ctx, deadline) {
                Ok(Frame::Packet(f, b)) => Ok((f, b)),
                Ok(Frame::TooLarge(n)) => Err(Error::PacketTooLarge(format!(
                    "{n} bytes, past {}",
                    c.cfg.max_packet_size
                ))),
                Ok(Frame::Malformed) => Err(Error::Malformed("the remaining length".to_owned())),
                Err(NetError::Stopped) => Err(Error::Stopped),
                Err(e) => Err(Error::Conn(e.to_string())),
            }
        };
        let mut x = x;
        let (mut first, mut body) =
            read(self).map_err(|e| wrap(e, &format!("mqtt: read CONNACK from {addr}")))?;
        while first == TYPE_AUTH << 4 {
            let Some(ex) = x.as_mut() else { break };
            // The exchange goes on until the CONNACK.
            let step = self.auth_step(&body, ex.as_mut()).and_then(|data| {
                let method = self.method();
                self.stream
                    .send_owned(auth_packet(0x18, &method, Some(&data)))
                    .map_err(net_error)?;
                read(self)
            });
            match step {
                Ok((f, b)) => {
                    first = f;
                    body = b;
                }
                Err(e) => return Err(wrap(e, &format!("mqtt: authenticate with {addr}"))),
            }
        }
        if first != TYPE_CONNACK << 4 {
            return Err(Error::other(format!(
                "mqtt: {addr} answered CONNECT with {}",
                type_name(first >> 4)
            )));
        }
        self.connack(&body, x)
    }

    fn method(&self) -> String {
        self.cfg
            .auth
            .as_ref()
            .map_or_else(String::new, |a| a.method().to_owned())
    }

    /// Answers an AUTH of the server's, continue authentication, of exchange `x`.
    fn auth_step(&self, body: &[u8], x: &mut dyn AuthExchange) -> Result<Vec<u8>, Error> {
        let (code, p) = auth_of(body)?;
        let method = self.method();
        if code != 0x18 || p.auth_method != method {
            return Err(Error::other(format!(
                "mqtt: AUTH 0x{code:02X} of the method {:?}, not continue authentication of {method}",
                p.auth_method
            )));
        }
        x.next(p.auth_data.as_deref().unwrap_or_default())
    }

    /// Reads the CONNACK's body.
    fn connack(&mut self, body: &[u8], x: Option<Box<dyn AuthExchange>>) -> Result<(), Error> {
        let mut r = Reader::new(body);
        let flags = r.byte();
        let code = r.byte();
        let mut p = Props::default();
        if self.version == VERSION_5 {
            p = r.props();
        }
        if r.bad || r.left() > 0 || flags & !1 != 0 {
            return Err(Error::Malformed(format!(
                "{} sent a malformed CONNACK",
                self.cfg.address
            )));
        }
        if code != 0 {
            return Err(Error::Connect(ConnectError {
                version: self.version,
                code,
                reason: p.reason,
            }));
        }
        if let Some(mut x) = x {
            x.done(p.auth_data.as_deref().unwrap_or_default())
                .map_err(|e| wrap(e, &format!("mqtt: authenticate with {}", self.cfg.address)))?;
        }
        self.session_present = flags & 1 == 1;
        if self.version == VERSION_5 {
            if p.receive_max > 0 {
                self.cfg.max_inflight = self.cfg.max_inflight.min(usize::from(p.receive_max));
            }
            if let Some(q) = p.max_qos {
                self.max_qos = q;
            }
            if let Some(r) = p.retain_available {
                self.retain_ok = r == 1;
            }
            self.sub_ids_ok = p.sub_ids_available.is_none_or(|v| v == 1);
            self.max_out = usize::try_from(p.max_packet).unwrap_or(usize::MAX);
            self.alias_max = p.alias_max;
            if let Some(ka) = p.server_keep_alive {
                self.cfg.keep_alive = Duration::from_secs(u64::from(ka));
            }
        }
        Ok(())
    }

    fn start_ticker(&mut self) {
        let shared = Arc::clone(&self.shared);
        let stream = Arc::clone(&self.stream);
        let ka = self.cfg.keep_alive;
        let spawned = std::thread::Builder::new()
            .name("akit-mqtt-keepalive".to_owned())
            .spawn(move || ticker(&shared, &stream, ka));
        self.ticker = spawned.ok();
    }

    fn stop_ticker(&self) {
        *self
            .shared
            .stop
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        self.shared.cv.notify_all();
    }

    /// Whether the server resumed a session of the client ID.
    #[must_use]
    pub fn session_present(&self) -> bool {
        self.session_present
    }

    /// Whether the server takes subscription identifiers: in version 5, unless its CONNACK
    /// said it does not.
    #[must_use]
    pub fn subscription_ids_available(&self) -> bool {
        self.sub_ids_ok
    }

    /// The most publishes of QoS 1 and 2 in flight, as the server lowered it.
    #[must_use]
    pub fn max_inflight(&self) -> usize {
        self.cfg.max_inflight
    }

    /// The keep-alive, as the server set it.
    #[must_use]
    pub fn keep_alive(&self) -> Duration {
        self.cfg.keep_alive
    }

    /// The topics given aliases, of the publishes sent.
    #[must_use]
    pub fn aliases(&self) -> usize {
        self.aliases.len()
    }

    /// The publishes of QoS 1 and 2 in flight.
    #[must_use]
    pub fn inflight(&self) -> usize {
        self.pending.len()
    }

    /// Why the connection ended: `None` while it is up.
    #[must_use]
    pub fn err(&self) -> Option<&Error> {
        self.err.as_ref()
    }

    /// Whether the connection has ended, or its server closed it (seen without reading): a
    /// publisher dials again rather than fail its next batch on it.
    pub fn is_broken(&mut self) -> bool {
        if self.err.is_none() && self.stream.broken().is_some() {
            let e = Error::Conn(format!(
                "mqtt: the connection to {}: {}",
                self.cfg.address,
                self.stream.broken().unwrap_or_default()
            ));
            self.fail(e, false);
        }
        self.err.is_some()
    }

    /// What wakes a [`poll`](Client::poll) under way, or the next, from another thread.
    #[must_use]
    pub fn waker(&self) -> Waker {
        self.stream.waker()
    }

    /// Messages that come are acknowledged and dropped, not handed out: a publisher's
    /// connection, which subscribes to nothing.
    pub fn discard_messages(&mut self, on: bool) {
        self.discard = on;
    }

    fn check(&self) -> Result<(), Error> {
        match &self.err {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }

    /// Ends the connection on `err`, the first one, and fails what waits on it; `graceful`
    /// lets what was queued (a DISCONNECT) go out first.
    fn fail(&mut self, err: Error, graceful: bool) -> Error {
        if let Some(e) = &self.err {
            return e.clone();
        }
        let err = if self.closing { Error::Closed } else { err };
        self.err = Some(err.clone());
        self.stop_ticker();
        if graceful {
            self.stream.close_after_send();
        } else {
            self.stream.close();
        }
        for (_, o) in std::mem::take(&mut self.pending) {
            self.finish(o.token, Err(err.clone()));
        }
        if let Some(ra) = self.reauth.as_mut() {
            ra.done.get_or_insert_with(|| Err(err.clone()));
        }
        err
    }

    /// Ends the connection on `err`, telling a server of version 5 the reason code first.
    fn abort(&mut self, code: u8, err: Error) -> Error {
        if self.version == VERSION_5 && self.err.is_none() {
            let _ = self.stream.send_owned(disconnect(self.version, code));
            return self.fail(err, true);
        }
        self.fail(err, false)
    }

    /// Sends DISCONNECT, normal, and closes the connection: the server keeps the session, as
    /// `clean_start` and `session_expiry` said, with the messages not acknowledged in it.
    pub fn close(&mut self) {
        if self.err.is_none() {
            self.closing = true;
            let _ = self.stream.send_owned(disconnect(self.version, 0));
        }
        self.fail(Error::Closed, true);
    }

    /// Writes a packet; `flush` waits, within the timeout, while what is queued is past the
    /// stream's bound. An error ends the connection.
    fn write(&mut self, p: Vec<u8>, flush: bool) -> Result<(), Error> {
        self.check()?;
        let res = self.stream.send_owned(p).and_then(|()| {
            if flush {
                self.stream.flush(&self.own, after(self.cfg.timeout))
            } else {
                Ok(())
            }
        });
        res.map_err(|e| {
            let e = Error::Conn(format!("mqtt: write to {}: {e}", self.cfg.address));
            self.fail(e, false)
        })
    }

    fn read_frame(&mut self, ctx: &Ctx, deadline: Instant) -> Result<Frame, NetError> {
        let max = self.cfg.max_packet_size;
        let shared = Arc::clone(&self.shared);
        self.stream.read(ctx, deadline, |b| {
            let f = parse(b, max);
            if matches!(f, Some((Frame::Packet(..), _))) {
                // Any packet answers a ping: the server is there.
                shared.ping_sent.store(0, Ordering::SeqCst);
            }
            Ok(f)
        })
    }

    /// The next message: one held, or the next the server sends, until `until`; `None` when
    /// `until` passed, a [`Waker`] woke the wait, or a packet other than a message was taken
    /// (an answer the caller may be waiting for). A message of QoS 1 or 2 is acknowledged once
    /// [`ack`](Client::ack) is called.
    ///
    /// # Errors
    ///
    /// The connection lost, or ended on what the server sent; [`Error::Stopped`] once `ctx` is
    /// done, the connection kept.
    pub fn poll(&mut self, ctx: &Ctx, until: Instant) -> Result<Option<Message>, Error> {
        if let Some(m) = self.held.pop_front() {
            return Ok(Some(m));
        }
        self.poll_wire(ctx, until)
    }

    fn poll_wire(&mut self, ctx: &Ctx, until: Instant) -> Result<Option<Message>, Error> {
        self.check()?;
        if ctx.is_done() {
            return Err(Error::Stopped);
        }
        if self.stream.pending() == 0 && !self.stream.wait(ctx, until) {
            return Ok(None);
        }
        if ctx.is_done() {
            return Err(Error::Stopped);
        }
        let addr = self.cfg.address.clone();
        let frame = match self.read_frame(ctx, after(self.cfg.timeout)) {
            Ok(f) => f,
            Err(NetError::Interrupted) => return Ok(None),
            Err(NetError::Stopped) => return Err(self.fail(Error::Stopped, false)),
            Err(e) => {
                let err = if self.shared.late.load(Ordering::SeqCst) {
                    Error::KeepAlive
                } else {
                    Error::Conn(format!("mqtt: the connection to {addr}: {e}"))
                };
                return Err(self.fail(err, false));
            }
        };
        let (first, body) = match frame {
            Frame::Packet(f, b) => (f, b),
            Frame::TooLarge(n) => {
                let e =
                    Error::PacketTooLarge(format!("{n} bytes, past {}", self.cfg.max_packet_size));
                return Err(self.abort(0x95, e));
            }
            Frame::Malformed => {
                return Err(self.abort(0x81, Error::Malformed("the remaining length".to_owned())));
            }
        };
        match self.handle(first, &body) {
            Ok(Some(m)) if self.discard => {
                self.ack(&m)?;
                Ok(None)
            }
            Ok(m) => Ok(m),
            Err((code, e)) => Err(self.abort(code, e)),
        }
    }

    /// Reads one packet within `until`, holding a message it is (or dropping it, discarding).
    fn step(&mut self, ctx: &Ctx, until: Instant) -> Result<(), Error> {
        if let Some(m) = self.poll_wire(ctx, until)? {
            if self.held.len() >= self.cfg.receive_maximum.saturating_add(16) {
                return Err(Error::other(format!(
                    "mqtt: more than {} messages while waiting for the server's answer",
                    self.held.len()
                )));
            }
            self.held.push_back(m);
        }
        Ok(())
    }

    /// Takes a packet; an error ends the connection, with its reason code.
    fn handle(&mut self, first: u8, body: &[u8]) -> Result<Option<Message>, (u8, Error)> {
        let mut r = Reader::new(body);
        let (typ, flags) = (first >> 4, first & 0x0F);
        if typ != TYPE_PUBLISH && flags != 0 && !(typ == TYPE_PUBREL && flags == 2) {
            return Err((
                0x81,
                Error::Malformed(format!("{} with flags {flags:x}", type_name(typ))),
            ));
        }
        match typ {
            TYPE_PUBLISH => return self.on_publish(flags, &mut r),
            TYPE_PUBACK | TYPE_PUBREC | TYPE_PUBCOMP => self.acked(typ, &mut r)?,
            TYPE_PUBREL => {
                let id = r.u16();
                self.reason_of(&mut r);
                if r.bad || flags != 2 {
                    return Err((0x81, Error::Malformed("PUBREL".to_owned())));
                }
                self.in_qos2.remove(&id);
                let _ = self.write(ack_packet(TYPE_PUBCOMP, id), true);
            }
            TYPE_SUBACK | TYPE_UNSUBACK => {
                let id = r.u16();
                let mut p = Props::default();
                if self.version == VERSION_5 {
                    p = r.props();
                }
                let codes = r.rest().to_vec();
                if r.bad || codes.is_empty() && (typ == TYPE_SUBACK || self.version == VERSION_5) {
                    return Err((0x81, Error::Malformed(type_name(typ).to_owned())));
                }
                if let Some(req) = self.requests.get_mut(&id) {
                    req.answer = Some((typ, codes, p.reason));
                }
            }
            TYPE_AUTH => {
                if self.version == VERSION_311 {
                    return Err((
                        0x82,
                        Error::other("mqtt: the server sent AUTH, which MQTT 3.1.1 servers do not"),
                    ));
                }
                self.reauth_step(body)?;
            }
            TYPE_PINGRESP => {}
            TYPE_DISCONNECT => {
                if self.version == VERSION_311 {
                    return Err((
                        0x82,
                        Error::other(
                            "mqtt: the server sent DISCONNECT, which MQTT 3.1.1 servers do not",
                        ),
                    ));
                }
                let (code, reason) = self.reason_of(&mut r);
                return Err((
                    0,
                    Error::Reason(ReasonError {
                        packet: "DISCONNECT",
                        code,
                        reason,
                    }),
                ));
            }
            _ => {
                return Err((
                    0x82,
                    Error::other(format!(
                        "mqtt: the server sent {}, which this client does not take",
                        type_name(typ)
                    )),
                ));
            }
        }
        Ok(None)
    }

    /// An acknowledgement's reason code and reason string, in MQTT 5: what is left of the
    /// body, which may be nothing (success).
    fn reason_of(&self, r: &mut Reader<'_>) -> (u8, String) {
        if self.version != VERSION_5 || r.left() == 0 {
            return (0, String::new());
        }
        let code = r.byte();
        if r.left() == 0 {
            return (code, String::new());
        }
        (code, r.props().reason)
    }

    /// Takes a PUBLISH, and hands its message out.
    fn on_publish(
        &mut self,
        flags: u8,
        r: &mut Reader<'_>,
    ) -> Result<Option<Message>, (u8, Error)> {
        let mut m = Message {
            qos: flags >> 1 & 3,
            retain: flags & 1 == 1,
            dup: flags & 8 == 8,
            ..Message::default()
        };
        if m.qos == 3 {
            return Err((0x81, Error::Malformed("PUBLISH of QoS 3".to_owned())));
        }
        m.topic = r.string();
        if m.qos > 0 {
            m.id = r.u16();
        }
        if self.version == VERSION_5 {
            let p = r.props();
            m.payload_utf8 = p.payload_utf8;
            m.content_type = p.content_type;
            m.response_topic = p.response_topic;
            m.correlation_data = p.correlation;
            m.user_properties = p.user;
            m.subscription_ids = p.sub_ids;
            if m.subscription_ids.contains(&0) {
                return Err((
                    0x82,
                    Error::other("mqtt: PUBLISH of subscription identifier 0"),
                ));
            }
            if let Some(e) = p.expiry {
                m.message_expiry = Duration::from_secs(u64::from(e));
            }
            if p.alias != 0 && !r.bad {
                if usize::from(p.alias) > self.cfg.topic_alias_maximum {
                    return Err((
                        0x94,
                        Error::other(format!(
                            "mqtt: topic alias {} past the most, {}",
                            p.alias, self.cfg.topic_alias_maximum
                        )),
                    ));
                }
                if m.topic.is_empty() {
                    m.topic = self.in_aliases.get(&p.alias).cloned().unwrap_or_default();
                } else {
                    self.in_aliases.insert(p.alias, m.topic.clone());
                }
                if m.topic.is_empty() {
                    return Err((
                        0x82,
                        Error::other(format!("mqtt: topic alias {} was never set", p.alias)),
                    ));
                }
            }
        }
        if r.bad {
            return Err((0x81, Error::Malformed("PUBLISH".to_owned())));
        }
        if let Err(e) = valid_topic_name(&m.topic) {
            return Err((0x82, e));
        }
        if m.qos > 0 && m.id == 0 {
            return Err((0x82, Error::other("mqtt: PUBLISH of packet identifier 0")));
        }
        m.payload = r.rest().to_vec();
        if m.qos == 2 {
            if let Some(&rec) = self.in_qos2.get(&m.id) {
                // A copy of one handed out already: answered once that one is acknowledged,
                // or again now if it was.
                if rec {
                    let _ = self.write(ack_packet(TYPE_PUBREC, m.id), true);
                }
                return Ok(None);
            }
            self.in_qos2.insert(m.id, false);
        }
        Ok(Some(m))
    }

    /// Takes a PUBACK, PUBREC or PUBCOMP of a publish.
    fn acked(&mut self, typ: u8, r: &mut Reader<'_>) -> Result<(), (u8, Error)> {
        let id = r.u16();
        let (code, reason) = self.reason_of(r);
        if r.bad || r.left() > 0 {
            return Err((0x81, Error::Malformed(type_name(typ).to_owned())));
        }
        let want = if typ == TYPE_PUBACK { 1 } else { 2 };
        let out = self.pending.get(&id).copied();
        let Some(o) = out.filter(|o| o.qos == want && (typ == TYPE_PUBCOMP) == (o.stage == 1))
        else {
            if typ != TYPE_PUBREC {
                return Ok(());
            }
            // A PUBREC again: PUBREL again. Not one of ours: PUBREL too, so that the server
            // lets it go (MQTT 5: packet identifier not found).
            let again = out.is_some_and(|o| o.stage == 1);
            let p = pubrel(self.version, id, if again { 0 } else { 0x92 });
            let _ = self.write(p, true);
            return Ok(());
        };
        let err = (code >= 0x80).then(|| {
            Error::Reason(ReasonError {
                packet: type_name(typ),
                code,
                reason,
            })
        });
        if typ == TYPE_PUBREC && err.is_none() {
            if let Some(o) = self.pending.get_mut(&id) {
                o.stage = 1;
            }
            let _ = self.write(pubrel(self.version, id, 0), true);
            return Ok(());
        }
        self.pending.remove(&id);
        self.finish(o.token, err.map_or(Ok(()), Err));
        Ok(())
    }

    fn finish(&mut self, token: u64, res: Result<(), Error>) {
        if token >= self.floor {
            self.results.insert(token, res);
        }
    }

    /// Acknowledges a message [`poll`](Client::poll) handed out: PUBACK for QoS 1, PUBREC for
    /// QoS 2 (PUBCOMP follows the server's PUBREL by itself), nothing for QoS 0. Messages are
    /// acknowledged in the order they came, as MQTT asks; the server sends again, on a later
    /// connection of the session, those that were not.
    ///
    /// # Errors
    ///
    /// The connection lost.
    pub fn ack(&mut self, m: &Message) -> Result<(), Error> {
        self.ack_id(m.qos, m.id, true)
    }

    /// [`ack`](Client::ack) of a message's QoS and packet identifier; without `flush` it only
    /// queues the packet, never waiting: for a thread that must not block, while no other uses
    /// the connection.
    ///
    /// # Errors
    ///
    /// The connection lost.
    pub fn ack_id(&mut self, qos: u8, id: u16, flush: bool) -> Result<(), Error> {
        match qos {
            1 => self.write(ack_packet(TYPE_PUBACK, id), flush),
            2 => {
                self.check()?;
                self.in_qos2.insert(id, true);
                self.write(ack_packet(TYPE_PUBREC, id), flush)
            }
            _ => Ok(()),
        }
    }

    /// A packet identifier no publish or request under way holds.
    pub(crate) fn alloc_id(&mut self) -> Result<u16, Error> {
        for _ in 0..u16::MAX {
            self.next_id = self.next_id.wrapping_add(1);
            if self.next_id == 0 {
                self.next_id = 1;
            }
            if !self.pending.contains_key(&self.next_id)
                && !self.requests.contains_key(&self.next_id)
            {
                return Ok(self.next_id);
            }
        }
        Err(Error::other("mqtt: every packet identifier is in use"))
    }

    #[cfg(test)]
    pub(crate) fn hold_ids(&mut self, ids: impl IntoIterator<Item = u16>) {
        for i in ids {
            self.pending.insert(
                i,
                Out {
                    token: 0,
                    qos: 1,
                    stage: 0,
                },
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn hold_request(&mut self, id: u16) {
        self.requests.insert(
            id,
            Request {
                typ: TYPE_SUBSCRIBE,
                filters: Vec::new(),
                answer: None,
            },
        );
    }

    #[cfg(test)]
    pub(crate) fn set_next_id(&mut self, id: u16) {
        self.next_id = id;
    }

    #[cfg(test)]
    pub(crate) fn clear_ids(&mut self) {
        self.pending.clear();
    }

    #[cfg(test)]
    pub(crate) fn set_err(&mut self, e: Option<Error>) {
        self.err = e;
    }

    /// Sends a SUBSCRIBE of `subs`, whose answer [`answer`](Client::answer) takes once
    /// [`poll`](Client::poll) has read it.
    ///
    /// # Errors
    ///
    /// A subscription not valid, an identifier the server does not take, or the connection
    /// lost.
    pub fn send_subscribe(&mut self, subs: &[Subscription]) -> Result<u16, Error> {
        let Some(first) = subs.first() else {
            return Err(Error::other("mqtt: no subscriptions"));
        };
        let id = first.id;
        for s in subs {
            valid_topic_filter(&s.filter)?;
            if s.qos > 2 || s.retain_handling > 2 {
                return Err(Error::other(format!(
                    "mqtt: subscription {}: QoS {} or retain handling {} past 2",
                    s.filter, s.qos, s.retain_handling
                )));
            }
            if s.id != id || s.id > MAX_SUBSCRIPTION_ID {
                return Err(Error::other(format!(
                    "mqtt: subscription {}: identifier {} is not the others' or out of 1 to {MAX_SUBSCRIPTION_ID}",
                    s.filter, s.id
                )));
            }
        }
        let mut props = Vec::new();
        if id > 0 {
            if !self.sub_ids_ok {
                return Err(Error::NotSupported("subscription identifiers".to_owned()));
            }
            let mut w = PropsWriter::default();
            w.varint(PROP_SUBSCRIPTION_ID, usize::try_from(id).unwrap_or(0));
            props = w.b;
        }
        let mut b = Vec::new();
        for s in subs {
            let mut o = s.qos;
            if self.version == VERSION_5 {
                if s.no_local {
                    o |= 4;
                }
                if s.retain_as_published {
                    o |= 8;
                }
                o |= (s.retain_handling & 3) << 4;
            }
            append_string(&mut b, &s.filter);
            b.push(o);
        }
        let filters = subs.iter().map(|s| s.filter.clone()).collect();
        self.request(TYPE_SUBSCRIBE, filters, &props, &b)
    }

    /// Sends an UNSUBSCRIBE of `filters`, as [`send_subscribe`](Client::send_subscribe).
    ///
    /// # Errors
    ///
    /// A filter not valid, or the connection lost.
    pub fn send_unsubscribe(&mut self, filters: &[String]) -> Result<u16, Error> {
        if filters.is_empty() {
            return Err(Error::other("mqtt: no topic filters"));
        }
        let mut b = Vec::new();
        for f in filters {
            valid_topic_filter(f)?;
            append_string(&mut b, f);
        }
        self.request(TYPE_UNSUBSCRIBE, filters.to_vec(), &[], &b)
    }

    fn request(
        &mut self,
        typ: u8,
        filters: Vec<String>,
        props: &[u8],
        entries: &[u8],
    ) -> Result<u16, Error> {
        self.check()?;
        let id = self.alloc_id()?;
        let mut b = Vec::with_capacity(entries.len().saturating_add(8));
        append_u16(&mut b, id);
        if self.version == VERSION_5 {
            append_varint(&mut b, props.len());
            b.extend_from_slice(props);
        }
        b.extend_from_slice(entries);
        self.write(packet(typ << 4 | 2, &b), true)?;
        self.requests.insert(
            id,
            Request {
                typ,
                filters,
                answer: None,
            },
        );
        Ok(id)
    }

    /// The answer to request `id`, once it came: the server's reason code for each entry. A
    /// SUBACK's codes are the QoS granted; an UNSUBACK's, in version 5, 0 or 0x11 (no
    /// subscription existed), and in 3.1.1, which has none, zeros. `None` while it has not come.
    ///
    /// # Errors
    ///
    /// A code of 0x80 or more ([`Error::Reason`]), an answer of the wrong kind or count, or the
    /// connection lost.
    pub fn answer(&mut self, id: u16) -> Option<Result<Vec<u8>, Error>> {
        let Some(req) = self.requests.get(&id) else {
            return Some(Err(Error::other(format!("mqtt: no request {id}"))));
        };
        if req.answer.is_none() {
            return self.err.clone().map(|e| {
                self.requests.remove(&id);
                Err(e)
            });
        }
        let req = self.requests.remove(&id)?;
        let (typ, mut codes, reason) = req.answer?;
        let n = req.filters.len();
        if typ != req.typ.saturating_add(1) {
            return Some(Err(Error::other(format!(
                "mqtt: {} answered with {}",
                type_name(req.typ),
                type_name(typ)
            ))));
        }
        if typ == TYPE_UNSUBACK && self.version == VERSION_311 {
            codes = vec![0; n];
        }
        if codes.len() != n {
            return Some(Err(Error::other(format!(
                "mqtt: {} of {} codes for {n} entries",
                type_name(typ),
                codes.len()
            ))));
        }
        for code in &codes {
            if *code >= 0x80 {
                return Some(Err(Error::Reason(ReasonError {
                    packet: type_name(typ),
                    code: *code,
                    reason,
                })));
            }
        }
        Some(Ok(codes))
    }

    /// Waits for request `id`'s answer, within the timeout.
    fn wait_answer(&mut self, ctx: &Ctx, id: u16) -> Result<Vec<u8>, Error> {
        let deadline = after(self.cfg.timeout);
        loop {
            if let Some(a) = self.answer(id) {
                return a;
            }
            if Instant::now() >= deadline {
                self.requests.remove(&id);
                return Err(Error::Timeout(format!(
                    "mqtt: no answer from {} in time",
                    self.cfg.address
                )));
            }
            if let Err(e) = self.step(ctx, deadline) {
                self.requests.remove(&id);
                return Err(e);
            }
        }
    }

    /// Subscribes to `subs`, and returns the QoS the server granted each; a filter it refused
    /// is an [`Error::Reason`]. Messages that come meanwhile are held for
    /// [`poll`](Client::poll).
    ///
    /// # Errors
    ///
    /// As [`send_subscribe`](Client::send_subscribe) and [`answer`](Client::answer), or no
    /// answer within the timeout.
    pub fn subscribe(&mut self, ctx: &Ctx, subs: &[Subscription]) -> Result<Vec<u8>, Error> {
        let id = self.send_subscribe(subs)?;
        self.wait_answer(ctx, id)
    }

    /// Unsubscribes from `filters`, as [`subscribe`](Client::subscribe). Messages the server
    /// had queued for a filter may still come after it.
    ///
    /// # Errors
    ///
    /// As [`send_unsubscribe`](Client::send_unsubscribe) and [`answer`](Client::answer).
    pub fn unsubscribe(&mut self, ctx: &Ctx, filters: &[String]) -> Result<Vec<u8>, Error> {
        let id = self.send_unsubscribe(filters)?;
        self.wait_answer(ctx, id)
    }

    /// Authenticates again on the connection, by `Config::auth`'s method, as MQTT 5 lets a
    /// client do while connected. The server's refusal ends the connection, as does a server
    /// that fails the method's checks. One at a time; one whose answer does not come within
    /// the timeout goes on without its caller.
    ///
    /// # Errors
    ///
    /// No method, one under way, the exchange refused, or the connection lost.
    pub fn reauthenticate(&mut self, ctx: &Ctx) -> Result<(), Error> {
        let Some(a) = self.cfg.auth.clone() else {
            return Err(Error::other("mqtt: re-authentication needs Config.auth"));
        };
        let (x, data) = a.start()?;
        self.check()?;
        if self.reauth.as_ref().is_some_and(|r| r.done.is_none()) {
            return Err(Error::other("mqtt: a re-authentication is under way"));
        }
        self.reauth = Some(Reauth { x, done: None });
        self.write(auth_packet(0x19, a.method(), data.as_deref()), true)?;
        let deadline = after(self.cfg.timeout);
        loop {
            if let Some(res) = self.reauth.as_mut().and_then(|r| r.done.take()) {
                self.reauth = None;
                return res;
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout(
                    "mqtt: no answer to the re-authentication in time".to_owned(),
                ));
            }
            self.step(ctx, deadline)?;
        }
    }

    /// Takes the server's AUTH of a re-authentication: continue, or success.
    fn reauth_step(&mut self, body: &[u8]) -> Result<(), (u8, Error)> {
        let Some(mut ra) = self.reauth.take().filter(|r| r.done.is_none()) else {
            return Err((
                0x82,
                Error::other("mqtt: the server sent AUTH, and no re-authentication is under way"),
            ));
        };
        let res = self.reauth_with(&mut ra, body);
        self.reauth = Some(ra);
        res
    }

    fn reauth_with(&mut self, ra: &mut Reauth, body: &[u8]) -> Result<(), (u8, Error)> {
        let (code, p) = auth_of(body).map_err(|e| (0x81, e))?;
        match code {
            0x18 => {
                let data = self
                    .auth_step(body, ra.x.as_mut())
                    .map_err(|e| (0x80, wrap(e, "mqtt: re-authenticate")))?;
                let method = self.method();
                let _ = self.write(auth_packet(0x18, &method, Some(&data)), true);
                Ok(())
            }
            0 => {
                ra.x.done(p.auth_data.as_deref().unwrap_or_default())
                    .map_err(|e| (0x80, wrap(e, "mqtt: re-authenticate")))?;
                ra.done = Some(Ok(()));
                Ok(())
            }
            c => Err((
                0x82,
                Error::other(format!("mqtt: the server sent AUTH 0x{c:02X}")),
            )),
        }
    }

    /// Publishes `m` and waits for its acknowledgement: [`send`](Client::send), then
    /// [`wait`](Client::wait).
    ///
    /// # Errors
    ///
    /// As those.
    pub fn publish(&mut self, ctx: &Ctx, m: &Message) -> Result<(), Error> {
        match self.send(ctx, m)? {
            Some(t) => self.wait(ctx, t),
            None => Ok(()),
        }
    }

    /// Publishes `m` without waiting for its acknowledgement, which [`wait`](Client::wait)
    /// waits for with the token it returns (none for QoS 0); it waits, though, while
    /// `max_inflight` publishes are not acknowledged, within the timeout. Publishes go out in
    /// the order they are sent, a topic sent before as its alias when the server takes aliases.
    ///
    /// # Errors
    ///
    /// A topic, QoS or retain flag not valid or the server does not take, a packet past the
    /// server's most, no room in time, or the connection lost.
    pub fn send(&mut self, ctx: &Ctx, m: &Message) -> Result<Option<u64>, Error> {
        valid_topic_name(&m.topic)?;
        if m.qos > 2 {
            return Err(Error::other(format!("mqtt: QoS {}", m.qos)));
        }
        if m.qos > self.max_qos {
            return Err(Error::NotSupported(format!(
                "QoS {}, past the server's most, {}",
                m.qos, self.max_qos
            )));
        }
        if m.retain && !self.retain_ok {
            return Err(Error::NotSupported("retain".to_owned()));
        }
        let mut id = 0;
        if m.qos > 0 {
            let deadline = after(self.cfg.timeout);
            while self.pending.len() >= self.cfg.max_inflight {
                self.check()?;
                if Instant::now() >= deadline {
                    return Err(Error::Timeout(
                        "mqtt: no room among the publishes in flight in time".to_owned(),
                    ));
                }
                self.step(ctx, deadline)?;
            }
            self.check()?;
            id = self.alloc_id()?;
        }
        let mut p = self.encode_publish(m, &m.topic, id, 0);
        if self.max_out > 0 && p.len() > self.max_out {
            return Err(Error::PacketTooLarge(format!(
                "a message to {} of {} bytes, past the server's {}",
                m.topic,
                p.len(),
                self.max_out
            )));
        }
        if self.alias_max > 0 {
            if let Some(&a) = self.aliases.get(&m.topic) {
                p = self.encode_publish(m, "", id, a);
            } else if self.aliases.len() < usize::from(self.alias_max) {
                // The first with the alias carries the topic too.
                let a = u16::try_from(self.aliases.len().saturating_add(1)).unwrap_or(u16::MAX);
                self.aliases.insert(m.topic.clone(), a);
                p = self.encode_publish(m, &m.topic, id, a);
            }
        }
        self.write(p, true)?;
        if m.qos == 0 {
            return Ok(None);
        }
        let token = self.next_token;
        self.next_token = self.next_token.saturating_add(1);
        self.pending.insert(
            id,
            Out {
                token,
                qos: m.qos,
                stage: 0,
            },
        );
        Ok(Some(token))
    }

    /// Waits, within the timeout, until the server acknowledges the publish of `token`: a
    /// PUBACK for QoS 1, a PUBCOMP for QoS 2.
    ///
    /// # Errors
    ///
    /// An [`Error::Reason`] the server answered with, the connection's error, no answer in time
    /// (the publish still under way), or [`Error::Stopped`].
    pub fn wait(&mut self, ctx: &Ctx, token: u64) -> Result<(), Error> {
        let deadline = after(self.cfg.timeout);
        loop {
            if let Some(r) = self.results.remove(&token) {
                return r;
            }
            self.check()?;
            if !self.pending.values().any(|o| o.token == token) {
                return Err(Error::other(format!("mqtt: no publish {token} under way")));
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout(format!(
                    "mqtt: no acknowledgement from {} in time",
                    self.cfg.address
                )));
            }
            self.step(ctx, deadline)?;
        }
    }

    /// Lets go of the outcomes of the publishes sent so far that no one waited for: those
    /// still under way are not kept either.
    pub fn forget_results(&mut self) {
        self.results.clear();
        self.floor = self.next_token;
    }

    /// A PUBLISH of `m` to `topic`, empty when `alias` stands for it, or setting `alias` to it.
    fn encode_publish(&self, m: &Message, topic: &str, id: u16, alias: u16) -> Vec<u8> {
        let mut first = TYPE_PUBLISH << 4 | (m.qos & 3) << 1;
        if m.retain {
            first |= 1;
        }
        let mut b = Vec::with_capacity(
            topic
                .len()
                .saturating_add(m.payload.len())
                .saturating_add(32),
        );
        append_string(&mut b, topic);
        if m.qos > 0 {
            append_u16(&mut b, id);
        }
        if self.version == VERSION_5 {
            let mut w = PropsWriter::default();
            message_props(&mut w, m, alias);
            w.append_to(&mut b);
        }
        b.extend_from_slice(&m.payload);
        packet(first, &b)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop_ticker();
        if let Some(t) = self.ticker.take() {
            let _ = t.join();
        }
        self.stream.close();
    }
}

/// `e` with what was being done before it.
fn wrap(e: Error, what: &str) -> Error {
    match e {
        Error::Stopped => Error::Stopped,
        Error::Connect(c) => Error::Connect(c),
        Error::Conn(s) => Error::Conn(format!("{what}: {s}")),
        Error::Timeout(s) => Error::Timeout(format!("{what}: {s}")),
        Error::Scram(s) => Error::Scram(format!("{what}: {s}")),
        Error::Reason(r) => Error::Reason(r),
        e => Error::Other(format!("{what}: {e}")),
    }
}

/// Pings the server every half of the keep-alive, and ends the connection when a ping is not
/// answered within it, unless the answer may wait unread behind what the owner has not taken.
fn ticker(shared: &Shared, stream: &Stream, ka: Duration) {
    let half = ka
        .checked_div(2)
        .unwrap_or(ka)
        .max(Duration::from_millis(1));
    let ka_nanos = u64::try_from(ka.as_nanos()).unwrap_or(u64::MAX);
    let ping = [TYPE_PINGREQ << 4, 0];
    let mut stop = shared.stop.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        // Checked before each wait too: a stop asked before the first wait is not missed.
        if *stop {
            return;
        }
        stop = shared
            .cv
            .wait_timeout(stop, half)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
        if *stop {
            return;
        }
        let now = shared.now();
        let sent = shared.ping_sent.load(Ordering::SeqCst);
        if sent != 0
            && now.saturating_sub(sent) >= ka_nanos
            && stream.pending() == 0
            && shared.ping_sent.load(Ordering::SeqCst) == sent
        {
            shared.late.store(true, Ordering::SeqCst);
            stream.close();
            return;
        }
        if stream.send(&ping).is_err() {
            return;
        }
        let _ = shared
            .ping_sent
            .compare_exchange(0, now, Ordering::SeqCst, Ordering::SeqCst);
    }
}
