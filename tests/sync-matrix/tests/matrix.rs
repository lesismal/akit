//! The interoperability and recovery matrix (I199, fit's I192 and the second round's sources of
//! fit's I222): each source against one fixed set of sinks. For each source, a table (or
//! collection, topic, queue, stream) is filled, a pipeline of the source into every sink at once
//! is started, a mixed load of inserts, updates, deletes, key changes and transactions of several
//! changes is written to the source while the pipeline is killed at random crash points again and
//! again, and at the end every sink must hold what the source holds, row for row.
//!
//! The sinks are PostgreSQL, MySQL, MongoDB, Elasticsearch, ClickHouse and Redis (keys), one
//! server each. The sources are those of `sources.rs`: PostgreSQL, MySQL, MongoDB, TiDB through
//! TiCDC, Debezium's events in Kafka, RabbitMQ, NATS JetStream, Pulsar and MQTT (Mosquitto and
//! EMQX), SQL Server through CDC, and Doris polled by a cursor.
//! `AKIT_SYNC_MATRIX_SOURCES` (families separated by commas or spaces) picks some, every one when
//! unset; `AKIT_SYNC_MATRIX=full` runs a larger load with more kills. `tests/sync/matrix.sh`
//! starts one server of each kind and runs it. Without the sinks' servers the test says why and
//! passes, unless `AKIT_SYNC_INTEROP=required`. Every wait is bounded (rule 31).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    missing_docs,
    dead_code
)]

#[path = "matrix/configs.rs"]
mod configs;
#[path = "matrix/model.rs"]
mod model;
#[path = "matrix/servers.rs"]
mod servers;
#[path = "matrix/sinks.rs"]
mod sinks;
#[path = "matrix/sources.rs"]
mod sources;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_sync::{Options, Point, Runtime};

use model::{Model, Rnd, diff};
use servers::{Sinks, env, js, required};
use sources::Source;

/// The matrix's scale: the rows before the pipeline starts (its snapshot), the transactions of
/// the load, the kill rounds (fit's `mxScale`).
struct Size {
    rows: usize,
    txs: usize,
    kills: usize,
}

fn size() -> Size {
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

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

fn base36(mut n: u128) -> String {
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
struct Cleanups(Vec<Box<dyn FnOnce() + Send>>);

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
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn options(crash: Option<akit_sync::CrashHook>) -> Options {
    Options {
        registry: akit::sync_registry(),
        crash,
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    }
}

fn state_of(rt: &Runtime) -> String {
    rt.pipeline("p")
        .map_or_else(|| "none".into(), |s| s.state.to_owned())
}

/// One source through every sink, killed again and again under the load (fit's `mxRunSource`).
fn run_source(src: &Source, sinks: &Sinks, size: &Size) {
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
    for s in sinks::setup(sinks, &run) {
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
    let load_thread = std::thread::Builder::new()
        .name(format!("load-{}", src.name))
        .spawn(move || {
            let mut lr = Rnd::new(seed, 2);
            for tx in &txs {
                if stop2.load(Ordering::SeqCst) {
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
        let (mut at, mut c) = (points[rnd.below(points.len())], &cfg);
        if round == 0 {
            (at, c) = (Point::Written, &cfg_first); // killed for sure, before its first checkpoint
        }
        let mut nth = 1 + rnd.below(200) as u32;
        if matches!(at, Point::CheckpointWritten | Point::CheckpointSaved) {
            nth = 1 + rnd.below(5) as u32;
        }
        let seen = Arc::new(AtomicU32::new(0));
        let s2 = Arc::clone(&seen);
        let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
            p == at && s2.fetch_add(1, Ordering::SeqCst) + 1 == nth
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

/// Every source of the environment against the sinks, in parallel.
#[test]
fn matrix() {
    let sinks = match Sinks::from_env() {
        Ok(s) => s,
        Err(e) => {
            assert!(!required(), "{e}");
            eprintln!("matrix: skipped, {e} (tests/sync/matrix.sh sets them)");
            return;
        }
    };
    let (sources, none) = sources::sources();
    for n in &none {
        eprintln!("matrix: {n}");
    }
    if required() {
        assert!(none.is_empty(), "sources missing: {none:?}");
    }
    assert!(
        !sources.is_empty(),
        "AKIT_SYNC_MATRIX_SOURCES picks no source"
    );
    let size = size();
    let sinks = Arc::new(sinks);
    let size = Arc::new(size);
    let handles: Vec<_> = sources
        .into_iter()
        .map(|src| {
            let (sinks, size) = (Arc::clone(&sinks), Arc::clone(&size));
            let name = src.name.clone();
            let h = std::thread::Builder::new()
                .name(format!("matrix-{name}"))
                .spawn(move || run_source(&src, &sinks, &size))
                .unwrap();
            (name, h)
        })
        .collect();
    let failed: Vec<String> = handles
        .into_iter()
        .filter_map(|(name, h)| h.join().is_err().then_some(name))
        .collect();
    assert!(failed.is_empty(), "the matrix failed for {failed:?}");
}
