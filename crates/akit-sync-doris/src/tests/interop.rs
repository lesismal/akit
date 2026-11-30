//! fit's interop tests (`test/sync/olap_test.go`), against real servers: Apache Doris and
//! StarRocks as fit's `test/sync/olap.sh` starts them (`apache/doris:fe-2.1.10` and
//! `be-2.1.10` sharing a network namespace, the frontend's redirect to the backend followed;
//! `starrocks/allin1-ubuntu:3.4.8`, loaded through its backend), user root without a password.
//!
//! They are `#[ignore]`d, and run with `cargo test -p akit-sync-doris -- --ignored` when the
//! environment names a server: `AKIT_SYNC_DORIS_URL` (a frontend's HTTP port, or a backend's)
//! and `AKIT_SYNC_DORIS_ADDR` (a frontend's MySQL port), `AKIT_SYNC_STARROCKS_URL` and
//! `AKIT_SYNC_STARROCKS_ADDR`; without either they are skipped, unless
//! `AKIT_SYNC_INTEROP=required`, which fails instead.

use std::sync::Arc;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akit_sync::{
    Ctx, Field, Op, Options, Point, Record, Registry, Run, Sink, Source as _, Stopped, Time, Value,
    run_pipeline,
};
use akit_sync_mysql::wire;
use akit_sync_net::Net;

use super::{TempDir, lock, sink_conf, source_conf};
use crate::values::Cell;
use crate::{DorisSink, DorisSource, register};

/// A Doris or StarRocks the tests use (fit's `olapServer`).
struct Server {
    flavor: &'static str,
    url: String,
    addr: String,
}

fn servers() -> Vec<Server> {
    let mut out = Vec::new();
    for flavor in ["doris", "starrocks"] {
        let up = flavor.to_uppercase();
        let var = |k: &str| std::env::var(format!("AKIT_SYNC_{up}_{k}")).unwrap_or_default();
        let (url, addr) = (var("URL"), var("ADDR"));
        if !url.is_empty() && !addr.is_empty() {
            out.push(Server { flavor, url, addr });
        }
    }
    if out.is_empty() {
        assert!(
            std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
            "neither AKIT_SYNC_DORIS_URL nor AKIT_SYNC_STARROCKS_URL is set"
        );
        eprintln!(
            "skipped: no Doris or StarRocks, AKIT_SYNC_DORIS_URL and AKIT_SYNC_STARROCKS_URL are not set"
        );
    }
    out
}

/// A `Ctx` cancelled after `d` unless it is done before: a hang fails the test rather than
/// holding it.
fn guard(d: Duration) -> Ctx {
    let ctx = Ctx::new();
    let c = ctx.clone();
    std::thread::spawn(move || {
        if !c.wait(d) {
            c.cancel();
        }
    });
    ctx
}

fn now_nanos() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
    .unwrap_or(0)
}

/// The admin's connection: SQL over the frontend's MySQL port.
struct Admin {
    c: wire::Conn,
    _net: Net,
}

impl Admin {
    fn exec(&mut self, sql: &str) {
        if let Err(e) = self.c.exec(sql, &[]) {
            panic!("{sql}: {e}");
        }
    }

    /// The rows of `sql`, each as its values joined by `|`, sorted (fit's `olapRows`).
    fn rows(&mut self, sql: &str) -> Vec<String> {
        let mut rows = self
            .c
            .query(sql, &[])
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        let mut out = Vec::new();
        while rows.next_row().unwrap() {
            let parts: Vec<String> = rows
                .values()
                .map(|v| match Cell::of(v) {
                    Cell::Null => "NULL".to_owned(),
                    Cell::Int(i) => i.to_string(),
                    Cell::Uint(u) => u.to_string(),
                    Cell::Float(f) => f.to_string(),
                    Cell::Double(f) => f.to_string(),
                    Cell::DateTime(d) => d.to_string(),
                    Cell::Time(t) => t.to_string(),
                    Cell::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
                })
                .collect();
            out.push(parts.join("|"));
        }
        rows.close().unwrap();
        out.sort();
        out
    }
}

impl Server {
    fn admin(&self, ctx: &Ctx) -> Admin {
        let net = Net::own().unwrap();
        let cfg = wire::Config {
            address: self.addr.clone(),
            user: "root".into(),
            timeout: Duration::from_secs(60),
            ..wire::Config::default()
        };
        let c = wire::Conn::dial(&net, cfg, ctx).unwrap();
        let mut a = Admin { c, _net: net };
        a.exec("CREATE DATABASE IF NOT EXISTS akit_sync_test");
        a
    }

    /// Makes `akit_sync_test.name` afresh, of the unique (Doris) or primary (StarRocks) key
    /// model on id, or the duplicate model with `dup` (fit's `table`).
    fn table(&self, a: &mut Admin, name: &str, cols: &str, dup: bool) -> String {
        let full = format!("akit_sync_test.{name}");
        let mut model = if self.flavor == "starrocks" {
            "PRIMARY KEY(id)"
        } else {
            "UNIQUE KEY(id)"
        };
        let mut props = r#""replication_num" = "1""#.to_owned();
        if dup {
            model = "DUPLICATE KEY(id)";
        } else if self.flavor == "doris" {
            props.push_str(r#", "enable_unique_key_merge_on_write" = "true""#);
        }
        a.exec(&format!("DROP TABLE IF EXISTS {full}"));
        a.exec(&format!(
            "CREATE TABLE {full} ({cols}) {model} DISTRIBUTED BY HASH(id) BUCKETS 2 PROPERTIES ({props})"
        ));
        full
    }

    /// The sink's params with `extra`: its labels its own, since labels outlive a table dropped
    /// and made again.
    fn sink_params(&self, extra: &str) -> String {
        let mut p = format!(
            r#""urls": [{:?}], "username": "root", "flavor": {:?}"#,
            self.url, self.flavor
        );
        if !extra.contains("\"label_prefix\"") {
            p.push_str(&format!(r#", "label_prefix": "t{}""#, now_nanos()));
        }
        if !extra.is_empty() {
            p.push_str(", ");
            p.push_str(extra);
        }
        format!("{{{p}}}")
    }

    fn sink(&self, extra: &str) -> DorisSink {
        let c = sink_conf(&self.sink_params(extra)).unwrap();
        DorisSink::with_env(&c, &Registry::standard(), &super::env).unwrap()
    }
}

/// The n-th change of a stream: an op on id with value v, its position n (fit's `changes`'s).
fn change(table: &str, n: usize, op: Op, id: i64, v: &str) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = table.into();
    r.op = Some(op);
    r.key = Value::Map(vec![Field::new("id", Value::Int(id))]);
    r.commit_time = Some(Time::utc(1_700_000_000 + i64::try_from(n).unwrap(), 0));
    r.position = Some(format!(r#"{{"n":{n}}}"#));
    let row = Value::Map(vec![
        Field::new("id", Value::Int(id)),
        Field::new("v", Value::String(v.into())),
    ]);
    if op == Op::Delete {
        r.before = row;
    } else {
        r.after = row;
    }
    Arc::new(r)
}

/// A stream of inserts, updates and deletes of 200 ids, and the rows it leaves as `id|v`,
/// sorted (fit's `changes`).
fn changes(table: &str) -> (Vec<Arc<Record>>, Vec<String>) {
    let mut recs = Vec::new();
    let mut want = std::collections::BTreeMap::new();
    let mut add = |op: Op, id: i64, v: &str| {
        recs.push(change(table, recs.len() + 1, op, id, v));
        if op == Op::Delete {
            want.remove(&id);
        } else {
            want.insert(id, v.to_owned());
        }
    };
    for i in 0..200 {
        add(Op::Insert, i, "v1");
    }
    for i in 0..200 {
        if i % 10 == 0 {
            add(Op::Delete, i, "v1");
            add(Op::Insert, i, "v3");
        } else if i % 5 == 0 {
            add(Op::Delete, i, "v1");
        } else if i % 2 == 0 {
            add(Op::Update, i, "v2");
        }
    }
    let mut rows: Vec<String> = want.iter().map(|(id, v)| format!("{id}|{v}")).collect();
    rows.sort();
    (recs, rows)
}

fn write_all(s: &DorisSink, ctx: &Ctx, recs: &[Arc<Record>], size: usize) {
    for chunk in recs.chunks(size) {
        s.write(ctx, chunk).unwrap();
    }
}

/// fit's `TestDorisSinkDedup`: a batch loaded twice into a duplicate model table, as a pipeline
/// does when it crashes after the load and before the checkpoint, is kept once; a batch cut
/// differently is a new load.
#[test]
#[ignore = "needs Doris or StarRocks: AKIT_SYNC_DORIS_URL, AKIT_SYNC_STARROCKS_URL"]
fn interop_sink_dedup() {
    for s in servers() {
        eprintln!("{}", s.flavor);
        let ctx = guard(Duration::from_secs(300));
        let mut a = s.admin(&ctx);
        let table = s.table(&mut a, "dedup", "id BIGINT, v VARCHAR(20)", true);
        let (recs, _) = changes(&table);
        let recs = &recs[..100];
        let sink = s.sink("");
        sink.test(&ctx).unwrap();
        write_all(&sink, &ctx, recs, 100);
        write_all(&sink, &ctx, recs, 100);
        assert_eq!(a.rows(&format!("SELECT COUNT(*) FROM {table}")), ["100"]);
        write_all(&sink, &ctx, &recs[..50], 50);
        assert_eq!(
            a.rows(&format!("SELECT COUNT(*) FROM {table}")),
            ["150"],
            "a batch cut differently"
        );
    }
}

/// fit's `TestDorisSinkConverges`: inserts, updates and deletes replayed from the middle and
/// from the start in batches of other sizes, as JSON and as CSV: the table holds each id's last
/// state.
#[test]
#[ignore = "needs Doris or StarRocks: AKIT_SYNC_DORIS_URL, AKIT_SYNC_STARROCKS_URL"]
fn interop_sink_converges() {
    for s in servers() {
        let ctx = guard(Duration::from_secs(600));
        let mut a = s.admin(&ctx);
        for format in ["json", "csv"] {
            eprintln!("{} {format}", s.flavor);
            let table = s.table(
                &mut a,
                &format!("converge_{format}"),
                "id BIGINT NOT NULL, v VARCHAR(20)",
                false,
            );
            let (recs, want) = changes(&table);
            let sink = s.sink(&format!(r#""format": {format:?}"#));
            write_all(&sink, &ctx, &recs, 37);
            write_all(&sink, &ctx, &recs[recs.len() / 2..], 23);
            write_all(&sink, &ctx, &recs, 101);
            write_all(&sink, &ctx, &recs[recs.len() / 3..], 37);
            let got = a.rows(&format!("SELECT id, v FROM {table}"));
            assert_eq!(got, want, "{} {format}", s.flavor);
        }
    }
}

/// fit's `TestDorisSinkPartial`: only the columns a record has are updated.
#[test]
#[ignore = "needs Doris or StarRocks: AKIT_SYNC_DORIS_URL, AKIT_SYNC_STARROCKS_URL"]
fn interop_sink_partial() {
    for s in servers() {
        eprintln!("{}", s.flavor);
        let ctx = guard(Duration::from_secs(300));
        let mut a = s.admin(&ctx);
        let table = s.table(
            &mut a,
            "partial",
            "id BIGINT NOT NULL, v VARCHAR(20), w VARCHAR(20)",
            false,
        );
        let rec = |op: Op, n: i64, fields: Vec<Field>| {
            let mut r = Record::default();
            r.namespace.clone_from(&table);
            r.op = Some(op);
            r.position = Some(format!(r#"{{"n":{n}}}"#));
            r.after = Value::Map(fields);
            Arc::new(r)
        };
        let full: Vec<Arc<Record>> = (0..10)
            .map(|i| {
                rec(
                    Op::Insert,
                    i + 1,
                    vec![
                        Field::new("id", Value::Int(i)),
                        Field::new("v", Value::String("v".into())),
                        Field::new("w", Value::String("w".into())),
                    ],
                )
            })
            .collect();
        write_all(&s.sink(""), &ctx, &full, 10);
        let ups: Vec<Arc<Record>> = (0..5)
            .map(|i| {
                rec(
                    Op::Update,
                    i + 1,
                    vec![
                        Field::new("id", Value::Int(i * 2)),
                        Field::new("w", Value::String("W".into())),
                    ],
                )
            })
            .collect();
        let partial = s.sink(&format!(
            r#""partial_columns": true, "label_prefix": "p{}""#,
            now_nanos()
        ));
        write_all(&partial, &ctx, &ups, 5);
        let got = a.rows(&format!("SELECT id, v, w FROM {table} WHERE w = 'W'"));
        assert_eq!(got.len(), 5, "{got:?}");
        assert_eq!(got[0], "0|v|W");
    }
}

/// fit's `TestDorisSinkBadRow`: a batch with a row the table refuses: only that record fails,
/// for good, the rows before it loaded.
#[test]
#[ignore = "needs Doris or StarRocks: AKIT_SYNC_DORIS_URL, AKIT_SYNC_STARROCKS_URL"]
fn interop_sink_bad_row() {
    for s in servers() {
        eprintln!("{}", s.flavor);
        let ctx = guard(Duration::from_secs(300));
        let mut a = s.admin(&ctx);
        let table = s.table(&mut a, "bad", "id BIGINT NOT NULL, v INT NOT NULL", true);
        let recs: Vec<Arc<Record>> = (0..10)
            .map(|i| {
                let mut r = Record::default();
                r.namespace.clone_from(&table);
                r.op = Some(Op::Insert);
                r.position = Some(format!(r#"{{"n":{}}}"#, i + 1));
                r.after = Value::Map(vec![
                    Field::new("id", Value::Int(i)),
                    Field::new("v", if i == 6 { Value::Null } else { Value::Int(i) }),
                ]);
                Arc::new(r)
            })
            .collect();
        let err = s.sink("").write(&ctx, &recs).unwrap_err();
        assert_eq!(err.index, Some(6), "{err}");
        assert!(err.permanent, "{err}");
        assert_eq!(a.rows(&format!("SELECT COUNT(*) FROM {table}")), ["6"]);
    }
}

/// Runs `src` until it has emitted `n` records (0: all), or ends.
fn collect(src: &DorisSource, from: Option<&str>, once: bool, n: usize) -> Vec<Record> {
    let ctx = guard(Duration::from_secs(180));
    let got = std::sync::Mutex::new(Vec::new());
    let emit = |r: Record| {
        let mut g = lock(&got);
        g.push(r);
        if g.len() == n { Err(Stopped) } else { Ok(()) }
    };
    let res = src.run(&ctx, &Run::new(from.map(str::to_owned), once, "p", &emit));
    let got = got.into_inner().unwrap();
    ctx.cancel();
    if let Err(e) = res {
        assert!(n > 0 && got.len() == n, "after {} records: {e}", got.len());
    }
    got
}

fn ids(recs: &[Record]) -> String {
    recs.iter()
        .map(|r| {
            let id = r.key.get("id").map_or(-1, Value::as_int);
            format!("{}:{id}", r.op.unwrap())
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// fit's `TestDorisSource`: a table read by a cursor with many rows on each cursor value, in
/// small pages, stopped half way and resumed from the last record's position without a gap or a
/// repeat; then rows written since polled, a delete among them.
#[test]
#[ignore = "needs Doris or StarRocks: AKIT_SYNC_DORIS_URL, AKIT_SYNC_STARROCKS_URL"]
fn interop_source() {
    for s in servers() {
        eprintln!("{}", s.flavor);
        let ctx = guard(Duration::from_secs(300));
        let mut a = s.admin(&ctx);
        let table = s.table(
            &mut a,
            "source",
            "id BIGINT NOT NULL, v VARCHAR(20), updated_at DATETIME, deleted BOOLEAN",
            false,
        );
        let vals: Vec<String> = (0..100)
            .map(|i| format!("({i}, 'v{i}', '2026-01-01 00:00:{:02}', false)", i / 10))
            .collect();
        a.exec(&format!("INSERT INTO {table} VALUES {}", vals.join(",")));
        let c = source_conf(&format!(
            r#"{{"address": {:?}, "username": "root", "table": {table:?}, "key": ["id"], "cursor": "updated_at", "deleted_column": "deleted", "page_rows": 7, "poll_interval": "100ms"}}"#,
            s.addr
        ))
        .unwrap();
        let src = DorisSource::with_env(&c, &Registry::standard(), &super::env).unwrap();
        src.test(&ctx).unwrap();
        let first = collect(&src, None, false, 45);
        let rest = collect(&src, first[44].position.as_deref(), true, 0);
        let all: Vec<Record> = first.into_iter().chain(rest).collect();
        assert_eq!(all.len(), 100);
        let mut seen = std::collections::HashSet::new();
        for r in &all {
            let id = r.key.get("id").map_or(-1, Value::as_int);
            assert!(seen.insert(id), "id {id} twice");
        }
        assert!(
            matches!(all[0].after.get("updated_at"), Some(Value::Time(_))),
            "{:?}",
            all[0]
        );
        a.exec(&format!("INSERT INTO {table} VALUES (5, 'gone', '2026-01-02 00:00:00', true), (500, 'new', '2026-01-02 00:00:00', false)"));
        let more = collect(&src, all[99].position.as_deref(), false, 2);
        assert_eq!(ids(&more), "delete:5,insert:500");
    }
}

/// A seed of the time, and numbers from it (`SplitMix64`).
struct Rand(u64);

impl Rand {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n.max(1)
    }
}

/// Runs the pipeline `p` of `cfg` again and again, killed at random points by the crash hook,
/// then once to its end; the kills (fit's `runKilled`).
fn run_killed(cfg: &akit_config::sync::Sync, rnd: &mut Rand, rounds: usize) -> usize {
    let registry = || register(Registry::standard());
    let mut kills = 0;
    for round in 0..rounds {
        let mut at = Point::ALL[usize::try_from(rnd.below(Point::ALL.len() as u64)).unwrap()];
        if round == 0 {
            at = Point::Emitted;
        }
        let nth = if matches!(at, Point::CheckpointWritten | Point::CheckpointSaved) {
            1 + i32::try_from(rnd.below(3)).unwrap()
        } else {
            1 + i32::try_from(rnd.below(300)).unwrap()
        };
        let seen = Arc::new(AtomicI32::new(0));
        let st = run_pipeline(
            cfg,
            "p",
            Options {
                registry: registry(),
                crash: Some(Arc::new(move |_, p| {
                    p == at && seen.fetch_add(1, Ordering::AcqRel) + 1 == nth
                })),
                ..Options::default()
            },
            &guard(Duration::from_secs(180)),
        )
        .unwrap();
        match st.state {
            "killed" => kills += 1,
            "finished" => break,
            _ => panic!("the pipeline is {}: {st:?}", st.state),
        }
    }
    let st = run_pipeline(
        cfg,
        "p",
        Options {
            registry: registry(),
            ..Options::default()
        },
        &guard(Duration::from_secs(300)),
    )
    .unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    kills
}

/// fit's `TestDorisAcrossKills`: generate's records, of every value type and with updates and
/// deletes, copied into a table through a pipeline killed at random points and started again
/// from its checkpoint: the table ends with every row as the records leave it.
#[test]
#[ignore = "needs Doris or StarRocks: AKIT_SYNC_DORIS_URL, AKIT_SYNC_STARROCKS_URL"]
fn interop_across_kills() {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    for s in servers() {
        let seed = now_nanos() ^ SEQ.fetch_add(1, Ordering::Relaxed);
        eprintln!("{} seed {seed}", s.flavor);
        let mut rnd = Rand(seed);
        let ctx = guard(Duration::from_secs(900));
        let mut a = s.admin(&ctx);
        let table = s.table(
            &mut a,
            "kills",
            "id BIGINT NOT NULL, name VARCHAR(40), `count` BIGINT, score DOUBLE, price DECIMAL(20, 2), even BOOLEAN, \
             `blob` VARCHAR(40), `at` DATETIME, `day` DATE, doc JSON, tags JSON, `none` VARCHAR(10)",
            false,
        );
        const TOTAL: usize = 3000;
        let dir = TempDir::new();
        let format = ["json", "csv"][usize::try_from(rnd.below(2)).unwrap()];
        let params = s.sink_params(&format!(
            r#""format": {format:?}, "label_prefix": "k{seed}""#
        ));
        let cfg = format!(
            r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
            "source": {{"module": "generate", "params": {{"records": {TOTAL}, "tx_size": {}, "namespace": {table:?}}}}},
            "sinks": [{{"name": "olap", "batch": {{"max_records": {}, "max_wait": "1ms"}}, "sink": {{"module": "doris", "params": {params}}}}}]}}]}}}}"#,
            dir.join("state"),
            1 + rnd.below(20),
            1 + rnd.below(300),
        );
        let conf = akit_config::from_json(&cfg, None).unwrap();
        let kills = run_killed(conf.sync.as_ref().unwrap(), &mut rnd, 8);
        let want = (0..TOTAL).filter(|n| n % 7 != 6).count();
        assert_eq!(
            a.rows(&format!("SELECT COUNT(*) FROM {table}")),
            [want.to_string()],
            "{format}"
        );
        let got = a.rows(&format!(
            "SELECT id, name, `count`, score, price, even, `blob`, `at`, `day`, `none` FROM {table} WHERE id = 12"
        ));
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(
            got[0].starts_with("12|record-12|36|3|12.12|1|DAD/|2023-11-14 22:13:32"),
            "{format}: {got:?}"
        );
        assert!(got[0].ends_with("|NULL"), "{got:?}");
        assert!(got[0].contains("|2026-01-13"), "{got:?}");
        eprintln!("{TOTAL} records across {kills} kills, {format}");
    }
}
