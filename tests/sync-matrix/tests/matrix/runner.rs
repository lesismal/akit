//! The matrix's runner (fit's `mxRunSource`): a source through a set of sinks, its pipeline
//! killed at random crash points under the load, every sink then compared with the source. The
//! matrix (`tests/matrix.rs`) gives it its six sinks; `tests/obs.rs` the vector stores.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_sync::{Options, Point, Runtime};

use super::model::{Model, Rnd, diff};
use super::servers::{env, js};
use super::sinks::SinkRun;
use super::sources::Source;

/// The matrix's scale: the rows before the pipeline starts (its snapshot), the transactions of
/// the load, the kill rounds (fit's `mxScale`).
pub(crate) struct Size {
    pub(crate) rows: usize,
    pub(crate) txs: usize,
    pub(crate) kills: usize,
}

pub(crate) fn size() -> Size {
    if env("AKIT_SYNC_MATRIX").as_deref() == Some("full") {
        Size {
            rows: 1000,
            txs: 2500,
            kills: 10,
        }
    } else {
        Size {
            rows: 200,
            txs: 500,
            kills: 4,
        }
    }
}

pub(crate) fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

pub(crate) fn base36(mut n: u128) -> String {
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = Vec::new();
    while n > 0 {
        s.push(digits[(n % 36) as usize]);
        n /= 36;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

/// What a run made, dropped however it ends.
pub(crate) struct Cleanups(pub(crate) Vec<Box<dyn FnOnce() + Send>>);

impl Drop for Cleanups {
    fn drop(&mut self) {
        for c in self.0.drain(..).rev() {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(c)).is_err() {
                eprintln!("a cleanup failed");
            }
        }
    }
}

/// Stops the load however the run ends.
pub(crate) struct StopOnDrop(pub(crate) Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

pub(crate) fn options(crash: Option<akit_sync::CrashHook>) -> Options {
    Options {
        registry: akit::sync_registry(),
        crash,
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    }
}

pub(crate) fn state_of(rt: &Runtime) -> String {
    rt.pipeline("p")
        .map_or_else(|| "none".into(), |s| s.state.to_owned())
}

/// Spreads the load over the kill rounds, so that the last of them still have changes to be
/// killed at: a source whose load ends early (SQL Server's, in about six seconds) left the rounds
/// after it nothing to pass the crash points with, and they ended unkilled. Each round not yet
/// started holds back an equal share of the transactions (half of `txs / (rounds + 1)`); once
/// the load reaches what is held back for the later rounds it waits for the next round, and is
/// `hungry`: the round kills at its point's next time. While it waits, a transaction goes
/// through every two seconds, so that the point is passed again.
struct Gate {
    round: Mutex<usize>,
    next: Condvar,
    hungry: AtomicBool,
    rounds: usize,
    txs: usize,
    share: usize,
}

impl Gate {
    fn new(rounds: usize, txs: usize) -> Gate {
        Gate {
            round: Mutex::new(0),
            next: Condvar::new(),
            hungry: AtomicBool::new(false),
            rounds,
            txs,
            share: txs / (2 * (rounds + 1)),
        }
    }

    /// Round `round` starts (`rounds` once the last has ended): the load may go on.
    fn start(&self, round: usize) {
        let mut r = self.round.lock().unwrap_or_else(|e| e.into_inner());
        *r = round;
        self.hungry.store(false, Ordering::SeqCst);
        self.next.notify_all();
    }

    fn hungry(&self) -> bool {
        self.hungry.load(Ordering::SeqCst)
    }

    /// Waits until the load's `i`th transaction may be applied; false if `stop` was set.
    fn wait_for(&self, i: usize, stop: &AtomicBool) -> bool {
        let mut r = self.round.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if stop.load(Ordering::SeqCst) {
                return false;
            }
            let round = *r;
            let held = self.rounds.saturating_sub(round) * self.share;
            if round >= self.rounds || i < self.txs.saturating_sub(held) {
                return true;
            }
            self.hungry.store(true, Ordering::SeqCst);
            let (g, waited) = self
                .next
                .wait_timeout(r, Duration::from_secs(2))
                .unwrap_or_else(|e| e.into_inner());
            r = g;
            if waited.timed_out() && *r == round {
                return true; // one more, to pass the point again
            }
        }
    }
}

/// The sinks of a run, their tables (or collections, indexes) made for the run's name.
pub(crate) type SinksOf<'a> = &'a (dyn Fn(&str) -> Vec<SinkRun> + Sync);

/// One source through every sink `sinks` makes, killed again and again under the load (fit's
/// `mxRunSource`).
pub(crate) fn run_source(src: &Source, sinks: SinksOf<'_>, size: &Size) {
    let seed = nanos() as u64
        ^ u64::from(
            src.name
                .bytes()
                .fold(0u32, |a, b| a.rotate_left(5) ^ u32::from(b)),
        );
    eprintln!("{}: seed {seed}", src.name);
    let mut rnd = Rnd::new(seed, 1);
    let mut m = Model::new(seed);
    for _ in 0..size.rows {
        m.insert();
    }
    let run = format!("mx_{}_{}", src.name, base36(nanos()));
    let mut cleanups = Cleanups(Vec::new());
    let r = (src.setup)(&run, &m);
    cleanups.0.push(r.cleanup);
    let mut readers = Vec::new();
    let mut sink_conf = Vec::new();
    for s in sinks(&run) {
        cleanups.0.push(s.cleanup);
        sink_conf.push(format!(
            r#"{{"name": {}, "batch": {{"max_records": {}, "max_wait": "5ms"}}, "sink": {}}}"#,
            js(s.name),
            1 + rnd.below(100),
            s.sink
        ));
        readers.push((s.name, s.read));
    }
    let queue = 20 + rnd.below(300);
    let pipeline = |interval: &str| {
        format!(
            r#"{{"name": "p", "on_error": "stop", "checkpoint_interval": {}, "queue": {{"max_records": {queue}}},
                "source": {}, "transforms": {}, "sinks": [{}]}}"#,
            js(interval),
            r.source,
            r.transforms,
            sink_conf.join(", ")
        )
    };
    let dir = std::env::temp_dir().join(format!("akit-{run}"));
    std::fs::create_dir_all(&dir).unwrap();
    let load = |interval: &str| {
        let text = format!(
            r#"{{"sync": {{"state_dir": {}, "pipelines": [{}]}}}}"#,
            js(&dir.display().to_string()),
            pipeline(interval)
        );
        akit_config::from_json(&text, None)
            .unwrap_or_else(|e| panic!("{}: the pipeline's config: {e:?}\n{text}", src.name))
            .sync
            .expect("a sync section")
    };
    let cfg = load("1ms");
    // The first run saves no checkpoint but its source's start: it is killed before its first,
    // with rows in the sinks, as a source of a snapshot then a stream must survive (fit's I192
    // fix, akit's `save_start`).
    let cfg_first = load("1h");

    // The load, while the pipeline runs and is killed.
    let txs: Vec<_> = (0..size.txs).map(|_| m.tx(src.txs, src.rekey)).collect();
    let stop = Arc::new(AtomicBool::new(false));
    let _stop_guard = StopOnDrop(Arc::clone(&stop));
    let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let mut apply = r.apply;
    let stop2 = Arc::clone(&stop);
    let gate = Arc::new(Gate::new(size.kills, txs.len()));
    let gate2 = Arc::clone(&gate);
    let load_thread = std::thread::Builder::new()
        .name(format!("load-{}", src.name))
        .spawn(move || {
            let mut lr = Rnd::new(seed, 2);
            for (i, tx) in txs.iter().enumerate() {
                if stop2.load(Ordering::SeqCst) || !gate2.wait_for(i, &stop2) {
                    break;
                }
                if let Err(e) = apply(tx) {
                    let _ = done_tx.send(Err(e));
                    return;
                }
                // Two milliseconds at least: ClickHouse versions a key's rows by their commit
                // times, MongoDB's and TiDB's in milliseconds.
                std::thread::sleep(Duration::from_millis(2 + lr.below(8) as u64));
            }
            let _ = done_tx.send(Ok(()));
        })
        .unwrap();

    let points = Point::ALL;
    let mut kills = 0;
    for round in 0..size.kills {
        gate.start(round);
        let (mut at, mut c) = (points[rnd.below(points.len())], &cfg);
        if round == 0 {
            (at, c) = (Point::Written, &cfg_first); // killed for sure, before its first checkpoint
        }
        let mut nth = 1 + rnd.below(200) as u32;
        if matches!(at, Point::CheckpointWritten | Point::CheckpointSaved) {
            nth = 1 + rnd.below(5) as u32;
        }
        // Killed at the point's nth time, or at its next once the round has used the load's share
        // it was given (`Gate`): a source that hands its changes over in fewer, larger batches
        // (SQL Server's CDC) may not pass a point 200 times in it.
        let seen = Arc::new(AtomicU32::new(0));
        let s2 = Arc::clone(&seen);
        let g2 = Arc::clone(&gate);
        let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
            p == at && (s2.fetch_add(1, Ordering::SeqCst) + 1 == nth || g2.hungry())
        }))));
        rt.apply(Some(c))
            .unwrap_or_else(|e| panic!("{}: {e}", src.name));
        let deadline = Instant::now() + Duration::from_secs(20);
        while state_of(&rt) != "killed" && Instant::now() < deadline {
            assert_ne!(
                state_of(&rt),
                "stopped",
                "{}: the pipeline stopped: {:?}",
                src.name,
                rt.status()
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        if state_of(&rt) == "killed" {
            kills += 1;
        } else {
            eprintln!("{}: not killed at {} #{nth}", src.name, at.name());
        }
        rt.close(Duration::from_secs(10));
    }
    gate.start(size.kills);
    // Every round is given load enough to be killed in (`Gate`); one that is not is logged, as
    // fit does, but a run with none tested no recovery at all.
    assert!(
        kills > 0 || size.kills == 0,
        "{}: not killed in any of {} rounds",
        src.name,
        size.kills
    );
    let rt = Runtime::new(options(None));
    rt.apply(Some(&cfg))
        .unwrap_or_else(|e| panic!("{}: {e}", src.name));
    let ended = done_rx.recv_timeout(Duration::from_secs(600)); // a hang guard
    match ended {
        Ok(Ok(())) => {}
        Ok(Err(e)) => panic!("{}: the load: {e}", src.name),
        Err(_) => panic!("{}: the load did not end", src.name),
    }
    let _ = load_thread.join();
    let want = m.state();
    if let Some(mut st) = r.state {
        let d = diff(&want, &st());
        assert!(
            d.is_empty(),
            "{}: the source does not hold the load's rows: {d}",
            src.name
        );
    }
    let mut pending: Vec<(&str, String)> = readers
        .iter()
        .map(|(n, _)| (*n, "not read".to_owned()))
        .collect();
    let deadline = Instant::now() + Duration::from_secs(300); // a hang guard
    loop {
        pending.clear();
        for (name, read) in &mut readers {
            let d = diff(&want, &read());
            if !d.is_empty() {
                pending.push((name, d));
            }
        }
        if pending.is_empty() {
            break;
        }
        let st = state_of(&rt);
        if st == "stopped" || Instant::now() > deadline {
            let all: Vec<String> = pending.iter().map(|(n, d)| format!("{n}: {d}")).collect();
            panic!(
                "{}: the pipeline is {st}: {:?}\n{}",
                src.name,
                rt.status(),
                all.join("\n")
            );
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    rt.close(Duration::from_secs(10));
    let _ = std::fs::remove_dir_all(&dir);
    eprintln!(
        "{}: {} rows in every sink, equal to the source's, after {} transactions across {kills} kills",
        src.name,
        want.len(),
        size.txs
    );
}

/// The gate holds each round's share back until the round starts, is hungry while it waits, lets
/// one transaction through every two seconds, and lets everything through after the last round.
#[test]
fn gate_holds_the_rounds_shares() {
    let stop = AtomicBool::new(false);
    let g = Arc::new(Gate::new(4, 500)); // a share of 50; round 0 may apply 300
    assert!(g.wait_for(299, &stop));
    assert!(!g.hungry());

    // The 300th waits for round 1, hungry meanwhile.
    let g2 = Arc::clone(&g);
    let t = Instant::now();
    let starter = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !g2.hungry() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        let hungry = g2.hungry();
        g2.start(1);
        hungry
    });
    assert!(g.wait_for(300, &stop));
    assert!(starter.join().unwrap(), "not hungry while it waited");
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    assert!(!g.hungry());

    // Round 1 may apply 350; the 350th goes through alone after two seconds.
    assert!(g.wait_for(349, &stop));
    let t = Instant::now();
    assert!(g.wait_for(350, &stop));
    assert!(g.hungry());
    assert!(
        t.elapsed() >= Duration::from_millis(1900),
        "{:?}",
        t.elapsed()
    );

    // After the last round, everything.
    g.start(4);
    let t = Instant::now();
    assert!(g.wait_for(499, &stop));
    assert!(t.elapsed() < Duration::from_millis(100));

    // A stopped load ends.
    let g = Gate::new(4, 500);
    stop.store(true, Ordering::SeqCst);
    assert!(!g.wait_for(300, &stop));
}
