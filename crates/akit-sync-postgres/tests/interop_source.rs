//! The source `postgres` against PostgreSQL 13 to 17 (I185; fit's
//! `test/sync/postgres_source_test.go`): changes across tables and transactions, a key changed, a
//! TOASTed value unchanged, `REPLICA IDENTITY FULL`, a truncate, a large transaction with a
//! savepoint rolled back (streamed on 14 and later, spilled on 13); the slot told only what is
//! confirmed; a restart from a checkpoint; writes to an unpublished table moving the slot on; the
//! walsender terminated and the server restarted, losing nothing; and a pipeline to a memory sink
//! killed at random points while transactions are written, ending with every row.
//!
//! `tests/sync/postgres.sh` starts the servers and runs it with `AKIT_SYNC_POSTGRES`,
//! `AKIT_SYNC_POSTGRES_PASSWORD`, `AKIT_SYNC_POSTGRES_CA` and `AKIT_SYNC_POSTGRES_PREFIX` (the
//! containers' prefix, for the restart; without it the restart is left out). Without the servers
//! each test says why and passes, unless `AKIT_SYNC_INTEROP=required`. Every wait is bounded.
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

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_sync::testconn::memory_store;
use akit_sync::{Ctx, Kind, Op, Options, Point, Record, Registry, Run, Runtime, Source, Value};
use akit_sync_net::Net;
use akit_sync_postgres::PgSource;
use akit_sync_postgres::wire::{Config, Conn, Lsn, TlsOptions};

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

/// The first column of the single row of `sql`, as text; `None` for no row or NULL.
fn one(c: &mut Conn, sql: &str) -> Option<String> {
    let r = c.simple_query(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
    r.first()
        .and_then(|r| r.rows.first())
        .and_then(|row| row.first().cloned().flatten())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn wait_pg(what: &str, mut cond: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(120); // a hang guard
    while !cond() {
        assert!(Instant::now() < until, "waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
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
        let mut c = s.connect().unwrap();
        // Large transactions are streamed (14 and later) or spilled (13) past 64kB of changes.
        exec(
            &mut c,
            "ALTER SYSTEM SET logical_decoding_work_mem = '64kB'",
        );
        exec(&mut c, "SELECT pg_reload_conf()");
        Fixture {
            s: s.clone(),
            c,
            publ: format!("srcpub_{suffix}"),
            slot: format!("srcslot_{suffix}"),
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
            "ca_file": {:?}, "publication": {:?}, "slot": {:?}, "create": true, "status_interval": "100ms",
            "snapshot": "never"{extra}}}"#,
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

    fn confirmed_flush(&mut self) -> Lsn {
        let q = format!(
            "SELECT confirmed_flush_lsn::text FROM pg_replication_slots WHERE slot_name = '{}'",
            self.slot
        );
        one(&mut self.c, &q).map_or(Lsn(0), |s| Lsn::parse(&s).unwrap())
    }

    /// Waits until no walsender holds the slot: the next START_REPLICATION would fail with
    /// 55006 while one does.
    fn slot_let_go(&mut self) {
        let q = format!(
            "SELECT active::text FROM pg_replication_slots WHERE slot_name = '{}'",
            self.slot
        );
        wait_pg("the slot to be let go", || {
            one(&mut self.c, &q).as_deref() == Some("false")
        });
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

fn run_source(src: &Arc<PgSource>, from: Option<String>) -> SrcRun {
    let recs: Arc<Mutex<Vec<Record>>> = Arc::default();
    let ctx = Ctx::new();
    let (tx, done) = std::sync::mpsc::channel();
    let (s2, r2, c2) = (Arc::clone(src), Arc::clone(&recs), ctx.clone());
    std::thread::spawn(move || {
        let emit = move |r: Record| {
            r2.lock().unwrap().push(r);
            Ok(())
        };
        let _ = tx.send(s2.run(&c2, &Run::new(from, false, "p", &emit)));
    });
    SrcRun { recs, ctx, done }
}

impl SrcRun {
    fn wait(&self, n: usize) -> Vec<Record> {
        let until = Instant::now() + Duration::from_secs(180); // a hang guard
        loop {
            {
                let r = self.recs.lock().unwrap();
                if r.len() >= n {
                    return r.clone();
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

    fn end(self) -> Result<(), String> {
        self.ctx.cancel();
        self.done
            .recv_timeout(Duration::from_secs(60))
            .expect("the run did not end")
    }
}

fn pos_lsn(p: Option<&str>) -> Lsn {
    let p = p.unwrap();
    let l = p
        .strip_prefix(r#"{"lsn":""#)
        .and_then(|r| r.strip_suffix(r#""}"#))
        .unwrap_or_else(|| panic!("{p}"));
    Lsn::parse(l).unwrap()
}

/// Splits records into their transactions, checking the boundaries: one ID each, first on the
/// first, last and the position on the last alone, positions rising.
fn txs(recs: &[Record]) -> Vec<Vec<Record>> {
    let mut out = Vec::new();
    let mut cur: Vec<Record> = Vec::new();
    let mut last = Lsn(0);
    for (i, r) in recs.iter().enumerate() {
        assert!(
            r.tx.first == cur.is_empty()
                && !r.tx.id.is_empty()
                && cur.first().is_none_or(|c| c.tx.id == r.tx.id)
                && r.source == "postgres",
            "record {i}: {:?} after {} of its transaction",
            r.tx,
            cur.len()
        );
        assert_eq!(r.position.is_some(), r.tx.last, "record {i}");
        cur.push(r.clone());
        if r.tx.last {
            let l = pos_lsn(r.position.as_deref());
            assert!(l > last, "record {i}: the position {l} after {last}");
            last = l;
            out.push(std::mem::take(&mut cur));
        }
    }
    assert!(
        cur.is_empty(),
        "a transaction of {} records without its last",
        cur.len()
    );
    out
}

fn rec_string(r: &Record) -> String {
    let ns = r.namespace.trim_start_matches("public.");
    let ns = ns.split('_').next().unwrap_or(ns);
    format!(
        "{ns} {} {}",
        r.op.map_or("", Op::name),
        r.key.to_json().unwrap()
    )
}

/// fit's `TestPostgresSourceChanges`.
#[test]
fn postgres_source_changes() {
    each("postgres_source_changes", |s| {
        let mut f = Fixture::new(s, &["a", "b", "quiet"]);
        let (a, b, quiet) = (f.table("a"), f.table("b"), f.table("quiet"));
        exec(
            &mut f.c,
            &format!(
                "CREATE TABLE {a} (id int PRIMARY KEY, v text, big text, at timestamptz, n numeric, tags int[], doc jsonb)"
            ),
        );
        exec(&mut f.c, &format!("CREATE TABLE {b} (k int, v text)"));
        exec(&mut f.c, &format!("ALTER TABLE {b} REPLICA IDENTITY FULL"));
        exec(
            &mut f.c,
            &format!("CREATE TABLE {quiet} (id int PRIMARY KEY)"),
        );
        let src = f.source(&format!(r#", "tables": [{a:?}, "public.{b}"]"#));
        let run = run_source(&src, None);
        // The slot is made by the run: wait for it before writing, as a slot has what comes
        // after its consistent point alone.
        let q = format!(
            "SELECT count(*) FROM pg_replication_slots WHERE slot_name = '{}' AND active AND confirmed_flush_lsn IS NOT NULL",
            f.slot
        );
        wait_pg("the slot", || one(&mut f.c, &q).as_deref() == Some("1"));
        let start = f.confirmed_flush();

        // md5s compress little: the value is stored out of line, TOASTed.
        let big = one(
            &mut f.c,
            "SELECT string_agg(md5(g::text), '') FROM generate_series(1, 2000) g",
        )
        .unwrap();
        for sql in [
            format!(
                "BEGIN; INSERT INTO {a} VALUES (1, 'one', '{big}', '2026-11-08 10:00:00.5+08', 12.50, '{{1,NULL,3}}', '{{\"x\": 1}}'), (2, 'two', NULL, NULL, NULL, NULL, NULL), (3, 'three', NULL, NULL, NULL, NULL, NULL); INSERT INTO {b} VALUES (1, 'x'); COMMIT"
            ),
            format!("UPDATE {a} SET v = 'uno' WHERE id = 1"),
            format!("UPDATE {a} SET id = 10 WHERE id = 2"),
            format!("BEGIN; DELETE FROM {a} WHERE id = 3; UPDATE {b} SET v = 'y'; COMMIT"),
            format!("TRUNCATE {b}"),
            format!(
                "BEGIN; INSERT INTO {a} SELECT g, 'bulk' FROM generate_series(1000, 20999) g; SAVEPOINT s; INSERT INTO {a} SELECT g, 'gone' FROM generate_series(50000, 59999) g; ROLLBACK TO s; INSERT INTO {a} SELECT g, 'bulk' FROM generate_series(21000, 30999) g; COMMIT"
            ),
        ] {
            exec(&mut f.c, &sql);
        }
        let recs = run.wait(4 + 1 + 2 + 3 + 1 + 30000);
        let t = txs(&recs);
        assert!(
            recs.len() == 30011 && t.len() == 6,
            "{} records in {} transactions",
            recs.len(),
            t.len()
        );
        let head: Vec<String> = t[..5].iter().flatten().map(rec_string).collect();
        let want = [
            r#"a insert {"map":{"id":{"int":1}}}"#,
            r#"a insert {"map":{"id":{"int":2}}}"#,
            r#"a insert {"map":{"id":{"int":3}}}"#,
            r#"b insert {"map":{"k":{"int":1},"v":"x"}}"#,
            r#"a update {"map":{"id":{"int":1}}}"#,
            r#"a delete {"map":{"id":{"int":2}}}"#,
            r#"a insert {"map":{"id":{"int":10}}}"#,
            r#"a delete {"map":{"id":{"int":3}}}"#,
            r#"b delete {"map":{"k":{"int":1},"v":"x"}}"#,
            r#"b insert {"map":{"k":{"int":1},"v":"y"}}"#,
            "b ddl null",
        ];
        assert_eq!(head, want);
        let one_row = &t[0][0].after;
        assert_eq!(
            one_row.get("big").map(Value::text),
            Some(big.as_str()),
            "the TOASTed value"
        );
        match one_row.get("at") {
            // 2026-11-08 02:00:00.5 UTC.
            Some(Value::Time(at)) => assert!(
                at.secs == 1_794_103_200 && at.nanos == 500_000_000,
                "at {at:?}"
            ),
            v => panic!("at {v:?}"),
        }
        let n = one_row.get("n").unwrap();
        assert!(n.kind() == Kind::Decimal && n.text() == "12.50", "n {n:?}");
        let tags = one_row.get("tags").unwrap();
        assert!(
            tags.elems().len() == 3 && tags.elems()[0].as_int() == 1 && tags.elems()[1].is_null(),
            "tags {tags:?}"
        );
        assert_eq!(one_row.get("doc").map(Value::kind), Some(Kind::Json));
        let upd = &t[1][0];
        assert!(
            upd.after.get("big").is_none(),
            "an unchanged TOASTed value is in the update"
        );
        assert!(upd.after.get("v").map(Value::text) == Some("uno") && upd.before.is_null());
        assert_eq!(
            t[3][1].before.get("v").map(Value::text),
            Some("x"),
            "REPLICA IDENTITY FULL's before"
        );
        assert!(
            t[4][0]
                .after
                .get("statement")
                .unwrap()
                .text()
                .starts_with("TRUNCATE public.")
        );
        for (i, r) in t[5].iter().enumerate() {
            assert!(
                r.op == Some(Op::Insert)
                    && r.key.get("id").map(Value::as_int) == Some(1000 + i as i64),
                "the large transaction's record {i}: {}",
                rec_string(r)
            );
        }
        if f.c.server_version() >= 140_000 {
            let q = format!(
                "SELECT stream_txns FROM pg_stat_replication_slots WHERE slot_name = '{}'",
                f.slot
            );
            wait_pg("the large transaction to be streamed", || {
                one(&mut f.c, &q)
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(0)
                    > 0
            });
        }

        // Nothing confirmed: the slot stays where it was made.
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(
            f.confirmed_flush(),
            start,
            "the slot moved before any checkpoint"
        );
        let pos = |i: usize| t[i].last().unwrap().position.clone().unwrap();
        src.confirm(&pos(2));
        let at2 = pos_lsn(Some(&pos(2)));
        wait_pg("the slot to take the checkpoint", || {
            f.confirmed_flush() == at2
        });
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(f.confirmed_flush(), at2, "the slot past the checkpoint");

        // A restart from the checkpoint reads what comes after it, from the fourth transaction on.
        let e = run.end().unwrap_err();
        assert!(e.contains("stopping"), "the run ended with {e}");
        f.slot_let_go();
        let run = run_source(&src, Some(pos(2)));
        let again = txs(&run.wait(3 + 1 + 30000));
        assert!(
            again.len() == 3
                && rec_string(&again[0][0]) == rec_string(&t[3][0])
                && again[2].last().unwrap().position.as_deref() == Some(pos(5).as_str()),
            "after a restart, {} transactions from {}",
            again.len(),
            rec_string(&again[0][0])
        );

        // Everything confirmed, writes to a table not published move the slot on: nothing is
        // owed before them.
        src.confirm(&pos(5));
        let at5 = pos_lsn(Some(&pos(5)));
        wait_pg("the slot to take the checkpoint", || {
            f.confirmed_flush() >= at5
        });
        let at_checkpoint = f.confirmed_flush();
        exec(&mut f.c, &format!("INSERT INTO {quiet} VALUES (1)"));
        wait_pg("the slot to pass unpublished writes", || {
            f.confirmed_flush() > at_checkpoint
        });

        // The connection broken, the source fails, and a run from the checkpoint misses nothing
        // written meanwhile.
        exec(
            &mut f.c,
            &format!(
                "SELECT pg_terminate_backend(active_pid) FROM pg_replication_slots WHERE slot_name = '{}'",
                f.slot
            ),
        );
        match run.done.recv_timeout(Duration::from_secs(60)) {
            Ok(Err(_)) => {}
            other => panic!("the run did not see its connection broken: {other:?}"),
        }
        exec(
            &mut f.c,
            &format!("INSERT INTO {a} VALUES (100, 'while away')"),
        );
        let restarted = match std::env::var("AKIT_SYNC_POSTGRES_PREFIX") {
            Ok(prefix) if !prefix.is_empty() => {
                // A server restart, when the test knows the containers.
                let out = std::process::Command::new("docker")
                    .args(["restart", &format!("{prefix}{}", s.version)])
                    .output()
                    .unwrap();
                assert!(out.status.success(), "docker restart: {out:?}");
                wait_pg("the server to come back", || match s.connect() {
                    Ok(c) => {
                        f.c = c;
                        true
                    }
                    Err(_) => false,
                });
                exec(
                    &mut f.c,
                    &format!("INSERT INTO {a} VALUES (101, 'after the restart')"),
                );
                true
            }
            _ => {
                exec(
                    &mut f.c,
                    &format!("INSERT INTO {a} VALUES (101, 'no restart')"),
                );
                false
            }
        };
        f.slot_let_go();
        let run = run_source(&src, Some(pos(5)));
        let last = txs(&run.wait(2));
        assert!(
            last.len() == 2
                && rec_string(&last[0][0]) == r#"a insert {"map":{"id":{"int":100}}}"#
                && rec_string(&last[1][0]) == r#"a insert {"map":{"id":{"int":101}}}"#,
            "after the break: {} transactions",
            last.len()
        );
        let _ = run.end();
        eprintln!(
            "pg{}: checked, the server restarted: {restarted}",
            s.version
        );
    });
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

/// fit's `TestPostgresSourceAcrossKills`: a pipeline from the source to a memory sink while
/// transactions are written, killed at random points as `kill -9` would and started again from
/// its checkpoint: every transaction comes whole, none is lost.
#[test]
fn postgres_source_across_kills() {
    each("postgres_source_across_kills", |s| {
        let mut f = Fixture::new(s, &["k"]);
        let k = f.table("k");
        exec(
            &mut f.c,
            &format!("CREATE TABLE {k} (id int PRIMARY KEY, tx int, v text)"),
        );
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos() as u64
            | 1;
        eprintln!("pg{}: seed {seed}", s.version);
        let mut rnd = Rnd(seed);
        let store = format!("pg-kills-{}", f.suffix);
        let mem = memory_store(&store);
        mem.reset();
        let state = std::env::temp_dir().join(format!("akit-pg-kills-{}", f.suffix));
        let pipeline = format!(
            r#"{{"name": "p", "checkpoint_interval": "1ms", "queue": {{"max_records": {}}},
            "source": {{"module": "postgres", "params": {}}},
            "sinks": [{{"name": "m", "batch": {{"max_records": {}, "max_wait": "1ms"}}, "sink": {{"module": "memory", "params": {{"store": {store:?}}}}}}}]}}"#,
            20 + rnd.n(200),
            f.params(&format!(r#", "tables": [{k:?}]"#)),
            1 + rnd.n(50)
        );
        let cfg = f.sync(&state.to_string_lossy(), &pipeline);
        let registry = || akit_sync_postgres::register(Registry::standard());
        let options = |crash: Option<akit_sync::CrashHook>| Options {
            registry: registry(),
            crash,
            log: Some(Arc::new(|_, _| {})),
            ..Options::default()
        };

        const TXS: usize = 300;
        let wrote = Arc::new(AtomicU64::new(0));
        let (go, started) = std::sync::mpsc::channel::<()>();
        let writer = {
            let (s, k, wrote) = (s.clone(), k.clone(), Arc::clone(&wrote));
            std::thread::spawn(move || {
                started.recv_timeout(Duration::from_secs(120)).unwrap();
                let mut c = s.connect().unwrap();
                let mut id = 0;
                for n in 0..TXS {
                    let mut b = String::from("BEGIN;");
                    for _ in 0..1 + n % 5 {
                        b.push_str(&format!("INSERT INTO {k} VALUES ({id}, {n}, 'v');"));
                        id += 1;
                    }
                    b.push_str("COMMIT");
                    c.simple_query(&b).unwrap();
                    wrote.store(n as u64 + 1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
        };

        let mut kills = 0;
        let mut round = 0;
        let mut go = Some(go);
        while (wrote.load(Ordering::SeqCst) as usize) < TXS || round < 12 {
            let at = Point::ALL[rnd.n(Point::ALL.len())];
            let nth = 1 + rnd.n(100) as u32;
            let seen = Arc::new(AtomicU32::new(0));
            // The first run makes the slot and is not killed: a kill before a slow server had
            // the slot made would leave none.
            let first = round == 0;
            let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
                !first && p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
            }))));
            rt.apply(Some(&cfg)).unwrap();
            if let Some(go) = go.take() {
                let q = format!(
                    "SELECT count(*) FROM pg_replication_slots WHERE slot_name = '{}' AND confirmed_flush_lsn IS NOT NULL",
                    f.slot
                );
                wait_pg("the slot", || one(&mut f.c, &q).as_deref() == Some("1"));
                go.send(()).unwrap();
            }
            let run_for = Duration::from_millis(100 + rnd.n(400) as u64);
            if rt.wait(run_for, |all| all.iter().any(|s| s.state == "killed")) {
                kills += 1;
            }
            rt.close(Duration::from_secs(30));
            round += 1;
        }
        writer.join().unwrap();
        let rt = Runtime::new(options(None));
        rt.apply(Some(&cfg)).unwrap();
        let total: usize = (0..TXS).map(|n| 1 + n % 5).sum();
        let ids = || {
            let mut ids: Vec<i64> = mem
                .records()
                .iter()
                .filter_map(|r| r.key.get("id").map(Value::as_int))
                .collect();
            ids.sort_unstable();
            ids.dedup();
            ids.len()
        };
        wait_pg("every row", || ids() == total);
        rt.close(Duration::from_secs(30));
        eprintln!(
            "pg{}: {TXS} transactions, {} records written for {total} rows, across {kills} kills",
            s.version,
            mem.records().len()
        );
        mem.reset();
        let _ = std::fs::remove_dir_all(&state);
    });
}
