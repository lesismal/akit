//! fit's `mongo_source_test.go`: the source `mongo` against the sets: a snapshot then every kind
//! of change and a transaction, over TLS; a restart from a position; a drop and an invalidate;
//! the primary stepped down mid-stream; a copy into a memory store across random kills; a job's
//! chunks; a start racing writes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use akit_config::sync::MongoSource as Conf;
use akit_sync::{Ctx, Op, Options, Point, Record, Registry, Run, Runtime, Source, Stopped};
use akit_sync_mongo::doc;
use akit_sync_mongo::source::MongoSource;
use akit_sync_mongo::wire::{A, Binary, Bson, D, Error, Raw, is_net_error, is_not_primary};

use crate::{
    Rand, Set, TempDir, client, conn, conn_json, conn_sets, drop_db, guard, insert, rec_id,
    registry, run, seed, sync_config,
};

/// The source of `set`, the user in its connection string, its params changed by `edit`.
fn conf(set: &Set, edit: impl FnOnce(&mut Conf)) -> Conf {
    let mut c = Conf {
        conn: conn(set, false, false),
        ..Conf::default()
    };
    edit(&mut c);
    c
}

/// A source of `c`, with a client of its own: a run stopped by its context leaves the
/// connections it used stopped, so a source is not run again once a run of it was stopped.
fn source(c: &Conf) -> Arc<MongoSource> {
    Arc::new(MongoSource::new(&Registry::standard(), c).unwrap())
}

enum Msg {
    Rec(Box<Record>),
    Done(Result<(), String>),
}

/// A source run on a thread of its own, its records on a channel (fit's `running`).
struct Running {
    rx: Receiver<Msg>,
    ctx: Ctx,
    thread: Option<JoinHandle<()>>,
    done: Option<Result<(), String>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.ctx.cancel();
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

/// Runs `src` from `from`, until `parent` (the hang guard) or the run's stop.
fn run_source(src: Arc<MongoSource>, from: Option<String>, parent: &Ctx) -> Running {
    let (tx, rx) = mpsc::channel();
    let ctx = parent.child();
    let c = ctx.clone();
    let thread = std::thread::spawn(move || {
        let t = tx.clone();
        let emit = move |r: Record| t.send(Msg::Rec(Box::new(r))).map_err(|_| Stopped);
        let run = Run::new(from, false, "p", &emit);
        let r = src.run(&c, &run);
        let _ = tx.send(Msg::Done(r));
    });
    Running {
        rx,
        ctx,
        thread: Some(thread),
        done: None,
    }
}

impl Running {
    /// The next record, `None` once the source stopped (its result in `done`) or after `until`.
    fn next(&mut self, until: Instant) -> Option<Record> {
        if self.done.is_some() {
            return None;
        }
        match self
            .rx
            .recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            Ok(Msg::Rec(r)) => Some(*r),
            Ok(Msg::Done(r)) => {
                self.done = Some(r);
                None
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                self.done = Some(Err("the source's thread is gone".to_owned()));
                None
            }
        }
    }

    /// The next `n` records, failing after a hang guard.
    fn take(&mut self, n: usize) -> Vec<Record> {
        let until = Instant::now() + Duration::from_secs(2 * 60);
        let mut out = Vec::new();
        while out.len() < n {
            match self.next(until) {
                Some(r) => out.push(r),
                None => match &self.done {
                    Some(e) => panic!(
                        "the source stopped after {} of {n} records: {e:?}",
                        out.len()
                    ),
                    None => panic!("{} of {n} records", out.len()),
                },
            }
        }
        out
    }

    /// Stops the run and returns its result.
    fn stop(&mut self) -> Result<(), String> {
        self.ctx.cancel();
        let until = Instant::now() + Duration::from_secs(60);
        while self.done.is_none() {
            assert!(Instant::now() < until, "the source did not stop");
            let _ = self.next(until);
        }
        if let Some(h) = self.thread.take() {
            h.join().unwrap();
        }
        self.done.clone().unwrap()
    }
}

fn ins(id: i64) -> D {
    doc! {"insert" => "c", "documents" => A::from([Bson::from(doc!{"_id" => id})]),
    "writeConcern" => doc!{"w" => "majority"}}
}

/// fit's `TestMongoSourceStream`: a snapshot of two collections, then their changes: inserts,
/// updates, replaces, deletes and a transaction's, each as a record of its kind; a restart from
/// the last position reads only what came after it, a dropped collection is reported, and a
/// stream of one collection dropped says a snapshot is needed.
#[test]
fn mongo_source_stream() {
    let (_serial, sets) = conn_sets("mongo_source_stream");
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = client(&set.uri, |_| {});
        let db = crate::db_name("src", &set);
        drop_db(&c, &ctx, &db);
        let mut docs: Vec<D> = (0..40i64).map(|i| doc! {"_id" => i, "n" => i}).collect();
        docs.push(doc! {"_id" => "s1", "n" => -1i64}); // after the numbers, in _id order
        insert(&c, &ctx, &db, "a", docs);
        insert(
            &c,
            &ctx,
            &db,
            "b",
            vec![
                doc! {"_id" => 1i64, "v" => "b1"},
                doc! {"_id" => 2i64, "v" => "b2"},
            ],
        );

        // The connection params the sink takes too: the user in username, TLS in tls and
        // ca_file rather than in uri.
        let p = Conf {
            conn: conn(&set, true, true),
            database: db.clone(),
            collections: vec!["b".into(), "a".into()],
            batch_size: 7,
            ..Conf::default()
        };
        let src = source(&p);
        src.test(&ctx).unwrap();
        let mut r = run_source(Arc::clone(&src), None, &ctx);
        let snap = r.take(43);
        let got: Vec<String> = snap
            .iter()
            .map(|r| {
                assert_eq!(r.op, Some(Op::Insert), "a snapshot's {:?}", r.op);
                format!("{}/{}", r.namespace, rec_id(r))
            })
            .collect();
        assert!(
            got[0] == format!("{db}.a/0")
                && got[40] == format!("{db}.a/\"s1\"")
                && got[41] == format!("{db}.b/1")
                && got[42] == format!("{db}.b/2"),
            "the snapshot in the order {got:?}"
        );
        let p42 = snap[42].position.clone().unwrap_or_default();
        assert!(
            p42.starts_with(r#"{"token":"#),
            "the snapshot's last position {p42}"
        );
        let p3 = snap[3].position.clone().unwrap_or_default();
        assert!(
            p3.contains(&format!(r#""ns":"{db}.a""#)) && p3.contains(r#""id":{"int":3}"#),
            "a snapshot's position {p3}"
        );

        insert(
            &c,
            &ctx,
            &db,
            "a",
            vec![doc! {"_id" => 100i64, "n" => 100i64}],
        );
        run(
            &c,
            &ctx,
            &db,
            &doc! {"update" => "a", "updates" => vec![
                doc!{"q" => doc!{"_id" => 1i64}, "u" => doc!{"$set" => doc!{"n" => 1001i64}}},
                doc!{"q" => doc!{"_id" => 2i64}, "u" => doc!{"n" => 2002i64, "replaced" => true}},
            ]},
        );
        run(
            &c,
            &ctx,
            &db,
            &doc! {"delete" => "a", "deletes" => vec![doc!{"q" => doc!{"_id" => 3i64}, "limit" => 1i32}]},
        );
        // A transaction of three writes in two collections.
        let mut rnd = Rand::new(seed());
        let uuid: Vec<u8> = (0..16).map(|_| rnd.next() as u8).collect();
        let lsid = doc! {"id" => Binary { subtype: 4, data: uuid }};
        let tx = |mut cmd: D, first: bool| {
            cmd.push("lsid", lsid.clone());
            cmd.push("txnNumber", 1i64);
            cmd.push("autocommit", false);
            if first {
                cmd.push("startTransaction", true);
            }
            run(&c, &ctx, &db, &cmd);
        };
        tx(
            doc! {"insert" => "a", "documents" => vec![doc!{"_id" => 101i64}]},
            true,
        );
        tx(
            doc! {"insert" => "b", "documents" => vec![doc!{"_id" => 3i64, "v" => "b3"}]},
            false,
        );
        tx(
            doc! {"delete" => "b", "deletes" => vec![doc!{"q" => doc!{"_id" => 1i64}, "limit" => 1i32}]},
            false,
        );
        run(
            &c,
            &ctx,
            "admin",
            &doc! {"commitTransaction" => 1i32, "lsid" => lsid.clone(), "txnNumber" => 1i64, "autocommit" => false},
        );
        insert(&c, &ctx, &db, "b", vec![doc! {"_id" => 4i64}]);

        let changes = r.take(8);
        let seen: Vec<String> = changes
            .iter()
            .map(|r| {
                let pos = r.position.as_deref().unwrap_or_default();
                assert!(
                    r.commit_time.is_some() && pos.starts_with(r#"{"token":"#),
                    "record {}: commit time {:?}, position {pos}",
                    rec_id(r),
                    r.commit_time
                );
                format!(
                    "{} {}/{} first={} last={}",
                    r.op.map_or("", Op::name),
                    &r.namespace[db.len() + 1..],
                    rec_id(r),
                    r.tx.first,
                    r.tx.last
                )
            })
            .collect();
        let want = [
            "insert a/100 first=false last=false",
            "update a/1 first=false last=false",
            "update a/2 first=false last=false",
            "delete a/3 first=false last=false",
            "insert a/101 first=true last=false",
            "insert b/3 first=false last=false",
            "delete b/1 first=false last=true",
            "insert b/4 first=false last=false",
        ];
        assert_eq!(seen.join("\n"), want.join("\n"), "the changes");
        let n = changes[1].after.get("n").map(akit_sync::Value::as_int);
        assert_eq!(n, Some(1001), "the update's after {:?}", changes[1].after);
        let replaced = changes[2]
            .after
            .get("replaced")
            .map(akit_sync::Value::as_bool);
        assert_eq!(
            replaced,
            Some(true),
            "the replace's after {:?}",
            changes[2].after
        );
        let ids = (&changes[4].tx.id, &changes[6].tx.id, &changes[7].tx.id);
        assert!(
            !ids.0.is_empty() && ids.0 == ids.1 && ids.2.is_empty(),
            "the transaction's IDs {ids:?}"
        );
        let stopped = r.stop();
        assert!(
            matches!(&stopped, Err(e) if e.contains("stopping")),
            "stopped: {stopped:?}"
        );

        // A restart from the last position reads only what came after.
        insert(&c, &ctx, &db, "a", vec![doc! {"_id" => 200i64}]);
        let mut r = run_source(source(&p), changes[7].position.clone(), &ctx);
        let after = &r.take(1)[0];
        assert_eq!(
            rec_id(after),
            "200",
            "after the restart: {:?} {}",
            after.op,
            rec_id(after)
        );
        run(&c, &ctx, &db, &doc! {"drop" => "b"});
        let d = &r.take(1)[0];
        assert!(
            d.op == Some(Op::Ddl) && d.namespace == format!("{db}.b"),
            "the drop: {:?} {} {:?}",
            d.op,
            d.namespace,
            d.after
        );
        let _ = r.stop();

        // A stream of one collection is invalidated by its drop.
        let one = source(&conf(&set, |p| {
            p.database.clone_from(&db);
            p.collections = vec!["a".into()];
            "never".clone_into(&mut p.snapshot);
        }));
        let mut r = run_source(one, None, &ctx);
        std::thread::sleep(Duration::from_millis(500)); // the stream opened before the drop
        run(&c, &ctx, &db, &doc! {"drop" => "a"});
        let until = Instant::now() + Duration::from_secs(2 * 60);
        while let Some(rec) = r.next(until) {
            assert_eq!(rec.op, Some(Op::Ddl), "before the invalidate");
        }
        let done = r.done.clone().expect("no invalidate");
        assert!(
            matches!(&done, Err(e) if e.contains("snapshot is needed")),
            "after the drop: {done:?}"
        );
        drop_db(&c, &ctx, &db);
        c.close();
    }
}

/// fit's `TestMongoSourceFailover`: documents written while the primary steps down are all read,
/// the source opening its stream again on the new primary, or, as the runtime would, restarted
/// from its last position.
#[test]
fn mongo_source_failover() {
    let (_serial, sets) = conn_sets("mongo_source_failover");
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = client(&set.uri, |o| {
            o.server_selection_timeout = Duration::from_secs(2 * 60);
        });
        let db = crate::db_name("src_failover", &set);
        drop_db(&c, &ctx, &db);
        run(&c, &ctx, &db, &doc! {"create" => "c"});
        let old = c.primary(&ctx, None).unwrap();
        let p = conf(&set, |p| p.database.clone_from(&db));
        const TOTAL: i64 = 300;
        let errs = Arc::new(Mutex::new(Vec::<String>::new()));
        let writing = {
            let (c, ctx, db, errs) = (c.clone(), ctx.clone(), db.clone(), Arc::clone(&errs));
            std::thread::spawn(move || {
                for i in 0..TOTAL {
                    loop {
                        match c.run(&ctx, None, &db, &ins(i), &[]) {
                            Ok(_) => break,
                            Err(Error::Command(ce)) if ce.code == 11000 => break,
                            Err(_) if ctx.is_done() => return,
                            Err(_) => std::thread::sleep(Duration::from_millis(100)),
                        }
                    }
                    if i == TOTAL / 3 {
                        // A step down soon after the last one (a test run again) finds no
                        // electable secondary for a while: it is asked again.
                        loop {
                            let r = c.run(
                                &ctx,
                                None,
                                "admin",
                                &doc! {"replSetStepDown" => 30i32, "secondaryCatchUpPeriodSecs" => 15i32},
                                &[],
                            );
                            match r {
                                Ok(_) => break,
                                Err(e) if is_net_error(&e) || is_not_primary(&e) => break,
                                Err(Error::Command(ce)) if ce.code == 262 && !ctx.is_done() => {
                                    std::thread::sleep(Duration::from_secs(1));
                                }
                                Err(e) => {
                                    errs.lock().unwrap().push(format!("step down: {e}"));
                                    break;
                                }
                            }
                        }
                    }
                }
            })
        };
        let mut seen = BTreeSet::new();
        let mut last: Option<String> = None;
        let mut restarts = 0;
        let until = Instant::now() + Duration::from_secs(4 * 60);
        let mut r = run_source(source(&p), None, &ctx);
        while (seen.len() as i64) < TOTAL {
            if let Some(rec) = r.next(until) {
                seen.insert(rec_id(&rec));
                if rec.position.is_some() {
                    last.clone_from(&rec.position);
                }
            } else if let Some(e) = r.done.take() {
                eprintln!("the source stopped, restarting from its last position: {e:?}");
                restarts += 1;
                r = run_source(source(&p), last.clone(), &ctx);
            } else {
                let missing: Vec<i64> = (0..TOTAL)
                    .filter(|i| !seen.contains(&i.to_string()))
                    .collect();
                panic!(
                    "{} of {TOTAL} documents read, missing {missing:?}",
                    seen.len()
                );
            }
        }
        writing.join().unwrap();
        let _ = r.stop();
        let errs = errs.lock().unwrap().clone();
        assert!(errs.is_empty(), "{errs:?}");
        let now = c.primary(&ctx, None).unwrap();
        assert_ne!(now, old, "the primary is still {old}");
        eprintln!(
            "{TOTAL} documents read across the failover from {old} to {now}, {restarts} restarts"
        );
        drop_db(&c, &ctx, &db);
        c.close();
    }
}

/// fit's `TestMongoSourceAcrossKills`: a collection changing under the pipeline, by inserts,
/// updates, replaces and deletes, is copied into a memory store, the pipeline killed at random
/// points and started again from its checkpoint, during the snapshot and the stream: the store's
/// records, applied in order, end as the collection is.
#[test]
fn mongo_source_across_kills() {
    let (_serial, sets) = conn_sets("mongo_source_across_kills");
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(8 * 60));
        let seed = seed();
        eprintln!("seed {seed}");
        let mut rnd = Rand::new(seed);
        let c = client(&set.uri, |_| {});
        let db = crate::db_name("src_kills", &set);
        drop_db(&c, &ctx, &db);
        let docs: Vec<D> = (0..2000i64)
            .map(|i| doc! {"_id" => i, "v" => 0i64, "pad" => "x".repeat((i % 50) as usize)})
            .collect();
        insert(&c, &ctx, &db, "c", docs);
        let store = format!("mongo-kills-{}-{}", std::process::id(), set.name);
        let mem = akit_sync::testconn::memory_store(&store);
        mem.reset();
        let dir = TempDir::new(&format!("src-kills-{}", set.name));
        let pipeline = format!(
            r#"{{"name": "p", "checkpoint_interval": "1ms", "queue": {{"max_records": {}}},
            "source": {{"module": "mongo", "params": {}, "database": {db:?}, "batch_size": {}, "max_await": "50ms"}}}},
            "sinks": [{{"name": "s", "batch": {{"max_records": 50, "max_wait": "1ms"}},
              "sink": {{"module": "memory", "params": {{"store": {store:?}, "max_records": 1000000}}}}}}]}}"#,
            20 + rnd.below(200),
            conn_json(&conn(&set, false, false)),
            1 + rnd.below(300),
        );
        let cfg = sync_config(dir.path(), &pipeline);
        akit_sync::check(Some(&cfg), &registry()).unwrap();

        const OPS: i64 = 3000;
        let wrote = Arc::new(AtomicI64::new(0));
        let werr = Arc::new(Mutex::new(None::<String>));
        let writing = {
            let (c, ctx, db) = (c.clone(), ctx.clone(), db.clone());
            let (wrote, werr) = (Arc::clone(&wrote), Arc::clone(&werr));
            let mut r = Rand::new(seed ^ 10);
            std::thread::spawn(move || {
                for n in 1..=OPS {
                    let id = r.below(2500) as i64;
                    let cmd = match r.below(4) {
                        0 => doc! {"delete" => "c", "deletes" => vec![
                        doc!{"q" => doc!{"_id" => id}, "limit" => 1i32}]},
                        1 => doc! {"update" => "c", "updates" => vec![
                        doc!{"q" => doc!{"_id" => id}, "u" => doc!{"_id" => id, "v" => n, "replaced" => true}, "upsert" => true}]},
                        _ => doc! {"update" => "c", "updates" => vec![
                        doc!{"q" => doc!{"_id" => id}, "u" => doc!{"$set" => doc!{"v" => n}}, "upsert" => true}]},
                    };
                    if let Err(e) = c.run(&ctx, None, &db, &cmd, &[]) {
                        *werr.lock().unwrap() = Some(e.to_string());
                        return;
                    }
                    wrote.store(n, Ordering::Release);
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
        };

        let mut kills = 0;
        let mut round = 0;
        while (wrote.load(Ordering::Acquire) < OPS && !writing.is_finished()) || round < 20 {
            round += 1;
            let at = Point::ALL[rnd.below(Point::ALL.len() as u64) as usize];
            let nth = 1 + rnd.below(300) as i32;
            let hits = Arc::new(AtomicI32::new(0));
            let rt = Runtime::new(Options {
                registry: registry(),
                crash: Some(Arc::new(move |_, p| {
                    p == at && hits.fetch_add(1, Ordering::AcqRel) + 1 == nth
                })),
                ..Options::default()
            });
            rt.apply(Some(&cfg)).unwrap();
            let wait = Duration::from_millis(100 + rnd.below(400));
            if rt.wait(wait, |st| st.iter().any(|s| s.state == "killed")) {
                kills += 1;
            }
            rt.close(Duration::from_secs(30));
            assert!(!ctx.is_done(), "the hang guard: round {round}");
        }
        writing.join().unwrap();
        if let Some(e) = werr.lock().unwrap().take() {
            panic!("the writes: {e}");
        }

        let mut want = BTreeMap::new();
        for d in crate::docs_raw(&c, &ctx, &db, "c") {
            let id = Raw(&d).lookup("_id").and_then(|v| v.int()).unwrap();
            want.insert(id.to_string(), Raw(&d).to_string());
        }
        let rt = Runtime::new(Options {
            registry: registry(),
            ..Options::default()
        });
        rt.apply(Some(&cfg)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3 * 60); // a hang guard
        loop {
            let mut got = BTreeMap::new();
            for r in mem.records() {
                match r.op {
                    Some(Op::Delete) => {
                        got.remove(&rec_id(&r));
                    }
                    Some(Op::Insert | Op::Update) => {
                        let mut b = String::new();
                        akit_sync::append_plain(&mut b, &r.after).unwrap();
                        got.insert(rec_id(&r), b);
                    }
                    _ => {}
                }
            }
            if got == want {
                break;
            }
            if Instant::now() > deadline {
                let mut diff: Vec<String> = want
                    .iter()
                    .filter(|(k, v)| got.get(*k) != Some(*v))
                    .map(|(k, v)| format!("{k}: {:?}, want {v:?}", got.get(k)))
                    .collect();
                diff.extend(
                    got.keys()
                        .filter(|k| !want.contains_key(*k))
                        .map(|k| format!("{k}: not in the collection")),
                );
                panic!(
                    "{} differences, {} documents: {}",
                    diff.len(),
                    want.len(),
                    diff[..diff.len().min(10)].join("; ")
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        rt.close(Duration::from_secs(30));
        eprintln!(
            "{} documents, {OPS} changes, {} records kept across {kills} kills",
            want.len(),
            mem.len()
        );
        mem.reset();
        drop_db(&c, &ctx, &db);
        c.close();
    }
}

/// fit's `TestMongoSourceJob`: a collection split into ranges of `_id` and read: every document
/// once.
#[test]
fn mongo_source_job() {
    let (_serial, sets) = conn_sets("mongo_source_job");
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = client(&set.uri, |_| {});
        let db = crate::db_name("src_job", &set);
        drop_db(&c, &ctx, &db);
        const N: usize = 5000;
        let docs: Vec<D> = (0..N).map(|i| doc! {"_id" => format!("k{i:05}")}).collect();
        insert(&c, &ctx, &db, "c", docs);
        insert(&c, &ctx, &db, "d", vec![doc! {"_id" => 1i64}]);
        let src = source(&conf(&set, |p| {
            p.database.clone_from(&db);
            p.chunk_documents = 700;
        }));
        let ch = src.chunker().unwrap();
        let plan = ch.chunks(&ctx).unwrap();
        assert!(
            plan.len() >= 4 && plan.last().unwrap().namespace == format!("{db}.d"),
            "the plan {plan:?}"
        );
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for chunk in &plan {
            ch.read_chunk(&ctx, chunk, None, &mut |r| {
                *seen
                    .entry(format!("{}/{}", r.namespace, rec_id(&r)))
                    .or_default() += 1;
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(seen.len(), N + 1, "documents read");
        for (k, v) in &seen {
            assert_eq!(*v, 1, "{k} read {v} times");
        }
        eprintln!("{} chunks", plan.len());
        drop_db(&c, &ctx, &db);
        c.close();
    }
}

/// fit's `TestMongoSourceStartHandover`: the source started again and again while documents are
/// written with w:majority reads each, by the snapshot or by the stream. The stream's start can
/// be past a write the primary has applied and a majority not yet; a snapshot read at the
/// majority's point before it got there missed such a write.
#[test]
fn mongo_source_start_handover() {
    let (_serial, sets) = conn_sets("mongo_source_start_handover");
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = client(&set.uri, |_| {});
        let db = crate::db_name("src_handover", &set);
        const TOTAL: i64 = 40;
        for round in 0..40u64 {
            drop_db(&c, &ctx, &db);
            run(&c, &ctx, &db, &doc! {"create" => "c"});
            let src = source(&conf(&set, |p| p.database.clone_from(&db)));
            let writing = {
                let (c, ctx, db) = (c.clone(), ctx.clone(), db.clone());
                std::thread::spawn(move || {
                    for i in 0..TOTAL {
                        run(&c, &ctx, &db, &ins(i));
                    }
                })
            };
            std::thread::sleep(Duration::from_millis(round % 8));
            let mut r = run_source(src, None, &ctx);
            let mut seen = BTreeSet::new();
            let until = Instant::now() + Duration::from_secs(60);
            while (seen.len() as i64) < TOTAL {
                match r.next(until) {
                    Some(rec) => {
                        seen.insert(rec_id(&rec));
                    }
                    None => {
                        let missing: Vec<i64> = (0..TOTAL)
                            .filter(|i| !seen.contains(&i.to_string()))
                            .collect();
                        panic!(
                            "round {round}: {} of {TOTAL} documents read, missing {missing:?}; the source: {:?}",
                            seen.len(),
                            r.done
                        );
                    }
                }
            }
            writing.join().unwrap();
            let _ = r.stop();
        }
        drop_db(&c, &ctx, &db);
        c.close();
    }
}
