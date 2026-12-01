//! The WASM transform against the built-in doing the same work (I172b, fit's I165b's benchmark,
//! `BenchmarkSyncTransform` in fit's `plugin/wasm/sync_test.go`): fit's test plugin in mode
//! `route`, renaming the namespace, against the built-in `route` with the same rename, per
//! record: the time and the host's allocations a record, over batches of 64 and 256 records, on
//! one instance and four, offered the binary form and JSON alone. Then a `generate` pipeline
//! through the plugin against one without, records a second, and the plugin's start (Go's
//! runtime in akio-wasm's interpreter) and its memory per instance.
//!
//! ```text
//! cargo bench -p akit-sync --features bench --bench sync_transform [-- FILTER]
//! ```
//!
//! On the benchmark host only (rules 23 and 30). `BENCH_SECS` sets how long each case runs (2 s
//! by default), `BENCH_RECORDS` the pipelines' records (200,000). The allocations are the
//! process's, counted by a global allocator (`stats_alloc`, so that akit has no `unsafe` of its
//! own), the instances' threads' included, as fit counts Go's `Mallocs`.

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::print_stdout
)]

use std::alloc::System;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use akit_config::sync as conf;
use akit_sync::wasm::{FORM_BINARY, FORM_JSON, WasmTransform};
use akit_sync::{Ctx, Options, Record, Registry, Transform, bench, run_pipeline};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// The plugin's config: fit's test plugin renaming `shop.orders` to `orders`, failing nothing.
const ROUTE: &str = r#"{"mode":"route","fail":-1}"#;

/// The records each op takes: fit's 256.
const RECORDS: u64 = 256;

fn secs() -> Duration {
    let s = std::env::var("BENCH_SECS")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(2.0);
    Duration::from_secs_f64(s)
}

/// fit's test plugin, built for akit's ABI (the tests' `tests/guests/sync-akit.wasm.gz`),
/// unpacked into a file of its own.
fn guest() -> PathBuf {
    let gz =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/guests/sync-akit.wasm.gz"))
            .unwrap();
    let code = akio_deflate::decompress(akio_deflate::Format::Gzip, &gz, 64 << 20).unwrap();
    let p = std::env::temp_dir().join(format!("akit-sync-bench-{}.wasm", std::process::id()));
    std::fs::write(&p, code).unwrap();
    p
}

/// fit's `GenerateRecord` of namespace `shop.orders`, `0` to `n`.
fn records(n: u64) -> Vec<Arc<Record>> {
    (0..n)
        .map(|i| Arc::new(akit_sync::testconn::generate_record("shop.orders", i, 0, 1)))
        .collect()
}

/// Runs `op` (over `n` records) for [`secs`], after one run unmeasured: the time and the
/// allocations a record.
fn per_record(name: &str, n: u64, mut op: impl FnMut()) {
    op();
    let region = Region::new(GLOBAL);
    let (start, mut ops) = (Instant::now(), 0u64);
    while start.elapsed() < secs() {
        op();
        ops += 1;
    }
    let took = start.elapsed();
    let allocs = region.change().allocations;
    let recs = (ops * n) as f64;
    println!(
        "{name:<28} {:>10.1} ns/record {:>8.2} allocs/record  ({ops} ops)",
        took.as_nanos() as f64 / recs,
        allocs as f64 / recs
    );
}

fn wasm(path: &Path, instances: usize, batch_records: usize) -> WasmTransform {
    WasmTransform::new(&conf::WasmTransform {
        path: path.to_string_lossy().into_owned(),
        config: ROUTE.to_owned(),
        instances,
        batch_records,
        ..conf::WasmTransform::default()
    })
    .unwrap()
}

/// The built-in `route` and the plugin, per record.
fn transforms(path: &Path, filter: &str) {
    let input = records(RECORDS);
    if "builtin".contains(filter) {
        let mut map = BTreeMap::new();
        map.insert("shop.orders".to_owned(), "orders".to_owned());
        let mut tr = bench::builtin(&conf::Transform::Route(conf::Route {
            map,
            rules: Vec::new(),
            drop_unmatched: false,
        }))
        .unwrap();
        check(|emit: &mut dyn FnMut(Arc<Record>)| {
            for r in &input {
                tr.apply(Arc::clone(r), &mut |o| emit(o)).unwrap();
            }
        });
        per_record("builtin", RECORDS, || {
            for r in &input {
                tr.apply(Arc::clone(r), &mut |_| {}).unwrap();
            }
        });
    }
    for (form_name, form) in [("binary", FORM_BINARY), ("json", FORM_JSON)] {
        for batch in [64, 256] {
            for instances in [1, 4] {
                let name = format!("wasm-{form_name}-b{batch}-{instances}");
                if !name.contains(filter) {
                    continue;
                }
                let mut tr = bench::with_form(form, || wasm(path, instances, batch));
                assert_eq!(tr.form(), form, "{name}: the form the plugin took");
                let bt = tr.as_batch().unwrap();
                check(|emit: &mut dyn FnMut(Arc<Record>)| {
                    bt.apply_batch(&input, &mut |_, o| emit(o), &mut |i, e| {
                        panic!("record {i}: {e}")
                    })
                    .unwrap();
                });
                per_record(&name, RECORDS, || {
                    bt.apply_batch(&input, &mut |_, _| {}, &mut |i, e| {
                        panic!("record {i}: {e}")
                    })
                    .unwrap();
                });
            }
        }
    }
}

/// Checks once that `run` renames every record, before it is timed.
fn check(run: impl FnOnce(&mut dyn FnMut(Arc<Record>))) {
    let mut n = 0;
    run(&mut |o| {
        assert_eq!(o.namespace, "orders");
        n += 1;
    });
    assert_eq!(n, RECORDS);
}

/// A `generate` pipeline of `BENCH_RECORDS` records into `stdout` (to a null writer), through
/// the plugin on `instances` (none: no transform): records a second.
fn pipeline(path: &Path, name: &str, instances: Option<usize>) {
    let n: u64 = std::env::var("BENCH_RECORDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200_000);
    let dir = std::env::temp_dir().join(format!("akit-sync-bench-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let transforms = instances.map_or(String::new(), |i| {
        format!(
            r#""transforms": [{{"module": "wasm", "params": {{"path": {:?}, "config": {ROUTE:?}, "instances": {i}, "batch_records": 256}}}}],"#,
            path.to_string_lossy()
        )
    });
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
            "source": {{"module": "generate", "params": {{"records": {n}, "namespace": "shop.orders"}}}},
            {transforms}
            "sinks": [{{"name": "out", "sink": {{"module": "stdout"}}}}]}}]}}}}"#,
        dir.to_string_lossy()
    );
    let s = akit_config::from_json(&src, None)
        .unwrap_or_else(|e| panic!("{e}\n{src}"))
        .sync
        .unwrap();
    let opts = Options {
        registry: Registry::standard(),
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    };
    let start = Instant::now();
    let st = run_pipeline(&s, "p", opts, &Ctx::new()).unwrap();
    let took = start.elapsed();
    assert_eq!(st.state, "finished", "{name}: {st:?}");
    println!(
        "{name:<28} {:>10.0} records/s  ({n} records in {took:?})",
        n as f64 / took.as_secs_f64()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Resident bytes, from `/proc/self/statm` (Linux; `None` elsewhere).
fn resident() -> Option<usize> {
    let s = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: usize = s.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4096)
}

/// The plugin's start on `instances` instances, and its resident memory per instance.
fn start(path: &Path, instances: usize) {
    let before = resident();
    let t = Instant::now();
    let tr = wasm(path, instances, 256);
    let took = t.elapsed();
    let per = before.zip(resident()).map(|(b, a)| {
        format!(
            "{:.1} MiB",
            a.saturating_sub(b) as f64 / f64::from(1 << 20) / instances as f64
        )
    });
    println!(
        "start-{instances:<22} {took:>12.2?}  resident a instance: {}",
        per.as_deref().unwrap_or("not measured here")
    );
    drop(tr);
}

fn main() {
    // `cargo bench` passes `--bench`; the first other argument filters the cases by name.
    let filter = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .unwrap_or_default();
    akit_sync::testconn::set_stdout(Some(Box::new(std::io::sink())));
    let path = guest();
    for i in [1, 4] {
        if format!("start-{i}").contains(filter.as_str()) {
            start(&path, i);
        }
    }
    transforms(&path, &filter);
    for (name, instances) in [
        ("pipeline-none", None),
        ("pipeline-wasm-1", Some(1)),
        ("pipeline-wasm-4", Some(4)),
    ] {
        if name.contains(filter.as_str()) {
            pipeline(&path, name, instances);
        }
    }
    let _ = std::fs::remove_file(&path);
}
