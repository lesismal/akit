//! fit's `sync/job_test.go`, ported (I174): a chunked job killed half way resumes without reading
//! its finished chunks again; a parallel sink's writers each get one reader's runs of keys; a
//! queue smaller than a batch still finishes; the progress and failed records; a job whose source
//! does not split, one whose source fails past its attempts, one stopped from outside; schedules
//! by a fake clock, never overlapping, an interrupted job resumed at once and a finished one
//! waiting. Every wait has a deadline.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::sync::atomic::AtomicI64;
use std::sync::mpsc;
use std::time::SystemTime;

use super::*;
use crate::{Clock, Progress, Sink, run_pipeline};

type Hook = Box<dyn Fn(&[Arc<Record>]) -> Result<(), WriteError> + Send + Sync>;

/// The tests' sink for jobs of many records (fit's `counter`): it counts how often each id was
/// written rather than keeping the records, and takes parallel writes.
#[derive(Default)]
struct Counts {
    n: Mutex<Vec<u8>>,
    written: AtomicI64,
    /// Called with each batch, as `MemStore`'s hook is.
    hook: Mutex<Option<Hook>>,
}

fn counters() -> &'static Mutex<BTreeMap<String, Arc<Counts>>> {
    static C: OnceLock<Mutex<BTreeMap<String, Arc<Counts>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn counter_store(name: &str, size: usize) -> Arc<Counts> {
    let c = Arc::new(Counts {
        n: Mutex::new(vec![0; size]),
        ..Counts::default()
    });
    counters()
        .lock()
        .unwrap()
        .insert(name.to_owned(), Arc::clone(&c));
    c
}

struct Counter(Arc<Counts>);

impl Sink for Counter {
    fn write(&self, _ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let s = &self.0;
        let mut keep = batch;
        let mut err = None;
        if let Some(h) = s.hook.lock().unwrap().as_ref() {
            if let Err(e) = h(batch) {
                keep = match e.index {
                    Some(i) if i < batch.len() => &batch[..i],
                    _ => &[],
                };
                err = Some(e);
            }
        }
        {
            let mut n = s.n.lock().unwrap();
            for r in keep {
                n[usize::try_from(key_id(r)).unwrap()] += 1;
            }
        }
        s.written.fetch_add(keep.len() as i64, Ordering::AcqRel);
        err.map_or(Ok(()), Err)
    }

    fn parallel_writes(&self) -> bool {
        true
    }
}

fn param_str(p: Option<&Params>, name: &str) -> String {
    match p.and_then(|p| p.get(name)) {
        Some(Params::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// The schedule test's source: holds each run until let go, to see that runs never overlap
/// (fit's `gate`).
struct GateSource;

#[derive(Default)]
struct GateState {
    runs: AtomicI64,
    running: AtomicI64,
    most: AtomicI64,
    release: Mutex<usize>,
    cv: Condvar,
}

fn gate_state() -> &'static GateState {
    static G: OnceLock<GateState> = OnceLock::new();
    G.get_or_init(GateState::default)
}

fn release() {
    let g = gate_state();
    *g.release.lock().unwrap() += 1;
    g.cv.notify_all();
}

impl Source for GateSource {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let g = gate_state();
        let runs = g.runs.fetch_add(1, Ordering::AcqRel) + 1;
        let n = g.running.fetch_add(1, Ordering::AcqRel) + 1;
        g.most.fetch_max(n, Ordering::AcqRel);
        ctx.on_cancel(|| {
            let g = gate_state();
            let _l = g.release.lock().unwrap();
            g.cv.notify_all();
        });
        let mut r = g.release.lock().unwrap();
        while *r == 0 && !ctx.is_done() {
            r = g.cv.wait(r).unwrap();
        }
        let released = *r > 0 && !ctx.is_done();
        if released {
            *r -= 1;
        }
        drop(r);
        g.running.fetch_sub(1, Ordering::AcqRel);
        if !released {
            return Err("context canceled".into());
        }
        run.emit(generate_record("", runs as u64, 0, 1))
            .map_err(|e| e.to_string())
    }
}

fn job_registry() -> Registry {
    registry()
        .sink("counter", |p| {
            let name = param_str(p, "store");
            let c = counters()
                .lock()
                .unwrap()
                .get(&name)
                .cloned()
                .ok_or_else(|| format!("no counter store {name:?}"))?;
            Ok(Arc::new(Counter(c)) as Arc<dyn Sink>)
        })
        .source("gate", |_| Ok(Arc::new(GateSource) as Arc<dyn Source>))
}

fn job_options() -> Options {
    Options {
        registry: job_registry(),
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    }
}

fn job_config(dir: &str, pipelines: &[String]) -> akit_config::sync::Sync {
    let src = format!(
        r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{}]}}}}"#,
        pipelines.join(",")
    );
    let c = akit_config::from_json(&src, None).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let s = c.sync.unwrap();
    check(Some(&s), &job_registry()).unwrap();
    s
}

/// A job's checkpoint: its progress and the chunks done (fit's `readJob`).
fn read_job(dir: &Path, name: &str) -> (Progress, Vec<bool>) {
    let l = read_checkpoint(&dir.join(format!("{name}.json"))).unwrap();
    let job = l.job.unwrap();
    let mut done = vec![job.finished.is_some(); job.chunks.len()];
    if job.finished.is_none() {
        if let Some(d) = l.position.as_deref().and_then(crate::job::done_of) {
            crate::job::for_ranges(&d, |i| done[i.unwrap()] = true);
        }
    }
    (job, done)
}

fn run(s: &akit_config::sync::Sync, name: &str, opts: Options) -> Result<Status, String> {
    run_pipeline(s, name, opts, &Ctx::new())
}

/// fit's `TestJobResumesByChunk`: copies a million records in 100 chunks read four at a time,
/// kills the job half way as `kill -9` would at one of the six points, picked at random, and runs
/// it again: the chunks its checkpoint had done are not read again, and every record is written.
#[test]
fn job_resumes_by_chunk() {
    let (total, chunk) = (1_000_000i64, 10_000i64);
    let dir = TempDir::new();
    let name = "job_resumes_by_chunk";
    let c = counter_store(name, total as usize);
    let pipeline = format!(
        r#"{{"name": "copy", "mode": "once", "checkpoint_interval": "5ms",
		"source": {{"module": "generate", "params": {{"records": {total}, "chunk_records": {chunk}}}}},
		"job": {{"max_parallel": 4}},
		"sinks": [{{"name": "c", "sink": {{"module": "counter", "params": {{"store": {name:?}}}}}, "batch": {{"max_records": 1000, "max_wait": "1ms"}}}}]}}"#
    );
    let seed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
        | 1;
    let at = Point::ALL[Rand(seed).below(Point::ALL.len() as u64) as usize];
    eprintln!("killed at {} (seed {seed})", at.name());
    let checkpoints = Arc::new(AtomicUsize::new(0));
    let cc = Arc::clone(&c);
    let ck = Arc::clone(&checkpoints);
    let rt = Runtime::new(Options {
        crash: Some(Arc::new(move |_, p| {
            if p == Point::CheckpointSaved {
                ck.fetch_add(1, Ordering::AcqRel);
            }
            p == at && cc.written.load(Ordering::Acquire) >= total / 2
        })),
        ..job_options()
    });
    let cfg = job_config(&dir.s(), std::slice::from_ref(&pipeline));
    rt.apply(Some(&cfg)).unwrap();
    wait_state(&rt, "copy", "killed");
    rt.close(T);
    assert!(
        checkpoints.load(Ordering::Acquire) > 0,
        "no checkpoint before the kill"
    );
    let (prog, done) = read_job(dir.path(), "copy");
    let ndone = done.iter().filter(|d| **d).count();
    assert!(
        ndone > 0
            && ndone < done.len()
            && prog.finished.is_none()
            && prog.chunks.len() == (total / chunk) as usize
            && prog.written > 0,
        "after the kill: {ndone} of {} chunks done, {prog:?}",
        done.len()
    );
    let first_run = c.written.load(Ordering::Acquire);

    let rt = Runtime::new(job_options());
    rt.apply(Some(&cfg)).unwrap();
    wait_state(&rt, "copy", "finished");
    rt.close(T);
    let mut again = 0i64;
    for (id, n) in c.n.lock().unwrap().iter().enumerate() {
        let i = id / chunk as usize;
        assert!(*n != 0, "record {id} was lost");
        assert!(
            !(done[i] && *n != 1),
            "record {id}, of chunk {i} done before the kill, was written {n} times"
        );
        assert!(*n <= 2, "record {id} was written {n} times");
        if *n == 2 {
            again += 1;
        }
    }
    // What is written twice is only what the first run wrote outside the chunks its checkpoint
    // had done.
    let limit = first_run - ndone as i64 * chunk;
    assert!(
        again <= limit,
        "{again} records written twice, more than the {limit} the first run wrote outside the chunks done"
    );
    let (end, _) = read_job(dir.path(), "copy");
    assert!(
        end.finished.is_some()
            && end.written == total
            && end.failed == 0
            && end.chunks_done == end.chunks.len()
            && end.rows == total,
        "at the end: {end:?}"
    );
    eprintln!(
        "{ndone} chunks of {} done at the kill, {first_run} records written before it, {again} twice",
        done.len()
    );
}

/// fit's `TestJobLanesByReader`: a parallel sink's writer gets the records of one reader of the
/// chunks, runs of a chunk's keys in order, not keys hashed from across the table. The writer is
/// told by its thread's name (`akit-sync-sink-<sink>.<writer>`).
#[test]
fn job_lanes_by_reader() {
    let dir = TempDir::new();
    let name = "job_lanes_by_reader";
    let c = counter_store(name, 20_000);
    let lanes: Arc<Mutex<BTreeMap<String, usize>>> = Arc::default();
    let bad: Arc<Mutex<Vec<String>>> = Arc::default();
    let (l, b) = (Arc::clone(&lanes), Arc::clone(&bad));
    *c.hook.lock().unwrap() = Some(Box::new(move |batch| {
        let w = std::thread::current().name().unwrap_or("").to_owned();
        *l.lock().unwrap().entry(w.clone()).or_default() += batch.len();
        for pair in batch.windows(2) {
            let (p, r) = (key_id(&pair[0]), key_id(&pair[1]));
            if r != p + 1 && r % 500 != 0 {
                b.lock().unwrap().push(format!("{r} after {p} on {w}"));
            }
        }
        Ok(())
    }));
    let pipeline = format!(
        r#"{{"name": "j", "mode": "once", "job": {{"max_parallel": 4}},
		"source": {{"module": "generate", "params": {{"records": 20000, "chunk_records": 500}}}},
		"sinks": [{{"name": "c", "sink": {{"module": "counter", "params": {{"store": {name:?}}}}}, "batch": {{"max_records": 200, "max_wait": "1ms"}}}}]}}"#
    );
    let st = run(&job_config(&dir.s(), &[pipeline]), "j", job_options()).unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    assert_eq!(st.job.as_ref().unwrap().written, 20_000);
    let lanes = lanes.lock().unwrap();
    let bad = bad.lock().unwrap();
    assert!(
        bad.is_empty() && lanes.len() == 4,
        "lanes {lanes:?}; out of a run: {:?}",
        &bad[..bad.len().min(5)]
    );
    assert!(
        lanes.keys().all(|w| w.starts_with("akit-sync-sink-0.")),
        "{lanes:?}"
    );
    for (i, n) in c.n.lock().unwrap().iter().enumerate() {
        assert_eq!(*n, 1, "id {i}");
    }
}

/// fit's `TestQueueFullWritesHead`: a queue smaller than a batch, and a `max_wait` past any test,
/// still finishes: once the source waits for room, the writer holding the oldest record writes
/// its batch unfilled, with one writer and with a job's four.
#[test]
fn queue_full_writes_head() {
    for parallel in [1, 4] {
        let dir = TempDir::new();
        let name = format!("queue_full_writes_head-{parallel}");
        let c = counter_store(&name, 5000);
        let pipeline = format!(
            r#"{{"name": "j", "mode": "once", "job": {{"max_parallel": {parallel}}}, "queue": {{"max_records": 100}},
			"source": {{"module": "generate", "params": {{"records": 5000, "chunk_records": 250}}}},
			"sinks": [{{"name": "c", "sink": {{"module": "counter", "params": {{"store": {name:?}}}}}, "batch": {{"max_records": 1000, "max_wait": "1h"}}}}]}}"#
        );
        let cfg = job_config(&dir.s(), &[pipeline]);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(run(&cfg, "j", job_options()));
        });
        let st = rx
            .recv_timeout(Duration::from_secs(120))
            .expect("the job waits for its batches to fill")
            .unwrap();
        assert_eq!(st.state, "finished", "{st:?}");
        assert_eq!(c.written.load(Ordering::Acquire), 5000, "{parallel}");
    }
}

/// fit's `TestJobProgressAndFailures`: a chunked job whose sink fails some records, skipped by
/// `on_error`: the progress counts them, and a finished job is not run again until asked.
#[test]
fn job_progress_and_failures() {
    let dir = TempDir::new();
    let name = "job_progress_and_failures";
    let c = counter_store(name, 1000);
    *c.hook.lock().unwrap() = Some(Box::new(|batch| {
        match batch.iter().position(|r| key_id(r) % 100 == 7) {
            Some(i) => Err(WriteError::at(i, "a bad row")),
            None => Ok(()),
        }
    }));
    let pipeline = format!(
        r#"{{"name": "j", "mode": "once", "on_error": "skip", "retry": {{"max_attempts": 1}},
		"source": {{"module": "generate", "params": {{"records": 1000, "chunk_records": 64}}}},
		"sinks": [{{"name": "c", "sink": {{"module": "counter", "params": {{"store": {name:?}}}}}, "batch": {{"max_records": 50, "max_wait": "1ms"}}}}]}}"#
    );
    let cfg = job_config(&dir.s(), &[pipeline]);
    let st = run(&cfg, "j", job_options()).unwrap();
    let j = st.job.clone().unwrap();
    assert!(
        st.state == "finished"
            && j.failed == 10
            && j.written == 990
            && j.read == 1000
            && j.chunks_done == 16
            && j.finished.is_some()
            && j.eta.is_empty(),
        "{st:?}"
    );
    // The runtime does not run a finished job again; run_pipeline does.
    let rt = Runtime::new(job_options());
    rt.apply(Some(&cfg)).unwrap();
    wait_state(&rt, "j", "finished");
    assert_eq!(
        state(&rt, "j").job.and_then(|j| j.finished),
        j.finished,
        "the job ran again"
    );
    rt.close(T);
    assert_eq!(c.written.load(Ordering::Acquire), 990);
    let st = run(&cfg, "j", job_options()).unwrap();
    assert!(
        st.state == "finished"
            && st.job.as_ref().unwrap().failed == 10
            && c.written.load(Ordering::Acquire) == 1980,
        "{st:?}, {} written",
        c.written.load(Ordering::Acquire)
    );
    let e = run(&cfg, "nope", job_options()).unwrap_err();
    assert!(e.contains(r#"no pipeline "nope""#), "{e}");
}

/// fit's `TestJobWithoutChunks`: a job whose source is not split, one whose source fails past
/// `run_pipeline`'s attempts, and one stopped from outside, which keeps its checkpoint and is not
/// done.
#[test]
fn job_without_chunks() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("job-plain");
    let (_, bn) = mem_store("job-broken");
    let cfg = job_config(
        &dir.s(),
        &[
            format!(
                r#"{{"name": "plain", "mode": "once", "job": {{"max_parallel": 8}},
		"source": {{"module": "generate", "params": {{"records": 100, "tx_size": 10}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}}}]}}"#
            ),
            format!(
                r#"{{"name": "broken", "mode": "once", "retry": {{"max_attempts": 2, "backoff": "1ms"}},
		"source": {{"module": "flaky", "params": {{"records": 100, "fail_at": 0}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {bn:?}}}}}}}]}}"#
            ),
        ],
    );
    let st = run(&cfg, "plain", job_options()).unwrap();
    let j = st.job.clone().unwrap();
    assert!(
        st.state == "finished" && j.written == 100 && j.chunks.is_empty(),
        "{st:?}"
    );
    check_exactly_once(&s.records(), 100);
    let flaky = FLAKY_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    FLAKY_FAILS.store(100, Ordering::Release);
    let st = run(
        &cfg,
        "broken",
        Options {
            source_attempts: 2,
            ..job_options()
        },
    );
    FLAKY_FAILS.store(0, Ordering::Release);
    drop(flaky);
    let st = st.unwrap();
    assert!(st.state == "stopped" && st.error.is_some(), "{st:?}");

    // Stopped once 50 records are written, more than the four chunks of 10 under way can hold,
    // so that one chunk at least is done.
    let (slow_store, slown) = mem_store("job-slow");
    let slow = job_config(
        &dir.s(),
        &[format!(
            r#"{{"name": "slow", "mode": "once", "checkpoint_interval": "1ms",
		"source": {{"module": "generate", "params": {{"records": 100000, "chunk_records": 10, "interval": "1ms"}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {slown:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]}}"#
        )],
    );
    let stop = Ctx::new();
    let canceller = {
        let stop = stop.clone();
        let st = Arc::clone(&slow_store);
        std::thread::spawn(move || {
            assert!(st.wait_len(50, T), "50 records never came");
            stop.cancel();
        })
    };
    let st = run_pipeline(&slow, "slow", job_options(), &stop).unwrap();
    canceller.join().unwrap();
    assert!(
        st.state != "finished" && st.job.as_ref().is_some_and(|j| j.finished.is_none()),
        "{st:?}"
    );
    let (prog, _) = read_job(dir.path(), "slow");
    assert!(prog.finished.is_none() && prog.written > 0, "{prog:?}");
}

/// A [`Clock`] the test moves (fit's `fakeClock`): a wait ends when the clock passes its time, or
/// its context is done.
#[derive(Clone)]
struct FakeClock(Arc<FakeInner>);

struct FakeInner {
    m: Mutex<FakeState>,
    cv: Condvar,
}

struct FakeState {
    now: SystemTime,
    /// The waits under way: their number and when they end.
    waiters: Vec<(u64, SystemTime)>,
    fired: Vec<u64>,
    seq: u64,
}

impl FakeClock {
    fn new(now: SystemTime) -> FakeClock {
        FakeClock(Arc::new(FakeInner {
            m: Mutex::new(FakeState {
                now,
                waiters: Vec::new(),
                fired: Vec::new(),
                seq: 0,
            }),
            cv: Condvar::new(),
        }))
    }

    fn waiting(&self) -> usize {
        self.0.m.lock().unwrap().waiters.len()
    }

    /// Moves the clock by `d`, ending the waits due.
    fn advance(&self, d: Duration) {
        let mut s = self.0.m.lock().unwrap();
        s.now += d;
        let now = s.now;
        let due: Vec<u64> = s
            .waiters
            .iter()
            .filter(|(_, at)| *at <= now)
            .map(|(id, _)| *id)
            .collect();
        s.waiters.retain(|(_, at)| *at > now);
        s.fired.extend(due);
        self.0.cv.notify_all();
    }
}

impl Clock for FakeClock {
    fn now(&self) -> SystemTime {
        self.0.m.lock().unwrap().now
    }

    fn wait(&self, d: Duration, stop: &Ctx) -> bool {
        let inner = Arc::clone(&self.0);
        stop.on_cancel(move || {
            let _l = inner.m.lock().unwrap();
            inner.cv.notify_all();
        });
        let mut s = self.0.m.lock().unwrap();
        s.seq += 1;
        let id = s.seq;
        let at = s.now + d;
        s.waiters.push((id, at));
        loop {
            if let Some(i) = s.fired.iter().position(|f| *f == id) {
                s.fired.remove(i);
                return true;
            }
            if stop.is_done() {
                s.waiters.retain(|(w, _)| *w != id);
                return false;
            }
            s = self.0.cv.wait(s).unwrap();
        }
    }
}

/// Waits until `cond`, `T` at most, polling the runtime's events.
fn wait_for(rt: &Runtime, what: &str, mut cond: impl FnMut() -> bool) {
    let until = Instant::now() + T;
    while !cond() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        let _ = rt.wait(Duration::from_millis(20), |_| false);
    }
}

fn utc(y: i64, m: u32, d: u32, h: u64, mi: u64, s: u64) -> SystemTime {
    let days = akit_observe::time::days_from_civil(y, m, d);
    SystemTime::UNIX_EPOCH + Duration::from_secs(days as u64 * 86_400 + h * 3600 + mi * 60 + s)
}

/// fit's `TestSchedule`: a job every minute by a fake clock: a run still going when its next time
/// passes is not overlapped, the times it missed are skipped, and a finished job's next run is a
/// new job; started again with its job finished, it waits for the next time; stopped while a run
/// goes on, it starts again at once.
#[test]
fn schedule() {
    let g = gate_state();
    let dir = TempDir::new();
    let (_, sn) = mem_store("cron");
    let clock = FakeClock::new(utc(2026, 11, 8, 10, 0, 30));
    let options = || Options {
        clock: Some(Arc::new(clock.clone()) as Arc<dyn Clock>),
        ..job_options()
    };
    let pipeline = format!(
        r#"{{"name": "cron", "mode": "once",
		"job": {{"schedule": "* * * * *", "time_zone": "Asia/Shanghai"}},
		"source": {{"module": "gate"}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]}}"#
    );
    let cfg = job_config(&dir.s(), &[pipeline]);
    let runs = || g.runs.load(Ordering::Acquire);
    let running = || g.running.load(Ordering::Acquire);
    let next = |rt: &Runtime| {
        state(rt, "cron")
            .next
            .map(|t| SystemTime::UNIX_EPOCH + Duration::from_secs(t.secs as u64))
    };
    let rt = Runtime::new(options());
    rt.apply(Some(&cfg)).unwrap();
    wait_for(&rt, "the job to wait for its time", || clock.waiting() == 1);
    let st = state(&rt, "cron");
    assert_eq!(st.state, "scheduled", "{st:?}");
    assert_eq!(next(&rt), Some(utc(2026, 11, 8, 10, 1, 0)));
    assert_eq!(runs(), 0);
    clock.advance(Duration::from_secs(30));
    wait_for(&rt, "the first run", || running() == 1);
    // Five minutes pass while it runs: nothing else starts.
    for _ in 0..5 {
        clock.advance(Duration::from_secs(60));
    }
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(
        (runs(), clock.waiting()),
        (1, 0),
        "runs while the first went on"
    );
    release();
    wait_for(&rt, "the job to wait again", || {
        clock.waiting() == 1 && state(&rt, "cron").state == "scheduled"
    });
    assert_eq!(next(&rt), Some(utc(2026, 11, 8, 10, 7, 0)));
    assert!(
        state(&rt, "cron").job.is_some_and(|j| j.finished.is_some()),
        "{:?}",
        state(&rt, "cron")
    );
    clock.advance(Duration::from_secs(60));
    wait_for(&rt, "the second run", || runs() == 2);
    release();
    wait_for(&rt, "the job to wait again", || {
        clock.waiting() == 1 && state(&rt, "cron").state == "scheduled"
    });
    rt.close(T);
    assert_eq!(clock.waiting(), 0, "a stopped pipeline still waits");

    // Started again with its job finished, it waits for the next time; stopped while a run goes
    // on, it starts again at once.
    let rt = Runtime::new(options());
    rt.apply(Some(&cfg)).unwrap();
    wait_for(&rt, "the job to wait", || {
        clock.waiting() == 1 && state(&rt, "cron").state == "scheduled"
    });
    clock.advance(Duration::from_secs(60));
    wait_for(&rt, "the third run", || running() == 1 && runs() == 3);
    rt.close(T);
    let rt = Runtime::new(options());
    rt.apply(Some(&cfg)).unwrap();
    wait_for(&rt, "the interrupted job to go on", || {
        running() == 1 && runs() == 4
    });
    release();
    wait_for(&rt, "the job to wait again", || {
        clock.waiting() == 1 && state(&rt, "cron").state == "scheduled"
    });
    rt.close(T);
    assert_eq!(g.most.load(Ordering::Acquire), 1, "runs at once");
}

/// `akit validate`'s check loads a job's time zone, as fit's config check does.
#[test]
fn job_time_zone_checked() {
    let src = r#"{"sync": {"state_dir": "/tmp/x", "pipelines": [{"name": "a", "mode": "once",
        "job": {"schedule": "@daily", "time_zone": "Mars/Base"},
        "source": {"module": "generate"}, "sinks": [{"name": "m", "sink": {"module": "memory"}}]}]}}"#;
    let s = akit_config::from_json(src, None).unwrap().sync.unwrap();
    let e = check(Some(&s), &job_registry()).unwrap_err().to_string();
    assert!(
        e.contains("sync.pipelines[0].job.time_zone") && e.contains("not a time zone"),
        "{e}"
    );
}
