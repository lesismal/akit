//! fit's `sync/mongo/source_test.go`, ported (I189): the params, a snapshot then the stream, a
//! restart from positions, the stream's targets, a stream's and a snapshot's errors, a job's
//! chunks and the deployment's test, against [`SrcFake`](super::fake::SrcFake).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use akit_config::sync::{DEFAULT_MONGO_TIMEOUT, MongoConn};
use akit_sync::{Chunk, Chunker, Ctx, Record, Registry, Run, Source, Stopped, Time, Value};

use super::fake::{Ans, SrcFake, src_err};
use super::*;
use crate::doc;
use crate::wire::{Binary, Bson, D, Timestamp};

/// A context cancelled after a minute: a hang guard. It is not cancelled when the run
/// returns: a connection a context hooked stays stopped once it is, and the source's client is
/// shared by the runs of a test (see the report on `akit-sync-net`'s `Stream::hook`).
struct Guard(Ctx);

fn guard() -> Guard {
    let ctx = Ctx::new();
    let c = ctx.clone();
    std::thread::spawn(move || {
        if !c.wait(Duration::from_secs(60)) {
            c.cancel();
        }
    });
    Guard(ctx)
}

/// A context cancelled from another thread after `d`.
fn cancelled_after(d: Duration) -> Ctx {
    let ctx = Ctx::new();
    let c = ctx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(d);
        c.cancel();
    });
    ctx
}

fn params(uri: &str) -> Conf {
    Conf {
        conn: MongoConn {
            uri: uri.to_owned(),
            ..MongoConn::default()
        },
        ..Conf::default()
    }
}

/// The source for the fake `f`, its params changed by `edit`.
fn src_of(f: &SrcFake, edit: impl FnOnce(&mut Conf)) -> MongoSource {
    let mut p = params(&format!(
        "mongodb://{}/?serverSelectionTimeoutMS=2000",
        f.addr
    ));
    p.max_await = Duration::from_millis(20);
    edit(&mut p);
    let mut s = MongoSource::new(&Registry::standard(), &p).unwrap();
    s.retry_backoff = Duration::from_millis(1);
    s
}

fn db(name: &str, colls: &[&str]) -> impl FnOnce(&mut Conf) {
    let (name, colls) = (
        name.to_owned(),
        colls.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>(),
    );
    move |p| {
        p.database = name;
        p.collections = colls;
    }
}

/// Runs `s` from `from` until it returns, keeping its records.
fn collect(s: &MongoSource, from: Option<&str>, once: bool) -> (Vec<Record>, Result<(), String>) {
    let g = guard();
    let recs = Mutex::new(Vec::new());
    let emit = |r: Record| {
        recs.lock().unwrap().push(r);
        Ok(())
    };
    let run = Run::new(from.map(str::to_owned), once, "p", &emit);
    let r = s.run(&g.0, &run);
    (recs.into_inner().unwrap(), r)
}

/// Runs `s` with `emit`.
fn run_with(
    s: &MongoSource,
    ctx: &Ctx,
    from: Option<&str>,
    once: bool,
    emit: &(dyn Fn(Record) -> Result<(), Stopped> + Sync),
) -> Result<(), String> {
    let run = Run::new(from.map(str::to_owned), once, "p", emit);
    s.run(ctx, &run)
}

fn id_text(r: &Record) -> String {
    let id = r.key.get("_id").cloned().unwrap_or_default();
    let mut b = String::new();
    akit_sync::append_plain(&mut b, &id).unwrap();
    b
}

fn summary(recs: &[Record]) -> String {
    recs.iter()
        .map(|r| {
            let mut s = format!(
                "{} {}/{}",
                r.op.map_or("", Op::name),
                r.namespace,
                id_text(r)
            );
            if !r.tx.id.is_empty() {
                s += &format!(" tx first={} last={}", r.tx.first, r.tx.last);
            }
            s
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn cmd_name(c: &[u8]) -> String {
    Raw(c).keys().unwrap()[0].clone()
}

fn cmds_named(f: &SrcFake, name: &str) -> Vec<String> {
    f.commands()
        .iter()
        .filter(|c| cmd_name(c) == name)
        .map(|c| Raw(c).to_string())
        .collect()
}

fn wall() -> Time {
    Time::utc(1_794_132_000, 0)
}

/// A change event of `d.<coll>`, with its document (null when `None`, but for a delete) and
/// `extra` fields.
fn ev(op: &str, coll: &str, id: impl Into<Bson>, full: Option<D>, extra: D) -> D {
    let mut d = doc! {"operationType" => op, "ns" => doc! {"db" => "d", "coll" => coll},
    "documentKey" => doc! {"_id" => id}};
    match full {
        Some(f) => d.push("fullDocument", f),
        None if op != "delete" => d.push("fullDocument", ()),
        None => {}
    }
    d.0.extend(extra.0);
    d
}

fn ins(coll: &str, id: i32) -> D {
    ev("insert", coll, id, Some(doc! {"_id" => id}), D::new())
}

fn seed(f: &SrcFake) {
    f.set(|s| {
        s.colls.insert(
            "d.a".into(),
            vec![
                doc! {"_id" => 1i32, "v" => "a1"},
                doc! {"_id" => 2i32, "v" => "a2"},
                doc! {"_id" => "x", "v" => "ax"},
            ],
        );
        s.colls
            .insert("d.b".into(), vec![doc! {"_id" => 1i32, "v" => "b1"}]);
        s.colls.insert("e.c".into(), vec![doc! {"_id" => 1i32}]);
    });
}

#[test]
fn source_new() {
    let base = || params("mongodb://h");
    for (edit, want) in [
        (
            Box::new(|p: &mut Conf| p.conn.uri = "mongodb://u:p@h".into())
                as Box<dyn Fn(&mut Conf)>,
            "holds a password",
        ),
        (
            Box::new(|p: &mut Conf| p.conn.uri = "mongodb://u@h".into()),
            "needs password_env",
        ),
        (
            Box::new(|p: &mut Conf| p.conn.password_env = "PATH".into()),
            "needs a user",
        ),
        (
            Box::new(|p: &mut Conf| p.database = "a.b".into()),
            "not a database",
        ),
        (
            Box::new(|p: &mut Conf| p.collections = vec!["c".into()]),
            "needs database",
        ),
        (
            Box::new(|p: &mut Conf| {
                p.database = "d".into();
                p.collections = vec!["c".into(), "c".into()];
            }),
            "named twice",
        ),
        (
            Box::new(|p: &mut Conf| {
                p.database = "d".into();
                p.collections = vec!["system.views".into()];
            }),
            "not a collection",
        ),
        (
            Box::new(|p: &mut Conf| {
                p.database = "d".into();
                p.collections = vec!["a$b".into()];
            }),
            "not a collection",
        ),
        (
            Box::new(|p: &mut Conf| {
                p.max_await = Duration::from_secs(5);
                p.conn.timeout = Duration::from_secs(5);
            }),
            "not below timeout",
        ),
    ] {
        let mut p = base();
        edit(&mut p);
        let e = MongoSource::new(&Registry::standard(), &p).unwrap_err();
        assert!(e.contains(want), "{p:?}: {e}, want {want:?}");
    }
    // A variable every process has stands in for the password: akit sets none.
    let mut p = params("mongodb://u@h1,h2/?replicaSet=rs&appName=x");
    p.conn.password_env = "PATH".into();
    p.conn.timeout = Duration::from_secs(3);
    let s = MongoSource::new(&Registry::standard(), &p).unwrap();
    let o = s.client.options();
    assert_eq!(o.password, std::env::var("PATH").unwrap());
    assert_eq!(
        (o.timeout, o.app_name.as_str(), o.hosts.len()),
        (Duration::from_secs(3), "x", 2)
    );
    let mut s = MongoSource::new(&Registry::standard(), &base()).unwrap();
    let o = s.client.options();
    assert_eq!(
        (o.timeout, o.app_name.as_str()),
        (DEFAULT_MONGO_TIMEOUT, crate::conn::APP_NAME)
    );
    assert_eq!(
        (s.batch_size(), s.p.max_await(), s.p.full_document()),
        (1000, Duration::from_secs(1), "updateLookup")
    );
    s.p.batch_size = MAX_MONGO_BATCH_SIZE + 1;
    assert_eq!(s.batch_size(), 100_000);
}

/// Reads a database's collections, then its change stream from the token taken before them:
/// each kind of event, a transaction's boundaries, an update passed over, and an invalidate.
#[test]
fn snapshot_then_stream() {
    let f = SrcFake::new();
    seed(&f);
    f.emit(vec![ins("a", 0)]); // before the start: not read
    let s = Arc::new(src_of(&f, |p| {
        p.database = "d".into();
        p.before = "whenAvailable".into();
        p.batch_size = 2;
    }));
    let g = guard();
    let (tx, rx) = mpsc::channel();
    let (s2, ctx) = (Arc::clone(&s), g.0.clone());
    let done = std::thread::spawn(move || {
        let emit = move |r: Record| {
            let _ = tx.send(r);
            Ok(())
        };
        run_with(&s2, &ctx, None, false, &emit)
    });
    let take = |n: usize| -> Vec<Record> {
        (0..n)
            .map(|i| {
                rx.recv_timeout(Duration::from_secs(30))
                    .unwrap_or_else(|e| panic!("record {i}: {e}"))
            })
            .collect()
    };
    let snap = take(4);
    assert_eq!(
        summary(&snap),
        r#"insert d.a/1; insert d.a/2; insert d.a/"x"; insert d.b/1"#
    );
    assert_eq!(
        snap[1].position.as_deref(),
        Some(r#"{"start":{"map":{"_data":"00000001"}},"ns":"d.a","id":{"int":2}}"#)
    );
    assert_eq!(
        snap[3].position.as_deref(),
        Some(r#"{"token":{"map":{"_data":"00000001"}}}"#)
    );
    let ts = Timestamp {
        t: 1_700_000_000,
        i: 1,
    };
    let lsid = || {
        doc! {"id" => Binary { subtype: 4, data: vec![1, 2] }}
    };
    f.emit(vec![
        ev(
            "insert",
            "a",
            3i32,
            Some(doc! {"_id" => 3i32, "v" => "a3"}),
            doc! {"wallTime" => wall()},
        ),
        ev(
            "update",
            "a",
            1i32,
            Some(doc! {"_id" => 1i32, "v" => "a1+"}),
            doc! {"fullDocumentBeforeChange" => doc! {"_id" => 1i32, "v" => "a1"}, "clusterTime" => ts},
        ),
        ev("update", "a", 9i32, None, D::new()), // deleted since: passed over
        ev(
            "replace",
            "a",
            2i32,
            Some(doc! {"_id" => 2i32, "w" => 1i32}),
            D::new(),
        ),
        ev("delete", "a", 3i32, None, D::new()),
        ev(
            "insert",
            "a",
            4i32,
            Some(doc! {"_id" => 4i32}),
            doc! {"lsid" => lsid(), "txnNumber" => 7i64},
        ),
        ev(
            "insert",
            "b",
            5i32,
            Some(doc! {"_id" => 5i32}),
            doc! {"lsid" => lsid(), "txnNumber" => 7i64},
        ),
        ev(
            "insert",
            "b",
            6i32,
            Some(doc! {"_id" => 6i32}),
            doc! {"lsid" => lsid(), "txnNumber" => 8i64},
        ),
        ev("delete", "b", 6i32, None, D::new()),
        doc! {"operationType" => "rename", "ns" => doc! {"db" => "d", "coll" => "b"},
        "to" => doc! {"db" => "d", "coll" => "b2"}},
        doc! {"operationType" => "dropDatabase", "ns" => doc! {"db" => "d"}},
    ]);
    let ch = take(10);
    assert_eq!(
        summary(&ch),
        "insert d.a/3; update d.a/1; update d.a/2; delete d.a/3; insert d.a/4 tx first=true last=false; insert d.b/5 tx first=false last=true; \
         insert d.b/6 tx first=true last=true; delete d.b/6; ddl d.b/null; ddl d/null"
    );
    assert_eq!(ch[0].commit_time, Some(wall()));
    assert_eq!(ch[1].commit_time, Some(Time::utc(1_700_000_000, 0)));
    assert_eq!(ch[1].before.get("v"), Some(&Value::String("a1".into())));
    assert_eq!(
        (ch[4].tx.id.as_str(), ch[6].tx.id.as_str()),
        ("0102:7", "0102:8")
    );
    assert_eq!(ch[8].after.get("to"), Some(&Value::String("d.b2".into())));
    assert_eq!(
        ch[9].position.as_deref(),
        Some(r#"{"token":{"map":{"_data":"00000012"}}}"#)
    );
    f.emit(vec![doc! {"operationType" => "invalidate"}]);
    assert_eq!(done.join().unwrap(), Err(INVALIDATED.to_owned()));
    // The command: a database's stream, with its documents.
    let agg = cmds_named(&f, "aggregate").pop().unwrap();
    assert!(agg.contains(r#""aggregate":1"#), "{agg}");
    assert!(
        agg.contains(r#""fullDocument":"updateLookup","fullDocumentBeforeChange":"whenAvailable","resumeAfter":{"_data":"00000001"}"#),
        "{agg}"
    );
    assert!(
        agg.contains(r#""$db":"d""#) && !agg.contains("allChangesForCluster"),
        "{agg}"
    );
}

/// Starts from checkpoints: a token, a snapshot under way; in a job it stops once the stream
/// is caught up.
#[test]
fn resume() {
    let f = SrcFake::new();
    seed(&f);
    f.emit(vec![ins("a", 7), ins("a", 8)]);
    let s = src_of(&f, db("d", &["a"]));
    let (recs, r) = collect(&s, Some(r#"{"token":{"map":{"_data":"00000001"}}}"#), true);
    assert_eq!((summary(&recs).as_str(), r), ("insert d.a/8", Ok(())));
    let (recs, r) = collect(
        &s,
        Some(r#"{"start":{"map":{"_data":"00000000"}},"ns":"d.a","id":{"int":1}}"#),
        true,
    );
    assert_eq!(
        (summary(&recs).as_str(), r),
        (
            r#"insert d.a/2; insert d.a/"x"; insert d.a/7; insert d.a/8"#,
            Ok(())
        )
    );
    // A collection of the snapshot before the checkpoint's is passed over.
    let s2 = src_of(&f, db("d", &["a", "b"]));
    let (recs, r) = collect(
        &s2,
        Some(r#"{"start":{"map":{"_data":"00000002"}},"ns":"d.b"}"#),
        true,
    );
    assert_eq!((summary(&recs).as_str(), r), ("insert d.b/1", Ok(())));
    for (from, want) in [
        ("{", "the checkpoint"),
        ("{}", "neither a token"),
        (r#"{"token":5}"#, "the checkpoint's token"),
        (r#"{"token":{"int":5}}"#, "not a document"),
        (
            r#"{"token":{"map":{"x":{"bad":1}}}}"#,
            "the checkpoint's token",
        ),
        (
            r#"{"start":{"map":{}},"ns":"d.a","id":{"bad":1}}"#,
            "the checkpoint's _id",
        ),
        (
            r#"{"token":{"map":{"_data":"old"}}}"#,
            "a new snapshot is needed",
        ),
    ] {
        let e = collect(&s, Some(from), true).1.unwrap_err();
        assert!(e.contains(want), "from {from}: {e}, want {want:?}");
    }
    // snapshot never: the changes from now, of one collection.
    let s3 = src_of(&f, |p| {
        db("d", &["a"])(p);
        p.snapshot = "never".into();
    });
    let (recs, r) = collect(&s3, None, true);
    assert_eq!((recs.len(), r), (0, Ok(())));
    let last = f.commands();
    let got = Raw(&last[last.len() - 3]).to_string();
    assert!(
        got.contains(r#""aggregate":"a""#) && !got.contains("resumeAfter"),
        "the stream of one collection: {got}"
    );
}

/// fit's `TestSourceSavesStart`: the stream's start, the snapshot not begun, is saved before
/// the first record; a run from it reads the snapshot whole, then the stream from that start.
/// A start not saved fails the run.
#[test]
fn saves_start() {
    let f = SrcFake::new();
    seed(&f);
    let s = src_of(&f, db("d", &["a"]));
    let starts = Mutex::new(Vec::<String>::new());
    let save = |p: &str| {
        starts.lock().unwrap().push(p.to_owned());
        Ok(())
    };
    let n = AtomicUsize::new(0);
    let emit = |_: Record| {
        assert_eq!(
            starts.lock().unwrap().len(),
            1,
            "a record before the start was saved"
        );
        n.fetch_add(1, Ordering::SeqCst);
        Err(Stopped)
    };
    let g = guard();
    let r = s.run(&g.0, &Run::new(None, false, "p", &emit).with_start(&save));
    let starts = starts.into_inner().unwrap();
    assert!(r.is_err(), "{r:?}");
    assert_eq!(n.load(Ordering::SeqCst), 1);
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert!(
        starts[0].starts_with(r#"{"start":{"map":{"_data":"#) && !starts[0].contains(r#""ns""#),
        "{starts:?}"
    );
    f.emit(vec![ins("a", 7)]);
    let (recs, r) = collect(&s, Some(&starts[0]), true);
    assert_eq!(
        (summary(&recs).as_str(), r),
        (
            r#"insert d.a/1; insert d.a/2; insert d.a/"x"; insert d.a/7"#,
            Ok(())
        )
    );
    // A run from a checkpoint saves no start.
    let saved = AtomicUsize::new(0);
    let count = |_: &str| {
        saved.fetch_add(1, Ordering::SeqCst);
        Ok(())
    };
    let ok = |_: Record| Ok(());
    let r = s.run(
        &g.0,
        &Run::new(Some(starts[0].clone()), true, "p", &ok).with_start(&count),
    );
    assert_eq!((r, saved.load(Ordering::SeqCst)), (Ok(()), 0));
    // A start that cannot be saved ends the run before any record.
    let broke = |_: &str| Err("the disk is full".to_owned());
    let none = |_: Record| -> Result<(), Stopped> { panic!("a record") };
    let r = s.run(&g.0, &Run::new(None, false, "p", &none).with_start(&broke));
    assert_eq!(r, Err("the disk is full".to_owned()));
}

/// An empty snapshot, then the run killed before its first record: the restart reads from the
/// saved start, and loses no change made in between, which a new start would.
#[test]
fn empty_snapshot_killed_restarts_from_start() {
    let f = SrcFake::new();
    seed(&f);
    // The run is killed once its start is saved: its context cancelled (after 10s at the
    // latest, a hang guard should no start be saved).
    let ctx = cancelled_after(Duration::from_secs(10));
    let saved = Mutex::new(None::<String>);
    let save = |p: &str| {
        *saved.lock().unwrap() = Some(p.to_owned());
        ctx.cancel();
        Ok(())
    };
    let none = |_: Record| -> Result<(), Stopped> { panic!("a record of an empty collection") };
    let s = src_of(&f, db("d", &["z"]));
    let r = s.run(&ctx, &Run::new(None, false, "p", &none).with_start(&save));
    assert!(r.is_err(), "the killed run: {r:?}");
    let start = saved
        .into_inner()
        .unwrap()
        .expect("no start saved before the first record");
    // A change made while the pipeline was down.
    f.emit(vec![ins("z", 7)]);
    // The restart, a new process: its own client, from the saved start.
    let s = src_of(&f, db("d", &["z"]));
    let (recs, r) = collect(&s, Some(&start), true);
    assert_eq!((summary(&recs).as_str(), r), ("insert d.z/7", Ok(())));
    // Without the saved start, a run takes a newer one and misses the change.
    let (recs, r) = collect(&s, None, true);
    assert_eq!((recs.len(), r), (0, Ok(())));
}

/// Opens the stream of a deployment and of several collections; the deployment's snapshot
/// lists its databases.
#[test]
fn targets() {
    let f = SrcFake::new();
    seed(&f);
    let s = src_of(&f, |_| {});
    let (recs, r) = collect(&s, None, true);
    assert_eq!(
        (summary(&recs).as_str(), r),
        (
            r#"insert d.a/1; insert d.a/2; insert d.a/"x"; insert d.b/1; insert e.c/1"#,
            Ok(())
        )
    );
    let agg = cmds_named(&f, "aggregate");
    assert!(
        agg[0].contains(r#""allChangesForCluster":true"#) && agg[0].contains(r#""$db":"admin""#),
        "the deployment's stream {}",
        agg[0]
    );
    let f2 = SrcFake::new();
    seed(&f2);
    f2.emit(vec![ins("a", 7)]);
    let s = src_of(&f2, |p| {
        db("d", &["a", "b"])(p);
        p.snapshot = "never".into();
        p.full_document = "whenAvailable".into();
    });
    let (_, r) = collect(&s, Some(r#"{"token":{"map":{"_data":"00000000"}}}"#), true);
    r.unwrap();
    let got = Raw(&f2.commands()[0]).to_string();
    assert!(
        got.contains(r#""fullDocument":"whenAvailable""#)
            && got.contains(r#"{"$match":{"$or":[{"ns.coll":{"$in":["a","b"]}}"#),
        "the collections' stream {got}"
    );
    // A database without collections: an empty snapshot, then the stream.
    let s = src_of(&f2, db("z", &[]));
    let (recs, r) = collect(&s, None, true);
    assert_eq!((recs.len(), r), (0, Ok(())));
}

/// A cursor cut is opened again from the last token; errors that cannot be are returned.
#[test]
fn stream_errors() {
    let f = SrcFake::new();
    f.emit(vec![ins("a", 1), ins("a", 2)]);
    let s = src_of(&f, |p| {
        p.database = "d".into();
        p.snapshot = "never".into();
        p.batch_size = 1;
    });
    let cuts = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&cuts);
    f.over(move |name, _| {
        if name == "getMore" && c.load(Ordering::SeqCst) < 2 {
            if c.fetch_add(1, Ordering::SeqCst) == 0 {
                return Some(Ans::Close);
            }
            return Some(src_err(43, "cursor not found"));
        }
        None
    });
    let (recs, r) = collect(&s, Some(r#"{"token":{"map":{"_data":"00000000"}}}"#), true);
    assert_eq!(
        (summary(&recs).as_str(), r),
        ("insert d.a/1; insert d.a/2", Ok(()))
    );
    assert_eq!(cuts.load(Ordering::SeqCst), 2);
    // Past the retries, the error is the pipeline's.
    f.over(|name, _| {
        (name == "getMore").then(|| {
            Ans::Doc(doc! {"ok" => 0.0, "code" => 1i32, "errmsg" => "flaky",
            "errorLabels" => vec![Bson::from("ResumableChangeStreamError")]})
        })
    });
    let e = collect(&s, Some(r#"{"token":{"map":{"_data":"00000002"}}}"#), true)
        .1
        .unwrap_err();
    assert!(e.contains("flaky"), "past the retries: {e}");
    let event3 = || {
        doc! {"_id" => doc! {"_data" => "00000003"}, "operationType" => "insert",
        "ns" => doc! {"db" => "d", "coll" => "a"}, "documentKey" => doc! {"_id" => 3i32},
        "fullDocument" => doc! {"_id" => 3i32}}
    };
    let cursor = |id: i64, ev: D| {
        doc! {"cursor" => doc! {"id" => id, "ns" => "d.a", "nextBatch" => vec![ev]}}
    };
    let cases: Vec<(&str, D, &str)> = vec![
        (
            "getMore",
            doc! {"ok" => 0.0, "code" => 2i32, "errmsg" => "bad"},
            "bad",
        ),
        (
            "getMore",
            cursor(0, event3()),
            "closed the change stream's cursor",
        ),
        (
            "getMore",
            cursor(5, doc! {"operationType" => "insert"}),
            "without its resume token",
        ),
        (
            "getMore",
            cursor(
                5,
                doc! {"_id" => doc! {"_data" => "1"}, "operationType" => "insert",
                "ns" => doc! {"db" => "d", "coll" => "a"}},
            ),
            "without documentKey._id",
        ),
        (
            "aggregate",
            doc! {"ok" => 0.0, "code" => 280i32, "errmsg" => "fatal"},
            "a new snapshot is needed",
        ),
    ];
    for (name, ans, want) in cases {
        let a = ans.clone();
        f.over(move |n, _| (n == name).then(|| Ans::Doc(a.clone())));
        let e = collect(&s, Some(r#"{"token":{"map":{"_data":"00000002"}}}"#), true)
            .1
            .unwrap_err();
        assert!(
            e.contains(want),
            "{name} answering {ans:?}: {e}, want {want:?}"
        );
    }
    // The start's token missing, or its command failing.
    let s2 = src_of(&f, db("d", &[]));
    for ans in [
        doc! {"cursor" => doc! {"id" => 0i64, "ns" => "d.a", "firstBatch" => Vec::<D>::new()}},
        doc! {"ok" => 0.0, "code" => 40573i32, "errmsg" => "only supported on replica sets"},
    ] {
        let a = ans.clone();
        f.over(move |n, _| (n == "aggregate").then(|| Ans::Doc(a.clone())));
        assert!(
            collect(&s2, None, true).1.is_err(),
            "a start answered {ans:?}"
        );
    }
    f.set(|st| st.over = None);

    // Emit's error, and the context's end, stop it.
    let stopped = Err(Stopped.to_string());
    let ctx = Ctx::new();
    let r = run_with(
        &s,
        &ctx,
        Some(r#"{"token":{"map":{"_data":"00000000"}}}"#),
        false,
        &|_| Err(Stopped),
    );
    assert_eq!(r, stopped, "emit's error");
    let lsid = || doc! {"id" => Binary { subtype: 4, data: vec![1] }};
    f.emit(vec![
        ev(
            "insert",
            "a",
            3i32,
            Some(doc! {"_id" => 3i32}),
            doc! {"lsid" => lsid(), "txnNumber" => 1i64},
        ),
        ev(
            "insert",
            "a",
            4i32,
            Some(doc! {"_id" => 4i32}),
            doc! {"lsid" => lsid(), "txnNumber" => 1i64},
        ),
    ]);
    for at in [1, 2] {
        let n = AtomicUsize::new(0);
        let emit = |_| {
            if n.fetch_add(1, Ordering::SeqCst) + 1 == at {
                return Err(Stopped);
            }
            Ok(())
        };
        let r = run_with(
            &s,
            &ctx,
            Some(r#"{"token":{"map":{"_data":"00000002"}}}"#),
            true,
            &emit,
        );
        assert_eq!(r, stopped, "emit's error on a transaction's record {at}");
    }
    let ctx = cancelled_after(Duration::from_millis(50));
    let r = run_with(
        &s,
        &ctx,
        Some(r#"{"token":{"map":{"_data":"00000004"}}}"#),
        false,
        &|_| Ok(()),
    );
    assert_eq!(r, stopped, "a context's end");
    // A server gone: the selection's error, not retried past the context.
    f.close();
    let ctx = cancelled_after(Duration::from_millis(200));
    let r = run_with(
        &s,
        &ctx,
        Some(r#"{"token":{"map":{"_data":"00000004"}}}"#),
        false,
        &|_| Ok(()),
    );
    assert!(r.is_err(), "no server, no error");
}

/// A snapshot's cursor cut is opened again after its last `_id`; other errors are returned.
#[test]
fn snapshot_errors() {
    let f = SrcFake::new();
    f.set(|st| {
        st.colls
            .insert("d.a".into(), (0..5i32).map(|i| doc! {"_id" => i}).collect());
    });
    let s = src_of(&f, |p| {
        p.database = "d".into();
        p.batch_size = 2;
    });
    let cut = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&cut);
    f.over(move |name, _| {
        (name == "getMore" && c.fetch_add(1, Ordering::SeqCst) == 0)
            .then(|| src_err(43, "cursor not found"))
    });
    let (recs, r) = collect(&s, None, true);
    assert_eq!(
        (summary(&recs).as_str(), r),
        (
            "insert d.a/0; insert d.a/1; insert d.a/2; insert d.a/3; insert d.a/4",
            Ok(())
        )
    );
    let finds = cmds_named(&f, "find");
    assert_eq!(finds.len(), 2, "{finds:?}");
    assert!(finds[1].contains(r#""min":{"_id":1}"#), "{finds:?}");
    assert!(
        finds[0].contains(
            r#""readConcern":{"level":"majority","afterClusterTime":{"$timestamp":{"t":5,"i":7}}}"#
        ),
        "{finds:?}"
    );
    for name in ["ping", "listCollections", "find", "listDatabases"] {
        f.over(move |n, _| (n == name).then(|| src_err(13, "unauthorized")));
        let all;
        let s = if name == "listDatabases" {
            all = src_of(&f, |_| {});
            &all
        } else {
            &s
        };
        let e = collect(s, None, true).1.unwrap_err();
        assert!(e.contains("unauthorized"), "{name} failing: {e}");
    }
    f.set(|st| st.over = None);
    let stopped = Err(Stopped.to_string());
    for at in [1, 5] {
        let n = AtomicUsize::new(0);
        let emit = |_| {
            if n.fetch_add(1, Ordering::SeqCst) + 1 == at {
                return Err(Stopped);
            }
            Ok(())
        };
        let r = run_with(&s, &Ctx::new(), None, true, &emit);
        assert_eq!(r, stopped, "emit's error at {at}");
    }
    let ctx = Ctx::new();
    let c = ctx.clone();
    let r = run_with(&s, &ctx, None, true, &move |_| {
        c.cancel();
        Ok(())
    });
    assert_eq!(r, stopped, "a context's end");
}

/// Splits a job's snapshot by a sample of `_id`s and reads the chunks, each once, a chunk again
/// from its position.
#[test]
fn chunks() {
    let f = SrcFake::new();
    f.set(|st| {
        st.colls.insert(
            "d.a".into(),
            (0..101i32).map(|i| doc! {"_id" => i}).collect(),
        );
        st.colls.insert("d.b".into(), Vec::new());
    });
    let mut s = src_of(&f, |p| {
        p.database = "d".into();
        p.chunk_documents = 30;
    });
    let ctx = Ctx::new();
    let plan = s.chunks(&ctx).unwrap();
    assert_eq!(plan.len(), 5, "{plan:?}");
    assert_eq!(plan[4].namespace, "d.b");
    assert_eq!(
        (plan[0].lo.as_deref(), plan[0].hi.as_deref()),
        (None, Some(r#"{"int":25}"#))
    );
    assert_eq!(
        (plan[3].lo.as_deref(), plan[3].hi.as_deref()),
        (Some(r#"{"int":75}"#), None)
    );
    assert_eq!((plan[0].rows, plan[1].rows), (26, 25));
    let mut seen = std::collections::HashMap::new();
    for c in &plan {
        s.read_chunk(&ctx, c, None, &mut |r| {
            *seen.entry(id_text(&r)).or_insert(0) += 1;
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(seen.len(), 101);
    assert!(seen.values().all(|n| *n == 1));
    let mut got = Vec::new();
    s.read_chunk(&ctx, &plan[1], Some(r#"{"id":{"int":40}}"#), &mut |r| {
        got.push(format!(
            "{} {}",
            id_text(&r),
            r.position.unwrap_or_default()
        ));
        Ok(())
    })
    .unwrap();
    assert_eq!(got.len(), 9, "{got:?}");
    assert_eq!(got[0], r#"41 {"id":{"int":41}}"#);
    // A collection too small to split is one chunk; snapshot never, none.
    s.p.chunk_documents = 0;
    let plan = s.chunks(&ctx).unwrap();
    assert_eq!((plan.len(), plan[0].rows), (2, 101));
    s.p.snapshot = "never".into();
    assert!(s.chunks(&ctx).unwrap().is_empty());
    s.p.snapshot = String::new();
    let bad = Some(r#"{"bad":1}"#.to_owned());
    for (c, from) in [
        (
            Chunk {
                namespace: "d.a".into(),
                lo: bad.clone(),
                ..Chunk::default()
            },
            None,
        ),
        (
            Chunk {
                namespace: "d.a".into(),
                hi: bad.clone(),
                ..Chunk::default()
            },
            None,
        ),
        (
            Chunk {
                namespace: "d.a".into(),
                ..Chunk::default()
            },
            Some("{"),
        ),
        (
            Chunk {
                namespace: "d.a".into(),
                ..Chunk::default()
            },
            Some(r#"{"id":{"bad":1}}"#),
        ),
    ] {
        assert!(
            s.read_chunk(&ctx, &c, from, &mut |_| Ok(())).is_err(),
            "chunk {c:?} from {from:?}"
        );
    }
    s.p.chunk_documents = 30;
    for name in ["listCollections", "count", "aggregate"] {
        f.over(move |n, _| (n == name).then(|| src_err(13, "unauthorized")));
        let e = s.chunks(&ctx).unwrap_err();
        assert!(e.contains("unauthorized"), "{name} failing: {e}");
    }
    // The same _id sampled over and over.
    f.over(|n, _| {
        (n == "aggregate").then(|| {
            let ids: Vec<D> = (0..6).map(|_| doc! {"_id" => 5i32}).collect();
            Ans::Doc(doc! {"cursor" => doc! {"id" => 0i64, "ns" => "d.a", "firstBatch" => ids}})
        })
    });
    let plan = s.chunks(&ctx).unwrap();
    assert_eq!(plan.len(), 3, "{plan:?}");
    assert_eq!(plan[1].lo.as_deref(), Some(r#"{"int":5}"#));
}

#[test]
fn deployment_test() {
    let f = SrcFake::new();
    let s = src_of(&f, |_| {});
    let ctx = Ctx::new();
    s.test(&ctx).unwrap();
    f.set(|st| {
        st.hello =
            doc! {"isWritablePrimary" => true, "maxWireVersion" => 21i32, "msg" => "isdbgrid"};
    });
    s.test(&ctx).unwrap();
    f.set(|st| st.hello = doc! {"isWritablePrimary" => true, "maxWireVersion" => 21i32});
    let e = s.test(&ctx).unwrap_err();
    assert!(e.contains("standalone"), "{e}");
    for name in ["ping", "hello"] {
        f.over(move |n, _| (n == name).then(|| src_err(13, "unauthorized")));
        assert!(s.test(&ctx).is_err(), "a failing {name}");
    }
}
