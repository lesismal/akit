//! fit's `test/sync/exactly_once_test.go` (I198, fit's I191), shared by the MySQL, PostgreSQL and
//! SQL Server sinks' interop tests, which include it by path: the source `seqload`, inserts of
//! distinct keys in transactions of one to four, each row's `seq` its record's number; and
//! [`exactly_once`], which runs it into a sink through pipelines killed at random points (after
//! the sink's commit and before the file's checkpoint among them), then to its end, and counts
//! the writes with the caller's trigger: with `checkpoint: sink` as many writes as rows, none
//! twice; with `checkpoint: file` none lost, the writes made twice reported.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_sync::{
    Ctx, Field, Op, Options, Point, Record, Registry, Run, Runtime, Source, Tx, Value,
};

/// `total` inserts into `ns`, record `n` of key `n` and seq `n`, in transactions of one to four,
/// each record with a position (fit's `seqLoadRecords`).
pub(crate) fn seq_load_records(ns: &str, total: i64) -> Vec<Record> {
    let mut recs = Vec::new();
    let mut n = 0i64;
    while n < total {
        let size = (1 + n % 4).min(total - n);
        for i in 0..size {
            let k = n + i;
            let mut r = Record::default();
            r.namespace = ns.to_owned();
            r.op = Some(Op::Insert);
            r.key = Value::Map(vec![Field::new("id", Value::Int(k))]);
            r.after = Value::Map(vec![
                Field::new("id", Value::Int(k)),
                Field::new("seq", Value::Int(k)),
            ]);
            r.position = Some(format!(r#"{{"n":{}}}"#, k + 1));
            if size > 1 {
                r.tx = Tx {
                    id: format!("tx{n}"),
                    first: i == 0,
                    last: i == size - 1,
                };
            }
            recs.push(r);
        }
        n += size;
    }
    recs
}

/// The source `seqload`: the records, resumed after the checkpoint's; in mode `once` it ends at
/// their end, otherwise it waits.
struct SeqLoad(Arc<Vec<Record>>);

impl Source for SeqLoad {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let start = match run.from.as_deref() {
            None => 0,
            Some(p) => p
                .strip_prefix(r#"{"n":"#)
                .and_then(|p| p.strip_suffix('}'))
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or_else(|| format!("the position {p}"))?,
        };
        for r in self.0.iter().skip(start) {
            run.emit(r.clone()).map_err(|e| e.to_string())?;
        }
        if run.once {
            return Ok(());
        }
        let _ = ctx.wait(Duration::from_secs(3600));
        Ok(())
    }
}

/// A small random number generator (xorshift).
struct Rnd(u64);

impl Rnd {
    fn n(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % below
    }
}

/// Runs a seqload of `total` records into `ns` through a pipeline of `sink` (its JSON), in
/// `mode`, killed at random points twelve times and started again each time, then once to its
/// end (fit's `exactlyOnce`). `registry` adds the sink's module and its engine; `count` returns
/// how many rows the sink's table has, and how many writes its trigger counted, all and
/// distinct. With `checkpoint` `sink` every record is written once.
pub(crate) fn exactly_once(
    name: &str,
    mode: &str,
    checkpoint: &str,
    (ns, total): (&str, i64),
    sink: &str,
    registry: &(dyn Fn(Registry) -> Registry + Sync),
    count: &mut dyn FnMut() -> (i64, i64, i64),
) {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
        | 1;
    eprintln!("{name}: seed {seed}");
    let mut rnd = Rnd(seed);
    let recs = Arc::new(seq_load_records(ns, total));
    let options = |crash: Option<akit_sync::CrashHook>| {
        let recs = Arc::clone(&recs);
        Options {
            registry: registry(Registry::standard().source("seqload", move |_| {
                Ok(Arc::new(SeqLoad(Arc::clone(&recs))) as Arc<dyn Source>)
            })),
            crash,
            log: Some(Arc::new(|_, _| {})),
            ..Options::default()
        }
    };
    let dir = std::env::temp_dir().join(format!(
        "akit-exactly-once-{name}-{}-{}",
        std::process::id(),
        seed % 1_000_000
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": {mode:?}, "on_error": "stop", "checkpoint_interval": "1ms",
		"queue": {{"max_records": {}}},
		"source": {{"module": "seqload"}},
		"sinks": [{{"name": "db", "batch": {{"max_records": {}, "max_wait": "1ms"}}, "sink": {sink}}}]}}]}}}}"#,
        dir.to_string_lossy(),
        10 + rnd.n(60),
        1 + rnd.n(20),
    );
    let cfg = akit_config::from_json(&src, None)
        .unwrap_or_else(|e| panic!("{e}\n{src}"))
        .sync
        .unwrap();
    let points = [
        Point::Written,
        Point::Acknowledged,
        Point::CheckpointWritten,
        Point::Emitted,
        Point::Dispatched,
        Point::CheckpointSaved,
    ];
    let state = |rt: &Runtime| rt.status().first().map_or("", |s| s.state);
    let mut kills = 0;
    for round in 0..12 {
        let at = points[round % points.len()];
        let nth = 1 + u32::try_from(rnd.n(80)).unwrap();
        let seen = Arc::new(AtomicU32::new(0));
        let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
            p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
        }))));
        rt.apply(Some(&cfg)).unwrap();
        // A hang guard.
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            rt.wait(Duration::from_millis(20), |all| {
                all.iter()
                    .any(|s| s.state == "killed" || s.state == "finished")
            });
            let st = state(&rt);
            if st == "killed" {
                kills += 1;
                break;
            }
            if count().0 == total && (mode != "once" || st == "finished") {
                break;
            }
            assert!(
                st != "stopped" && Instant::now() < deadline,
                "{name}: the pipeline is {st}: {:?}",
                rt.status()
            );
        }
        rt.close(Duration::from_secs(30));
    }
    // To the end.
    let rt = Runtime::new(options(None));
    rt.apply(Some(&cfg)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(180);
    while count().0 < total {
        assert!(
            Instant::now() < deadline,
            "{name}: {} rows of {total}: {:?}",
            count().0,
            rt.status()
        );
        rt.wait(Duration::from_millis(20), |_| false);
    }
    rt.close(Duration::from_secs(30));
    let _ = std::fs::remove_dir_all(&dir);
    let (rows, writes, distinct) = count();
    assert!(
        rows == total && distinct == total,
        "{name}: {rows} rows and {distinct} records written, of {total}"
    );
    if checkpoint == "sink" {
        assert_eq!(
            writes,
            total,
            "{name}: checkpoint sink: {writes} writes of {total} records, {} twice, across {kills} kills",
            writes - total
        );
    }
    eprintln!(
        "{name}: checkpoint {checkpoint}: {total} records, {} written twice, across {kills} kills",
        writes - total
    );
}
