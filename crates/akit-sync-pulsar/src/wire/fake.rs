//! A Pulsar broker in the test's process (fit's `wire/fake_test.go`), over loopback TCP (or
//! TLS), keeping each topic's entries in memory; hooks change its answers. Each connection is
//! served by a thread of its own, which reads with a short timeout so that it also writes what
//! other threads queued for it (a message delivered by another connection's send), as a test
//! fake may; the client's real network (akio, through `akit-sync-net`) is what the tests run.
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
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use akio::tls::{Certificate, PrivateKey, ServerConfig};

use super::commands::*;
use super::frame::{Metadata, frame, parse_frame, payload_frame, split_payload};
use super::proto::{Pb, PbReader, WIRE_BYTES, WIRE_VARINT};

/// A protocol buffer's fields, as the fake reads the client's commands.
#[derive(Debug, Default, Clone)]
pub(crate) struct Fields(pub(crate) HashMap<u32, Vec<(u64, Vec<u8>)>>);

impl Fields {
    pub(crate) fn parse(b: &[u8]) -> Fields {
        let mut fs = Fields::default();
        let mut r = PbReader::new(b);
        while let Some(f) = r.field() {
            match r.wt {
                WIRE_VARINT => {
                    let v = r.uint();
                    fs.0.entry(f).or_default().push((v, Vec::new()));
                }
                WIRE_BYTES => {
                    let v = r.bytes().to_vec();
                    fs.0.entry(f).or_default().push((0, v));
                }
                _ => r.skip(),
            }
        }
        assert!(r.check().is_ok(), "a command that does not parse");
        fs
    }

    pub(crate) fn u(&self, f: u32) -> u64 {
        self.0.get(&f).and_then(|v| v.first()).map_or(0, |v| v.0)
    }

    pub(crate) fn s(&self, f: u32) -> String {
        self.0
            .get(&f)
            .and_then(|v| v.first())
            .map_or_else(String::new, |v| String::from_utf8_lossy(&v.1).into_owned())
    }

    pub(crate) fn b(&self, f: u32) -> Vec<u8> {
        self.0
            .get(&f)
            .and_then(|v| v.first())
            .map_or_else(Vec::new, |v| v.1.clone())
    }

    pub(crate) fn has(&self, f: u32) -> bool {
        self.0.get(&f).is_some_and(|v| !v.is_empty())
    }
}

pub(crate) const FAKE_LEDGER: i64 = 7;

/// A stored entry, as the producer sent it.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub(crate) meta: Vec<u8>,
    pub(crate) data: Vec<u8>,
    pub(crate) n: usize,
}

#[derive(Debug)]
struct Sub {
    topic: String,
    conn: usize,
    id: u64,
    permits: i64,
    next: usize,
    durable: bool,
    name: String,
}

pub(crate) type Hook = Arc<dyn Fn(&Arc<FConn>, u32, &Fields, &[u8]) -> bool + Send + Sync>;
pub(crate) type LookupHook = Arc<dyn Fn(&Arc<FConn>, &str, u64, &Fields) -> bool + Send + Sync>;

/// What the broker keeps.
#[derive(Default)]
pub(crate) struct BState {
    pub(crate) topics: HashMap<String, Vec<Entry>>,
    pub(crate) partitions: HashMap<String, u32>,
    /// By topic and producer name.
    pub(crate) last_seq: HashMap<String, i64>,
    /// Durable subscriptions' entries acknowledged, by topic and name.
    pub(crate) acked: HashMap<String, i64>,
    subs: Vec<Sub>,
    pub(crate) token: String,
    pub(crate) max_message: i32,
    /// When it returns true, has handled the command.
    pub(crate) hook: Option<Hook>,
    /// When set, answers a lookup.
    pub(crate) lookup: Option<LookupHook>,
    pub(crate) seen: HashMap<u32, usize>,
    pub(crate) acks: Vec<u64>,
    pub(crate) unexpected: Vec<u32>,
}

/// A connection of the fake.
pub(crate) struct FConn {
    pub(crate) id: usize,
    b: Arc<Shared>,
    out: Mutex<Vec<u8>>,
    sock: TcpStream,
    pub(crate) proxy_to: Mutex<String>,
    producers: Mutex<HashMap<u64, String>>,
}

pub(crate) struct Shared {
    pub(crate) st: Mutex<BState>,
    conns: Mutex<Vec<Arc<FConn>>>,
    stopped: AtomicBool,
    tls: Option<ServerConfig>,
    addr: Mutex<String>,
}

/// A fake broker.
pub(crate) struct FakeBroker {
    pub(crate) addr: String,
    pub(crate) sh: Arc<Shared>,
    accept: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for FakeBroker {
    fn drop(&mut self) {
        let Some(h) = self.accept.lock().unwrap().take() else {
            return;
        };
        self.sh.stopped.store(true, Ordering::Release);
        let _ = TcpStream::connect(&self.addr);
        let _ = h.join();
        self.close_conns();
    }
}

impl FakeBroker {
    pub(crate) fn new() -> FakeBroker {
        FakeBroker::start(None)
    }

    pub(crate) fn tls(cfg: ServerConfig) -> FakeBroker {
        FakeBroker::start(Some(cfg))
    }

    fn start(tls: Option<ServerConfig>) -> FakeBroker {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let sh = Arc::new(Shared {
            st: Mutex::new(BState::default()),
            conns: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
            tls,
            addr: Mutex::new(addr.clone()),
        });
        let s = Arc::clone(&sh);
        let accept = std::thread::spawn(move || {
            for c in ln.incoming() {
                if s.stopped.load(Ordering::Acquire) {
                    return;
                }
                let Ok(c) = c else { continue };
                let _ = c.set_nodelay(true);
                let mut conns = s.conns.lock().unwrap();
                let fc = Arc::new(FConn {
                    id: conns.len(),
                    b: Arc::clone(&s),
                    out: Mutex::new(Vec::new()),
                    sock: c.try_clone().unwrap(),
                    proxy_to: Mutex::new(String::new()),
                    producers: Mutex::new(HashMap::new()),
                });
                conns.push(Arc::clone(&fc));
                drop(conns);
                let s = Arc::clone(&s);
                std::thread::spawn(move || {
                    c.set_read_timeout(Some(Duration::from_millis(2))).unwrap();
                    match &s.tls {
                        Some(cfg) => fc.serve(akio::tls::stream::Stream::server(cfg, c)),
                        None => fc.serve(c),
                    }
                    let _ = fc.sock.shutdown(Shutdown::Both);
                });
            }
        });
        FakeBroker {
            addr,
            sh,
            accept: Mutex::new(Some(accept)),
        }
    }

    pub(crate) fn url(&self) -> String {
        format!("pulsar://{}", self.addr)
    }

    pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, BState> {
        self.sh.st.lock().unwrap()
    }

    pub(crate) fn set_hook(
        &self,
        h: impl Fn(&Arc<FConn>, u32, &Fields, &[u8]) -> bool + Send + Sync + 'static,
    ) {
        self.state().hook = Some(Arc::new(h));
    }

    pub(crate) fn clear_hook(&self) {
        self.state().hook = None;
    }

    pub(crate) fn set_lookup(
        &self,
        l: impl Fn(&Arc<FConn>, &str, u64, &Fields) -> bool + Send + Sync + 'static,
    ) {
        self.state().lookup = Some(Arc::new(l));
    }

    pub(crate) fn count(&self, typ: u32) -> usize {
        self.state().seen.get(&typ).copied().unwrap_or(0)
    }

    pub(crate) fn conns(&self) -> Vec<Arc<FConn>> {
        self.sh.conns.lock().unwrap().clone()
    }

    pub(crate) fn last_conn(&self) -> Arc<FConn> {
        self.conns().last().cloned().unwrap()
    }

    /// Drops every connection.
    pub(crate) fn close_conns(&self) {
        for c in self.conns() {
            c.close();
        }
    }

    pub(crate) fn entries(&self, topic: &str) -> usize {
        self.state().topics.get(topic).map_or(0, Vec::len)
    }
}

impl FConn {
    pub(crate) fn send(&self, f: &[u8]) {
        self.out.lock().unwrap().extend_from_slice(f);
    }

    pub(crate) fn cmd(&self, t: u32, inner: &Pb) {
        self.send(&frame(&base(t, inner)));
    }

    pub(crate) fn fail(&self, req: u64, code: i64, msg: &str) {
        self.cmd(T_ERROR, &Pb::new().uint(1, req).int(2, code).str(3, msg));
    }

    pub(crate) fn close(&self) {
        let _ = self.sock.shutdown(Shutdown::Both);
    }

    pub(crate) fn producer_topic(&self, id: u64) -> String {
        self.producers
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .unwrap_or_default()
    }

    fn serve(self: &Arc<Self>, mut s: impl Read + Write) {
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 64 << 10];
        loop {
            let out = std::mem::take(&mut *self.out.lock().unwrap());
            if !out.is_empty() && (s.write_all(&out).is_err() || s.flush().is_err()) {
                return;
            }
            match s.read(&mut chunk) {
                Ok(0) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => return,
            }
            loop {
                match parse_frame(&buf, 64 << 20) {
                    Ok(Some(((cmd, rest), took))) => {
                        buf.drain(..took);
                        self.command(&cmd, &rest);
                    }
                    Ok(None) => break,
                    Err(_) => return,
                }
            }
        }
    }

    fn command(self: &Arc<Self>, cmd: &[u8], rest: &[u8]) {
        let top = Fields::parse(cmd);
        let typ = top.u(1) as u32;
        let fs = if top.has(typ) {
            Fields::parse(&top.b(typ))
        } else {
            Fields::default()
        };
        let hook = {
            let mut st = self.b.st.lock().unwrap();
            *st.seen.entry(typ).or_default() += 1;
            st.hook.clone()
        };
        if let Some(h) = hook {
            if h(self, typ, &fs, rest) {
                return;
            }
        }
        self.handle(typ, &fs, rest);
    }

    pub(crate) fn handle(self: &Arc<Self>, typ: u32, fs: &Fields, rest: &[u8]) {
        let b = &self.b;
        match typ {
            T_CONNECT => {
                let (token, max) = {
                    let st = b.st.lock().unwrap();
                    (st.token.clone(), st.max_message)
                };
                if !token.is_empty() && (fs.s(5) != "token" || fs.s(3) != token) {
                    self.fail(0, 3, "bad token");
                    return;
                }
                *self.proxy_to.lock().unwrap() = fs.s(6);
                let mut p = Pb::new().str(1, "fake").int(2, PROTOCOL_VERSION);
                if max > 0 {
                    p = p.int(3, i64::from(max));
                }
                self.cmd(T_CONNECTED, &p);
            }
            T_PING => self.send(&frame(&pong_cmd())),
            T_PONG | T_AUTH_RESPONSE => {}
            T_PARTITIONED_METADATA => {
                let n =
                    b.st.lock()
                        .unwrap()
                        .partitions
                        .get(&fs.s(1))
                        .copied()
                        .unwrap_or(0);
                self.cmd(
                    T_PARTITIONED_METADATA_RESPONSE,
                    &Pb::new().uint(1, u64::from(n)).uint(2, fs.u(2)),
                );
            }
            T_LOOKUP => {
                let lookup = b.st.lock().unwrap().lookup.clone();
                if let Some(l) = lookup {
                    if l(self, &fs.s(1), fs.u(2), fs) {
                        return;
                    }
                }
                let addr = b.addr.lock().unwrap().clone();
                self.cmd(
                    T_LOOKUP_RESPONSE,
                    &Pb::new()
                        .str(1, &format!("pulsar://{addr}"))
                        .str(2, &format!("pulsar+ssl://{addr}"))
                        .uint(3, LOOKUP_CONNECT)
                        .uint(4, fs.u(2)),
                );
            }
            T_PRODUCER => {
                let mut name = fs.s(4);
                if name.is_empty() {
                    name = "fake-producer".to_owned();
                }
                let last = {
                    let st = b.st.lock().unwrap();
                    self.producers.lock().unwrap().insert(fs.u(2), fs.s(1));
                    st.last_seq
                        .get(&format!("{}|{name}", fs.s(1)))
                        .copied()
                        .unwrap_or(-1)
                };
                self.cmd(
                    T_PRODUCER_SUCCESS,
                    &Pb::new().uint(1, fs.u(3)).str(2, &name).int(3, last),
                );
            }
            T_SEND => {
                let (meta, data) = split_payload(rest).expect("send");
                let m = Metadata::decode(meta, false).unwrap();
                let topic = self.producer_topic(fs.u(1));
                let (seq, highest) = (fs.u(2), fs.u(6));
                let key = format!("{topic}|{}", m.producer_name);
                let mut st = b.st.lock().unwrap();
                if let Some(&last) = st.last_seq.get(&key) {
                    if seq as i64 <= last {
                        drop(st);
                        let id = MessageId {
                            ledger: -1,
                            entry: -1,
                            partition: -1,
                            batch_index: -1,
                            batch_size: 0,
                        };
                        self.cmd(
                            T_SEND_RECEIPT,
                            &Pb::new().uint(1, fs.u(1)).uint(2, seq).msg(3, &id.pb()),
                        );
                        return;
                    }
                }
                st.last_seq.insert(key, highest as i64);
                let entries = st.topics.entry(topic).or_default();
                entries.push(Entry {
                    meta: meta.to_vec(),
                    data: data.to_vec(),
                    n: usize::try_from(m.num_messages).unwrap_or(1),
                });
                let entry = entries.len() as i64 - 1;
                drop(st);
                self.cmd(
                    T_SEND_RECEIPT,
                    &Pb::new()
                        .uint(1, fs.u(1))
                        .uint(2, seq)
                        .msg(3, &MessageId::entry(FAKE_LEDGER, entry).pb()),
                );
                deliver(b);
            }
            T_SUBSCRIBE => {
                let mut s = Sub {
                    topic: fs.s(1),
                    conn: self.id,
                    id: fs.u(4),
                    permits: 0,
                    next: 0,
                    durable: fs.u(8) != 0,
                    name: fs.s(2),
                };
                let mut st = b.st.lock().unwrap();
                let n = st.topics.get(&s.topic).map_or(0, Vec::len);
                let key = format!("{}|{}", s.topic, s.name);
                if s.durable {
                    if let Some(&a) = st.acked.get(&key) {
                        s.next = (a + 1) as usize;
                    } else if fs.u(13) == 0 {
                        s.next = n;
                    }
                } else if fs.has(9) {
                    let id = MessageId::decode(&fs.b(9)).unwrap();
                    if id.ledger < 0 {
                    } else if id.ledger == LATEST_ID.ledger {
                        s.next = n;
                    } else if id.batch_index >= 0 {
                        s.next = id.entry as usize;
                    } else {
                        s.next = (id.entry + 1) as usize;
                    }
                }
                if s.durable {
                    st.acked.insert(key, s.next as i64 - 1);
                }
                st.subs.push(s);
                drop(st);
                self.cmd(T_SUCCESS, &Pb::new().uint(1, fs.u(5)));
            }
            T_FLOW => {
                {
                    let mut st = b.st.lock().unwrap();
                    for s in &mut st.subs {
                        if s.conn == self.id && s.id == fs.u(1) {
                            s.permits += fs.u(2) as i64;
                        }
                    }
                }
                deliver(b);
            }
            T_ACK => {
                let id = MessageId::decode(&fs.b(3)).unwrap();
                let mut st = b.st.lock().unwrap();
                st.acks.push(fs.u(1));
                let keys: Vec<String> = st
                    .subs
                    .iter()
                    .filter(|s| s.conn == self.id && s.id == fs.u(1) && s.durable)
                    .map(|s| format!("{}|{}", s.topic, s.name))
                    .collect();
                for k in keys {
                    st.acked.insert(k, id.entry);
                }
            }
            T_GET_LAST_MESSAGE_ID | T_CONSUMER_STATS => {
                let st = b.st.lock().unwrap();
                let cid = if typ == T_CONSUMER_STATS {
                    fs.u(4)
                } else {
                    fs.u(1)
                };
                let sub = st.subs.iter().find(|s| s.conn == self.id && s.id == cid);
                let topic = sub.map(|s| s.topic.clone()).unwrap_or_default();
                let next = sub.map_or(0, |s| s.next);
                let n = st.topics.get(&topic).map_or(0, Vec::len) as i64;
                drop(st);
                if typ == T_CONSUMER_STATS {
                    self.cmd(
                        T_CONSUMER_STATS_RESPONSE,
                        &Pb::new()
                            .uint(1, fs.u(1))
                            .uint(15, (n as u64).saturating_sub(next as u64)),
                    );
                } else {
                    self.cmd(
                        T_GET_LAST_MESSAGE_ID_RESPONSE,
                        &Pb::new()
                            .msg(1, &MessageId::entry(FAKE_LEDGER, n - 1).pb())
                            .uint(2, fs.u(2)),
                    );
                }
            }
            T_CLOSE_PRODUCER => self.cmd(T_SUCCESS, &Pb::new().uint(1, fs.u(2))),
            T_CLOSE_CONSUMER => {
                {
                    let mut st = b.st.lock().unwrap();
                    if let Some(i) = st
                        .subs
                        .iter()
                        .position(|s| s.conn == self.id && s.id == fs.u(1))
                    {
                        st.subs.remove(i);
                    }
                }
                self.cmd(T_SUCCESS, &Pb::new().uint(1, fs.u(2)));
            }
            t => b.st.lock().unwrap().unexpected.push(t),
        }
    }
}

/// Sends each subscription the entries its permits let it have.
fn deliver(b: &Arc<Shared>) {
    let conns = b.conns.lock().unwrap().clone();
    let mut st = b.st.lock().unwrap();
    let BState { subs, topics, .. } = &mut *st;
    for s in subs.iter_mut() {
        let entries = topics.get(&s.topic).map_or(&[][..], Vec::as_slice);
        while s.permits > 0 && s.next < entries.len() {
            let e = &entries[s.next];
            let id = MessageId::entry(FAKE_LEDGER, s.next as i64);
            let f = payload_frame(
                &base(T_MESSAGE, &Pb::new().uint(1, s.id).msg(2, &id.pb())),
                &e.meta,
                &e.data,
            );
            if let Some(c) = conns.get(s.conn) {
                c.send(&f);
            }
            s.permits -= e.n as i64;
            s.next += 1;
        }
    }
}

/// A self-signed certificate for 127.0.0.1, as PEM, and a server's configuration of it.
pub(crate) fn test_cert() -> (String, ServerConfig) {
    let (cert, key) = akio_x509::generate_simple_self_signed(["127.0.0.1"]).unwrap();
    let cert_pem = cert.to_pem();
    let key_pem = key.to_pkcs8_pem();
    let chain = Certificate::from_pem(cert_pem.as_bytes()).unwrap();
    let k = PrivateKey::from_pem(key_pem.as_bytes()).unwrap();
    (cert_pem, ServerConfig::builder(chain, k).build().unwrap())
}

/// Waits for `f`, five seconds at most.
pub(crate) fn eventually(what: &str, f: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("never: {what}");
}
