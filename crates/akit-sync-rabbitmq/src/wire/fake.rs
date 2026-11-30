//! An AMQP 0-9-1 broker in the test's process (fit's `fake_test.go`), on a port of 127.0.0.1: it
//! negotiates, authenticates PLAIN and EXTERNAL, opens channels, declares the queues it knows,
//! consumes, takes publishes and confirms them, as hooks change. Each connection has a thread.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::missing_panics_doc
)]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::codec::{
    BASIC_ACK, BASIC_CONSUME, BASIC_CONSUME_OK, BASIC_DELIVER, BASIC_NACK, BASIC_PUBLISH,
    BASIC_QOS, BASIC_QOS_OK, BASIC_RETURN, CHANNEL_CLOSE, CHANNEL_CLOSE_OK, CHANNEL_FLOW_OK,
    CHANNEL_OPEN, CHANNEL_OPEN_OK, CONFIRM_SELECT, CONFIRM_SELECT_OK, CONNECTION_CLOSE,
    CONNECTION_CLOSE_OK, CONNECTION_OPEN, CONNECTION_OPEN_OK, CONNECTION_START,
    CONNECTION_START_OK, CONNECTION_TUNE, CONNECTION_TUNE_OK, Dec, Enc, FRAME_BODY, FRAME_HEADER,
    FRAME_HEARTBEAT, FRAME_METHOD, FieldValue, Frame, Properties, QUEUE_DECLARE, QUEUE_DECLARE_OK,
    Table, append_frame, parse_frame, read_header,
};

/// A message published to the broker.
#[derive(Debug, Clone, Default)]
pub(crate) struct Msg {
    pub(crate) exchange: String,
    pub(crate) key: String,
    pub(crate) mandatory: bool,
    pub(crate) props: Properties,
    pub(crate) body: Vec<u8>,
}

/// An acknowledgement the client sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ack {
    pub(crate) tag: u64,
    pub(crate) multiple: bool,
    pub(crate) nack: bool,
    pub(crate) requeue: bool,
}

/// A hook: given the connection, the channel, the method and its arguments (none for the
/// connection's start, before `connection.start`), it returns true once it has handled them.
pub(crate) type Hook = Arc<dyn Fn(&FakeConn, u16, u32, &mut Dec<'_>) -> bool + Send + Sync>;

/// What the broker keeps.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) mechs: String,
    pub(crate) user: String,
    pub(crate) pass: String,
    pub(crate) frame_max: u32,
    pub(crate) heartbeat: u16,
    /// The broker never sends `connection.start`.
    pub(crate) no_start: bool,
    pub(crate) hook: Option<Hook>,
    pub(crate) queues: BTreeMap<String, u32>,
    pub(crate) published: Vec<Msg>,
    pub(crate) acks: Vec<Ack>,
    pub(crate) heartbeats: usize,
    pub(crate) conns: Vec<FakeConn>,
    /// `tune-ok`'s channel max, frame max and heartbeat.
    pub(crate) tuned: [u32; 3],
    /// The client's properties.
    pub(crate) props: Table,
}

/// The broker.
#[derive(Clone)]
pub(crate) struct Broker {
    pub(crate) st: Arc<Mutex<State>>,
    addr: String,
}

/// A connection of the broker's, which hooks write to.
#[derive(Clone)]
pub(crate) struct FakeConn {
    w: Arc<Mutex<TcpStream>>,
    confirm: Arc<Mutex<(bool, u64)>>,
}

impl FakeConn {
    /// Writes bytes as they are.
    pub(crate) fn raw(&self, b: &[u8]) {
        let _ = self.w.lock().unwrap().write_all(b);
    }

    /// Sends a method.
    pub(crate) fn send(&self, ch: u16, m: &Enc) {
        let mut b = Vec::new();
        append_frame(&mut b, FRAME_METHOD, ch, &m.0);
        self.raw(&b);
    }

    /// Sends a message to the client, its body in frames of at most `split` bytes.
    pub(crate) fn deliver(&self, ch: u16, head: &Enc, p: &Properties, body: &[u8], split: usize) {
        let mut b = Vec::new();
        append_frame(&mut b, FRAME_METHOD, ch, &head.0);
        append_frame(&mut b, FRAME_HEADER, ch, &p.header(body.len() as u64));
        for c in body.chunks(split.max(1)) {
            append_frame(&mut b, FRAME_BODY, ch, c);
        }
        self.raw(&b);
    }

    /// Closes the connection.
    pub(crate) fn close(&self) {
        let _ = self.w.lock().unwrap().shutdown(Shutdown::Both);
    }
}

/// The head of a `basic.deliver`.
pub(crate) fn deliver_method(tag: u64, redelivered: bool, key: &str) -> Enc {
    Enc::method(BASIC_DELIVER)
        .short("ctag")
        .u64(tag)
        .bits(&[redelivered])
        .short("ex")
        .short(key)
}

struct Reader {
    s: TcpStream,
    buf: Vec<u8>,
}

impl Reader {
    fn frame(&mut self) -> Option<Frame> {
        loop {
            match parse_frame(&self.buf, 1 << 20) {
                Ok(Some((f, n))) => {
                    self.buf.drain(..n);
                    return Some(f);
                }
                Ok(None) => {}
                Err(_) => return None,
            }
            let mut b = [0u8; 65536];
            match self.s.read(&mut b) {
                Ok(0) | Err(_) => return None,
                Ok(n) => self.buf.extend_from_slice(&b[..n]),
            }
        }
    }

    fn exact(&mut self, n: usize) -> Option<Vec<u8>> {
        while self.buf.len() < n {
            let mut b = [0u8; 4096];
            match self.s.read(&mut b) {
                Ok(0) | Err(_) => return None,
                Ok(k) => self.buf.extend_from_slice(&b[..k]),
            }
        }
        Some(self.buf.drain(..n).collect())
    }

    /// The next method frame, if it is `id`.
    fn expect(&mut self, id: u32) -> Option<Vec<u8>> {
        loop {
            let f = self.frame()?;
            if f.typ != FRAME_METHOD {
                continue;
            }
            let mut d = Dec::new(&f.payload);
            return (d.u32() == id).then(|| f.payload[4..].to_vec());
        }
    }
}

impl Broker {
    /// A broker listening on a port of 127.0.0.1, its queue `q` holding 3 messages.
    pub(crate) fn new() -> Broker {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let mut st = State {
            mechs: "AMQPLAIN PLAIN".to_owned(),
            user: "u".to_owned(),
            pass: "p".to_owned(),
            frame_max: 131_072,
            ..State::default()
        };
        st.queues.insert("q".to_owned(), 3);
        let b = Broker {
            st: Arc::new(Mutex::new(st)),
            addr,
        };
        let b2 = b.clone();
        std::thread::spawn(move || {
            for s in ln.incoming() {
                let Ok(s) = s else { return };
                let fc = FakeConn {
                    w: Arc::new(Mutex::new(s.try_clone().unwrap())),
                    confirm: Arc::new(Mutex::new((false, 0))),
                };
                b2.st.lock().unwrap().conns.push(fc.clone());
                let b3 = b2.clone();
                std::thread::spawn(move || b3.serve(&fc, s));
            }
        });
        b
    }

    pub(crate) fn addr(&self) -> String {
        self.addr.clone()
    }

    /// A client config of the broker's: its user, a short timeout, no heartbeats.
    pub(crate) fn cfg(&self) -> super::Config {
        super::Config {
            addrs: vec![self.addr()],
            username: "u".to_owned(),
            password: "p".to_owned(),
            timeout: Duration::from_secs(2),
            heartbeat: None,
            ..super::Config::default()
        }
    }

    /// The last connection.
    pub(crate) fn conn(&self) -> FakeConn {
        self.st.lock().unwrap().conns.last().cloned().unwrap()
    }

    pub(crate) fn set_hook(
        &self,
        h: impl Fn(&FakeConn, u16, u32, &mut Dec<'_>) -> bool + Send + Sync + 'static,
    ) {
        self.st.lock().unwrap().hook = Some(Arc::new(h));
    }

    fn hook(&self) -> Option<Hook> {
        self.st.lock().unwrap().hook.clone()
    }

    /// What was published and acknowledged, and the heartbeats received.
    pub(crate) fn snapshot(&self) -> (Vec<Msg>, Vec<Ack>, usize) {
        let st = self.st.lock().unwrap();
        (st.published.clone(), st.acks.clone(), st.heartbeats)
    }

    fn serve(&self, fc: &FakeConn, s: TcpStream) {
        let mut r = Reader { s, buf: Vec::new() };
        if r.exact(8).as_deref() != Some(b"AMQP\x00\x00\x09\x01") {
            return;
        }
        if self.st.lock().unwrap().no_start {
            while r.frame().is_some() {}
            return;
        }
        if let Some(h) = self.hook()
            && h(fc, 0, 0, &mut Dec::new(&[]))
        {
            return;
        }
        let (mechs, frame_max, heartbeat) = {
            let st = self.st.lock().unwrap();
            (st.mechs.clone(), st.frame_max, st.heartbeat)
        };
        let mut props = Table::new();
        props.insert("product".to_owned(), FieldValue::Str("fake".to_owned()));
        fc.send(
            0,
            &Enc::method(CONNECTION_START)
                .u8(0)
                .u8(9)
                .table(&props)
                .long(mechs.as_bytes())
                .long(b"en_US"),
        );
        let Some(p) = r.expect(CONNECTION_START_OK) else {
            return;
        };
        let mut d = Dec::new(&p);
        let props = d.table(0);
        let mech = d.short();
        let resp = d.long_bytes();
        let ok = {
            let mut st = self.st.lock().unwrap();
            st.props = props;
            let mut want = vec![0u8];
            want.extend_from_slice(st.user.as_bytes());
            want.push(0);
            want.extend_from_slice(st.pass.as_bytes());
            (mech == "PLAIN" && resp == want) || mech == "EXTERNAL"
        };
        if !ok {
            fc.send(
                0,
                &Enc::method(CONNECTION_CLOSE)
                    .u16(403)
                    .short("ACCESS_REFUSED")
                    .u32(0),
            );
            return;
        }
        fc.send(
            0,
            &Enc::method(CONNECTION_TUNE)
                .u16(2047)
                .u32(frame_max)
                .u16(heartbeat),
        );
        let Some(p) = r.expect(CONNECTION_TUNE_OK) else {
            return;
        };
        let mut d = Dec::new(&p);
        let tuned = [u32::from(d.u16()), d.u32(), u32::from(d.u16())];
        self.st.lock().unwrap().tuned = tuned;
        if r.expect(CONNECTION_OPEN).is_none() {
            return;
        }
        fc.send(0, &Enc::method(CONNECTION_OPEN_OK).short(""));
        let mut cur: Option<Msg> = None;
        let mut size = 0u64;
        while let Some(f) = r.frame() {
            match f.typ {
                FRAME_HEARTBEAT => {
                    self.st.lock().unwrap().heartbeats += 1;
                    continue;
                }
                FRAME_HEADER => {
                    let (sz, props) = read_header(&f.payload).unwrap_or_default();
                    size = sz;
                    if let Some(m) = cur.as_mut() {
                        m.props = props;
                    }
                    if size == 0
                        && let Some(m) = cur.take()
                    {
                        self.published(fc, m);
                    }
                    continue;
                }
                FRAME_BODY => {
                    if let Some(m) = cur.as_mut() {
                        m.body.extend_from_slice(&f.payload);
                        if m.body.len() as u64 == size
                            && let Some(m) = cur.take()
                        {
                            self.published(fc, m);
                        }
                    }
                    continue;
                }
                _ => {}
            }
            let mut d = Dec::new(&f.payload);
            let id = d.u32();
            if let Some(h) = self.hook()
                && h(fc, f.channel, id, &mut d)
            {
                continue;
            }
            match id {
                CHANNEL_OPEN => fc.send(f.channel, &Enc::method(CHANNEL_OPEN_OK).long(b"")),
                BASIC_QOS => fc.send(f.channel, &Enc::method(BASIC_QOS_OK)),
                BASIC_CONSUME => {
                    d.u16();
                    let q = d.short();
                    let mut tag = d.short();
                    if tag.is_empty() {
                        tag = format!("amq.ctag-{q}");
                    }
                    fc.send(f.channel, &Enc::method(BASIC_CONSUME_OK).short(&tag));
                }
                QUEUE_DECLARE => {
                    d.u16();
                    let q = d.short();
                    let passive = d.u8() & 1 != 0;
                    let found = {
                        let mut st = self.st.lock().unwrap();
                        let n = st.queues.get(&q).copied();
                        if n.is_none() && !passive {
                            st.queues.insert(q.clone(), 0);
                        }
                        n
                    };
                    match found {
                        None if passive => fc.send(
                            f.channel,
                            &Enc::method(CHANNEL_CLOSE)
                                .u16(404)
                                .short(&format!("NOT_FOUND - no queue '{q}'"))
                                .u32(QUEUE_DECLARE),
                        ),
                        n => fc.send(
                            f.channel,
                            &Enc::method(QUEUE_DECLARE_OK)
                                .short(&q)
                                .u32(n.unwrap_or(0))
                                .u32(1),
                        ),
                    }
                }
                CONFIRM_SELECT => {
                    fc.confirm.lock().unwrap().0 = true;
                    fc.send(f.channel, &Enc::method(CONFIRM_SELECT_OK));
                }
                BASIC_PUBLISH => {
                    d.u16();
                    let exchange = d.short();
                    let key = d.short();
                    let mandatory = d.u8() & 1 != 0;
                    cur = Some(Msg {
                        exchange,
                        key,
                        mandatory,
                        ..Msg::default()
                    });
                }
                BASIC_ACK | BASIC_NACK => {
                    let tag = d.u64();
                    let bits = d.u8();
                    self.st.lock().unwrap().acks.push(Ack {
                        tag,
                        multiple: bits & 1 != 0,
                        nack: id == BASIC_NACK,
                        requeue: bits & 2 != 0,
                    });
                }
                CONNECTION_CLOSE => {
                    fc.send(0, &Enc::method(CONNECTION_CLOSE_OK));
                    return;
                }
                CHANNEL_FLOW_OK | CHANNEL_CLOSE_OK => {}
                _ => {}
            }
        }
    }

    /// Keeps a message, returns it when its key is `unroutable`, and confirms it (nacks one
    /// keyed `nack`, holds one keyed `hold`).
    fn published(&self, fc: &FakeConn, m: Msg) {
        self.st.lock().unwrap().published.push(m.clone());
        if m.mandatory && m.key == "unroutable" {
            fc.deliver(
                1,
                &Enc::method(BASIC_RETURN)
                    .u16(312)
                    .short("NO_ROUTE")
                    .short(&m.exchange)
                    .short(&m.key),
                &m.props,
                &m.body,
                4000,
            );
        }
        let mut c = fc.confirm.lock().unwrap();
        if c.0 {
            c.1 += 1;
            let seq = c.1;
            drop(c);
            if m.key == "nack" {
                fc.send(1, &Enc::method(BASIC_NACK).u64(seq).bits(&[false, false]));
            } else if m.key != "hold" {
                fc.send(1, &Enc::method(BASIC_ACK).u64(seq).bits(&[false]));
            }
        }
    }
}

/// Waits until `cond` holds, failing the test after five seconds.
pub(crate) fn eventually(what: &str, mut cond: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < until, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
