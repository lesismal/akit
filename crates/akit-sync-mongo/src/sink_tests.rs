//! fit's `sync/mongo/sink_test.go`, ported (I190), against a fake of its own (fit's
//! `sink_fake_test.go`): an in-process MongoDB that answers `hello` and `ping`, and applies
//! `update` (replacement upserts) and `delete` statements by `_id`, sent as `OP_MSG` document
//! sequences, to documents it keeps.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::field_reassign_with_default
)]

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use akit_config::sync::{MongoConn, MongoSink as Conf};
use akit_sync::{Ctx, Field, Op, Record, Registry, Sink, Value, WriteError};

use crate::doc;
use crate::sink::MongoSink;
use crate::wire::{A, Bson, D, HEADER_SIZE, Raw, append_msg, marshal, parse_msg};

type ActionFn = Box<dyn Fn(&str, &str) -> String + Send>;
type FailFn = Box<dyn Fn(&str, &str, Raw<'_>) -> i32 + Send>;

#[derive(Default)]
struct State {
    /// db.coll, then the `_id`'s type and bytes.
    docs: HashMap<String, BTreeMap<Vec<u8>, Vec<u8>>>,
    /// "update db.coll n" for each write command.
    cmds: Vec<String>,
    /// The write commands' bodies.
    bodies: Vec<Vec<u8>>,
    /// Asked about each write command: "" to run it, "close" to close the connection, "wce" to
    /// run it and answer with a writeConcernError, or a code to answer ok: 0 with.
    action: Option<ActionFn>,
    /// Asked about each statement: a code to fail it with, 0 to apply it.
    fail: Option<FailFn>,
}

struct SinkFake {
    addr: String,
    st: Arc<Mutex<State>>,
    stopped: Arc<AtomicBool>,
    conns: Arc<Mutex<Vec<TcpStream>>>,
    accept: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for SinkFake {
    fn drop(&mut self) {
        self.close();
    }
}

impl SinkFake {
    fn new() -> SinkFake {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let st = Arc::new(Mutex::new(State::default()));
        let stopped = Arc::new(AtomicBool::new(false));
        let conns = Arc::new(Mutex::new(Vec::new()));
        let (s, stop, cs) = (Arc::clone(&st), Arc::clone(&stopped), Arc::clone(&conns));
        let accept = std::thread::spawn(move || {
            for c in ln.incoming() {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                let Ok(c) = c else { continue };
                cs.lock().unwrap().push(c.try_clone().unwrap());
                let s = Arc::clone(&s);
                std::thread::spawn(move || serve(&s, c));
            }
        });
        SinkFake {
            addr,
            st,
            stopped,
            conns,
            accept: Mutex::new(Some(accept)),
        }
    }

    fn close(&self) {
        let Some(h) = self.accept.lock().unwrap().take() else {
            return;
        };
        self.stopped.store(true, Ordering::Release);
        let _ = TcpStream::connect(&self.addr);
        let _ = h.join();
        for c in self.conns.lock().unwrap().drain(..) {
            let _ = c.shutdown(Shutdown::Both);
        }
    }

    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.st.lock().unwrap());
    }

    fn commands(&self) -> Vec<String> {
        self.st.lock().unwrap().cmds.clone()
    }

    /// A collection's documents as text, sorted.
    fn dump(&self, ns: &str) -> Vec<String> {
        let st = self.st.lock().unwrap();
        let mut out: Vec<String> = st
            .docs
            .get(ns)
            .map(|m| m.values().map(|d| Raw(d).to_string()).collect())
            .unwrap_or_default();
        out.sort();
        out
    }
}

fn serve(st: &Mutex<State>, mut c: TcpStream) {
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
        let name = m.body.keys().unwrap()[0].clone();
        let mut ans = match name.as_str() {
            "hello" => doc! {"isWritablePrimary" => true, "maxWireVersion" => 21i32},
            "ping" => D::new(),
            "update" | "delete" => {
                let stmts: Vec<Raw<'_>> = m.seqs.iter().flat_map(|s| s.docs.clone()).collect();
                match write(st, &name, m.body, &stmts) {
                    Some(a) => a,
                    None => {
                        // The accept loop holds a clone: shut it, not only dropped.
                        let _ = c.shutdown(Shutdown::Both);
                        return;
                    }
                }
            }
            _ => {
                doc! {"ok" => 0.0, "code" => 59i32, "errmsg" => format!("no such command: {name}")}
            }
        };
        if !ans.0.iter().any(|e| e.key == "ok") {
            ans.push("ok", 1.0);
        }
        let r = marshal(&ans).unwrap();
        let mut out = Vec::new();
        append_msg(&mut out, 0, Raw(&r), &[]).unwrap();
        out[8..12].copy_from_slice(&id.to_le_bytes());
        if c.write_all(&out).and_then(|()| c.flush()).is_err() {
            return;
        }
    }
}

/// Runs an update or a delete; `None` closes the connection.
fn write(st: &Mutex<State>, name: &str, body: Raw<'_>, stmts: &[Raw<'_>]) -> Option<D> {
    let mut st = st.lock().unwrap();
    let coll = body.lookup(name)?.string_value()?.into_owned();
    let db = body.lookup("$db")?.string_value()?.into_owned();
    let ns = format!("{db}.{coll}");
    st.cmds.push(format!("{name} {ns} {}", stmts.len()));
    st.bodies.push(body.0.to_vec());
    let act = st.action.as_ref().map(|f| f(name, &ns)).unwrap_or_default();
    match act.as_str() {
        "close" => return None,
        "" | "wce" => {}
        code => {
            let code: i32 = code.parse().unwrap();
            return Some(
                doc! {"ok" => 0.0, "code" => code, "codeName" => "Fake", "errmsg" => "refused"},
            );
        }
    }
    let mut errs = A::new();
    for (i, s) in stmts.iter().enumerate() {
        if let Some(f) = &st.fail {
            let code = f(name, &ns, *s);
            if code != 0 {
                errs.push(Bson::Document(
                    doc! {"index" => i as i32, "code" => code, "errmsg" => "statement refused"},
                ));
                continue;
            }
        }
        let idv = s
            .lookup("q")
            .unwrap()
            .document()
            .unwrap()
            .lookup("_id")
            .unwrap();
        let mut id = vec![idv.typ];
        id.extend_from_slice(idv.data);
        let docs = st.docs.entry(ns.clone()).or_default();
        if name == "delete" {
            docs.remove(&id);
            continue;
        }
        let u = s.lookup("u").unwrap().document().unwrap();
        docs.insert(id, u.0.to_vec());
    }
    let mut ans = doc! {"n" => (stmts.len() - errs.len()) as i32};
    if !errs.is_empty() {
        ans.push("writeErrors", errs);
    }
    if act == "wce" {
        ans.push(
            "writeConcernError",
            doc! {"code" => 64i32, "errmsg" => "waiting for replication timed out"},
        );
    }
    Some(ans)
}

fn conf(f: &SinkFake) -> Conf {
    Conf {
        conn: MongoConn {
            hosts: vec![f.addr.clone()],
            timeout: Duration::from_secs(20),
            connect_timeout: Duration::from_secs(20),
            ..MongoConn::default()
        },
        ..Conf::default()
    }
}

fn sink(c: &Conf) -> MongoSink {
    MongoSink::new(&Registry::standard(), c).unwrap()
}

fn rec(ns: &str, op: Op, key: Value, after: Value) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = ns.to_owned();
    r.op = Some(op);
    r.key = key;
    if op == Op::Delete {
        r.before = after;
    } else {
        r.after = after;
    }
    Arc::new(r)
}

fn ddl(ns: &str) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = ns.to_owned();
    r.op = Some(Op::Ddl);
    Arc::new(r)
}

fn map(fs: &[(&str, Value)]) -> Value {
    Value::Map(fs.iter().map(|(k, v)| Field::new(*k, v.clone())).collect())
}

fn row(id: i64, v: &str) -> Value {
    map(&[("id", Value::Int(id)), ("v", Value::String(v.to_owned()))])
}

fn id_key(id: i64) -> Value {
    map(&[("id", Value::Int(id))])
}

fn wc_text(s: &MongoSink) -> String {
    let b = marshal(&s.wc_for_tests()).unwrap();
    Raw(&b).to_string()
}

#[test]
fn params() {
    let f = SinkFake::new();
    let mut c = conf(&f);
    c.write_concern = "majority".into();
    c.journal = true;
    c.write_timeout = Duration::from_secs(5);
    assert_eq!(
        wc_text(&sink(&c)),
        r#"{"w":"majority","j":true,"wtimeout":5000}"#
    );
    let mut c = conf(&f);
    c.write_concern = "2".into();
    c.max_request_bytes = 100;
    let s = sink(&c);
    assert_eq!(wc_text(&s), r#"{"w":2}"#);
    assert_eq!(s.max_bytes_for_tests(), 100);
    assert!(s.parallel_writes());
    assert_eq!(sink(&conf(&f)).max_bytes_for_tests(), 8 << 20);
    for (field, value, want) in [
        ("write_concern", "0", "unacknowledged"),
        ("write_concern", "-1", "unacknowledged"),
        ("database", "a.b", "database"),
        ("collection", "$x", "collection"),
    ] {
        let mut c = conf(&f);
        match field {
            "write_concern" => c.write_concern = value.into(),
            "database" => c.database = value.into(),
            _ => c.collection = value.into(),
        }
        let e = MongoSink::new(&Registry::standard(), &c).unwrap_err();
        assert!(e.contains(want), "{field} {value}: {e}");
    }
    let mut c = conf(&f);
    c.conn.hosts.clear();
    assert!(MongoSink::new(&Registry::standard(), &c).is_err());
}

#[test]
fn writes() {
    let f = SinkFake::new();
    let s = sink(&conf(&f));
    let ctx = Ctx::new();
    s.test(&ctx).unwrap();
    let oid = map(&[("$oid", Value::String("65a1b2c3d4e5f60718293a4b".into()))]);
    let batch = vec![
        rec("shop.orders", Op::Insert, id_key(1), row(1, "a")),
        rec("shop.orders", Op::Insert, id_key(2), row(2, "a")),
        rec("shop.orders", Op::Update, id_key(1), row(1, "b")),
        ddl("shop.orders"),
        rec("shop.orders", Op::Delete, id_key(2), row(2, "a")),
        rec("shop.orders", Op::Insert, id_key(3), row(3, "c")),
        rec(
            "shop.items",
            Op::Insert,
            map(&[("o", Value::Int(1)), ("n", Value::Int(2))]),
            row(9, "x"),
        ),
        rec(
            "shop.items",
            Op::Message,
            Value::String("k".into()),
            row(8, "y"),
        ),
        rec(
            "shop.items",
            Op::Insert,
            Value::Null,
            map(&[("_id", Value::Int(7)), ("v", Value::String("z".into()))]),
        ),
        rec(
            "shop.items",
            Op::Insert,
            oid.clone(),
            map(&[("v", Value::String("o".into()))]),
        ),
        rec(
            "shop.items",
            Op::Update,
            map(&[("_id", oid.clone())]),
            map(&[("_id", oid), ("v", Value::String("p".into()))]),
        ),
        rec(
            "shop.items",
            Op::Delete,
            Value::Null,
            map(&[("_id", Value::Int(7))]),
        ),
    ];
    s.write(&ctx, &batch).unwrap();
    assert_eq!(
        f.dump("shop.orders").join(" "),
        r#"{"_id":1,"id":1,"v":"b"} {"_id":3,"id":3,"v":"c"}"#
    );
    assert_eq!(
        f.dump("shop.items").join(" "),
        r#"{"_id":"k","id":8,"v":"y"} {"_id":{"$oid":"65a1b2c3d4e5f60718293a4b"},"v":"p"} {"_id":{"o":1,"n":2},"id":9,"v":"x"}"#
    );
    // One update and one delete a collection, each document's last record.
    assert_eq!(
        f.commands().join(","),
        "update shop.orders 2,delete shop.orders 1,update shop.items 3,delete shop.items 1"
    );
    // A replay converges.
    s.write(&ctx, &batch).unwrap();
    assert_eq!(f.dump("shop.orders").len() + f.dump("shop.items").len(), 5);
    s.write(&ctx, &[]).unwrap();
}

#[test]
fn targets() {
    let f = SinkFake::new();
    let ctx = Ctx::new();
    let mut c = conf(&f);
    c.database = "dst".into();
    sink(&c)
        .write(
            &ctx,
            &[
                rec("shop.orders", Op::Insert, id_key(1), row(1, "a")),
                rec("plain", Op::Insert, id_key(1), row(1, "a")),
            ],
        )
        .unwrap();
    let mut c = conf(&f);
    c.collection = "all".into();
    sink(&c)
        .write(
            &ctx,
            &[rec("shop.orders", Op::Insert, id_key(2), row(2, "a"))],
        )
        .unwrap();
    for ns in ["dst.orders", "dst.plain", "shop.all"] {
        assert_eq!(f.dump(ns).len(), 1, "{ns}: {:?}", f.dump(ns));
    }
    let e = sink(&conf(&f))
        .write(
            &ctx,
            &[
                rec("shop.orders", Op::Insert, id_key(3), row(3, "a")),
                rec("plain", Op::Insert, id_key(1), row(1, "a")),
            ],
        )
        .unwrap_err();
    assert_eq!(e.index, Some(1), "{e}");
    assert!(e.permanent && e.error.contains("names no database"), "{e}");
    assert_eq!(
        f.dump("shop.orders").len(),
        1,
        "the record before the bad one was not written"
    );
}

#[test]
fn bad_records() {
    let f = SinkFake::new();
    let mut s = sink(&conf(&f));
    s.max_doc_bytes = 200;
    let good = rec("d.c", Op::Insert, id_key(1), row(1, "a"));
    for (r, want) in [
        (rec("d.c", Op::Insert, Value::Null, row(1, "a")), "no key"),
        (rec("d.c", Op::Insert, map(&[]), row(1, "a")), "no fields"),
        (
            rec("d.c", Op::Insert, map(&[("id", Value::Null)]), row(1, "a")),
            "is null",
        ),
        (
            rec("d.c", Op::Insert, id_key(1), Value::String("x".into())),
            "not a map",
        ),
        (
            rec("d.c", Op::Insert, Value::Decimal("x".into()), row(1, "a")),
            "_id",
        ),
        (
            rec(
                "d.c",
                Op::Insert,
                id_key(1),
                map(&[(
                    "d",
                    Value::Decimal("1.00000000000000000000000000000000000001".into()),
                )]),
            ),
            "decimal",
        ),
        (
            rec("d.c", Op::Insert, id_key(1), row(1, &"x".repeat(300))),
            "more than",
        ),
        // Neither a key nor an _id in the row of a delete.
        (
            rec("d.c", Op::Delete, Value::Null, map(&[("v", Value::Int(1))])),
            "no key",
        ),
    ] {
        let e = s.write(&Ctx::new(), &[Arc::clone(&good), r]).unwrap_err();
        assert!(
            e.index == Some(1) && e.permanent && e.error.to_lowercase().contains(want),
            "{e}, want {want:?}"
        );
    }
    assert_eq!(f.dump("d.c").len(), 1);
}

/// The string `v` of an update statement's row.
fn row_v(st: Raw<'_>) -> Option<String> {
    let u = st.lookup("u")?.document()?;
    Some(u.lookup("v")?.string_value()?.into_owned())
}

#[test]
fn write_errors() {
    let f = SinkFake::new();
    let s = sink(&conf(&f));
    let ctx = Ctx::new();
    let failing = Arc::new(Mutex::new(HashMap::<String, i32>::new()));
    let fl = Arc::clone(&failing);
    f.set(|st| {
        st.fail = Some(Box::new(move |_, _, stmt| {
            row_v(stmt)
                .and_then(|v| fl.lock().unwrap().get(&v).copied())
                .unwrap_or(0)
        }));
    });
    // A document refused for good, its key once in the batch: named at once.
    failing.lock().unwrap().insert("bad".into(), 121);
    let batch = vec![
        rec("d.c", Op::Insert, id_key(1), row(1, "a")),
        rec("d.c", Op::Insert, id_key(2), row(2, "bad")),
        rec("d.c", Op::Insert, id_key(3), row(3, "c")),
    ];
    let e = s.write(&ctx, &batch).unwrap_err();
    assert!(e.index == Some(1) && e.permanent, "{e}");
    assert_eq!(f.commands().len(), 1);
    // Its key earlier in the batch too: runs find the record that fails.
    f.set(|st| st.cmds.clear());
    let batch = vec![
        rec("d.c", Op::Insert, id_key(1), row(1, "a")),
        rec("d.c", Op::Insert, id_key(2), row(2, "ok")),
        rec("d.c", Op::Insert, id_key(3), row(3, "c")),
        rec("d.c", Op::Update, id_key(2), row(2, "bad")),
        ddl("d.c"),
    ];
    let e = s.write(&ctx, &batch).unwrap_err();
    assert!(e.index == Some(3) && e.permanent, "{e}");
    assert_eq!(
        f.commands().join(","),
        "update d.c 3,update d.c 2,update d.c 1"
    );
    // A conflict may pass.
    failing.lock().unwrap().insert("bad".into(), 112);
    let e = s.write(&ctx, &batch[..4]).unwrap_err();
    assert!(e.index == Some(3) && !e.permanent, "{e}");
    // Written once it passes.
    failing.lock().unwrap().insert("bad".into(), 0);
    s.write(&ctx, &batch).unwrap();
    assert_eq!(
        f.dump("d.c").join(" "),
        r#"{"_id":1,"id":1,"v":"a"} {"_id":2,"id":2,"v":"bad"} {"_id":3,"id":3,"v":"c"}"#
    );
}

#[test]
fn command_errors() {
    let f = SinkFake::new();
    let mut c = conf(&f);
    c.write_concern = "majority".into();
    let s = sink(&c);
    let ctx = Ctx::new();
    let batch = vec![
        rec("d.a", Op::Insert, id_key(1), row(1, "a")),
        rec("d.a", Op::Insert, id_key(2), row(2, "a")),
        rec("d.b", Op::Insert, id_key(1), row(1, "a")),
        rec("d.a", Op::Update, id_key(1), row(1, "b")),
    ];
    for (action, index, permanent) in [
        ("13", 2, false),    // unauthorized on d.b: d.a written, d.b's record named
        ("73", 2, true),     // an invalid namespace
        ("wce", 2, false),   // the write concern
        ("close", 2, false), // the connection lost, twice
    ] {
        f.set(|st| {
            st.action = Some(Box::new(move |_, ns| {
                if ns == "d.b" {
                    action.to_owned()
                } else {
                    String::new()
                }
            }));
        });
        let e: WriteError = s.write(&ctx, &batch).unwrap_err();
        assert!(
            e.index == Some(index) && e.permanent == permanent,
            "{action}: {e}"
        );
    }
    // The first command failing names the first record of every document.
    f.set(|st| st.action = Some(Box::new(|_, _| "13".to_owned())));
    let e = s.write(&ctx, &batch).unwrap_err();
    assert_eq!(e.index, Some(0), "{e}");
    f.set(|st| st.action = None);
    s.write(&ctx, &batch).unwrap();
    let st = f.st.lock().unwrap();
    let body = st.bodies.last().unwrap();
    let wc = Raw(body)
        .lookup("writeConcern")
        .and_then(|v| v.document())
        .map(|d| d.to_string());
    assert_eq!(wc.as_deref(), Some(r#"{"w":"majority"}"#));
    let ordered = Raw(body).lookup("ordered").and_then(|v| v.bool());
    assert_eq!(ordered, Some(false));
}

#[test]
fn commands_cut() {
    let f = SinkFake::new();
    let mut c = conf(&f);
    c.max_request_bytes = 150;
    let mut s = sink(&c);
    s.max_ops = 3;
    let batch: Vec<_> = (0..10)
        .map(|i| rec("d.c", Op::Insert, id_key(i), row(i, "v")))
        .collect();
    s.write(&Ctx::new(), &batch).unwrap();
    let cmds = f.commands();
    assert!(cmds.len() >= 4, "{cmds:?}");
    assert_eq!(f.dump("d.c").len(), 10);
    for c in &cmds {
        let n: usize = c.rsplit(' ').next().unwrap().parse().unwrap();
        assert!(n <= 3, "{c}");
    }
}

#[test]
fn down() {
    let f = SinkFake::new();
    f.close();
    let mut c = conf(&f);
    c.conn.hosts.clear();
    c.conn.uri = format!("mongodb://{}/?serverSelectionTimeoutMS=500", f.addr);
    c.conn.connect_timeout = Duration::from_secs(1);
    c.conn.timeout = Duration::from_secs(1);
    let s = sink(&c);
    assert!(
        s.test(&Ctx::new()).is_err(),
        "a test of a server that is down passed"
    );
    let e = s
        .write(
            &Ctx::new(),
            &[rec("d.c", Op::Insert, id_key(1), row(1, "a"))],
        )
        .unwrap_err();
    assert!(e.index == Some(0) && !e.permanent, "{e}");
}

/// `generate`'s records, of every type, through a pipeline into the fake.
#[test]
fn pipeline() {
    let f = SinkFake::new();
    let dir = std::env::temp_dir().join(format!(
        "akit-sync-mongo-sink-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
        "source": {{"module": "generate", "params": {{"records": 300, "tx_size": 7}}}},
        "sinks": [{{"name": "m", "batch": {{"max_records": 50}},
          "sink": {{"module": "mongo", "params": {{"hosts": [{:?}]}}}}}}]}}]}}}}"#,
        dir.to_string_lossy(),
        f.addr
    );
    let cfg = akit_config::from_json(&src, None).unwrap().sync.unwrap();
    let registry = Registry::standard().sink_of("mongo", |s, reg| match s {
        akit_config::sync::SinkModule::Mongo(c) => {
            Ok(Arc::new(MongoSink::new(reg, c)?) as Arc<dyn Sink>)
        }
        other => Err(format!("{:?} is not the mongo sink", other.name())),
    });
    let opts = akit_sync::Options {
        registry,
        ..akit_sync::Options::default()
    };
    let st = akit_sync::run_pipeline(&cfg, "p", opts, &Ctx::new()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(st.state, "finished", "{st:?}");
    let n: usize = f.st.lock().unwrap().docs.values().map(BTreeMap::len).sum();
    assert!(n > 0, "nothing written");
}
