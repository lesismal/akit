//! The source `postgres`'s snapshot against PostgreSQL 13 to 17 (I186; fit's
//! `test/sync/postgres_snapshot_test.go`): a table read while rows are inserted, through a slot
//! made with the snapshot exported and through a temporary slot beside a slot that exists, every
//! row exactly once; three tables (an int key, a composite text and int key, none with `REPLICA
//! IDENTITY FULL`) written to while a pipeline into a memory sink is killed at its fifth saved
//! checkpoint, usually mid-snapshot, and run again, the snapshot then gone and the tables read
//! again, ending equal to the tables row for row (a checksum of every row); a job's chunks read
//! once each, and a chunk resumed after a key.
//!
//! `tests/sync/postgres.sh` starts the servers and runs it with `AKIT_SYNC_POSTGRES`,
//! `AKIT_SYNC_POSTGRES_PASSWORD` and `AKIT_SYNC_POSTGRES_CA`. Without the servers each test says
//! why and passes, unless `AKIT_SYNC_INTEROP=required`. Every wait is bounded.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    missing_docs
)]

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_sync::testconn::memory_store;
use akit_sync::{
    Chunker, Ctx, Op, Options, Point, Record, Registry, Run, Runtime, Source, Value, text_of,
};
use akit_sync_net::Net;
use akit_sync_postgres::PgSource;
use akit_sync_postgres::wire::{Config, Conn, TlsOptions};

/// One server of `AKIT_SYNC_POSTGRES`.
#[derive(Clone)]
struct Server {
    version: String,
    addr: String,
}

fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

fn servers(test: &str) -> Option<Vec<Server>> {
    let list = std::env::var("AKIT_SYNC_POSTGRES").unwrap_or_default();
    if list.is_empty() {
        assert!(
            std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
            "AKIT_SYNC_POSTGRES is not set"
        );
        eprintln!(
            "{test}: skipped, no PostgreSQL: AKIT_SYNC_POSTGRES is not set (tests/sync/postgres.sh sets it)"
        );
        return None;
    }
    Some(
        list.split(',')
            .map(|kv| {
                let (v, addr) = kv.split_once('=').unwrap_or(("", kv));
                Server {
                    version: v.to_owned(),
                    addr: addr.to_owned(),
                }
            })
            .collect(),
    )
}

/// Runs `f` against every server, in parallel; a failure names its server.
fn each(test: &str, f: impl Fn(&Server) + Sync) {
    let Some(list) = servers(test) else { return };
    std::thread::scope(|s| {
        let hs: Vec<_> = list
            .iter()
            .map(|srv| {
                let f = &f;
                std::thread::Builder::new()
                    .name(format!("{test}-pg{}", srv.version))
                    .spawn_scoped(s, move || f(srv))
                    .unwrap()
            })
            .collect();
        let mut failed = Vec::new();
        for (h, srv) in hs.into_iter().zip(&list) {
            if h.join().is_err() {
                failed.push(srv.version.clone());
            }
        }
        assert!(
            failed.is_empty(),
            "{test} failed against PostgreSQL {failed:?}"
        );
    });
}

fn user() -> String {
    std::env::var("AKIT_SYNC_POSTGRES_USER").unwrap_or_else(|_| "akit".into())
}

impl Server {
    fn config(&self) -> Config {
        let ca = std::env::var("AKIT_SYNC_POSTGRES_CA").expect("AKIT_SYNC_POSTGRES_CA is not set");
        let mut roots = akio::tls::RootCerts::empty();
        roots.add_pem(&std::fs::read(&ca).unwrap()).unwrap();
        Config {
            address: self.addr.clone(),
            user: user(),
            password: std::env::var("AKIT_SYNC_POSTGRES_PASSWORD").unwrap_or_default(),
            database: "akit".into(),
            tls: TlsOptions {
                roots: Some(roots),
                ..TlsOptions::default()
            },
            // A hang guard on every wait.
            timeout: Duration::from_secs(120),
            ..Config::default()
        }
    }

    fn connect(&self) -> Result<Conn, String> {
        Conn::connect(&net(), &Ctx::new(), self.config()).map_err(|e| e.to_string())
    }
}

fn exec(c: &mut Conn, sql: &str) {
    c.simple_query(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// A source's tables, publication and slot on one server, removed at the test's end.
struct Fixture {
    s: Server,
    c: Conn,
    suffix: String,
    publ: String,
    slot: String,
    tables: Vec<String>,
}

impl Fixture {
    fn new(s: &Server, tables: &[&str]) -> Fixture {
        static N: AtomicU64 = AtomicU64::new(0);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let suffix = format!(
            "{}_{}_{}",
            s.version,
            now.as_millis(),
            N.fetch_add(1, Ordering::Relaxed)
        );
        Fixture {
            s: s.clone(),
            c: s.connect().unwrap(),
            publ: format!("snappub_{suffix}"),
            slot: format!("snapslot_{suffix}"),
            tables: tables.iter().map(|t| format!("{t}_{suffix}")).collect(),
            suffix,
        }
    }

    fn table(&self, name: &str) -> String {
        format!("{name}_{}", self.suffix)
    }

    /// The source's params, `extra` (raw JSON members) added.
    fn params(&self, extra: &str) -> String {
        format!(
            r#"{{"address": {:?}, "user": {:?}, "password_env": "AKIT_SYNC_POSTGRES_PASSWORD", "database": "akit",
            "ca_file": {:?}, "publication": {:?}, "slot": {:?}, "create": true, "status_interval": "100ms"{extra}}}"#,
            self.s.addr,
            user(),
            std::env::var("AKIT_SYNC_POSTGRES_CA").unwrap_or_default(),
            self.publ,
            self.slot
        )
    }

    fn sync(&self, state_dir: &str, pipeline: &str) -> akit_config::sync::Sync {
        let src =
            format!(r#"{{"sync": {{"state_dir": {state_dir:?}, "pipelines": [{pipeline}]}}}}"#);
        akit_config::from_json(&src, None)
            .unwrap_or_else(|e| panic!("{e}\n{src}"))
            .sync
            .unwrap()
    }

    fn source(&self, extra: &str) -> Arc<PgSource> {
        let p = format!(
            r#"{{"name": "p", "source": {{"module": "postgres", "params": {}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}"#,
            self.params(extra)
        );
        let cfg = self.sync("/tmp/unused", &p);
        match &cfg.pipelines[0].source {
            akit_config::sync::Source::Postgres(c) => {
                Arc::new(PgSource::new(c, &Registry::standard()).unwrap())
            }
            other => panic!("{other:?}"),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let Ok(mut c) = self.s.connect() else { return };
        // The source's walsender may take a moment to go.
        for _ in 0..100 {
            let q = format!(
                "SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots WHERE slot_name = '{}'",
                self.slot
            );
            if c.simple_query(&q).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = c.simple_query(&format!("DROP PUBLICATION IF EXISTS {}", self.publ));
        for t in &self.tables {
            let _ = c.simple_query(&format!("DROP TABLE IF EXISTS {t}"));
        }
    }
}

/// A source run on a thread of its own, keeping what it emits.
struct SrcRun {
    recs: Arc<Mutex<Vec<Record>>>,
    ctx: Ctx,
    done: std::sync::mpsc::Receiver<Result<(), String>>,
}

fn run_source(src: &Arc<PgSource>) -> SrcRun {
    let recs: Arc<Mutex<Vec<Record>>> = Arc::default();
    let ctx = Ctx::new();
    let (tx, done) = std::sync::mpsc::channel();
    let (s2, r2, c2) = (Arc::clone(src), Arc::clone(&recs), ctx.clone());
    std::thread::spawn(move || {
        let emit = move |r: Record| {
            r2.lock().unwrap().push(r);
            Ok(())
        };
        let _ = tx.send(s2.run(&c2, &Run::new(None, false, "p", &emit)));
    });
    SrcRun { recs, ctx, done }
}

impl SrcRun {
    fn wait(&self, n: usize) {
        let until = Instant::now() + Duration::from_secs(180); // a hang guard
        loop {
            {
                let r = self.recs.lock().unwrap();
                if r.len() >= n {
                    return;
                }
                assert!(Instant::now() < until, "{} of {n} records", r.len());
            }
            if let Ok(e) = self.done.try_recv() {
                panic!(
                    "the source stopped after {} of {n} records: {e:?}",
                    self.recs.lock().unwrap().len()
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn end(self) {
        self.ctx.cancel();
        let _ = self
            .done
            .recv_timeout(Duration::from_secs(60))
            .expect("the run did not end");
    }
}

/// A value as the tests compare rows (fit's `pgSnapText`): ints in decimal, NULL, and the text
/// of the rest.
fn snap_text(v: &Value) -> String {
    match v {
        Value::Null => "NULL".into(),
        Value::Int(i) => i.to_string(),
        v => String::from_utf8_lossy(&text_of(v)).into_owned(),
    }
}

/// Applies records by key, as a sink writing by key does, and returns each table's rows as
/// text, sorted (fit's `pgConverge`): the table is the namespace's name before its suffix.
fn converge(recs: &[Arc<Record>]) -> BTreeMap<String, Vec<String>> {
    let mut state: HashMap<String, HashMap<String, String>> = HashMap::new();
    for r in recs {
        let name = r.namespace.trim_start_matches("public.");
        let ns = name.split_once('_').map_or(name, |(n, _)| n).to_owned();
        let rows = state.entry(ns).or_default();
        let key = r.key.to_json().unwrap();
        match r.op {
            Some(Op::Insert | Op::Update) => {
                let Value::Map(fs) = &r.after else {
                    panic!("{r:?}")
                };
                let cols: Vec<String> = fs.iter().map(|f| snap_text(&f.value)).collect();
                rows.insert(key, cols.join("|"));
            }
            Some(Op::Delete) => {
                rows.remove(&key);
            }
            _ => {}
        }
    }
    state
        .into_iter()
        .map(|(ns, rows)| {
            let mut v: Vec<String> = rows.into_values().collect();
            v.sort();
            (ns, v)
        })
        .collect()
}

/// A table's rows as [`converge`] has them (fit's `pgTableRows`).
fn table_rows(c: &mut Conn, table: &str, cols: &[&str]) -> Vec<String> {
    let exprs: Vec<String> = cols
        .iter()
        .map(|c| format!("coalesce({c}::text, 'NULL')"))
        .collect();
    let q = format!("SELECT concat_ws('|', {}) FROM {table}", exprs.join(", "));
    let res = c.simple_query(&q).unwrap_or_else(|e| panic!("{q}: {e}"));
    let mut out: Vec<String> = res[0]
        .rows
        .iter()
        .map(|r| String::from_utf8_lossy(r[0].as_deref().unwrap_or_default()).into_owned())
        .collect();
    out.sort();
    out
}

/// A checksum of rows (FNV-1a 64 of each in order), as the test reports them.
fn checksum(rows: &[String]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for r in rows {
        for b in r.bytes().chain(std::iter::once(b'\n')) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// A little random generator of the test's own (a seed logged).
struct Rnd(u64);

impl Rnd {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// fit's `TestPostgresSnapshotExact`: a table's snapshot read while rows are inserted, through a
/// slot made with the snapshot exported and through a temporary slot beside a slot that exists:
/// every row comes exactly once, from the snapshot or from the stream, never both, none missed.
#[test]
fn postgres_snapshot_exact() {
    each("postgres_snapshot_exact", |s| {
        for existing in [false, true] {
            let mut f = Fixture::new(s, &["x"]);
            let x = f.table("x");
            exec(
                &mut f.c,
                &format!("CREATE TABLE {x} (id int PRIMARY KEY, v text)"),
            );
            exec(
                &mut f.c,
                &format!("INSERT INTO {x} SELECT g, 'old' FROM generate_series(1, 3000) g"),
            );
            if existing {
                exec(
                    &mut f.c,
                    &format!("CREATE PUBLICATION {} FOR TABLE {x}", f.publ),
                );
                exec(
                    &mut f.c,
                    &format!(
                        "SELECT pg_create_logical_replication_slot('{}', 'pgoutput')",
                        f.slot
                    ),
                );
            }
            let stop = Arc::new(AtomicBool::new(false));
            let next = Arc::new(AtomicI64::new(3001));
            let writer = {
                let (s, x, stop, next) =
                    (s.clone(), x.clone(), Arc::clone(&stop), Arc::clone(&next));
                std::thread::spawn(move || {
                    let mut c = s.connect().unwrap();
                    while !stop.load(Ordering::SeqCst) {
                        let id = next.fetch_add(1, Ordering::SeqCst);
                        exec(&mut c, &format!("INSERT INTO {x} VALUES ({id}, 'new')"));
                    }
                })
            };
            let src = f.source(&format!(
                r#", "tables": [{x:?}], "snapshot": "initial", "chunk_rows": 400, "snapshot_parallel": 3"#
            ));
            let run = run_source(&src);
            run.wait(3000);
            std::thread::sleep(Duration::from_millis(200));
            stop.store(true, Ordering::SeqCst);
            writer.join().unwrap();
            let total = (next.load(Ordering::SeqCst) - 1) as usize;
            run.wait(total);
            std::thread::sleep(Duration::from_millis(200)); // anything more would be a duplicate
            let recs = run.recs.lock().unwrap().clone();
            run.end();
            let mut seen: HashMap<i64, usize> = HashMap::new();
            let mut snapshot = 0;
            for r in &recs {
                *seen.entry(r.key.get("id").unwrap().as_int()).or_default() += 1;
                if r.tx.id.is_empty() {
                    snapshot += 1;
                }
            }
            assert!(
                recs.len() == total && seen.len() == total,
                "pg{} existing slot {existing}: {} records of {} ids for {total} rows",
                s.version,
                recs.len(),
                seen.len()
            );
            eprintln!(
                "pg{} existing slot {existing}: {total} rows: {snapshot} from the snapshot, {} from the stream",
                s.version,
                total - snapshot
            );
        }
    });
}

/// fit's `TestPostgresSnapshotConverges`: tables with a primary key, a composite one and none
/// (`REPLICA IDENTITY FULL`) read while they are written to, through the runtime into a memory
/// sink; the run killed part way (at its fifth saved checkpoint), so the next resumes the
/// snapshot after its exported one is gone and reads the unfinished tables again; the sink ends
/// equal to the tables, row for row and by checksum.
#[test]
fn postgres_snapshot_converges() {
    each("postgres_snapshot_converges", |s| {
        let mut f = Fixture::new(s, &["a", "b", "c"]);
        let (a, b, c) = (f.table("a"), f.table("b"), f.table("c"));
        for sql in [
            format!("CREATE TABLE {a} (id int PRIMARY KEY, v text, n numeric)"),
            format!("CREATE TABLE {b} (k int, v text)"),
            format!("ALTER TABLE {b} REPLICA IDENTITY FULL"),
            format!("CREATE TABLE {c} (k1 text, k2 int, v text, PRIMARY KEY (k1, k2))"),
            format!("INSERT INTO {a} SELECT g, 'a' || g, g * 1.5 FROM generate_series(1, 5000) g"),
            format!("INSERT INTO {b} SELECT g, 'b' FROM generate_series(1, 50) g"),
            format!(
                "INSERT INTO {c} SELECT 'k' || (g % 7), g, 'c' FROM generate_series(1, 1200) g"
            ),
        ] {
            exec(&mut f.c, &sql);
        }
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos() as u64
            | 1;
        eprintln!("pg{}: seed {seed}", s.version);
        let stop = Arc::new(AtomicBool::new(false));
        let writer = {
            let (s, a, b, c, stop) = (
                s.clone(),
                a.clone(),
                b.clone(),
                c.clone(),
                Arc::clone(&stop),
            );
            std::thread::spawn(move || {
                let mut rnd = Rnd(seed ^ 3);
                let mut conn = s.connect().unwrap();
                let mut next = 10_000;
                while !stop.load(Ordering::SeqCst) {
                    let sql = match rnd.n(6) {
                        0 => format!(
                            "UPDATE {a} SET v = 'u{}', n = n + 1 WHERE id = {}",
                            rnd.n(1000),
                            1 + rnd.n(5000)
                        ),
                        1 => format!("DELETE FROM {a} WHERE id = {}", 1 + rnd.n(5000)),
                        2 => {
                            next += 1;
                            format!("INSERT INTO {a} VALUES ({next}, 'i', NULL)")
                        }
                        3 => format!(
                            "UPDATE {b} SET v = 'u{}' WHERE k = {}",
                            rnd.n(1000),
                            1 + rnd.n(50)
                        ),
                        4 => format!(
                            "UPDATE {c} SET v = 'u{}' WHERE k2 = {}",
                            rnd.n(1000),
                            1 + rnd.n(1200)
                        ),
                        _ => format!(
                            "UPDATE {a} SET id = {} WHERE id = {}",
                            20_000 + rnd.n(100_000),
                            1 + rnd.n(5000)
                        ),
                    };
                    if let Err(e) = conn.simple_query(&sql) {
                        assert!(e.to_string().contains("23505"), "{sql}: {e}");
                    }
                    std::thread::sleep(Duration::from_micros(rnd.n(500) as u64));
                }
            })
        };

        let store = format!("pg-snapshot-{}", f.suffix);
        let mem = memory_store(&store);
        mem.reset();
        let state = std::env::temp_dir().join(format!("akit-pg-snapshot-{}", f.suffix));
        let pipeline = format!(
            r#"{{"name": "p", "checkpoint_interval": "1ms",
            "source": {{"module": "postgres", "params": {}}},
            "sinks": [{{"name": "m", "batch": {{"max_records": 50, "max_wait": "1ms"}}, "sink": {{"module": "memory", "params": {{"store": {store:?}}}}}}}]}}"#,
            f.params(&format!(
                r#", "tables": [{a:?}, {b:?}, {c:?}], "snapshot": "initial", "chunk_rows": 600, "snapshot_parallel": 3"#
            )),
        );
        let cfg = f.sync(&state.to_string_lossy(), &pipeline);
        let options = |crash: Option<akit_sync::CrashHook>| Options {
            registry: akit_sync_postgres::register(Registry::standard()),
            crash,
            log: Some(Arc::new(|_, _| {})),
            ..Options::default()
        };
        let saved = Arc::new(AtomicU32::new(0));
        let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
            p == Point::CheckpointSaved && saved.fetch_add(1, Ordering::SeqCst) + 1 == 5
        }))));
        rt.apply(Some(&cfg)).unwrap();
        assert!(
            rt.wait(Duration::from_secs(180), |all| all
                .iter()
                .any(|s| s.state == "killed")),
            "the kill"
        );
        rt.close(Duration::from_secs(30));
        eprintln!(
            "pg{}: killed after {} records",
            s.version,
            mem.records().len()
        );

        let rt = Runtime::new(options(None));
        rt.apply(Some(&cfg)).unwrap();
        std::thread::sleep(Duration::from_secs(1));
        stop.store(true, Ordering::SeqCst);
        writer.join().unwrap();
        let mut want = BTreeMap::new();
        want.insert("a".to_owned(), table_rows(&mut f.c, &a, &["id", "v", "n"]));
        want.insert("b".to_owned(), table_rows(&mut f.c, &b, &["k", "v"]));
        want.insert("c".to_owned(), table_rows(&mut f.c, &c, &["k1", "k2", "v"]));
        let deadline = Instant::now() + Duration::from_secs(180); // a hang guard
        loop {
            let got = converge(&mem.records());
            if got == want {
                break;
            }
            if Instant::now() > deadline {
                for ns in ["a", "b", "c"] {
                    let (g, w) = (got.get(ns).map_or(&[][..], Vec::as_slice), &want[ns][..]);
                    eprintln!(
                        "pg{} {ns}: {} rows in the sink (checksum {:x}), {} in the table ({:x})",
                        s.version,
                        g.len(),
                        checksum(g),
                        w.len(),
                        checksum(w)
                    );
                }
                panic!("pg{}: the sink differs from the tables", s.version);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        rt.close(Duration::from_secs(30));
        let rows: usize = want.values().map(Vec::len).sum();
        let sums: Vec<String> = want
            .iter()
            .map(|(ns, r)| format!("{ns} {:x}", checksum(r)))
            .collect();
        eprintln!(
            "pg{}: {} records for {rows} rows, equal by checksum ({})",
            s.version,
            mem.records().len(),
            sums.join(", ")
        );
        mem.reset();
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// fit's `TestPostgresSnapshotJob`: a job's tables split into chunks by key and read, every row
/// once; a chunk resumed after its first key.
#[test]
fn postgres_snapshot_job() {
    each("postgres_snapshot_job", |s| {
        let mut f = Fixture::new(s, &["j", "k"]);
        let (j, k) = (f.table("j"), f.table("k"));
        for sql in [
            format!("CREATE TABLE {j} (a text, b int, PRIMARY KEY (a, b))"),
            format!("CREATE TABLE {k} (v int)"),
            format!("INSERT INTO {j} SELECT 'x' || (g % 13), g FROM generate_series(1, 4000) g"),
            format!("INSERT INTO {k} SELECT g FROM generate_series(1, 10) g"),
        ] {
            exec(&mut f.c, &sql);
        }
        let src = f.source(&format!(
            r#", "tables": [{j:?}, {k:?}], "snapshot": "initial", "chunk_rows": 700"#
        ));
        let ctx = Ctx::new();
        let ch: &dyn Chunker = src.chunker().unwrap();
        let plan = ch.chunks(&ctx).unwrap();
        assert_eq!(plan.len(), 7, "the plan {plan:?}");
        let mut seen: HashMap<String, usize> = HashMap::new();
        for c in &plan {
            ch.read_chunk(&ctx, c, None, &mut |r: Record| {
                *seen.entry(r.after.to_json().unwrap()).or_default() += 1;
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(seen.len(), 4010);
        assert!(seen.values().all(|n| *n == 1), "a row read twice");
        // A chunk resumed after its first key.
        let mut n = 0;
        let from = format!(r#"{{"key":{}}}"#, plan[1].lo.as_deref().unwrap());
        ch.read_chunk(&ctx, &plan[1], Some(&from), &mut |_: Record| {
            n += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(n, 699);
    });
}
