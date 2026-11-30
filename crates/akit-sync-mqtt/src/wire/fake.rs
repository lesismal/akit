//! fit's `fake_test.go`: an MQTT server in the test's process, of both versions, over loopback
//! TCP: sessions kept by client ID, with their subscriptions and the messages of QoS 1 and 2 not
//! acknowledged, sent again on the session's next connection; publishes routed to the
//! subscriptions they match. Its knobs make it refuse, answer with reason codes, use topic
//! aliases, or not answer pings. A raw server lets a test write any bytes.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    missing_docs
)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use akio_crypto::base64::STANDARD;
use akio_crypto::hash::{Hash, Sha1, Sha256, Sha512};
use akio_crypto::kdf::pbkdf2_hmac;
use akio_crypto::mac::Hmac;
use akit_sync::Ctx;
use akit_sync_net::Net;

use super::client::{auth_of, auth_packet};
use super::packet::*;
use super::{Client, Config, Error, Message, Will, match_topic};

/// The engine the tests' clients run on.
pub(crate) fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

/// Reads a packet: its first byte and body, of at most `max` bytes with its fixed header.
pub(crate) fn read_packet(r: &mut impl Read, max: usize) -> io::Result<(u8, Vec<u8>)> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    let first = b[0];
    let mut n = 0usize;
    let mut shift = 0;
    for i in 0..=4 {
        if i == 4 {
            return Err(io::Error::other("malformed"));
        }
        r.read_exact(&mut b)?;
        n |= usize::from(b[0] & 0x7F) << shift;
        shift += 7;
        if b[0] & 0x80 == 0 {
            if n + 2 + i > max {
                return Err(io::Error::other("too large"));
            }
            break;
        }
    }
    let mut body = vec![0u8; n];
    r.read_exact(&mut body)?;
    Ok((first, body))
}

pub(crate) type ConnackFn = Arc<dyn Fn(&mut PropsWriter) + Send + Sync>;

/// The broker's knobs and state.
#[derive(Default)]
pub(crate) struct St {
    sessions: HashMap<String, FSession>,
    /// The users and passwords; `None`: anyone.
    pub users: Option<HashMap<String, String>>,
    /// CONNACK's code, when not 0.
    pub refuse: u8,
    pub connack: Option<ConnackFn>,
    /// The PUBACK's or PUBREC's reason codes, by topic.
    pub codes: HashMap<String, u8>,
    /// Filters SUBACK refuses.
    pub deny: HashSet<String>,
    pub no_ping: bool,
    pub no_suback: bool,
    /// SUBACKs are held until [`Broker::release_subacks`].
    pub gate_subacks: bool,
    gated: Vec<(Arc<FConn>, Vec<u8>)>,
    /// PUBACK, PUBREC and PUBCOMP are not sent.
    pub hold_acks: bool,
    /// Messages sent use topic aliases, when the client takes them.
    pub aliases: bool,
    /// Messages sent carry the subscription identifier 300.
    pub sub_ids: bool,
    /// The messages clients published, once received whole.
    got: Vec<Message>,
    /// The client's packets, by name.
    flow: Vec<&'static str>,
    /// Filters UNSUBACK refuses; `no_unsuback` holds it.
    pub deny_unsub: HashSet<String>,
    pub no_unsuback: bool,
    /// The packet type UNSUBSCRIBE is answered with, when not 0; `unsub_codes`, when set, the
    /// UNSUBACK's codes.
    pub unsub_as: u8,
    pub unsub_codes: Option<Vec<u8>>,
    /// The users and passwords of SCRAM; `None` refuses it.
    pub scram: Option<HashMap<String, String>>,
    pub bad_sig: bool,
    pub no_final: bool,
    pub hold_reauth: bool,
    /// The topics of each session's messages its clients acknowledged (PUBACK, PUBREC).
    acked: HashMap<String, Vec<String>>,
    /// Each session's SUBSCRIBEs: the filter, its options and the identifier.
    subscribes: HashMap<String, Vec<(String, u8, u32)>>,
    /// Each session's filters unsubscribed.
    unsubscribed: HashMap<String, Vec<String>>,
}

#[derive(Default)]
struct FSession {
    subs: HashMap<String, u8>,
    ids: HashMap<String, u32>,
    inflight: Vec<FOut>,
    next_id: u16,
    conn: Option<Arc<FConn>>,
    /// The client's QoS 2 publishes PUBREC'd, until PUBREL.
    rec: HashMap<u16, Message>,
}

#[derive(Clone)]
struct FOut {
    m: Message,
    id: u16,
    /// QoS 2: 1 once the client's PUBREC came.
    stage: u8,
    sent: bool,
    ids: Vec<u32>,
}

/// A connection of the broker's.
pub(crate) struct FConn {
    w: Mutex<TcpStream>,
    pub version: u8,
    pub keep_alive: u16,
    pub props: Props,
    pub user: String,
    pub clean: bool,
    sess: String,
    aliases: Mutex<HashMap<u16, String>>,
    sent: Mutex<HashMap<String, u16>>,
    will: Mutex<Option<Will>>,
    auth: Mutex<Option<ScramServer>>,
    disc: Mutex<Option<u8>>,
    closed: AtomicBool,
    cv: Condvar,
}

impl FConn {
    fn write(&self, p: &[u8]) {
        let _ = self.w.lock().unwrap().write_all(p);
    }

    /// Cuts the connection.
    pub fn cut(&self) {
        let _ = self.w.lock().unwrap().shutdown(Shutdown::Both);
    }

    /// The DISCONNECT's reason code, waiting for it.
    pub fn disconnect(&self) -> Option<u8> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut g = self.disc.lock().unwrap();
        while g.is_none() && Instant::now() < deadline {
            g = self
                .cv
                .wait_timeout(g, Duration::from_millis(10))
                .unwrap()
                .0;
        }
        *g
    }

    /// The will's delay, as CONNECT carried it.
    pub fn will_delay(&self) -> Option<Duration> {
        self.will.lock().unwrap().as_ref().map(|w| w.delay)
    }

    fn write_connack(&self, present: bool, code: u8, w: &PropsWriter) {
        let mut body = vec![u8::from(present), code];
        if self.version == super::VERSION_5 {
            w.append_to(&mut body);
        }
        self.write(&packet(TYPE_CONNACK << 4, &body));
    }

    fn write_ack(&self, typ: u8, id: u16, code: u8) {
        let [hi, lo] = id.to_be_bytes();
        if self.version == super::VERSION_5 && code != 0 {
            let mut w = PropsWriter::default();
            w.str(PROP_REASON_STRING, "no");
            let mut b = vec![hi, lo, code];
            w.append_to(&mut b);
            self.write(&packet(typ << 4, &b));
            return;
        }
        self.write(&[typ << 4, 2, hi, lo]);
    }
}

struct Sh {
    st: Mutex<St>,
    conns: Mutex<Vec<Arc<FConn>>>,
    socks: Mutex<Vec<TcpStream>>,
    connect: Mutex<VecDeque<Arc<FConn>>>,
    cv: Condvar,
    stopped: AtomicBool,
}

/// The fake broker.
pub(crate) struct Broker {
    addr: String,
    sh: Arc<Sh>,
}

impl Drop for Broker {
    fn drop(&mut self) {
        self.sh.stopped.store(true, Ordering::Release);
        let _ = TcpStream::connect(&self.addr);
        for s in self.sh.socks.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

impl Broker {
    pub fn new() -> Broker {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let sh = Arc::new(Sh {
            st: Mutex::new(St::default()),
            conns: Mutex::new(Vec::new()),
            socks: Mutex::new(Vec::new()),
            connect: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            stopped: AtomicBool::new(false),
        });
        let s = Arc::clone(&sh);
        std::thread::spawn(move || {
            for c in ln.incoming() {
                if s.stopped.load(Ordering::Acquire) {
                    return;
                }
                let Ok(c) = c else { continue };
                let _ = c.set_nodelay(true);
                s.socks.lock().unwrap().push(c.try_clone().unwrap());
                let s = Arc::clone(&s);
                std::thread::spawn(move || serve(&s, c));
            }
        });
        Broker { addr, sh }
    }

    pub fn addr(&self) -> String {
        self.addr.clone()
    }

    /// Changes the knobs.
    pub fn set(&self, f: impl FnOnce(&mut St)) {
        f(&mut self.sh.st.lock().unwrap());
    }

    pub fn published(&self) -> Vec<Message> {
        self.sh.st.lock().unwrap().got.clone()
    }

    pub fn flow(&self) -> String {
        self.sh.st.lock().unwrap().flow.join(" ")
    }

    /// Whether session `id` has a connection.
    pub fn connected(&self, id: &str) -> bool {
        let st = self.sh.st.lock().unwrap();
        st.sessions.get(id).is_some_and(|s| s.conn.is_some())
    }

    /// Session `id`'s messages not acknowledged yet.
    pub fn inflight(&self, id: &str) -> usize {
        let st = self.sh.st.lock().unwrap();
        st.sessions.get(id).map_or(0, |s| s.inflight.len())
    }

    /// The topics of session `id`'s messages its clients acknowledged.
    pub fn acked(&self, id: &str) -> Vec<String> {
        let st = self.sh.st.lock().unwrap();
        st.acked.get(id).cloned().unwrap_or_default()
    }

    /// Session `id`'s SUBSCRIBEs' entries: filter, options, identifier.
    pub fn subscribes(&self, id: &str) -> Vec<(String, u8, u32)> {
        let st = self.sh.st.lock().unwrap();
        st.subscribes.get(id).cloned().unwrap_or_default()
    }

    /// Session `id`'s filters unsubscribed.
    pub fn unsubscribed(&self, id: &str) -> Vec<String> {
        let st = self.sh.st.lock().unwrap();
        st.unsubscribed.get(id).cloned().unwrap_or_default()
    }

    /// Session `id`'s subscriptions, with their identifiers, as a run before left them.
    pub fn preset(&self, id: &str, subs: &[(&str, u32)]) {
        let mut st = self.sh.st.lock().unwrap();
        let s = st.sessions.entry(id.to_owned()).or_default();
        for (f, i) in subs {
            s.subs.insert((*f).to_owned(), 2);
            s.ids.insert((*f).to_owned(), *i);
        }
    }

    /// Queues `m` in session `id`, with the subscription identifiers `ids` whatever it
    /// matches, and sends it to the session's connection.
    pub fn inject(&self, id: &str, m: Message, ids: &[u32]) {
        let conn;
        let o;
        {
            let mut st = self.sh.st.lock().unwrap();
            let s = st.sessions.entry(id.to_owned()).or_default();
            let mut out = FOut {
                m,
                id: 0,
                stage: 0,
                sent: false,
                ids: ids.to_vec(),
            };
            if out.m.qos > 0 {
                s.next_id = s.next_id.wrapping_add(1).max(1);
                out.id = s.next_id;
                s.inflight.push(out.clone());
            }
            conn = s.conn.clone();
            o = out;
        }
        if let Some(c) = conn {
            send_publish(&self.sh, &c, &o, false);
        }
    }

    /// Sends the SUBACKs held.
    pub fn release_subacks(&self) {
        let gated = {
            let mut st = self.sh.st.lock().unwrap();
            st.gate_subacks = false;
            std::mem::take(&mut st.gated)
        };
        for (c, p) in gated {
            c.write(&p);
        }
    }

    /// The next connection taken.
    pub fn wait_conn(&self) -> Arc<FConn> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut q = self.sh.connect.lock().unwrap();
        loop {
            if let Some(c) = q.pop_front() {
                return c;
            }
            assert!(Instant::now() < deadline, "no connection");
            q = self
                .sh
                .cv
                .wait_timeout(q, Duration::from_millis(10))
                .unwrap()
                .0;
        }
    }

    /// Every connection the broker has taken, cut.
    pub fn cut_all(&self) {
        for c in self.sh.conns.lock().unwrap().iter() {
            c.cut();
        }
    }
}

fn serve(sh: &Arc<Sh>, nc: TcpStream) {
    let mut br = BufReader::new(nc.try_clone().unwrap());
    let Ok((first, body)) = read_packet(&mut br, 1 << 20) else {
        return;
    };
    if first != TYPE_CONNECT << 4 {
        return;
    }
    let Some(c) = connect(sh, nc, &mut br, &body) else {
        return;
    };
    sh.conns.lock().unwrap().push(Arc::clone(&c));
    sh.connect.lock().unwrap().push_back(Arc::clone(&c));
    sh.cv.notify_all();
    while let Ok((first, body)) = read_packet(&mut br, 1 << 24) {
        if !handle(sh, &c, first, &body) {
            break;
        }
    }
    c.cut();
    let will = {
        let mut st = sh.st.lock().unwrap();
        let mut drop_sess = false;
        if let Some(s) = st.sessions.get_mut(&c.sess) {
            if s.conn.as_ref().is_some_and(|x| Arc::ptr_eq(x, &c)) {
                s.conn = None;
                drop_sess = c.clean;
            }
        }
        if drop_sess {
            st.sessions.remove(&c.sess);
        }
        c.will.lock().unwrap().clone()
    };
    c.closed.store(true, Ordering::Release);
    if let Some(w) = will {
        take(sh, w.message);
    }
}

/// Reads CONNECT and answers it.
fn connect(
    sh: &Arc<Sh>,
    nc: TcpStream,
    br: &mut BufReader<TcpStream>,
    body: &[u8],
) -> Option<Arc<FConn>> {
    let mut r = Reader::new(body);
    if r.string() != "MQTT" {
        return None;
    }
    let version = r.byte();
    let flags = r.byte();
    let keep_alive = r.u16();
    let mut props = Props::default();
    if version == super::VERSION_5 {
        props = r.props();
    }
    let mut id = r.string();
    let mut will = None;
    if flags & 0x04 != 0 {
        let mut w = Will::default();
        w.message.qos = flags >> 3 & 3;
        w.message.retain = flags & 0x20 != 0;
        if version == super::VERSION_5 {
            let p = r.props();
            w.message.payload_utf8 = p.payload_utf8;
            w.message.content_type = p.content_type;
            w.message.response_topic = p.response_topic;
            w.message.correlation_data = p.correlation;
            w.message.user_properties = p.user;
            w.message.message_expiry = Duration::from_secs(u64::from(p.expiry.unwrap_or(0)));
            w.delay = Duration::from_secs(u64::from(p.will_delay));
        }
        w.message.topic = r.string();
        w.message.payload = r.binary().unwrap_or_default();
        will = Some(w);
    }
    let mut user = String::new();
    let mut pass = String::new();
    if flags & 0x80 != 0 {
        user = r.string();
    }
    if flags & 0x40 != 0 {
        pass = r.string();
    }
    assert!(!r.bad && r.left() == 0, "a malformed CONNECT");
    let mut c = FConn {
        w: Mutex::new(nc),
        version,
        keep_alive,
        props,
        user: user.clone(),
        clean: flags & 2 != 0,
        sess: String::new(),
        aliases: Mutex::new(HashMap::new()),
        sent: Mutex::new(HashMap::new()),
        will: Mutex::new(None),
        auth: Mutex::new(None),
        disc: Mutex::new(None),
        closed: AtomicBool::new(false),
        cv: Condvar::new(),
    };
    let mut fin = None;
    if !c.props.auth_method.is_empty() {
        let method = c.props.auth_method.clone();
        let data = c.props.auth_data.clone().unwrap_or_default();
        fin = Some(authenticate(sh, &c, br, &method, &data)?);
    }
    let mut st = sh.st.lock().unwrap();
    let mut code = st.refuse;
    if code == 0
        && fin.is_none()
        && st
            .users
            .as_ref()
            .is_some_and(|u| u.get(&user) != Some(&pass) || user.is_empty())
    {
        code = if version == super::VERSION_5 { 0x86 } else { 4 };
    }
    let mut w = PropsWriter::default();
    if let Some(f) = &st.connack {
        f(&mut w);
    }
    if let Some(f) = &fin {
        w.str(PROP_AUTH_METHOD, &c.props.auth_method);
        w.bin(PROP_AUTH_DATA, f);
    }
    if code != 0 {
        drop(st);
        c.write_connack(false, code, &w);
        return None;
    }
    if id.is_empty() {
        id = format!("auto-{:?}", Instant::now());
        if version == super::VERSION_5 {
            w.str(PROP_ASSIGNED_CLIENT_ID, &id);
        }
    }
    c.sess.clone_from(&id);
    *c.will.lock().unwrap() = will;
    let c = Arc::new(c);
    let present = st.sessions.contains_key(&id) && !c.clean;
    if !present {
        st.sessions.insert(id.clone(), FSession::default());
    }
    let s = st.sessions.get_mut(&id).unwrap();
    if let Some(old) = s.conn.replace(Arc::clone(&c)) {
        old.cut();
    }
    let resend = s.inflight.clone();
    drop(st);
    c.write_connack(present, 0, &w);
    for o in resend {
        if o.stage == 1 {
            let [hi, lo] = o.id.to_be_bytes();
            c.write(&[TYPE_PUBREL << 4 | 2, 2, hi, lo]);
        } else {
            send_publish(sh, &c, &o, true);
        }
    }
    Some(c)
}

/// Sends a message of the session to the client.
fn send_publish(sh: &Sh, c: &FConn, o: &FOut, dup: bool) {
    let m = &o.m;
    let mut first = TYPE_PUBLISH << 4 | m.qos << 1;
    if m.retain {
        first |= 1;
    }
    let (aliases, sub_ids) = {
        let mut st = sh.st.lock().unwrap();
        if let Some(s) = st.sessions.get_mut(&c.sess) {
            if let Some(x) = s.inflight.iter_mut().find(|x| x.id == o.id && o.id != 0) {
                if dup && x.sent {
                    first |= 8;
                }
                x.sent = true;
            }
        }
        (st.aliases, st.sub_ids)
    };
    let mut topic = m.topic.clone();
    let mut alias = 0u16;
    if aliases && c.props.alias_max > 0 {
        let mut sent = c.sent.lock().unwrap();
        if let Some(a) = sent.get(&m.topic) {
            topic = String::new();
            alias = *a;
        } else if sent.len() < usize::from(c.props.alias_max) {
            alias = sent.len() as u16 + 1;
            sent.insert(m.topic.clone(), alias);
        }
    }
    let mut body = Vec::new();
    append_string(&mut body, &topic);
    if m.qos > 0 {
        append_u16(&mut body, o.id);
    }
    if c.version == super::VERSION_5 {
        let mut w = PropsWriter::default();
        if m.payload_utf8 {
            w.byte(PROP_PAYLOAD_FORMAT, 1);
        }
        if !m.message_expiry.is_zero() {
            w.u32(PROP_MESSAGE_EXPIRY, m.message_expiry.as_secs() as u32);
        }
        if alias != 0 {
            w.u16(PROP_TOPIC_ALIAS, alias);
        }
        if !m.response_topic.is_empty() {
            w.str(PROP_RESPONSE_TOPIC, &m.response_topic);
        }
        if let Some(cd) = &m.correlation_data {
            w.bin(PROP_CORRELATION_DATA, cd);
        }
        w.user(&m.user_properties);
        if !m.content_type.is_empty() {
            w.str(PROP_CONTENT_TYPE, &m.content_type);
        }
        if sub_ids {
            w.varint(PROP_SUBSCRIPTION_ID, 300);
        }
        for id in &o.ids {
            w.varint(PROP_SUBSCRIPTION_ID, *id as usize);
        }
        w.append_to(&mut body);
    }
    body.extend_from_slice(&m.payload);
    c.write(&packet(first, &body));
}

/// Hands `m` to every session subscribed to its topic.
fn take(sh: &Sh, m: Message) {
    let mut sends = Vec::new();
    {
        let mut st = sh.st.lock().unwrap();
        st.got.push(m.clone());
        for s in st.sessions.values_mut() {
            let mut q = 0u8;
            let mut ok = false;
            let mut ids = Vec::new();
            for (f, fq) in &s.subs {
                if match_topic(f, &m.topic) {
                    q = q.max(*fq);
                    ok = true;
                    if let Some(id) = s.ids.get(f).filter(|i| **i > 0) {
                        ids.push(*id);
                    }
                }
            }
            if !ok {
                continue;
            }
            ids.sort_unstable();
            let mut cp = m.clone();
            cp.qos = q.min(m.qos);
            let mut o = FOut {
                m: cp,
                id: 0,
                stage: 0,
                sent: false,
                ids,
            };
            if o.m.qos > 0 {
                s.next_id = s.next_id.wrapping_add(1).max(1);
                o.id = s.next_id;
                s.inflight.push(o.clone());
            }
            if let Some(c) = &s.conn {
                sends.push((Arc::clone(c), o));
            }
        }
    }
    for (c, o) in sends {
        send_publish(sh, &c, &o, false);
    }
}

/// Takes a client's packet; false ends the connection.
fn handle(sh: &Arc<Sh>, c: &Arc<FConn>, first: u8, body: &[u8]) -> bool {
    let mut r = Reader::new(body);
    let typ = first >> 4;
    let hold = {
        let mut st = sh.st.lock().unwrap();
        st.flow.push(type_name(typ));
        st.hold_acks
    };
    match typ {
        TYPE_PUBLISH => {
            let mut m = Message {
                qos: first >> 1 & 3,
                retain: first & 1 == 1,
                ..Message::default()
            };
            m.topic = r.string();
            let mut id = 0;
            if m.qos > 0 {
                id = r.u16();
            }
            if c.version == super::VERSION_5 {
                let p = r.props();
                m.payload_utf8 = p.payload_utf8;
                m.content_type = p.content_type;
                m.response_topic = p.response_topic;
                m.correlation_data = p.correlation;
                m.user_properties = p.user;
                m.message_expiry = Duration::from_secs(u64::from(p.expiry.unwrap_or(0)));
                if p.alias != 0 {
                    let mut al = c.aliases.lock().unwrap();
                    if m.topic.is_empty() {
                        m.topic = al.get(&p.alias).cloned().unwrap_or_default();
                    } else {
                        al.insert(p.alias, m.topic.clone());
                    }
                }
            }
            m.payload = r.rest().to_vec();
            assert!(!r.bad, "a malformed PUBLISH");
            let code = sh
                .st
                .lock()
                .unwrap()
                .codes
                .get(&m.topic)
                .copied()
                .unwrap_or(0);
            match m.qos {
                0 => take(sh, m),
                1 => {
                    if code < 0x80 {
                        take(sh, m);
                    }
                    if !hold {
                        c.write_ack(TYPE_PUBACK, id, code);
                    }
                }
                _ => {
                    if code < 0x80 {
                        let mut st = sh.st.lock().unwrap();
                        if let Some(s) = st.sessions.get_mut(&c.sess) {
                            s.rec.insert(id, m);
                        }
                    }
                    if !hold {
                        c.write_ack(TYPE_PUBREC, id, code);
                    }
                }
            }
        }
        TYPE_PUBREL => {
            let id = r.u16();
            let m = {
                let mut st = sh.st.lock().unwrap();
                st.sessions.get_mut(&c.sess).and_then(|s| s.rec.remove(&id))
            };
            if let Some(m) = m {
                take(sh, m);
            }
            if !hold {
                c.write_ack(TYPE_PUBCOMP, id, 0);
            }
        }
        TYPE_PUBACK | TYPE_PUBCOMP | TYPE_PUBREC => {
            let id = r.u16();
            {
                let mut st = sh.st.lock().unwrap();
                let mut topic = None;
                if let Some(s) = st.sessions.get_mut(&c.sess) {
                    if let Some(i) = s.inflight.iter().position(|o| o.id == id) {
                        if typ == TYPE_PUBREC {
                            s.inflight[i].stage = 1;
                            topic = Some(s.inflight[i].m.topic.clone());
                        } else {
                            let o = s.inflight.remove(i);
                            if typ == TYPE_PUBACK {
                                topic = Some(o.m.topic);
                            }
                        }
                    }
                }
                if let Some(t) = topic {
                    st.acked.entry(c.sess.clone()).or_default().push(t);
                }
            }
            if typ == TYPE_PUBREC {
                let [hi, lo] = id.to_be_bytes();
                c.write(&[TYPE_PUBREL << 4 | 2, 2, hi, lo]);
            }
        }
        TYPE_SUBSCRIBE => {
            let id = r.u16();
            let mut p = Props::default();
            if c.version == super::VERSION_5 {
                p = r.props();
            }
            let sub_id = p.sub_ids.first().copied().unwrap_or(0);
            let mut codes = Vec::new();
            let mut st = sh.st.lock().unwrap();
            while r.left() > 0 && !r.bad {
                let f = r.string();
                let o = r.byte();
                st.subscribes
                    .entry(c.sess.clone())
                    .or_default()
                    .push((f.clone(), o, sub_id));
                if st.deny.contains(&f) {
                    codes.push(0x87);
                    continue;
                }
                if let Some(s) = st.sessions.get_mut(&c.sess) {
                    s.subs.insert(f.clone(), o & 3);
                    s.ids.insert(f, sub_id);
                }
                codes.push(o & 3);
            }
            if st.no_suback {
                return true;
            }
            let mut b = Vec::new();
            append_u16(&mut b, id);
            if c.version == super::VERSION_5 {
                let mut w = PropsWriter::default();
                w.str(PROP_REASON_STRING, "as asked");
                w.append_to(&mut b);
            }
            b.extend_from_slice(&codes);
            let p = packet(TYPE_SUBACK << 4, &b);
            if st.gate_subacks {
                st.gated.push((Arc::clone(c), p));
                return true;
            }
            drop(st);
            c.write(&p);
        }
        TYPE_PINGREQ => {
            if !sh.st.lock().unwrap().no_ping {
                c.write(&[TYPE_PINGRESP << 4, 0]);
            }
        }
        TYPE_UNSUBSCRIBE => {
            let id = r.u16();
            if c.version == super::VERSION_5 {
                r.props();
            }
            let mut codes = Vec::new();
            let mut st = sh.st.lock().unwrap();
            while r.left() > 0 && !r.bad {
                let f = r.string();
                st.unsubscribed
                    .entry(c.sess.clone())
                    .or_default()
                    .push(f.clone());
                let had = st
                    .sessions
                    .get(&c.sess)
                    .is_some_and(|s| s.subs.contains_key(&f));
                if st.deny_unsub.contains(&f) {
                    codes.push(0x87);
                } else if had {
                    if let Some(s) = st.sessions.get_mut(&c.sess) {
                        s.subs.remove(&f);
                        s.ids.remove(&f);
                    }
                    codes.push(0);
                } else {
                    codes.push(0x11);
                }
            }
            if let Some(cs) = &st.unsub_codes {
                codes.clone_from(cs);
            }
            let (no, mut as_) = (st.no_unsuback, st.unsub_as);
            drop(st);
            if no {
                return true;
            }
            if as_ == 0 {
                as_ = TYPE_UNSUBACK;
            }
            let mut b = Vec::new();
            append_u16(&mut b, id);
            if c.version == super::VERSION_5 {
                PropsWriter::default().append_to(&mut b);
                b.extend_from_slice(&codes);
            } else if as_ != TYPE_UNSUBACK {
                b.push(0);
            }
            c.write(&packet(as_ << 4, &b));
        }
        TYPE_AUTH => {
            let (code, p) = auth_of(body).expect("a malformed AUTH");
            if sh.st.lock().unwrap().hold_reauth {
                return true;
            }
            if code == 0x19 {
                let Some((s, first)) = scram_start(
                    sh,
                    &p.auth_method,
                    p.auth_data.as_deref().unwrap_or_default(),
                ) else {
                    c.write(&[TYPE_DISCONNECT << 4, 1, 0x8C]);
                    return false;
                };
                *c.auth.lock().unwrap() = Some(s);
                c.write(&auth_packet(0x18, &p.auth_method, Some(&first)));
                return true;
            }
            let fin = c
                .auth
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|s| s.finish(sh, p.auth_data.as_deref().unwrap_or_default()));
            let Some(fin) = fin else {
                c.write(&[TYPE_DISCONNECT << 4, 1, 0x87]);
                return false;
            };
            let mut w = PropsWriter::default();
            w.str(PROP_AUTH_METHOD, &p.auth_method);
            w.bin(PROP_AUTH_DATA, &fin);
            let mut b = vec![0];
            w.append_to(&mut b);
            c.write(&packet(TYPE_AUTH << 4, &b));
        }
        TYPE_DISCONNECT => {
            let code = body.first().copied().unwrap_or(0);
            if code == 0 {
                *c.will.lock().unwrap() = None;
            }
            *c.disc.lock().unwrap() = Some(code);
            c.cv.notify_all();
            return false;
        }
        _ => {}
    }
    true
}

/// CONNECT's SCRAM exchange: the server's final message for the CONNACK; `None` when it
/// answered with a refusal.
fn authenticate(
    sh: &Arc<Sh>,
    c: &FConn,
    br: &mut BufReader<TcpStream>,
    method: &str,
    data: &[u8],
) -> Option<Vec<u8>> {
    let Some((s, first)) = scram_start(sh, method, data) else {
        c.write_connack(false, 0x8C, &PropsWriter::default());
        return None;
    };
    c.write(&auth_packet(0x18, method, Some(&first)));
    let (pf, body) = read_packet(br, 1 << 20).ok()?;
    if pf != TYPE_AUTH << 4 {
        return None;
    }
    let (_, p) = auth_of(&body).ok()?;
    match s.finish(sh, p.auth_data.as_deref().unwrap_or_default()) {
        Some(f) => Some(f),
        None => {
            c.write_connack(false, 0x87, &PropsWriter::default());
            None
        }
    }
}

/// The server's side of a SCRAM exchange.
pub(crate) struct ScramServer {
    method: String,
    password: String,
    bare: String,
    srv_first: String,
    salt: Vec<u8>,
}

fn scram_start(sh: &Sh, method: &str, data: &[u8]) -> Option<(ScramServer, Vec<u8>)> {
    let users = sh.st.lock().unwrap().scram.clone()?;
    if super::scram(method, "x", "").is_err() {
        return None;
    }
    let msg = std::str::from_utf8(data)
        .ok()?
        .strip_prefix("n,,")?
        .to_owned();
    let mut user = "";
    let mut nonce = "";
    for f in msg.split(',') {
        if let Some(v) = f.strip_prefix("n=") {
            user = v;
        }
        if let Some(v) = f.strip_prefix("r=") {
            nonce = v;
        }
    }
    let password = users
        .get(user)
        .cloned()
        .unwrap_or_else(|| "\0unknown".to_owned());
    let salt = b"fake-salt".to_vec();
    let srv_first = format!("r={nonce}srv,s={},i=64", STANDARD.encode(&salt));
    let s = ScramServer {
        method: method.to_owned(),
        password,
        bare: msg.clone(),
        srv_first: srv_first.clone(),
        salt,
    };
    Some((s, srv_first.into_bytes()))
}

fn keys<H: Hash>(pw: &str, salt: &[u8], auth: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut salted = vec![0u8; H::OUTPUT_LEN];
    pbkdf2_hmac::<H>(pw.as_bytes(), salt, 64, &mut salted);
    let mac = |k: &[u8], m: &[u8]| Hmac::<H>::new(k).chain(m).finalize().as_ref().to_vec();
    let client_key = mac(&salted, b"Client Key");
    let stored = H::digest(&client_key).as_ref().to_vec();
    let sig = mac(&stored, auth.as_bytes());
    let ss = mac(&mac(&salted, b"Server Key"), auth.as_bytes());
    (client_key, sig, ss)
}

impl ScramServer {
    /// Checks the client's final message, and makes the server's.
    fn finish(&self, sh: &Sh, data: &[u8]) -> Option<Vec<u8>> {
        let msg = std::str::from_utf8(data).ok()?;
        let (without, proof64) = msg.split_once(",p=")?;
        let auth = format!("{},{},{without}", self.bare, self.srv_first);
        let (client_key, sig, mut ss) = match self.method.as_str() {
            super::SCRAM_SHA1 => keys::<Sha1>(&self.password, &self.salt, &auth),
            super::SCRAM_SHA256 => keys::<Sha256>(&self.password, &self.salt, &auth),
            _ => keys::<Sha512>(&self.password, &self.salt, &auth),
        };
        let mut proof = STANDARD.decode(proof64).ok()?;
        if proof.len() != sig.len() {
            return None;
        }
        for (p, s) in proof.iter_mut().zip(&sig) {
            *p ^= s;
        }
        if proof != client_key {
            return None;
        }
        let (bad, none) = {
            let st = sh.st.lock().unwrap();
            (st.bad_sig, st.no_final)
        };
        if none {
            return Some(Vec::new());
        }
        if bad {
            ss[0] ^= 1;
        }
        Some(format!("v={}", STANDARD.encode(&ss)).into_bytes())
    }
}

/// A listener whose connections the test drives itself.
pub(crate) struct RawServer {
    ln: TcpListener,
}

impl RawServer {
    pub fn new() -> RawServer {
        RawServer {
            ln: TcpListener::bind("127.0.0.1:0").unwrap(),
        }
    }

    pub fn addr(&self) -> String {
        self.ln.local_addr().unwrap().to_string()
    }

    /// Takes the next connection, reads its CONNECT and answers it with `connack`'s bytes
    /// (none when `None`).
    pub fn accept(&self, connack: Option<&[u8]>) -> Raw {
        let (nc, _) = self.ln.accept().unwrap();
        nc.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut br = BufReader::new(nc.try_clone().unwrap());
        read_packet(&mut br, 1 << 20).unwrap();
        let mut w = nc.try_clone().unwrap();
        if let Some(c) = connack {
            w.write_all(c).unwrap();
        }
        Raw { nc, br }
    }
}

/// The server's side of a raw connection.
pub(crate) struct Raw {
    pub nc: TcpStream,
    br: BufReader<TcpStream>,
}

impl Raw {
    pub fn write(&mut self, b: &[u8]) {
        let _ = self.nc.write_all(b);
    }

    /// The client's next packet.
    pub fn next(&mut self) -> (u8, Vec<u8>) {
        read_packet(&mut self.br, 1 << 20).unwrap()
    }

    pub fn close(&self) {
        let _ = self.nc.shutdown(Shutdown::Both);
    }
}

pub(crate) fn connack_ok(v: u8) -> Vec<u8> {
    if v == super::VERSION_5 {
        vec![TYPE_CONNACK << 4, 3, 0, 0, 0]
    } else {
        vec![TYPE_CONNACK << 4, 2, 0, 0]
    }
}

/// Dials `cfg` with the tests' engine.
pub(crate) fn dial(cfg: Config) -> Client {
    Client::dial(&net(), cfg, &Ctx::new()).unwrap()
}

pub(crate) fn try_dial(cfg: Config) -> Result<Client, Error> {
    Client::dial(&net(), cfg, &Ctx::new())
}

/// Dials the raw server `s` with `cfg`, answering CONNECT with `connack`.
pub(crate) fn raw_client(s: &RawServer, cfg: Config, connack: &[u8]) -> (Client, Raw) {
    let mut cfg = cfg;
    cfg.address = s.addr();
    let h = std::thread::spawn(move || try_dial(cfg));
    let raw = s.accept(Some(connack));
    (h.join().unwrap().unwrap(), raw)
}

fn soon(d: Duration) -> Instant {
    Instant::now() + d
}

/// The client's next message, failing after a while.
pub(crate) fn next(c: &mut Client) -> Message {
    let deadline = soon(Duration::from_secs(5));
    let ctx = Ctx::new();
    loop {
        match c.poll(&ctx, deadline) {
            Ok(Some(m)) => return m,
            Ok(None) => assert!(Instant::now() < deadline, "no message"),
            Err(e) => panic!("the connection ended: {e}"),
        }
    }
}

/// Checks the client gets no message for a short while.
pub(crate) fn none(c: &mut Client) {
    let deadline = soon(Duration::from_millis(50));
    let ctx = Ctx::new();
    while Instant::now() < deadline {
        if let Ok(Some(m)) = c.poll(&ctx, deadline) {
            panic!("a message {} {:?}", m.topic, m.payload);
        }
    }
}

/// Reads until the connection ends, and returns why.
pub(crate) fn done(c: &mut Client) -> Error {
    let deadline = soon(Duration::from_secs(5));
    let ctx = Ctx::new();
    loop {
        if let Some(e) = c.err() {
            return e.clone();
        }
        assert!(Instant::now() < deadline, "still up");
        let _ = c.poll(&ctx, soon(Duration::from_millis(20)));
    }
}

/// Polls `cond` until it holds.
pub(crate) fn wait_for(what: &str, cond: impl Fn() -> bool) {
    let deadline = soon(Duration::from_secs(5));
    while !cond() {
        assert!(Instant::now() < deadline, "waited in vain for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}
