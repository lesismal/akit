//! Brokers in the test's process (fit's `fake_test.go`) that speak the APIs the client does, at
//! the versions it picks, each partition's batches kept in memory. A hook can answer any request
//! instead, drop it, or close the connection, which is how the tests make leaders move and
//! brokers fail. They listen on loopback TCP, each connection on a thread of its own, so the
//! client's real network (akio, through `akit-sync-net`) is what the tests run.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::type_complexity
)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akio_crypto::base64::STANDARD;
use akio_crypto::hash::{Hash, Sha256, Sha512};
use akio_crypto::kdf::pbkdf2_hmac;
use akio_crypto::mac::Hmac;

use super::batch::{AbortedTxn, BatchReader};
use super::conn::{
    API_API_VERSIONS, API_CREATE_TOPICS, API_DELETE_TOPICS, API_FETCH, API_LIST_OFFSETS,
    API_METADATA, API_PRODUCE, API_SASL_AUTHENTICATE, API_SASL_HANDSHAKE, api_range,
};
use super::encoding::{Decoder, Encoder};
use super::errors::Code;
use super::sasl::{SASL_PLAIN, SASL_SCRAM_SHA256, SASL_SCRAM_SHA512};

const APIS: [i16; 9] = [
    API_PRODUCE,
    API_FETCH,
    API_LIST_OFFSETS,
    API_METADATA,
    API_SASL_HANDSHAKE,
    API_API_VERSIONS,
    API_CREATE_TOPICS,
    API_DELETE_TOPICS,
    API_SASL_AUTHENTICATE,
];

/// What a hook makes of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Normal,
    /// Answer with the body the hook returns.
    Reply,
    /// Never answer.
    Drop,
    /// Close the connection.
    Close,
    /// Answer with the wrong correlation ID.
    BadCorr,
    /// A size and half a correlation ID, then close.
    CutHeader,
    /// A size, a correlation ID and half the body, then close.
    CutBody,
}

pub(crate) type Hook = Arc<dyn Fn(i32, i16, i16, &[u8]) -> (Action, Vec<u8>) + Send + Sync>;

pub(crate) struct Part {
    pub(crate) leader: i32,
    pub(crate) batches: Vec<Vec<u8>>,
    pub(crate) next: i64,
    pub(crate) aborted: Option<Vec<AbortedTxn>>,
    pub(crate) err: i16,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) topics: HashMap<String, Vec<Part>>,
    pub(crate) controller: i32,
    /// Overrides of the versions the brokers speak.
    pub(crate) versions: HashMap<i16, (i16, i16)>,
    /// SASL users; `None`: no SASL.
    pub(crate) users: Option<HashMap<String, String>>,
    /// A SASL session's lifetime (ms).
    pub(crate) lifetime: i64,
    pub(crate) hook: Option<Hook>,
    pub(crate) requests: HashMap<i16, usize>,
    /// Brokers that refuse connections, as stopped ones, by ID.
    pub(crate) down: Vec<i32>,
}

pub(crate) struct Broker {
    pub(crate) id: i32,
    pub(crate) port: u16,
}

#[derive(Clone)]
pub(crate) struct Cluster {
    pub(crate) st: Arc<Mutex<State>>,
    pub(crate) brokers: Arc<Vec<Broker>>,
}

fn be64(b: &[u8], at: usize) -> i64 {
    i64::from_be_bytes(b[at..at + 8].try_into().unwrap())
}

fn be32(b: &[u8], at: usize) -> i32 {
    i32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}

impl Cluster {
    pub(crate) fn new(n: usize) -> Cluster {
        let st = Arc::new(Mutex::new(State {
            controller: 1,
            ..State::default()
        }));
        let mut brokers = Vec::new();
        let mut listeners = Vec::new();
        for i in 0..n {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            brokers.push(Broker {
                id: i as i32 + 1,
                port: l.local_addr().unwrap().port(),
            });
            listeners.push(l);
        }
        let c = Cluster {
            st,
            brokers: Arc::new(brokers),
        };
        for (i, l) in listeners.into_iter().enumerate() {
            let c2 = c.clone();
            let id = i as i32 + 1;
            std::thread::spawn(move || {
                for s in l.incoming() {
                    let Ok(s) = s else { return };
                    if c2.st.lock().unwrap().down.contains(&id) {
                        drop(s);
                        continue;
                    }
                    let c3 = c2.clone();
                    std::thread::spawn(move || c3.conn(id, s));
                }
            });
        }
        c
    }

    pub(crate) fn addrs(&self) -> Vec<String> {
        self.brokers
            .iter()
            .map(|b| format!("127.0.0.1:{}", b.port))
            .collect()
    }

    /// A topic whose partitions' leaders go round the brokers.
    pub(crate) fn add_topic(&self, name: &str, partitions: usize) {
        let n = self.brokers.len();
        let mut st = self.st.lock().unwrap();
        for i in 0..partitions {
            st.topics.entry(name.to_owned()).or_default().push(Part {
                leader: (i % n) as i32 + 1,
                batches: Vec::new(),
                next: 0,
                aborted: None,
                err: 0,
            });
        }
    }

    pub(crate) fn set_hook(&self, h: Option<Hook>) {
        self.st.lock().unwrap().hook = h;
    }

    pub(crate) fn set_leader(&self, topic: &str, p: usize, leader: i32) {
        self.st.lock().unwrap().topics.get_mut(topic).unwrap()[p].leader = leader;
    }

    pub(crate) fn count(&self, api: i16) -> usize {
        self.st
            .lock()
            .unwrap()
            .requests
            .get(&api)
            .copied()
            .unwrap_or(0)
    }

    /// Stores a batch as it is, at the partition's next offset.
    pub(crate) fn append_raw(st: &mut State, topic: &str, p: usize, batch: &[u8]) -> i64 {
        let fp = &mut st.topics.get_mut(topic).unwrap()[p];
        let mut b = batch.to_vec();
        b[..8].copy_from_slice(&fp.next.to_be_bytes());
        let base = fp.next;
        fp.next += i64::from(be32(&b, 23)) + 1;
        fp.batches.push(b);
        base
    }

    fn conn(&self, id: i32, mut s: TcpStream) {
        let mut scram: Option<FakeScram> = None;
        loop {
            let mut size = [0u8; 4];
            if s.read_exact(&mut size).is_err() {
                return;
            }
            let mut req = vec![0u8; u32::from_be_bytes(size) as usize];
            if s.read_exact(&mut req).is_err() {
                return;
            }
            let mut d = Decoder::new(&req);
            let api = d.int16();
            let version = d.int16();
            let mut corr = d.int32();
            d.string();
            let body = req[d.off..].to_vec();
            let hook = {
                let mut st = self.st.lock().unwrap();
                *st.requests.entry(api).or_default() += 1;
                st.hook.clone()
            };
            let (action, mut resp) = match hook {
                Some(h) => h(id, api, version, &body),
                None => (Action::Normal, Vec::new()),
            };
            match action {
                Action::Drop => continue,
                Action::Close => return,
                Action::Normal => match self.handle(id, api, version, &body, &mut scram) {
                    Some(r) => resp = r,
                    None => continue,
                },
                _ => {}
            }
            let mut e = Encoder::default();
            e.int32(4 + resp.len() as i32);
            if action == Action::BadCorr {
                corr += 1;
            }
            e.int32(corr);
            e.b.extend_from_slice(&resp);
            match action {
                Action::CutHeader => {
                    let _ = s.write_all(&e.b[..6]);
                    return;
                }
                Action::CutBody => {
                    let _ = s.write_all(&e.b[..8 + resp.len() / 2]);
                    return;
                }
                _ => {}
            }
            if s.write_all(&e.b).is_err() {
                return;
            }
        }
    }

    fn handle(
        &self,
        id: i32,
        api: i16,
        v: i16,
        body: &[u8],
        scram: &mut Option<FakeScram>,
    ) -> Option<Vec<u8>> {
        let mut d = Decoder::new(body);
        let mut e = Encoder::default();
        match api {
            API_API_VERSIONS => {
                let st = self.st.lock().unwrap();
                e.int16(0);
                e.int32(APIS.len() as i32);
                for k in APIS {
                    let r = st.versions.get(&k).copied().unwrap_or_else(|| api_range(k));
                    e.int16(k);
                    e.int16(r.0);
                    e.int16(r.1);
                }
            }
            API_METADATA => {
                let mut names = Vec::new();
                let n = d.int32();
                let st = self.st.lock().unwrap();
                if n < 0 {
                    names.extend(st.topics.keys().cloned());
                } else {
                    for _ in 0..n {
                        names.push(d.string());
                    }
                }
                if v >= 3 {
                    e.int32(0);
                }
                e.int32(self.brokers.len() as i32);
                for b in self.brokers.iter() {
                    e.int32(b.id);
                    e.string("127.0.0.1");
                    e.int32(i32::from(b.port));
                    e.nullable_string(Some(&format!("r{}", b.id)));
                }
                if v >= 2 {
                    e.nullable_string(Some("fake"));
                }
                e.int32(st.controller);
                e.int32(names.len() as i32);
                for n in &names {
                    let parts = st.topics.get(n);
                    e.int16(if parts.is_some() {
                        0
                    } else {
                        Code::UNKNOWN_TOPIC_OR_PARTITION.0
                    });
                    e.string(n);
                    e.boolean(false);
                    let parts: &[Part] = parts.map_or(&[], Vec::as_slice);
                    e.int32(parts.len() as i32);
                    for (i, p) in parts.iter().enumerate().rev() {
                        e.int16(p.err);
                        e.int32(i as i32);
                        e.int32(p.leader);
                        if v >= 7 {
                            e.int32(1);
                        }
                        e.int32(self.brokers.len() as i32);
                        for b in self.brokers.iter() {
                            e.int32(b.id);
                        }
                        e.int32(1);
                        e.int32(p.leader);
                        if v >= 5 {
                            e.int32(0);
                        }
                    }
                    if v >= 8 {
                        e.int32(0);
                    }
                }
                if v >= 8 {
                    e.int32(0);
                }
            }
            API_PRODUCE => {
                d.nullable_string();
                let acks = d.int16();
                d.int32();
                let mut out: Vec<(String, Vec<(i32, i16, i64)>)> = Vec::new();
                for _ in 0..d.array_len() {
                    let name = d.string();
                    let mut ps = Vec::new();
                    for _ in 0..d.array_len() {
                        let p = d.int32();
                        let set = d.bytes().unwrap_or_default().to_vec();
                        let (code, base) = self.produce(id, &name, p, &set);
                        ps.push((p, code, base));
                    }
                    out.push((name, ps));
                }
                if acks == 0 {
                    return None;
                }
                e.int32(out.len() as i32);
                for (name, ps) in out {
                    e.string(&name);
                    e.int32(ps.len() as i32);
                    for (p, code, base) in ps {
                        e.int32(p);
                        e.int16(code);
                        e.int64(base);
                        e.int64(1_000);
                        if v >= 5 {
                            e.int64(0);
                        }
                        if v >= 8 {
                            e.int32(0);
                            e.nullable_string(None);
                        }
                    }
                }
                e.int32(0);
            }
            API_FETCH => {
                d.int32();
                let max_wait = Duration::from_millis(d.int32().max(0) as u64);
                d.int32();
                d.int32();
                d.int8();
                if v >= 7 {
                    d.int32();
                    d.int32();
                }
                let mut asked: Vec<(String, Vec<(i32, i64)>)> = Vec::new();
                for _ in 0..d.array_len() {
                    let t = d.string();
                    let mut ps = Vec::new();
                    for _ in 0..d.array_len() {
                        let p = d.int32();
                        if v >= 9 {
                            d.int32();
                        }
                        let off = d.int64();
                        if v >= 5 {
                            d.int64();
                        }
                        d.int32();
                        ps.push((p, off));
                    }
                    asked.push((t, ps));
                }
                // Wait for data, as a broker does, up to max_wait.
                let deadline = Instant::now() + max_wait;
                while Instant::now() < deadline {
                    let st = self.st.lock().unwrap();
                    let has = asked.iter().any(|(t, ps)| {
                        ps.iter().any(|(p, off)| match st.topics.get(t) {
                            Some(parts) => match parts.get(*p as usize) {
                                Some(part) => part.leader != id || *off != part.next,
                                None => true,
                            },
                            None => true,
                        })
                    });
                    drop(st);
                    if has {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                e.int32(0);
                if v >= 7 {
                    e.int16(0);
                    e.int32(0);
                }
                let st = self.st.lock().unwrap();
                e.int32(asked.len() as i32);
                for (t, ps) in &asked {
                    e.string(t);
                    e.int32(ps.len() as i32);
                    for &(p, off) in ps {
                        e.int32(p);
                        let parts = st.topics.get(t);
                        let part = parts.and_then(|ps| ps.get(p as usize));
                        let code = match part {
                            None => Code::UNKNOWN_TOPIC_OR_PARTITION.0,
                            Some(part) if part.leader != id => Code::NOT_LEADER_OR_FOLLOWER.0,
                            Some(part) if off > part.next || off < 0 => Code::OFFSET_OUT_OF_RANGE.0,
                            Some(_) => 0,
                        };
                        let part =
                            part.filter(|_| code == 0 || code == Code::OFFSET_OUT_OF_RANGE.0);
                        e.int16(code);
                        let hw = part.map_or(-1, |p| p.next);
                        e.int64(hw);
                        e.int64(hw);
                        if v >= 5 {
                            e.int64(0);
                        }
                        match part.and_then(|p| p.aborted.as_ref()) {
                            Some(a) => {
                                e.int32(a.len() as i32);
                                for x in a {
                                    e.int64(x.producer_id);
                                    e.int64(x.first_offset);
                                }
                            }
                            None => e.int32(-1),
                        }
                        if v >= 11 {
                            e.int32(-1);
                        }
                        let mut set = Vec::new();
                        if code == 0 {
                            for bt in &part.unwrap().batches {
                                let last = be64(bt, 0) + i64::from(be32(bt, 23));
                                if last >= off {
                                    set.extend_from_slice(bt);
                                }
                            }
                        }
                        e.bytes(Some(&set));
                    }
                }
            }
            API_LIST_OFFSETS => {
                d.int32();
                if v >= 2 {
                    d.int8();
                    e.int32(0);
                }
                let st = self.st.lock().unwrap();
                let n = d.array_len();
                e.int32(n as i32);
                for _ in 0..n {
                    let t = d.string();
                    e.string(&t);
                    let m = d.array_len();
                    e.int32(m as i32);
                    for _ in 0..m {
                        let p = d.int32();
                        if v >= 4 {
                            d.int32();
                        }
                        let ts = d.int64();
                        e.int32(p);
                        match st.topics.get(&t).and_then(|ps| ps.get(p as usize)) {
                            None => {
                                e.int16(Code::UNKNOWN_TOPIC_OR_PARTITION.0);
                                e.int64(-1);
                                e.int64(-1);
                            }
                            Some(part) if part.leader != id => {
                                e.int16(Code::NOT_LEADER_OR_FOLLOWER.0);
                                e.int64(-1);
                                e.int64(-1);
                            }
                            Some(part) => {
                                e.int16(0);
                                e.int64(ts);
                                e.int64(match ts {
                                    -2 => 0,
                                    -1 => part.next,
                                    _ => part.next / 2,
                                });
                            }
                        }
                        if v >= 4 {
                            e.int32(1);
                        }
                    }
                }
            }
            API_CREATE_TOPICS | API_DELETE_TOPICS => {
                let mut st = self.st.lock().unwrap();
                let not_controller =
                    st.controller != id && (st.controller as usize) <= self.brokers.len();
                e.int32(0);
                let n = d.array_len();
                e.int32(n as i32);
                for _ in 0..n {
                    let name = d.string();
                    let mut code = 0;
                    let mut msg = String::new();
                    if api == API_CREATE_TOPICS {
                        let np = d.int32();
                        d.int16();
                        d.array_len();
                        for _ in 0..d.array_len() {
                            d.string();
                            d.nullable_string();
                        }
                        if st.topics.contains_key(&name) {
                            code = Code::TOPIC_ALREADY_EXISTS.0;
                            msg = format!("Topic '{name}' already exists.");
                        } else if !not_controller {
                            let nb = self.brokers.len() as i32;
                            for i in 0..np.max(1) {
                                st.topics.entry(name.clone()).or_default().push(Part {
                                    leader: i % nb + 1,
                                    batches: Vec::new(),
                                    next: 0,
                                    aborted: None,
                                    err: 0,
                                });
                            }
                        }
                    } else if !st.topics.contains_key(&name) {
                        code = Code::UNKNOWN_TOPIC_OR_PARTITION.0;
                    } else if !not_controller {
                        st.topics.remove(&name);
                    }
                    if not_controller {
                        code = Code::NOT_CONTROLLER.0;
                    }
                    e.string(&name);
                    e.int16(code);
                    if api == API_CREATE_TOPICS {
                        e.nullable_string((!msg.is_empty()).then_some(msg.as_str()));
                    }
                }
            }
            API_SASL_HANDSHAKE => {
                let mech = d.string();
                let st = self.st.lock().unwrap();
                let ok = st.users.is_some()
                    && [SASL_PLAIN, SASL_SCRAM_SHA256, SASL_SCRAM_SHA512].contains(&mech.as_str());
                e.int16(if ok {
                    0
                } else {
                    Code::UNSUPPORTED_SASL_MECHANISM.0
                });
                e.int32(3);
                e.string(SASL_PLAIN);
                e.string(SASL_SCRAM_SHA256);
                e.string(SASL_SCRAM_SHA512);
                if ok {
                    *scram = Some(FakeScram {
                        mech,
                        ..FakeScram::default()
                    });
                }
            }
            API_SASL_AUTHENTICATE => {
                let msg = d.bytes().unwrap_or_default().to_vec();
                let (users, lifetime) = {
                    let st = self.st.lock().unwrap();
                    (st.users.clone().unwrap_or_default(), st.lifetime)
                };
                match scram.as_mut().map(|s| s.step(&users, &msg)) {
                    Some(Ok(out)) => {
                        e.int16(0);
                        e.nullable_string(None);
                        e.bytes(Some(&out));
                    }
                    Some(Err(err)) => {
                        e.int16(Code::SASL_AUTHENTICATION_FAILED.0);
                        e.nullable_string(Some(&err));
                        e.bytes(None);
                    }
                    None => {
                        e.int16(Code::ILLEGAL_SASL_STATE.0);
                        e.nullable_string(None);
                        e.bytes(None);
                    }
                }
                e.int64(lifetime);
            }
            _ => panic!("fake broker: API {api}"),
        }
        Some(e.b)
    }

    /// Checks a record set and keeps its batches.
    fn produce(&self, id: i32, topic: &str, p: i32, set: &[u8]) -> (i16, i64) {
        let mut st = self.st.lock().unwrap();
        match st.topics.get(topic).and_then(|ps| ps.get(p as usize)) {
            None => return (Code::UNKNOWN_TOPIC_OR_PARTITION.0, -1),
            Some(part) if part.leader != id => return (Code::NOT_LEADER_OR_FOLLOWER.0, -1),
            Some(_) => {}
        }
        let mut br = BatchReader {
            max_batch_bytes: 1 << 26,
            ..BatchReader::default()
        };
        if br.read(set, 0, &mut Vec::new()).is_err() {
            return (Code::CORRUPT_MESSAGE.0, -1);
        }
        (0, Cluster::append_raw(&mut st, topic, p as usize, set))
    }
}

/// The server's side of PLAIN and SCRAM.
#[derive(Default)]
struct FakeScram {
    mech: String,
    user: String,
    first: String,
    nonce: String,
    server_first: String,
}

fn hmac<H: Hash>(k: &[u8], m: &[u8]) -> Vec<u8> {
    Hmac::<H>::new(k).chain(m).finalize().as_ref().to_vec()
}

fn attr(msg: &str, k: char) -> String {
    msg.split(',')
        .find_map(|kv| kv.strip_prefix(&format!("{k}=")).map(str::to_owned))
        .unwrap_or_default()
}

impl FakeScram {
    fn step(&mut self, users: &HashMap<String, String>, msg: &[u8]) -> Result<Vec<u8>, String> {
        let msg = String::from_utf8_lossy(msg).into_owned();
        if self.mech == SASL_PLAIN {
            let f: Vec<&str> = msg.split('\0').collect();
            if f.len() != 3 || users.get(f[1]).map(String::as_str) != Some(f[2]) || f[2].is_empty()
            {
                return Err("Authentication failed: Invalid username or password".to_owned());
            }
            return Ok(Vec::new());
        }
        if self.mech == SASL_SCRAM_SHA512 {
            self.step_h::<Sha512>(users, &msg)
        } else {
            self.step_h::<Sha256>(users, &msg)
        }
    }

    fn step_h<H: Hash>(
        &mut self,
        users: &HashMap<String, String>,
        msg: &str,
    ) -> Result<Vec<u8>, String> {
        let salt = b"fake salt";
        if self.first.is_empty() {
            self.first = msg.trim_start_matches("n,,").to_owned();
            self.user = attr(&self.first, 'n')
                .replace("=2C", ",")
                .replace("=3D", "=");
            self.nonce = format!("{}fakeserver", attr(&self.first, 'r'));
            self.server_first = format!("r={},s={},i=4096", self.nonce, STANDARD.encode(salt));
            return Ok(self.server_first.clone().into_bytes());
        }
        let fin = format!("c=biws,r={}", self.nonce);
        let pw = users.get(&self.user);
        let mut salted = vec![0u8; H::OUTPUT_LEN];
        pbkdf2_hmac::<H>(
            pw.map_or("", String::as_str).as_bytes(),
            salt,
            4096,
            &mut salted,
        );
        let auth = format!("{},{},{fin}", self.first, self.server_first);
        let client_key = hmac::<H>(&salted, b"Client Key");
        let stored = H::digest(&client_key);
        let mut want = hmac::<H>(stored.as_ref(), auth.as_bytes());
        for (w, k) in want.iter_mut().zip(&client_key) {
            *w ^= k;
        }
        let proof = STANDARD.decode(attr(msg, 'p')).unwrap_or_default();
        if pw.is_none() || proof != want {
            return Err(format!(
                "Authentication failed during authentication due to invalid credentials with SASL mechanism {}",
                self.mech
            ));
        }
        Ok(format!(
            "v={}",
            STANDARD.encode(hmac::<H>(
                &hmac::<H>(&salted, b"Server Key"),
                auth.as_bytes()
            ))
        )
        .into_bytes())
    }
}
