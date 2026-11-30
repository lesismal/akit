//! fit's `sync/pipeline_test.go`, ported (I170): records flow from `generate` to two sinks and
//! the checkpoint is the minimum both acknowledged; a sink failing mid-batch; crashes at the six
//! named points lose nothing and replay only after the checkpoint, never inside a transaction; a
//! full queue stops the source; `once`; `on_error`; transforms; a source failing; a reload
//! restarting only what changed; the module check; the checkpoint file refused; `stdout`; the
//! role. Every wait has a deadline, and waits on the runtime's events, not on a timer.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use akit_config::value::Value as Params;

use crate::testconn::{MemStore, generate_record, memory_store, set_stdout};
use crate::{
    Ctx, Options, Point, Record, Registry, Run, Runtime, Source, Status, Transform, WriteError,
    check, read_checkpoint,
};

/// The longest any test waits for anything.
const T: Duration = Duration::from_secs(30);

/// A directory of the test's own, removed when it is dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn s(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn param_i64(p: Option<&Params>, name: &str) -> i64 {
    p.and_then(|p| p.get(name))
        .and_then(|v| match v {
            Params::Number(n) => n.parse().ok(),
            _ => None,
        })
        .unwrap_or(0)
}

/// The test's transform: drops, splits or fails records by their id.
struct TestTransform {
    drop: i64,
    split: i64,
    fail: i64,
}

impl Transform for TestTransform {
    fn apply(&mut self, r: Arc<Record>, emit: &mut dyn FnMut(Arc<Record>)) -> Result<(), String> {
        let id = key_id(&r);
        if self.drop > 0 && id % self.drop == 0 {
            return Ok(());
        }
        if self.fail > 0 && id == self.fail {
            return Err(format!("record {id} refused"));
        }
        if self.split > 0 && id % self.split == 0 {
            let mut c = (*r).clone();
            c.namespace.push_str(".copy");
            emit(r);
            emit(Arc::new(c));
            return Ok(());
        }
        emit(r);
        Ok(())
    }
}

static FLAKY_FAILS: AtomicI32 = AtomicI32::new(0);
/// Held by the tests that set `FLAKY_FAILS`, which the tests' threads share.
static FLAKY_LOCK: Mutex<()> = Mutex::new(());

/// The test's source: `generate`'s records, failing once after `fail_at` of them for as many
/// times as `FLAKY_FAILS` says.
struct Flaky {
    records: u64,
    fail_at: u64,
}

impl Source for Flaky {
    fn run(&self, _ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut n: u64 = run
            .from
            .as_deref()
            .and_then(|p| p.strip_prefix("{\"n\":")?.strip_suffix('}')?.parse().ok())
            .unwrap_or(0);
        let mut emitted = 0;
        while n < self.records {
            emitted += 1;
            if emitted > self.fail_at && FLAKY_FAILS.fetch_sub(1, Ordering::AcqRel) > 0 {
                return Err("the connection broke".into());
            }
            run.emit(generate_record("", n, self.records, 1))
                .map_err(|e| e.to_string())?;
            n += 1;
        }
        Ok(())
    }
}

/// The positions the `acked` source was told of, and whether it was told while emitting.
static ACKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The test's source of [`Source::acknowledged`] and [`Origin`]: `generate`'s records, each with
/// its number as its origin, the positions it is told of kept in `ACKED`.
struct Acked {
    records: u64,
}

impl Source for Acked {
    fn run(&self, _ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        for n in 0..self.records {
            let mut r = generate_record("", n, self.records, 1);
            r.origin = crate::Origin {
                stream: "gen".to_owned(),
                n: [n, 0, 0, 0],
            };
            run.emit(r).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn acknowledged(&self, position: &str) {
        ACKED.lock().unwrap().push(position.to_owned());
    }
}

/// The confirms the `confirming` source was told, in order.
static CONFIRMED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The test's source that keeps what it is told is saved (fit's `Confirmer`): `generate`'s
/// records.
struct Confirming(u64);

impl Source for Confirming {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        Flaky {
            records: self.0,
            fail_at: u64::MAX,
        }
        .run(ctx, run)
    }

    fn confirm(&self, position: &str) {
        CONFIRMED.lock().unwrap().push(position.to_owned());
    }
}

fn registry() -> Registry {
    Registry::standard()
        .source("confirming", |p| {
            Ok(
                Arc::new(Confirming(u64::try_from(param_i64(p, "records")).unwrap()))
                    as Arc<dyn Source>,
            )
        })
        .source("acked", |p| {
            Ok(Arc::new(Acked {
                records: u64::try_from(param_i64(p, "records")).unwrap(),
            }) as Arc<dyn Source>)
        })
        .transform("test", |p| {
            Ok(Box::new(TestTransform {
                drop: param_i64(p, "drop"),
                split: param_i64(p, "split"),
                fail: param_i64(p, "fail"),
            }) as Box<dyn Transform>)
        })
        .source("flaky", |p| {
            Ok(Arc::new(Flaky {
                records: u64::try_from(param_i64(p, "records")).unwrap(),
                fail_at: u64::try_from(param_i64(p, "fail_at")).unwrap(),
            }) as Arc<dyn Source>)
        })
}

fn options() -> Options {
    Options {
        registry: registry(),
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    }
}

fn runtime() -> Runtime {
    Runtime::new(options())
}

fn key_id(r: &Record) -> i64 {
    r.key.get("id").map_or(-1, crate::Value::as_int)
}

/// A config of `pipelines`, checked as `akit validate` checks it.
fn sync_config(dir: &str, pipelines: &[String]) -> akit_config::sync::Sync {
    let src = format!(
        r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{}]}}}}"#,
        pipelines.join(",")
    );
    let c = akit_config::from_json(&src, None).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let s = c.sync.unwrap();
    check(Some(&s), &registry()).unwrap();
    s
}

fn state(rt: &Runtime, name: &str) -> Status {
    rt.pipeline(name).unwrap()
}

fn wait_state(rt: &Runtime, name: &str, want: &str) {
    assert!(
        rt.wait(T, |all| all
            .iter()
            .any(|s| s.name == name && s.state == want)),
        "timed out waiting for {name} to be {want}: {:?}",
        rt.pipeline(name)
    );
}

/// The count a generate pipeline's checkpoint file holds; 0 with none.
fn saved_n(dir: &Path, name: &str) -> u64 {
    let path = dir.join(format!("{name}.json"));
    if !path.exists() {
        return 0;
    }
    let l = read_checkpoint(&path).unwrap();
    pos_n(l.position.as_deref())
}

fn pos_n(p: Option<&str>) -> u64 {
    p.and_then(|p| p.strip_prefix("{\"n\":")?.strip_suffix('}')?.parse().ok())
        .unwrap_or(0)
}

fn mem_store(test: &str) -> (Arc<MemStore>, String) {
    static N: AtomicU64 = AtomicU64::new(0);
    let name = format!("{test}-{}", N.fetch_add(1, Ordering::Relaxed));
    let s = memory_store(&name);
    s.reset();
    (s, name)
}

fn ids(recs: &[Arc<Record>]) -> Vec<i64> {
    recs.iter().map(|r| key_id(r)).collect()
}

/// Fails unless `recs` hold 0..n-1 once each, in order.
fn check_exactly_once(recs: &[Arc<Record>], n: i64) {
    let got = ids(recs);
    assert_eq!(got.len(), usize::try_from(n).unwrap(), "{got:?}");
    for (i, id) in got.iter().enumerate() {
        assert_eq!(*id, i64::try_from(i).unwrap(), "record {i}");
    }
}

/// A flag a sink's hook waits on, or its context's end.
#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    cv: Condvar,
}

impl Gate {
    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }

    /// Waits until the gate opens or `ctx` is done, `T` at most; true when it opened.
    fn wait(self: &Arc<Gate>, ctx: &Ctx) -> bool {
        let g = Arc::clone(self);
        ctx.on_cancel(move || {
            let _l = g.open.lock().unwrap();
            g.cv.notify_all();
        });
        let until = Instant::now() + T;
        let mut open = self.open.lock().unwrap();
        while !*open && !ctx.is_done() {
            let left = until.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "the gate stayed shut");
            open = self.cv.wait_timeout(open, left).unwrap().0;
        }
        *open
    }
}

/// fit's `TestTwoSinksCheckpointIsTheMinimum`.
#[test]
fn two_sinks_checkpoint_is_the_minimum() {
    let dir = TempDir::new();
    let (a, an) = mem_store("two-a");
    let (b, bn) = mem_store("two-b");
    let release = Arc::new(Gate::default());
    let r2 = Arc::clone(&release);
    b.set_hook(Some(Arc::new(move |ctx: &Ctx, batch: &[Arc<Record>]| {
        for r in batch {
            if key_id(r) >= 300 && !r2.wait(ctx) {
                return Err(WriteError::whole("context canceled"));
            }
        }
        Ok(())
    })));
    let rt = runtime();
    let c = sync_config(
        &dir.s(),
        &[format!(
            r#"{{"name": "p", "mode": "once", "checkpoint_interval": "10ms",
		"source": {{"module": "generate", "params": {{"records": 1000, "tx_size": 10}}}},
		"queue": {{"max_records": 2000}},
		"sinks": [{{"name": "a", "sink": {{"module": "memory", "params": {{"store": {an:?}}}}}, "batch": {{"max_records": 7, "max_wait": "1ms"}}}},
		          {{"name": "b", "sink": {{"module": "memory", "params": {{"store": {bn:?}}}}}, "batch": {{"max_records": 50}}}}]}}"#
        )],
    );
    rt.apply(Some(&c)).unwrap();
    assert!(a.wait_len(1000, T), "sink a has {} records", a.len());
    // b acknowledged up to 300 and holds the rest: the checkpoint gets there, and no further.
    assert!(
        rt.wait(T, |s| s.first().and_then(|s| s.checkpoint.as_deref())
            == Some(r#"{"n":300}"#)),
        "{:?}",
        state(&rt, "p")
    );
    let n = saved_n(dir.path(), "p");
    assert!(
        n <= 300 && n % 10 == 0,
        "the checkpoint is at {n}, past b's 300 or inside a transaction"
    );
    assert_eq!(n, 300);
    release.open();
    wait_state(&rt, "p", "finished");
    assert_eq!(saved_n(dir.path(), "p"), 1000);
    check_exactly_once(&a.records(), 1000);
    check_exactly_once(&b.records(), 1000);
    rt.close(T);
}

/// fit's `TestSinkFailsMidBatch`.
#[test]
fn sink_fails_mid_batch() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("midbatch");
    let calls = Arc::new(AtomicUsize::new(0));
    let c2 = Arc::clone(&calls);
    s.set_hook(Some(Arc::new(move |_: &Ctx, _: &[Arc<Record>]| {
        match c2.fetch_add(1, Ordering::AcqRel) + 1 {
            1 => Err(WriteError::at(3, "record 3 conflicts")),
            2 | 3 => Err(WriteError::whole("the server is gone")),
            _ => Ok(()),
        }
    })));
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[format!(
            r#"{{"name": "p", "mode": "once",
		"source": {{"module": "generate", "params": {{"records": 200, "tx_size": 4}}}},
		"retry": {{"max_attempts": 5, "backoff": "1ms"}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_records": 10, "max_wait": "1ms"}}}}]}}"#
        )],
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    check_exactly_once(&s.records(), 200);
    assert!(calls.load(Ordering::Acquire) >= 4);
    rt.close(T);
}

/// A small random number generator for the crash test (xorshift), seeded by the clock and
/// logged, so that a failing run can be told apart.
struct Rand(u64);

impl Rand {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// fit's `TestCrashAnywhere`: kills the pipeline at random points, as `kill -9` would, then
/// runs it again to its end: nothing is lost, only what came after the checkpoint saved before
/// the kill is written twice, and no checkpoint falls inside a transaction.
#[test]
fn crash_anywhere() {
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
        | 1;
    println!("seed {seed}");
    let mut rnd = Rand(seed);
    const TOTAL: u64 = 400;
    for round in 0..24 {
        let at = Point::ALL[round % Point::ALL.len()];
        let nth = 1 + rnd.below(60) as usize;
        let tx = 1 + rnd.below(9);
        let dir = TempDir::new();
        let (s, sn) = mem_store("crash");
        let pipeline = format!(
            r#"{{"name": "p", "mode": "once", "checkpoint_interval": "1ms",
			"source": {{"module": "generate", "params": {{"records": {TOTAL}, "tx_size": {tx}}}}},
			"queue": {{"max_records": {}}},
			"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_records": {}, "max_wait": "1ms"}}}}]}}"#,
            5 + rnd.below(100),
            1 + rnd.below(30)
        );
        let what = format!(
            "round {round}: {} at {nth}, seed {seed}\n{pipeline}",
            at.name()
        );
        let seen = Arc::new(AtomicUsize::new(0));
        let ckpts = Arc::new(Mutex::new(Vec::new()));
        let (seen2, ckpts2, path) = (
            Arc::clone(&seen),
            Arc::clone(&ckpts),
            dir.path().to_path_buf(),
        );
        let rt = Runtime::new(Options {
            crash: Some(Arc::new(move |_: &str, p: Point| {
                if p == Point::CheckpointSaved {
                    ckpts2.lock().unwrap().push(saved_n(&path, "p"));
                }
                p == at && seen2.fetch_add(1, Ordering::AcqRel) + 1 == nth
            })),
            ..options()
        });
        rt.apply(Some(&sync_config(
            &dir.s(),
            std::slice::from_ref(&pipeline),
        )))
        .unwrap();
        assert!(
            rt.wait(T, |all| all
                .iter()
                .any(|s| s.state == "killed" || s.state == "finished")),
            "{what}: {:?}",
            rt.status()
        );
        rt.close(T);
        let before = saved_n(dir.path(), "p");
        let first_run = s.len();
        for n in ckpts.lock().unwrap().iter() {
            assert!(
                n % tx == 0 || *n == TOTAL,
                "{what}: checkpoint {n} inside a transaction of {tx}"
            );
        }

        let rt = runtime();
        rt.apply(Some(&sync_config(
            &dir.s(),
            std::slice::from_ref(&pipeline),
        )))
        .unwrap();
        wait_state(&rt, "p", "finished");
        rt.close(T);
        let got = ids(&s.records());
        let mut count = std::collections::BTreeMap::<i64, usize>::new();
        for id in &got {
            *count.entry(*id).or_default() += 1;
        }
        for id in 0..TOTAL as i64 {
            let c = count.get(&id).copied().unwrap_or(0);
            assert!(
                c > 0,
                "{what}: record {id} was lost (checkpoint {before}, {first_run} written before the kill)"
            );
            assert!(
                (id as u64) >= before || c == 1,
                "{what}: record {id}, before the checkpoint {before}, was written {c} times"
            );
            assert!(c <= 2, "{what}: record {id} written {c} times");
        }
        assert_eq!(
            saved_n(dir.path(), "p"),
            TOTAL,
            "{what}: the final checkpoint"
        );
        // What the second run wrote starts at the checkpoint.
        if let Some(first) = got.get(first_run) {
            assert_eq!(
                *first as u64, before,
                "{what}: the second run started at {first}, the checkpoint was {before}"
            );
        }
        s.reset();
    }
}

/// fit's `TestStalledSinkHoldsTheSource`: a sink that never acknowledges stops the source at
/// the queue's bound, in records and in bytes, and a stop within a short grace ends it.
#[test]
fn stalled_sink_holds_the_source() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("stalled");
    s.set_hook(Some(Arc::new(|ctx: &Ctx, _: &[Arc<Record>]| {
        let _ = ctx.wait(T);
        Err(WriteError::whole("context canceled"))
    })));
    let by_records = Arc::new(AtomicUsize::new(0));
    let by_bytes = Arc::new(AtomicUsize::new(0));
    let (r2, b2) = (Arc::clone(&by_records), Arc::clone(&by_bytes));
    let rt = Runtime::new(Options {
        crash: Some(Arc::new(move |name: &str, p: Point| {
            if p == Point::Emitted {
                if name == "records" { &r2 } else { &b2 }.fetch_add(1, Ordering::AcqRel);
            }
            false
        })),
        ..options()
    });
    let size = generate_record("", 1, 0, 1).size();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[
            format!(
                r#"{{"name": "records", "source": {{"module": "generate"}}, "queue": {{"max_records": 50}},
			"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]}}"#
            ),
            format!(
                r#"{{"name": "bytes", "source": {{"module": "generate"}}, "queue": {{"max_bytes": {}}},
			"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]}}"#,
                20 * size
            ),
        ],
    )))
    .unwrap();
    // Each source waits for room, which a stalled sink never frees.
    assert!(
        rt.wait(T, |all| all.len() == 2
            && all.iter().all(|s| s.queue.waiting > 0)),
        "{:?}",
        rt.status()
    );
    let n = by_records.load(Ordering::Acquire);
    assert_eq!(
        n, 50,
        "{n} records emitted past a stalled sink, with max_records 50"
    );
    let n = by_bytes.load(Ordering::Acquire);
    assert!(
        (15..=21).contains(&n),
        "{n} records emitted past a stalled sink, with max_bytes for 20"
    );
    let st = state(&rt, "records");
    assert_eq!((st.queue.records, st.max_records), (50, 50));
    assert!(state(&rt, "bytes").queue.bytes <= 20 * size as u64);
    let start = Instant::now();
    rt.close(Duration::from_millis(100));
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "closing took {:?}",
        start.elapsed()
    );
    assert!(s.is_empty(), "a stalled sink kept records");
}

/// fit's `TestOnceAndRestart`.
#[test]
fn once_and_restart() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("once");
    let pipeline = format!(
        r#"{{"name": "job", "mode": "once", "source": {{"module": "generate", "params": {{"records": 100, "tx_size": 3}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}}}]}}"#
    );
    for _ in 0..2 {
        let rt = runtime();
        rt.apply(Some(&sync_config(
            &dir.s(),
            std::slice::from_ref(&pipeline),
        )))
        .unwrap();
        wait_state(&rt, "job", "finished");
        assert_eq!(
            state(&rt, "job").checkpoint.as_deref(),
            Some(r#"{"n":100}"#)
        );
        rt.close(T);
    }
    check_exactly_once(&s.records(), 100);
    let data = std::fs::read_to_string(dir.path().join("job.json")).unwrap();
    assert!(data.contains("\"version\": 1"), "{data}");
    assert!(data.starts_with("{\n  \"version\": 1,\n  \"pipeline\": \"job\",\n  \"position\": {\n    \"n\": 100\n  },\n  \"saved\": \""), "{data}");
}

/// A source is told each checkpoint once it is saved, never one not saved (fit's `Confirmer`).
#[test]
fn confirm_after_save() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("confirm");
    let pipeline = format!(
        r#"{{"name": "c", "mode": "once", "checkpoint_interval": "1ms", "source": {{"module": "confirming", "params": {{"records": 50}}}},
		"sinks": [{{"name": "m", "batch": {{"max_records": 3, "max_wait": "1ms"}}, "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}}}]}}"#
    );
    CONFIRMED.lock().unwrap().clear();
    let rt = runtime();
    rt.apply(Some(&sync_config(&dir.s(), &[pipeline]))).unwrap();
    wait_state(&rt, "c", "finished");
    rt.close(T);
    check_exactly_once(&s.records(), 50);
    let got = CONFIRMED.lock().unwrap().clone();
    assert_eq!(
        got.last().map(String::as_str),
        Some(r#"{"n":50}"#),
        "{got:?}"
    );
    let ns: Vec<u64> = got.iter().map(|p| pos_n(Some(p))).collect();
    assert!(ns.windows(2).all(|w| w[0] <= w[1]), "{ns:?}");
    assert_eq!(saved_n(dir.path(), "c"), 50);
}

fn failing(_: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
    match batch.iter().position(|r| key_id(r) == 7) {
        Some(i) => Err(WriteError::at(i, "a bad row")),
        None => Ok(()),
    }
}

fn on_error_pipeline(policy: &str, sink: &str, dl: Option<&str>) -> String {
    let extra = dl.map_or(String::new(), |d| {
        format!(
            r#", "dead_letter": {{"name": "dl", "sink": {{"module": "memory", "params": {{"store": {d:?}}}}}}}"#
        )
    });
    format!(
        r#"{{"name": "p", "mode": "once", "on_error": {policy:?}, "retry": {{"max_attempts": 2, "backoff": "1ms"}},
		"source": {{"module": "generate", "params": {{"records": 20}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sink:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]{extra}}}"#
    )
}

fn without_7(recs: &[Arc<Record>]) {
    let got = ids(recs);
    assert!(got.len() == 19 && got[7] == 8, "{got:?}");
}

/// fit's `TestOnError`, skip.
#[test]
fn on_error_skip() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("skip");
    s.set_hook(Some(Arc::new(failing)));
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[on_error_pipeline("skip", &sn, None)],
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    without_7(&s.records());
    assert_eq!(state(&rt, "p").queue.failed, 1);
    rt.close(T);
}

/// fit's `TestOnError`, dead_letter: the record and its error kept.
#[test]
fn on_error_dead_letter() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("dl-sink");
    let (d, dn) = mem_store("dl");
    s.set_hook(Some(Arc::new(failing)));
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[on_error_pipeline("dead_letter", &sn, Some(&dn))],
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    without_7(&s.records());
    let dls = d.records();
    assert_eq!(dls.len(), 1);
    assert_eq!(dls[0].op, Some(crate::Op::Message));
    let after = &dls[0].after;
    let orig = Record::from_json(after.get("record").unwrap().text()).unwrap();
    assert_eq!(key_id(&orig), 7);
    assert!(after.get("error").unwrap().text().contains("a bad row"));
    assert_eq!(after.get("at").unwrap().text(), "sink m");
    assert_eq!(after.get("attempts").unwrap().as_int(), 2);
    assert_eq!(key_id(&dls[0]), 7);
    assert_eq!(dls[0].position.as_deref(), Some(r#"{"n":8}"#));
    rt.close(T);
}

/// fit's `TestOnError`, a dead letter that cannot be written either stops the pipeline.
#[test]
fn on_error_dead_letter_fails() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("dlf-sink");
    let (d, dn) = mem_store("dlf");
    s.set_hook(Some(Arc::new(failing)));
    d.set_hook(Some(Arc::new(|_: &Ctx, _: &[Arc<Record>]| {
        Err(WriteError::whole("no room"))
    })));
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[on_error_pipeline("dead_letter", &sn, Some(&dn))],
    )))
    .unwrap();
    wait_state(&rt, "p", "stopped");
    let st = state(&rt, "p");
    assert!(
        st.error.as_deref().unwrap_or_default().contains("no room")
            && saved_n(dir.path(), "p") <= 7,
        "{st:?}"
    );
    rt.close(T);
}

/// fit's `TestOnError`, stop: the checkpoint just before the record that failed.
#[test]
fn on_error_stop() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("stop");
    s.set_hook(Some(Arc::new(failing)));
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[on_error_pipeline("stop", &sn, None)],
    )))
    .unwrap();
    wait_state(&rt, "p", "stopped");
    assert_eq!(
        saved_n(dir.path(), "p"),
        7,
        "the checkpoint, just before the record that failed"
    );
    let st = state(&rt, "p");
    assert!(
        st.error
            .as_deref()
            .unwrap_or_default()
            .contains("sink m: a bad row"),
        "{st:?}"
    );
    rt.close(T);
}

/// The source is told each position every sink acknowledged, in order (fit's `Acknowledger`),
/// and records keep their IDs by their origins.
#[test]
fn acknowledged_and_record_ids() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("acked");
    ACKED.lock().unwrap().clear();
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[format!(
            r#"{{"name": "p", "mode": "once", "source": {{"module": "acked", "params": {{"records": 40}}}},
		"transforms": [{{"module": "test", "params": {{"split": 4}}}}],
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_records": 7, "max_wait": "1ms"}}}}]}}"#
        )],
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    rt.close(T);
    // Told in order, up to the checkpoint.
    let told: Vec<u64> = ACKED
        .lock()
        .unwrap()
        .iter()
        .map(|p| pos_n(Some(p)))
        .collect();
    assert!(
        !told.is_empty() && told.windows(2).all(|w| w[0] < w[1]),
        "{told:?}"
    );
    assert_eq!(told.last(), Some(&40));
    // A split record's copies share its origin and keep IDs of their own; each record alone
    // gets the ID it had in the batch (fit's `TestRecordIDsSplit`).
    let recs = s.records();
    assert_eq!(recs.len(), 50);
    let all = crate::record_ids(&recs);
    let unique: std::collections::HashSet<_> = all.iter().collect();
    assert_eq!(unique.len(), recs.len());
    for (i, r) in recs.iter().enumerate() {
        assert_eq!(
            crate::record_ids(std::slice::from_ref(r))[0],
            all[i],
            "record {i}"
        );
    }
}

/// fit's `TestTransforms`: drop, split and fail in a chain; the failed record a dead letter;
/// every record reaching a sink names its pipeline.
#[test]
fn transforms() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("tr");
    let (d, dn) = mem_store("tr-dl");
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[format!(
            r#"{{"name": "p", "mode": "once", "on_error": "dead_letter",
		"source": {{"module": "generate", "params": {{"records": 30, "tx_size": 5}}}},
		"transforms": [{{"module": "test", "params": {{"drop": 3}}}}, {{"module": "test", "params": {{"split": 5, "fail": 13}}}}],
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}}],
		"dead_letter": {{"name": "dl", "sink": {{"module": "memory", "params": {{"store": {dn:?}}}}}}}}}"#
        )],
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    let mut want = Vec::new();
    for id in 0..30 {
        if id % 3 == 0 || id == 13 {
            continue;
        }
        if id % 5 == 0 {
            want.extend([id, id]);
        } else {
            want.push(id);
        }
    }
    assert_eq!(ids(&s.records()), want);
    for r in s.records() {
        assert_eq!(r.pipeline(), Some("p"));
    }
    let dl = d.records();
    assert!(
        dl.len() == 1 && key_id(&dl[0]) == 13,
        "{} dead letters",
        dl.len()
    );
    assert_eq!(dl[0].after.get("at").unwrap().text(), "transform 1 (test)");
    assert_eq!(saved_n(dir.path(), "p"), 30);
    rt.close(T);
}

/// fit's `TestBuiltinTransformsInAPipeline` (I171): records of every operation through a
/// pipeline of built-in transforms.
#[test]
fn builtin_transforms_in_a_pipeline() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("builtin");
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[format!(
            r#"{{"name": "p", "mode": "once",
		"source": {{"module": "generate", "params": {{"records": 70, "namespace": "shop.orders"}}}},
		"transforms": [{{"module": "filter", "params": {{"ops": ["delete"], "action": "drop"}}}},
			{{"module": "route", "params": {{"rules": [{{"match": "shop.*", "to": "{{rest}}"}}]}}}},
			{{"module": "fields", "params": {{"keep": ["id", "name"]}}}},
			{{"module": "key", "params": {{"fields": ["id"], "format": "value"}}}},
			{{"module": "envelope", "params": {{"meta": {{"op": "op"}}}}}}],
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]}}"#
        )],
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    let recs = s.records();
    assert_eq!(recs.len(), 60);
    let r = &recs[5];
    assert_eq!(r.namespace, "orders");
    assert_eq!(r.key.to_json().unwrap(), r#"{"int":5}"#);
    assert_eq!(
        r.after.to_json().unwrap(),
        r#"{"map":{"id":{"int":5},"name":"record-5","op":"update"}}"#
    );
    rt.close(T);
}

/// fit's `TestSourceFailureRestarts`.
#[test]
fn source_failure_restarts() {
    let _flaky = FLAKY_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    FLAKY_FAILS.store(2, Ordering::Release);
    let dir = TempDir::new();
    let (s, sn) = mem_store("flaky");
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[format!(
            r#"{{"name": "p", "mode": "once", "retry": {{"backoff": "1ms"}},
		"source": {{"module": "flaky", "params": {{"records": 50, "fail_at": 20}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]}}"#
        )],
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    FLAKY_FAILS.store(0, Ordering::Release);
    let got = ids(&s.records());
    let seen: std::collections::BTreeSet<i64> = got.iter().copied().collect();
    assert!(seen.len() == 50 && got.last() == Some(&49), "{got:?}");
    assert!(state(&rt, "p").errors >= 2);
    rt.close(T);
}

/// fit's `TestReloadRestartsOnlyChanged`.
#[test]
fn reload_restarts_only_changed() {
    let dir = TempDir::new();
    let (_s, sn) = mem_store("reload");
    let p = |name: &str, wait: &str| {
        format!(
            r#"{{"name": {name:?}, "checkpoint_interval": "10ms", "source": {{"module": "generate", "params": {{"interval": "1ms"}}}},
			"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}, "max_records": 1000000}}}}, "batch": {{"max_wait": {wait:?}}}}}]}}"#
        )
    };
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[p("a", "1ms"), p("b", "1ms")],
    )))
    .unwrap();
    let (a, b) = (rt.instance("a").unwrap(), rt.instance("b").unwrap());
    assert!(
        rt.wait(T, |s| s
            .iter()
            .any(|s| s.name == "b" && pos_n(s.checkpoint.as_deref()) > 0)),
        "b's checkpoint"
    );
    assert!(saved_n(dir.path(), "b") > 0);
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[p("a", "1ms"), p("b", "2ms"), p("c", "1ms")],
    )))
    .unwrap();
    assert_eq!(rt.instance("a"), Some(a), "a was restarted");
    assert_ne!(rt.instance("b"), Some(b), "b was not restarted");
    assert!(rt.instance("c").is_some(), "c was not started");
    rt.apply(Some(&sync_config(&dir.s(), &[p("a", "1ms")])))
        .unwrap();
    let names: Vec<String> = rt.status().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["a"], "b and c were not removed");
    assert_eq!(rt.instance("a"), Some(a));
    // A config whose module does not load changes nothing.
    let mut bad = sync_config(&dir.s(), &[p("a", "5ms")]);
    bad.pipelines[0].sinks[0].sink =
        akit_config::sync::SinkModule::Module(akit_config::sync::Module {
            name: "nothing".into(),
            params: None,
        });
    let e = rt.apply(Some(&bad)).unwrap_err();
    assert!(e.contains(r#"no module "nothing" in sync.sinks"#), "{e}");
    assert_eq!(rt.instance("a"), Some(a));
    // Another state_dir restarts it.
    let other = TempDir::new();
    rt.apply(Some(&sync_config(&other.s(), &[p("a", "1ms")])))
        .unwrap();
    assert_ne!(rt.instance("a"), Some(a));
    rt.apply(None).unwrap();
    assert!(rt.status().is_empty());
}

/// fit's `TestCheck`: the modules a config names that the registry has not.
#[test]
fn check_modules() {
    for (pipeline, want) in [
        (
            r#"{"name": "p", "source": {"module": "nothing"}, "sinks": [{"name": "m", "sink": {"module": "memory"}}]}"#,
            r#"sync.pipelines[0].source.module: no module "nothing" in sync.sources"#,
        ),
        (
            r#"{"name": "p", "source": {"module": "generate"}, "sinks": [{"name": "m", "sink": {"module": "generate"}}]}"#,
            r#"sync.pipelines[0].sinks[0].sink.module: no module "generate" in sync.sinks"#,
        ),
        (
            r#"{"name": "p", "source": {"module": "generate"}, "transforms": [{"module": "memory"}], "sinks": [{"name": "m", "sink": {"module": "memory"}}]}"#,
            r#"sync.pipelines[0].transforms[0].module: no module "memory" in sync.transforms"#,
        ),
    ] {
        let c = akit_config::from_json(
            &format!(r#"{{"sync": {{"state_dir": "x", "pipelines": [{pipeline}]}}}}"#),
            None,
        )
        .unwrap();
        let e = check(c.sync.as_ref(), &Registry::standard()).unwrap_err();
        assert!(e.to_string().contains(want), "{pipeline}: {e}");
    }
    assert!(check(None, &Registry::standard()).is_ok());
}

/// fit's `TestCheckpointFile`, its runtime part: a checkpoint that cannot be read keeps the
/// pipeline from starting, rather than starting it from scratch.
#[test]
fn unreadable_checkpoint_retries() {
    let dir = TempDir::new();
    std::fs::write(dir.path().join("p.json"), r#"{"version": 0}"#).unwrap();
    let (s, sn) = mem_store("unreadable");
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[format!(
            r#"{{"name": "p", "retry": {{"backoff": "1ms"}}, "source": {{"module": "generate"}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}}}]}}"#
        )],
    )))
    .unwrap();
    assert!(
        rt.wait(T, |all| all.iter().any(|st| st.state == "retrying"
            && st
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("version 0"))),
        "{:?}",
        rt.status()
    );
    rt.close(T);
    assert!(s.is_empty());
}

struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// fit's `TestStdout`.
#[test]
fn stdout() {
    let buf = Arc::new(Mutex::new(Vec::new()));
    set_stdout(Some(Box::new(Shared(Arc::clone(&buf)))));
    let dir = TempDir::new();
    let rt = runtime();
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[r#"{"name": "p", "mode": "once", "source": {"module": "generate", "params": {"records": 3}},
		"sinks": [{"name": "out", "sink": {"module": "stdout"}}]}"#
            .to_owned()],
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    rt.close(T);
    set_stdout(None);
    let out = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(lines.len(), 3, "{lines:?}");
    for (i, l) in lines.iter().enumerate() {
        let r = Record::from_json(l).unwrap();
        assert_eq!(key_id(&r), i as i64);
        assert_eq!(r.after, generate_record("", i as u64, 3, 1).after);
        assert_eq!(*l, generate_record("", i as u64, 3, 1).to_json().unwrap());
    }
}

/// fit's `TestRole`: the role `sync`, run by the roles' host as `akit run` runs it, started by
/// a config that sets `sync` and stopped by one that leaves it out.
#[test]
fn role() {
    let (s, sn) = mem_store("role");
    let dir = TempDir::new();
    let engine = akio::Engine::builder().build().unwrap();
    engine.start().unwrap();
    let engine = Arc::new(engine);
    let mut m = akit_roles::host::Manager::new(&[crate::SYNC], Arc::clone(&engine), None);
    let c = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"source": {{"module": "generate", "params": {{"records": 20}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]}}]}}}}"#,
            dir.s()
        ),
        None,
    )
    .unwrap();
    let warnings = m.apply(&c);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(m.running().contains(&"sync"), "{:?}", m.running());
    assert!(s.wait_len(20, T));
    let rt = m.api("sync").unwrap().downcast::<Runtime>().unwrap();
    wait_state(&rt, "p", "finished");
    assert_eq!(saved_n(dir.path(), "p"), 20);
    let without = akit_config::from_json(
        r#"{"listeners": [{"name": "web", "address": "127.0.0.1:0"}], "routes": [{"handler": {"module": "respond"}}]}"#,
        None,
    )
    .unwrap();
    m.apply(&without);
    assert!(!m.running().contains(&"sync"), "the role runs on");
    m.stop(Duration::from_secs(1));
    engine.shutdown();
    engine.wait();
}

mod control;
mod deadletters;
mod job;
mod positiononly;
mod savestart;
mod sinkcheckpoint;

/// fit's `TestDeadLetterReplay`'s first half and `TestDeadLetterControls`' errors (I196): a
/// record a sink fails kept by `dead_letters` in `<state_dir>/<pipeline>.dead_letters.jsonl`,
/// listed with where and why, and dropped; the controls refuse a pipeline whose dead_letter
/// sink is another, and one that is not there; `dead_letters` among the sinks is refused.
#[test]
fn dead_letters_kept_listed_dropped() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("dls");
    let (_m, mn) = mem_store("dls-mem");
    let (_o, on) = mem_store("dls-other");
    s.set_hook(Some(Arc::new(failing)));
    let rt = runtime();
    let file = on_error_pipeline("dead_letter", &sn, None).replacen(
        r#""name": "p""#,
        r#""name": "p", "dead_letter": {"name": "dl", "sink": {"module": "dead_letters"}}"#,
        1,
    );
    rt.apply(Some(&sync_config(
        &dir.s(),
        &[
            file,
            on_error_pipeline("dead_letter", &on, Some(&mn)).replacen(
                r#""name": "p""#,
                r#""name": "mem""#,
                1,
            ),
        ],
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    without_7(&s.records());
    let page = rt.dead_letters("p", 0, 0).unwrap();
    assert_eq!(page.letters.len(), 1, "{page:?}");
    assert!(!page.more);
    assert_eq!(page.store.kept, 1);
    assert_eq!(
        page.store.path,
        dir.path().join("p.dead_letters.jsonl").to_string_lossy()
    );
    let l = &page.letters[0];
    let rec = Record::from_json(&l.record).unwrap();
    assert_eq!(key_id(&rec), 7);
    assert_eq!((l.at.as_str(), l.attempts), ("sink m", 2));
    assert!(l.error.contains("a bad row"), "{l:?}");
    assert!(rt.dead_letters("p", l.id, 0).unwrap().letters.is_empty());
    // The controls' errors.
    assert!(matches!(
        rt.dead_letters("mem", 0, 0),
        Err(crate::DeadLetterError::NoDeadLetters(_))
    ));
    assert!(matches!(
        rt.drop_dead_letters("mem", None),
        Err(crate::DeadLetterError::NoDeadLetters(_))
    ));
    assert!(matches!(
        rt.dead_letters("none", 0, 0),
        Err(crate::DeadLetterError::NoPipeline(_))
    ));
    assert_eq!(rt.drop_dead_letters("p", Some(&[42])).unwrap(), 0);
    assert_eq!(rt.drop_dead_letters("p", None).unwrap(), 1);
    assert_eq!(rt.dead_letters("p", 0, 0).unwrap().store.kept, 0);
    rt.close(T);

    // dead_letters among a pipeline's sinks is refused.
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "source": {{"module": "generate"}},
		"sinks": [{{"name": "d", "sink": {{"module": "dead_letters"}}}}]}}]}}}}"#,
        dir.s()
    );
    let e = akit_config::from_json(&src, None).unwrap_err().to_string();
    assert!(e.contains("only a pipeline's dead_letter sink"), "{e}");
}
