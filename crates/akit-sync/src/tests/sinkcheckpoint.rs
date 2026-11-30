//! fit's `sync/sinkcheckpoint_test.go`, ported (I198, fit's I191): a sink that keeps the
//! checkpoint itself, written with the records it covers as one transaction would. Killed at
//! random points, the commit before the file's checkpoint among them, every record reaches it
//! once; the sink's position ahead of the file's is taken, as is the sinks' when the file is
//! lost; a sink that keeps none beside it, or two keeping different positions, leave the file
//! serving; a sink failing to read its position retries the run; a job in chunks does not ask;
//! a pipeline stopped while its sink reads stops. fit's reset and position set by hand come with
//! the Admin API (I195). Every wait has a deadline.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::*;
use crate::Sink;

/// A keeper sink's server: the records written and the checkpoint, changed together, as one
/// transaction would (fit's `keptDB`).
#[derive(Default)]
struct KeptDb {
    recs: Vec<Arc<Record>>,
    pos: Option<String>,
    lineage: String,
    err: Option<String>,
    reads: usize,
    /// A read waits for its context's end.
    block: bool,
}

fn kept_dbs() -> &'static Mutex<BTreeMap<String, KeptDb>> {
    static D: OnceLock<Mutex<BTreeMap<String, KeptDb>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Runs `f` on the server `name`.
fn kept<R>(name: &str, f: impl FnOnce(&mut KeptDb) -> R) -> R {
    f(kept_dbs()
        .lock()
        .unwrap()
        .entry(name.to_owned())
        .or_default())
}

fn kept_ids(name: &str) -> Vec<i64> {
    kept(name, |db| ids(&db.recs))
}

/// A server of the test's own, removed when it is dropped (fit's `keeperName`).
struct DbName(String);

impl DbName {
    fn new(test: &str) -> DbName {
        static N: AtomicU64 = AtomicU64::new(0);
        DbName(format!("{test}-{}", N.fetch_add(1, Ordering::Relaxed)))
    }
}

impl Drop for DbName {
    fn drop(&mut self) {
        kept_dbs().lock().unwrap().remove(&self.0);
    }
}

/// A sink of the tests' that keeps the checkpoint when its params say `keep` (fit's `keeper`).
struct Keeper {
    db: String,
    keep: bool,
    /// What `read_checkpoint` was told, and a source transaction's records not committed yet.
    run: Mutex<(String, String, Vec<Arc<Record>>)>,
}

impl Sink for Keeper {
    fn write(&self, _: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut run = self.run.lock().unwrap();
        let (pipeline, lineage, held) = &mut *run;
        kept(&self.db, |db| {
            if let (Some(h), Some(b)) = (held.first(), batch.first())
                && (b.tx.first || b.tx.id != h.tx.id)
            {
                // The run went back to its checkpoint.
                held.clear();
            }
            let mut list = std::mem::take(held);
            list.extend(batch.iter().cloned());
            let mut cut = list.len();
            while cut > 0 && !list[cut - 1].boundary() {
                cut -= 1;
            }
            *held = list.split_off(cut);
            if !pipeline.is_empty() {
                for r in &list {
                    if r.position.is_some() && r.boundary() {
                        db.pos.clone_from(&r.position);
                        db.lineage.clone_from(lineage);
                    }
                }
            }
            db.recs.extend(list);
        });
        Ok(())
    }

    fn keeps_checkpoint(&self) -> bool {
        self.keep
    }

    fn read_checkpoint(
        &self,
        ctx: &Ctx,
        pipeline: &str,
        lineage: &str,
    ) -> Result<Option<(String, String)>, String> {
        if kept(&self.db, |db| {
            db.reads += 1;
            db.block
        }) {
            assert!(ctx.wait(T), "the read was not cancelled");
            return Err("cancelled".into());
        }
        if let Some(e) = kept(&self.db, |db| db.err.clone()) {
            return Err(e);
        }
        *self.run.lock().unwrap() = (pipeline.to_owned(), lineage.to_owned(), Vec::new());
        Ok(kept(&self.db, |db| {
            db.pos.clone().map(|p| (p, db.lineage.clone()))
        }))
    }
}

fn keeper_registry() -> Registry {
    registry().sink("keeper", |p| {
        Ok(Arc::new(Keeper {
            db: match p.and_then(|p| p.get("db")) {
                Some(Params::String(s)) => s.clone(),
                _ => String::new(),
            },
            keep: matches!(p.and_then(|p| p.get("keep")), Some(Params::Bool(true))),
            run: Mutex::new((String::new(), String::new(), Vec::new())),
        }) as Arc<dyn Sink>)
    })
}

fn keeper_options(crash: Option<crate::runtime::CrashHook>) -> Options {
    Options {
        registry: keeper_registry(),
        log: Some(Arc::new(|_, _| {})),
        crash,
        ..Options::default()
    }
}

fn keeper_config(dir: &str, pipeline: &str) -> akit_config::sync::Sync {
    let src = format!(r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{pipeline}]}}}}"#);
    let c = akit_config::from_json(&src, None).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let s = c.sync.unwrap();
    check(Some(&s), &keeper_registry()).unwrap();
    s
}

/// Fails unless `got` holds 0..n-1 once each, in order (fit's `checkOnce`).
fn check_once(got: &[i64], n: i64) {
    assert_eq!(got.len(), usize::try_from(n).unwrap(), "{got:?}");
    for (i, id) in got.iter().enumerate() {
        assert_eq!(*id, i64::try_from(i).unwrap(), "record {i}: {got:?}");
    }
}

/// Waits until `cond` holds, `T` at most.
fn wait_for(rt: &Runtime, what: &str, mut cond: impl FnMut(&[Status]) -> bool) {
    assert!(rt.wait(T, &mut cond), "timed out waiting for {what}");
}

fn finished_with(rt: &Runtime, db: &str, n: usize, what: &str) {
    wait_for(rt, what, |all| {
        all.iter().any(|s| s.name == "p" && s.state == "finished") && kept_ids(db).len() == n
    });
}

/// fit's `TestSinkCheckpointAcrossKills`: a pipeline whose sink keeps the checkpoint, killed
/// at points taken in turn, after the sink's write and before the file's checkpoint among
/// them, and started again each time: every record reaches the sink once.
#[test]
fn sink_checkpoint_across_kills() {
    for mode in ["stream", "once"] {
        const N: i64 = 400;
        let db = DbName::new("kills");
        let dir = TempDir::new();
        let cfg = keeper_config(
            &dir.s(),
            &format!(
                r#"{{"name": "p", "mode": {mode:?}, "checkpoint_interval": "1ms", "queue": {{"max_records": 30}},
				"source": {{"module": "generate", "params": {{"records": {N}, "tx_size": 3}}}},
				"sinks": [{{"name": "k", "batch": {{"max_records": 7, "max_wait": "1ms"}}, "sink": {{"module": "keeper", "params": {{"db": {:?}, "keep": true}}}}}}]}}"#,
                db.0
            ),
        );
        let points = [
            Point::Written,
            Point::Acknowledged,
            Point::CheckpointWritten,
            Point::CheckpointSaved,
            Point::Dispatched,
        ];
        let mut rnd = Rand(u64::try_from(mode.len()).unwrap() * 7 + 1);
        let mut i = 0usize;
        loop {
            let at = points[i % points.len()];
            let nth = 1 + u32::try_from(rnd.below(20)).unwrap();
            let seen = Arc::new(AtomicUsize::new(0));
            let rt = Runtime::new(keeper_options(Some(Arc::new(move |_: &str, p: Point| {
                p == at && seen.fetch_add(1, Ordering::AcqRel) + 1 == nth as usize
            }))));
            rt.apply(Some(&cfg)).unwrap();
            wait_for(&rt, "the pipeline", |all| {
                all.iter()
                    .any(|s| s.name == "p" && (s.state == "killed" || s.state == "finished"))
            });
            let st = state(&rt, "p").state;
            rt.close(T);
            if st == "finished" {
                break;
            }
            i += 1;
            assert!(i < 1000, "{mode}: never finished");
        }
        check_once(&kept_ids(&db.0), N);
    }
}

/// fit's `TestSinkCheckpointLineage`, but for the reset and the position set by hand, which come
/// with the Admin API (I195): the sink's checkpoint is of the file's lineage; the sink ahead of
/// the file, as after a crash between them, is where the run starts; a stream whose file is
/// lost takes the sink's; a file of no position and no lineage gets one.
#[test]
fn sink_checkpoint_lineage() {
    let db = DbName::new("lineage");
    let dir = TempDir::new();
    let pipeline = |n: i64| {
        format!(
            r#"{{"name": "p", "checkpoint_interval": "1ms",
		"source": {{"module": "generate", "params": {{"records": {n}}}}},
		"sinks": [{{"name": "k", "batch": {{"max_wait": "1ms"}}, "sink": {{"module": "keeper", "params": {{"db": {:?}, "keep": true}}}}}}]}}"#,
            db.0
        )
    };
    let rt = Runtime::new(keeper_options(None));
    rt.apply(Some(&keeper_config(&dir.s(), &pipeline(10))))
        .unwrap();
    finished_with(&rt, &db.0, 10, "the run");
    check_once(&kept_ids(&db.0), 10);
    let c = read_checkpoint(&dir.path().join("p.json")).unwrap();
    let lineage = kept(&db.0, |db| db.lineage.clone());
    assert!(
        c.lineage.as_deref().is_some_and(|l| l.len() == 32)
            && c.lineage.as_deref() == Some(&*lineage),
        "{c:?}; the sink's {lineage}"
    );
    assert_eq!(c.position.as_deref(), Some(r#"{"n":10}"#));

    // The sink ahead of the file, as after a crash between them: the run starts from the sink's.
    kept(&db.0, |db| db.pos = Some(r#"{"n": 12}"#.into()));
    let cfg2 = keeper_config(&dir.s(), &pipeline(15));
    rt.apply(Some(&cfg2)).unwrap();
    finished_with(&rt, &db.0, 13, "the run from 12");
    let got = kept_ids(&db.0);
    assert_eq!((got[10], got[12]), (12, 14), "{got:?}");
    rt.close(T);

    // The file lost: the stream starts from the sink's, and keeps its lineage from then on.
    std::fs::remove_file(dir.path().join("p.json")).unwrap();
    kept(&db.0, |db| {
        db.recs.clear();
        db.pos = Some(r#"{"n":13}"#.into());
    });
    let rt = Runtime::new(keeper_options(None));
    rt.apply(Some(&cfg2)).unwrap();
    finished_with(&rt, &db.0, 2, "the run from 13");
    assert_eq!(kept_ids(&db.0)[0], 13);
    let c = read_checkpoint(&dir.path().join("p.json")).unwrap();
    assert_eq!(
        c.lineage.as_deref(),
        Some(&*kept(&db.0, |db| db.lineage.clone()))
    );
    rt.close(T);

    // A file of no position and no lineage: the sink's position is of another lineage, the run
    // starts anew under a new one.
    std::fs::write(
        dir.path().join("p.json"),
        r#"{"version": 1, "pipeline": "p"}"#,
    )
    .unwrap();
    kept(&db.0, |db| db.recs.clear());
    let rt = Runtime::new(keeper_options(None));
    rt.apply(Some(&cfg2)).unwrap();
    finished_with(&rt, &db.0, 15, "a run anew");
    let c = read_checkpoint(&dir.path().join("p.json")).unwrap();
    assert!(c.lineage.as_deref().is_some_and(|l| l != lineage), "{c:?}");
    rt.close(T);
}

/// fit's `TestSinkCheckpointNotShared`: with a sink that keeps no checkpoint beside one that
/// does, or two keeping different positions, the file serves.
#[test]
fn sink_checkpoint_not_shared() {
    for second in ["memory", "keeper-off", "keeper"] {
        let (db, db2) = (DbName::new("shared"), DbName::new("shared2"));
        let (_s, sn) = mem_store("shared");
        let dir = TempDir::new();
        let other = match second {
            "keeper-off" => format!(r#"{{"module": "keeper", "params": {{"db": {:?}}}}}"#, db2.0),
            "keeper" => format!(
                r#"{{"module": "keeper", "params": {{"db": {:?}, "keep": true}}}}"#,
                db2.0
            ),
            _ => format!(r#"{{"module": "memory", "params": {{"store": {sn:?}}}}}"#),
        };
        let cfg = |n: i64| {
            keeper_config(
                &dir.s(),
                &format!(
                    r#"{{"name": "p", "checkpoint_interval": "1ms", "source": {{"module": "generate", "params": {{"records": {n}}}}},
				"sinks": [{{"name": "k", "batch": {{"max_wait": "1ms"}}, "sink": {{"module": "keeper", "params": {{"db": {:?}, "keep": true}}}}}},
				{{"name": "o", "batch": {{"max_wait": "1ms"}}, "sink": {other}}}]}}"#,
                    db.0
                ),
            )
        };
        let rt = Runtime::new(keeper_options(None));
        rt.apply(Some(&cfg(10))).unwrap();
        finished_with(&rt, &db.0, 10, "the run");
        kept(&db.0, |db| db.pos = Some(r#"{"n":12}"#.into()));
        rt.apply(Some(&cfg(15))).unwrap();
        finished_with(&rt, &db.0, 15, "the run from the file");
        check_once(&kept_ids(&db.0), 15);
        rt.close(T);
    }
}

/// fit's `TestSinkCheckpointErrors`: a sink failing to read its checkpoint, or keeping one that
/// is not JSON, retries the pipeline; a job in chunks does not ask.
#[test]
fn sink_checkpoint_errors() {
    let db = DbName::new("errors");
    kept(&db.0, |db| db.err = Some("the server is down".into()));
    let dir = TempDir::new();
    let sink = format!(
        r#""sinks": [{{"name": "k", "batch": {{"max_wait": "1ms"}}, "sink": {{"module": "keeper", "params": {{"db": {:?}, "keep": true}}}}}}]"#,
        db.0
    );
    let rt = Runtime::new(keeper_options(None));
    rt.apply(Some(&keeper_config(
        &dir.s(),
        &format!(
            r#"{{"name": "p", "retry": {{"backoff": "1ms"}}, "source": {{"module": "generate", "params": {{"records": 3}}}}, {sink}}}"#
        ),
    )))
    .unwrap();
    wait_for(&rt, "the retry", |all| {
        all.iter().any(|s| {
            s.name == "p"
                && s.state == "retrying"
                && s.error
                    .as_deref()
                    .is_some_and(|e| e.contains("the server is down"))
        })
    });
    kept(&db.0, |db| {
        db.err = None;
        db.pos = Some("{".into());
        db.lineage = "x".into();
    });
    std::fs::write(
        dir.path().join("p.json"),
        r#"{"version": 1, "pipeline": "p", "lineage": "x"}"#,
    )
    .unwrap();
    wait_for(&rt, "a retry of the position", |all| {
        all.iter().any(|s| {
            s.name == "p"
                && s.error
                    .as_deref()
                    .is_some_and(|e| e.contains("sink k's checkpoint"))
        })
    });
    kept(&db.0, |db| db.pos = None);
    finished_with(&rt, &db.0, 3, "the run");
    check_once(&kept_ids(&db.0), 3);
    rt.close(T);

    // A job in chunks keeps to its file.
    kept(&db.0, |db| {
        db.recs.clear();
        db.reads = 0;
    });
    let dir = TempDir::new();
    let rt = Runtime::new(keeper_options(None));
    rt.apply(Some(&keeper_config(
        &dir.s(),
        &format!(
            r#"{{"name": "p", "mode": "once", "source": {{"module": "generate", "params": {{"records": 20, "chunk_records": 5}}}}, {sink}}}"#
        ),
    )))
    .unwrap();
    finished_with(&rt, &db.0, 20, "the job");
    assert_eq!(kept(&db.0, |db| db.reads), 0);
    rt.close(T);
}

/// fit's `TestSinkCheckpointStops`: a pipeline stopped while its sink reads its checkpoint
/// stops.
#[test]
fn sink_checkpoint_stops() {
    let db = DbName::new("stops");
    kept(&db.0, |db| db.block = true);
    let dir = TempDir::new();
    let rt = Runtime::new(keeper_options(None));
    rt.apply(Some(&keeper_config(
        &dir.s(),
        &format!(
            r#"{{"name": "p", "source": {{"module": "generate", "params": {{"records": 3}}}},
		"sinks": [{{"name": "k", "sink": {{"module": "keeper", "params": {{"db": {:?}, "keep": true}}}}}}]}}"#,
            db.0
        ),
    )))
    .unwrap();
    let until = Instant::now() + T;
    while kept(&db.0, |db| db.reads) == 0 {
        assert!(Instant::now() < until, "the sink was not read");
        std::thread::yield_now();
    }
    let t0 = Instant::now();
    rt.close(T);
    assert!(t0.elapsed() < T, "the stop waited for the read");
}

/// A record's lineage is its checkpoint's, as the sinks see it.
#[test]
fn records_carry_the_lineage() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("lineage-records");
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[format!(
            r#"{{"name": "p", "checkpoint_interval": "1ms", "source": {{"module": "generate", "params": {{"records": 3}}}},
		"sinks": [{{"name": "m", "batch": {{"max_wait": "1ms"}}, "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}}}]}}"#
        )],
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    rt.close(T);
    let c = read_checkpoint(&dir.path().join("p.json")).unwrap();
    let l = c.lineage.expect("a stream's checkpoint has a lineage");
    let recs = s.records();
    assert_eq!(recs.len(), 3);
    assert!(recs.iter().all(|r| r.lineage() == Some(l.as_str())));
}
