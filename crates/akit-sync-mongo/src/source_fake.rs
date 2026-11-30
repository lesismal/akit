//! fit's `source_fake_test.go`: an in-process MongoDB for the source's tests, on `std` threads.
//! It speaks `OP_MSG`, keeps collections of documents and a log of change events, and answers
//! `hello`, `ping`, `find`, `aggregate` (a change stream, or a `$sample`), `getMore`,
//! `killCursors`, `count`, `listDatabases` and `listCollections` from them. Its override, when
//! it answers a command, answers in its place.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use akit_sync::Value;

use crate::doc;
use crate::wire::{
    A, Bson, D, E, HEADER_SIZE, Raw, RawValue, TYPE_DOCUMENT, Timestamp, append_msg, marshal,
    parse_msg,
};

/// What the fake, or its override, answers.
pub(crate) enum Ans {
    /// A document, `ok: 1` added when it has no `ok`.
    Doc(D),
    /// The connection is closed.
    Close,
}

/// Answers some commands in the fake's place: `None` leaves a command to the fake.
pub(crate) type Override = Arc<dyn Fn(&str, Raw<'_>) -> Option<Ans> + Send + Sync>;

/// What a cursor of the fake reads.
enum Kind {
    /// These documents.
    Slice(VecDeque<Bson>),
    /// The change events, from this one.
    Stream(usize),
}

struct Cur {
    ns: String,
    kind: Kind,
}

/// The fake's state, changed by [`SrcFake::set`].
pub(crate) struct State {
    pub(crate) hello: D,
    /// The collections' documents, by `db.collection`, in `_id` order.
    pub(crate) colls: BTreeMap<String, Vec<D>>,
    events: Vec<D>,
    curs: HashMap<i64, Cur>,
    next_id: i64,
    cmds: Vec<Vec<u8>>,
    pub(crate) over: Option<Override>,
}

struct Shared {
    st: Mutex<State>,
    /// Serializes the override's calls, from several connections.
    omu: Mutex<()>,
    conns: Mutex<Vec<TcpStream>>,
    stopped: AtomicBool,
}

/// The fake.
pub(crate) struct SrcFake {
    pub(crate) addr: String,
    shared: Arc<Shared>,
    accept: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for SrcFake {
    fn drop(&mut self) {
        self.close();
    }
}

/// A command's failure.
pub(crate) fn src_err(code: i32, msg: &str) -> Ans {
    Ans::Doc(doc! {"ok" => 0.0, "code" => code, "errmsg" => msg})
}

fn field<'a>(d: Raw<'a>, k: &str) -> Option<RawValue<'a>> {
    d.lookup(k)
}

fn text(v: Option<RawValue<'_>>) -> String {
    v.and_then(RawValue::string_value)
        .map(std::borrow::Cow::into_owned)
        .unwrap_or_default()
}

fn int(v: Option<RawValue<'_>>) -> i64 {
    v.and_then(RawValue::int).unwrap_or(0)
}

impl SrcFake {
    pub(crate) fn new() -> SrcFake {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let shared = Arc::new(Shared {
            st: Mutex::new(State {
                hello: doc! {"isWritablePrimary" => true, "maxWireVersion" => 21i32, "setName" => "rs0"},
                colls: BTreeMap::new(),
                events: Vec::new(),
                curs: HashMap::new(),
                next_id: 0,
                cmds: Vec::new(),
                over: None,
            }),
            omu: Mutex::new(()),
            conns: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
        });
        let s = Arc::clone(&shared);
        let accept = std::thread::spawn(move || {
            for c in ln.incoming() {
                if s.stopped.load(Ordering::Acquire) {
                    return;
                }
                let Ok(c) = c else { continue };
                let _ = c.set_nodelay(true);
                s.conns.lock().unwrap().push(c.try_clone().unwrap());
                let s = Arc::clone(&s);
                std::thread::spawn(move || {
                    let sock = c.try_clone().unwrap();
                    serve(&s, c);
                    let _ = sock.shutdown(Shutdown::Both);
                });
            }
        });
        SrcFake {
            addr,
            shared,
            accept: Mutex::new(Some(accept)),
        }
    }

    /// Changes the state.
    pub(crate) fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.shared.st.lock().unwrap());
    }

    /// Sets the override.
    pub(crate) fn over(&self, f: impl Fn(&str, Raw<'_>) -> Option<Ans> + Send + Sync + 'static) {
        self.set(|s| s.over = Some(Arc::new(f)));
    }

    /// Adds change events to the log, each with its token, `{_data: "<n>"}`.
    pub(crate) fn emit(&self, evs: Vec<D>) {
        let mut st = self.shared.st.lock().unwrap();
        for ev in evs {
            let tok = doc! {"_data" => format!("{:08}", st.events.len() + 1)};
            let mut d = doc! {"_id" => tok};
            d.0.extend(ev.0);
            st.events.push(d);
        }
    }

    /// The commands sent, but the connections' handshakes.
    pub(crate) fn commands(&self) -> Vec<Vec<u8>> {
        self.shared.st.lock().unwrap().cmds.clone()
    }

    /// Stops listening and cuts every connection.
    pub(crate) fn close(&self) {
        let Some(h) = self.accept.lock().unwrap().take() else {
            return;
        };
        self.shared.stopped.store(true, Ordering::Release);
        let _ = TcpStream::connect(&self.addr);
        let _ = h.join();
        for c in self.shared.conns.lock().unwrap().drain(..) {
            let _ = c.shutdown(Shutdown::Both);
        }
    }
}

/// Serves one connection until it closes.
fn serve(s: &Shared, mut c: TcpStream) {
    loop {
        let mut hdr = [0u8; HEADER_SIZE];
        if c.read_exact(&mut hdr).is_err() {
            return;
        }
        let n = u32::from_le_bytes(hdr[..4].try_into().unwrap()) as usize;
        if !(HEADER_SIZE..=64 << 20).contains(&n) {
            return;
        }
        let mut msg = vec![0u8; n];
        msg[..HEADER_SIZE].copy_from_slice(&hdr);
        if c.read_exact(&mut msg[HEADER_SIZE..]).is_err() {
            return;
        }
        let id = i32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let m = parse_msg(&msg).unwrap();
        let d = match answer(s, m.body) {
            Ans::Close => return,
            Ans::Doc(mut d) => {
                if !d.0.iter().any(|e| e.key == "ok") {
                    d.push("ok", 1.0);
                }
                d
            }
        };
        let r = marshal(&d).unwrap();
        let mut out = Vec::new();
        append_msg(&mut out, 0, Raw(&r), &[]).unwrap();
        out[8..12].copy_from_slice(&id.to_le_bytes());
        if c.write_all(&out).and_then(|()| c.flush()).is_err() {
            return;
        }
    }
}

fn answer(s: &Shared, cmd: Raw<'_>) -> Ans {
    let name = cmd.keys().unwrap()[0].clone();
    let over = {
        let mut st = s.st.lock().unwrap();
        if name == "hello" && cmd.lookup("helloOk").is_some() {
            return Ans::Doc(st.hello.clone()); // a connection's handshake
        }
        st.cmds.push(cmd.0.to_vec());
        st.over.clone()
    };
    if let Some(over) = over {
        let _g = s.omu.lock().unwrap();
        if let Some(a) = over(&name, cmd) {
            return a;
        }
    }
    let mut st = s.st.lock().unwrap();
    let db = text(field(cmd, "$db"));
    match name.as_str() {
        "ping" => Ans::Doc(doc! {"operationTime" => Timestamp { t: 5, i: 7 }}),
        "hello" => Ans::Doc(st.hello.clone()),
        "getMore" => {
            let id = int(field(cmd, "getMore"));
            let n = int(field(cmd, "batchSize"));
            st.batch(id, n, "nextBatch")
        }
        "killCursors" => {
            for v in field(cmd, "cursors")
                .and_then(RawValue::array)
                .unwrap_or_default()
            {
                st.curs.remove(&v.int().unwrap_or(0));
            }
            Ans::Doc(D::new())
        }
        "count" => {
            let coll = text(field(cmd, "count"));
            let n = st.colls.get(&format!("{db}.{coll}")).map_or(0, Vec::len);
            Ans::Doc(doc! {"n" => n as i64})
        }
        "listDatabases" => {
            let mut dbs: Vec<String> = vec!["admin".into()];
            for ns in st.colls.keys() {
                let d = ns.split_once('.').map_or(ns.as_str(), |(d, _)| d);
                if !dbs.iter().any(|x| x == d) {
                    dbs.push(d.to_owned());
                }
            }
            let a: Vec<D> = dbs.into_iter().map(|d| doc! {"name" => d}).collect();
            Ans::Doc(doc! {"databases" => a})
        }
        "listCollections" => {
            let mut names: VecDeque<Bson> = st
                .colls
                .keys()
                .filter_map(|ns| ns.split_once('.'))
                .filter(|(d, _)| *d == db)
                .map(|(_, c)| Bson::Document(doc! {"name" => c, "type" => "collection"}))
                .collect();
            names.push_back(Bson::Document(
                doc! {"name" => "system.views", "type" => "collection"},
            ));
            st.open(&format!("{db}.$cmd.listCollections"), Kind::Slice(names), 0)
        }
        "find" => {
            let coll = text(field(cmd, "find"));
            let lo = bound(field(cmd, "min"));
            let hi = bound(field(cmd, "max"));
            let docs: VecDeque<Bson> = st
                .colls
                .get(&format!("{db}.{coll}"))
                .into_iter()
                .flatten()
                .filter(|d| {
                    let id = id_of(d);
                    lo.as_ref().is_none_or(|l| compare(&id, l) >= 0)
                        && hi.as_ref().is_none_or(|h| compare(&id, h) < 0)
                })
                .map(|d| Bson::Document(d.clone()))
                .collect();
            let n = int(field(cmd, "batchSize"));
            st.open(&format!("{db}.{coll}"), Kind::Slice(docs), n)
        }
        "aggregate" => {
            let coll = text(field(cmd, "aggregate"));
            let stage = field(cmd, "pipeline").and_then(RawValue::array).unwrap()[0]
                .document()
                .unwrap();
            if let Some(sv) = stage.lookup("$sample") {
                let size = int(sv.document().and_then(|d| d.lookup("size"))) as usize;
                let ids: Vec<Bson> = st
                    .colls
                    .get(&format!("{db}.{coll}"))
                    .into_iter()
                    .flatten()
                    .map(|d| Bson::Document(doc! {"_id" => d.0[0].value.clone()}))
                    .collect();
                let sample: VecDeque<Bson> = if size < ids.len() {
                    (0..size)
                        .map(|i| ids[i * ids.len() / size].clone())
                        .collect()
                } else {
                    ids.into_iter().collect()
                };
                return st.open(&format!("{db}.{coll}"), Kind::Slice(sample), 0);
            }
            let cs = stage
                .lookup("$changeStream")
                .and_then(RawValue::document)
                .unwrap();
            let mut at = st.events.len();
            if let Some(tok) = cs.lookup("resumeAfter") {
                let s = text(tok.document().and_then(|d| d.lookup("_data")));
                match s.parse::<usize>() {
                    Ok(n) => at = n,
                    Err(_) => return src_err(286, "resume point may no longer be in the oplog"),
                }
            }
            let n = int(field(cmd, "cursor")
                .and_then(RawValue::document)
                .and_then(|c| c.lookup("batchSize")));
            st.open(&format!("{db}.{coll}"), Kind::Stream(at), n)
        }
        _ => src_err(59, &format!("no such command: {name}")),
    }
}

impl State {
    /// Makes a cursor and answers its first batch of `n` (0: all).
    fn open(&mut self, ns: &str, kind: Kind, n: i64) -> Ans {
        self.next_id += 1;
        let id = self.next_id;
        self.curs.insert(
            id,
            Cur {
                ns: ns.to_owned(),
                kind,
            },
        );
        self.batch(id, n, "firstBatch")
    }

    fn batch(&mut self, id: i64, n: i64, name: &str) -> Ans {
        let events = &self.events;
        let Some(cur) = self.curs.get_mut(&id) else {
            return src_err(43, "cursor not found");
        };
        let (docs, pbrt, more): (A, Option<D>, bool) = match &mut cur.kind {
            Kind::Slice(docs) => {
                let k = if n <= 0 || n as usize > docs.len() {
                    docs.len()
                } else {
                    n as usize
                };
                let out = docs.drain(..k).collect();
                (out, None, !docs.is_empty())
            }
            Kind::Stream(at) => {
                let mut out = A::new();
                while *at < events.len() && (n <= 0 || (out.len() as i64) < n) {
                    out.push(Bson::Document(events[*at].clone()));
                    *at += 1;
                }
                (out, Some(doc! {"_data" => format!("{:08}", *at)}), true)
            }
        };
        let ns = cur.ns.clone();
        let mut cid = id;
        if !more {
            self.curs.remove(&id);
            cid = 0;
        }
        let mut c = doc! {"id" => cid, "ns" => ns, name => docs};
        if let Some(p) = pbrt {
            c.0.push(E::new("postBatchResumeToken", p));
        }
        Ans::Doc(doc! {"cursor" => c})
    }
}

/// A find's `min` or `max`, `{_id: v}`.
fn bound(v: Option<RawValue<'_>>) -> Option<Value> {
    let v = v?;
    if v.typ != TYPE_DOCUMENT {
        return None;
    }
    v.document()?.lookup("_id")?.value().ok()
}

/// A document's `_id`, its first field, as a value.
fn id_of(d: &D) -> Value {
    let r = marshal(&doc! {"_id" => d.0[0].value.clone()}).unwrap();
    Raw(&r).lookup("_id").unwrap().value().unwrap()
}

/// Orders ints before strings, as BSON orders numbers and strings.
fn compare(a: &Value, b: &Value) -> i32 {
    let rank = |v: &Value| i32::from(matches!(v, Value::String(_)));
    let (ra, rb) = (rank(a), rank(b));
    if ra != rb {
        return ra - rb;
    }
    let o = match (a, b) {
        (Value::String(x), Value::String(y)) => x.cmp(y),
        _ => a.as_int().cmp(&b.as_int()),
    };
    o as i32
}
