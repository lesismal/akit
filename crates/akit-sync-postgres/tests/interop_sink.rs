//! The sink `postgres` against PostgreSQL 13 to 17 (I187; fit's `test/sync/postgres_sink_test.go`):
//!
//! - `types`: generate's records, of every value type, inserted and copied into tables of the
//!   matching types, written twice: the same rows both ways, read back as the docs' mapping says;
//!   a value the column refuses fails its record for good, those before it written; a table
//!   missing is tried again.
//! - `mixed_across_kills`: fit's mixed load (upserts and deletes of 37 two-column keys, in
//!   transactions of three) through pipelines killed at every crash point and started again,
//!   with each `transactions` mode, ending equal by checksum to the load applied in order.
//! - `postgres_to_postgres`: a table written at random (upserts and deletes in transactions)
//!   while the source `postgres` streams it into the sink on the same server, the pipeline
//!   killed and replayed from its checkpoint, the copy ending equal to the table by checksum.
//! - `mysql_to_postgres`: the same from MySQL (`akit-sync-mysql`'s source) when
//!   `AKIT_SYNC_MYSQL` is set too (`tests/sync/mysql.sh`'s servers), each MySQL server's table
//!   into the last PostgreSQL server.
//!
//! - `postgres_exactly_once`: fit's `TestPostgresExactlyOnce` (I198): a stream into each server
//!   with `checkpoint: sink`, killed at random points, runs of upserts copied as well as
//!   inserted, writes every record once, by a trigger that counts each row written; with
//!   `checkpoint: file` some twice.
//!
//! `tests/sync/postgres.sh` starts the servers and runs it with `AKIT_SYNC_POSTGRES`,
//! `AKIT_SYNC_POSTGRES_PASSWORD` and `AKIT_SYNC_POSTGRES_CA`. Without the servers each test says
//! why and passes, unless `AKIT_SYNC_INTEROP=required`. Every wait is bounded, and each test
//! drops what it made.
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

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_sync::testconn::generate_record;
use akit_sync::{
    Ctx, Field, Op, Options, Point, Record, Registry, Run, Runtime, Sink, Source, Time, Tx, Value,
};
use akit_sync_net::Net;

#[path = "../../../tests/sync/exactly_once.rs"]
mod exactly_once;
use akit_sync_postgres::PgSink;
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

fn ca() -> String {
    std::env::var("AKIT_SYNC_POSTGRES_CA").expect("AKIT_SYNC_POSTGRES_CA is not set")
}

/// A name of the test's own: `prefix`, the server's version, the time and a count.
fn unique(prefix: &str, s: &Server) -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    format!(
        "{prefix}_{}_{}_{}",
        s.version.replace(|c: char| !c.is_ascii_alphanumeric(), ""),
        now.as_millis(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

impl Server {
    fn connect(&self) -> Conn {
        let mut roots = akio::tls::RootCerts::empty();
        roots.add_pem(&std::fs::read(ca()).unwrap()).unwrap();
        let cfg = Config {
            address: self.addr.clone(),
            user: user(),
            password: std::env::var("AKIT_SYNC_POSTGRES_PASSWORD").unwrap_or_default(),
            database: "akit".into(),
            tls: TlsOptions {
                roots: Some(roots),
                ..TlsOptions::default()
            },
            params: vec![("TimeZone".into(), "UTC".into())],
            // A hang guard on every wait.
            timeout: Duration::from_secs(120),
            ..Config::default()
        };
        Conn::connect(&net(), &Ctx::new(), cfg).unwrap_or_else(|e| panic!("{}: {e}", self.addr))
    }

    /// The sink's params on it, over TLS with SCRAM, with `extra`'s members.
    fn sink_params(&self, extra: &str) -> String {
        format!(
            r#"{{"address": {:?}, "user": {:?}, "password_env": "AKIT_SYNC_POSTGRES_PASSWORD", "database": "akit",
            "ca_file": {:?}{extra}}}"#,
            self.addr,
            user(),
            ca()
        )
    }

    /// The sink of `extra` params, as a pipeline loads it.
    fn sink(&self, extra: &str) -> PgSink {
        let cfg = sync_config(
            "/tmp/unused",
            &format!(
                r#"{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "postgres", "params": {}}}}}]}}"#,
                self.sink_params(extra)
            ),
        );
        match &cfg.pipelines[0].sinks[0].sink {
            akit_config::sync::SinkModule::Postgres(c) => {
                PgSink::new(c, &Registry::standard()).unwrap()
            }
            other => panic!("{other:?}"),
        }
    }
}

fn sync_config(state_dir: &str, pipeline: &str) -> akit_config::sync::Sync {
    let src = format!(r#"{{"sync": {{"state_dir": {state_dir:?}, "pipelines": [{pipeline}]}}}}"#);
    akit_config::from_json(&src, None)
        .unwrap_or_else(|e| panic!("{e}\n{src}"))
        .sync
        .unwrap()
}

fn exec(c: &mut Conn, sql: &str) {
    c.simple_query(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// The first row of `sql`, each column as text, `None` for NULL.
fn one(c: &mut Conn, sql: &str) -> Vec<Option<String>> {
    let res = c.simple_query(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
    res.into_iter()
        .next()
        .and_then(|r| r.rows.into_iter().next())
        .unwrap_or_default()
        .into_iter()
        .map(|v| v.map(|b| String::from_utf8_lossy(&b).into_owned()))
        .collect()
}

/// The checksum of a table's rows, in key order (fit's `pgSum`).
fn sum(c: &mut Conn, table: &str, order: &str) -> String {
    one(
        c,
        &format!(
            "SELECT count(*)::text || ':' || coalesce(md5(string_agg(x::text, ',' ORDER BY {order})), '') FROM {table} x"
        ),
    )[0]
    .clone()
    .unwrap_or_default()
}

/// A state directory of the test's own, removed when it goes.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let p = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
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

/// A schema of the test's own, dropped when it goes.
struct Schema {
    s: Server,
    name: String,
}

impl Schema {
    fn new(c: &mut Conn, s: &Server, prefix: &str) -> Schema {
        let name = unique(prefix, s);
        exec(c, &format!("DROP SCHEMA IF EXISTS {name} CASCADE"));
        exec(c, &format!("CREATE SCHEMA {name}"));
        Schema { s: s.clone(), name }
    }
}

impl Drop for Schema {
    fn drop(&mut self) {
        let mut c = self.s.connect();
        let _ = c.simple_query(&format!("DROP SCHEMA IF EXISTS {} CASCADE", self.name));
    }
}

fn arcs(recs: Vec<Record>) -> Vec<Arc<Record>> {
    recs.into_iter().map(Arc::new).collect()
}

/// fit's `TestPostgresSinkTypes`.
#[test]
fn types() {
    each("types", |s| {
        let mut c = s.connect();
        let schema = Schema::new(&mut c, s, "sinktypes");
        let sc = &schema.name;
        for name in ["inserted", "copied"] {
            exec(
                &mut c,
                &format!(
                    "CREATE TABLE {sc}.{name} (id bigint PRIMARY KEY, name text, count numeric(20), score float8,
                    price numeric(12,2), even boolean, blob bytea, at timestamptz, day date, doc jsonb, tags text[], none text)"
                ),
            );
        }
        const TOTAL: u64 = 500;
        let recs: Vec<Arc<Record>> = (0..TOTAL)
            .map(|n| Arc::new(generate_record("records", n, TOTAL, 1)))
            .collect();
        let cx = Ctx::new();
        for (name, copy) in [("inserted", "never"), ("copied", "always")] {
            let sink = s.sink(&format!(r#", "table": "{sc}.{name}", "copy": "{copy}""#));
            sink.test(&cx).unwrap();
            for _ in 0..2 {
                for chunk in recs.chunks(100) {
                    sink.write(&cx, chunk)
                        .unwrap_or_else(|e| panic!("{name}: {e}"));
                }
            }
        }
        let a = sum(&mut c, &format!("{sc}.inserted"), "id");
        let b = sum(&mut c, &format!("{sc}.copied"), "id");
        // Every seventh a delete of a key never written.
        assert!(a == b && a.starts_with("429:"), "inserted {a}, copied {b}");
        let got = one(
            &mut c,
            &format!(
                "SELECT name, count::text, score::text, price::text, even::text, encode(blob, 'hex'),
                to_char(at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS.MS'), day::text, doc::text, tags::text, none
                FROM {sc}.copied WHERE id = 260"
            ),
        );
        let want: Vec<Option<String>> = [
            Some("record-260"),
            Some("780"),
            Some("65"),
            Some("260.60"),
            Some("true"),
            Some("0401ff"),
            Some("2023-11-14 22:17:40.260"),
            Some("2026-09-18"),
            Some(r#"{"n": 260}"#),
            Some("{a,0}"),
            None,
        ]
        .iter()
        .map(|v| v.map(str::to_owned))
        .collect();
        assert_eq!(got, want, "row 260");
        // A value the column refuses fails its record, the rows before it written.
        let sink = s.sink(&format!(r#", "table": "{sc}.inserted""#));
        let mut bad = generate_record("records", 1000, 0, 1);
        bad.op = Some(Op::Insert);
        bad.after = Value::Map(vec![
            Field::new("id", Value::Int(1000)),
            Field::new("even", Value::String("maybe".into())),
        ]);
        let e = sink
            .write(
                &cx,
                &arcs(vec![generate_record("records", 1001, 0, 1), bad]),
            )
            .unwrap_err();
        assert!(e.index == Some(1) && e.permanent, "{e:?}");
        assert_eq!(
            one(
                &mut c,
                &format!("SELECT count(*) FROM {sc}.inserted WHERE id >= 1000")
            ),
            [Some("1".to_owned())]
        );
        // A table missing is tried again, not failed for good.
        let missing = s.sink(&format!(r#", "table": "{sc}.nope""#));
        let e = missing.write(&cx, &recs[..1]).unwrap_err();
        assert!(e.index.is_none() && !e.permanent, "{e:?}");
    });
}

/// fit's `pgSinkMixedRecord`: of `total`, the `n`-th, an upsert of the key `n % 37` with
/// `v = n`, or, for `n % 5 == 4`, its delete, in transactions of three.
fn mixed(n: i64, total: i64) -> Record {
    let k = n % 37;
    let key = vec![
        Field::new("a", Value::Int(k)),
        Field::new("b", Value::String(format!("k{}", k % 3))),
    ];
    let mut r = Record::default();
    "public.mixed".clone_into(&mut r.namespace);
    r.key = Value::Map(key.clone());
    r.position = Some(format!(r#"{{"n":{}}}"#, n + 1));
    r.tx = Tx {
        id: format!("tx-{}", n / 3),
        first: n % 3 == 0,
        last: n % 3 == 2 || n == total - 1,
    };
    match n % 5 {
        4 => {
            r.op = Some(Op::Delete);
            r.before = Value::Map(key);
            return r;
        }
        1 => r.op = Some(Op::Update),
        _ => r.op = Some(Op::Insert),
    }
    let mut row = key;
    row.push(Field::new("v", Value::Int(n)));
    row.push(Field::new(
        "at",
        Value::Time(Time::utc(1_700_000_000 + n, 0)),
    ));
    r.after = Value::Map(row);
    r
}

/// fit's `pgsink_mixed` source: [`mixed`]'s records from the checkpoint on.
struct Mixed(i64);

impl Source for Mixed {
    fn run(&self, _ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut n = match &run.from {
            Some(p) => p
                .trim_start_matches(r#"{"n":"#)
                .trim_end_matches('}')
                .parse::<i64>()
                .map_err(|e| format!("{p}: {e}"))?,
            None => 0,
        };
        while n < self.0 {
            run.emit(mixed(n, self.0)).map_err(|e| e.to_string())?;
            n += 1;
        }
        Ok(())
    }
}

/// Kills the pipelines of `cfg` at every crash point in turn, `rounds` times, each run given
/// `pause` before it is closed.
fn kill_rounds(
    registry: &Registry,
    cfg: &akit_config::sync::Sync,
    rounds: usize,
    step: usize,
    pause: Duration,
) {
    for round in 0..rounds {
        let at = Point::ALL[round % Point::ALL.len()];
        let nth = u32::try_from(1 + round * step).unwrap();
        let seen = Arc::new(AtomicU32::new(0));
        let rt = Runtime::new(Options {
            registry: registry.clone(),
            crash: Some(Arc::new(move |_: &str, p: Point| {
                p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
            })),
            log: Some(Arc::new(|_, _| {})),
            ..Options::default()
        });
        rt.apply(Some(cfg)).unwrap();
        std::thread::sleep(pause);
        rt.close(Duration::from_secs(30));
    }
}

/// Runs the pipelines of `cfg` until `done` says so, within three minutes.
fn run_until(
    registry: &Registry,
    cfg: &akit_config::sync::Sync,
    mut done: impl FnMut() -> bool,
) -> bool {
    let rt = Runtime::new(Options {
        registry: registry.clone(),
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    });
    rt.apply(Some(cfg)).unwrap();
    // A hang guard.
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut ok = done();
    while !ok && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        ok = done();
    }
    rt.close(Duration::from_secs(30));
    ok
}

/// fit's `TestPostgresSinkAcrossKills`.
#[test]
fn mixed_across_kills() {
    each("mixed_across_kills", |s| {
        const TOTAL: i64 = 2000;
        let mut c = s.connect();
        let schema = Schema::new(&mut c, s, "sinkkills");
        let sc = &schema.name;
        let cols = "(a bigint, b text, v bigint, at timestamptz, PRIMARY KEY (a, b))";
        exec(&mut c, &format!("CREATE TABLE {sc}.expected {cols}"));
        let mut state = std::collections::BTreeMap::new();
        for n in 0..TOTAL {
            let r = mixed(n, TOTAL);
            let Some(Value::Int(a)) = r.key.get("a").cloned() else {
                panic!()
            };
            if r.op == Some(Op::Delete) {
                state.remove(&a);
            } else {
                state.insert(a, r);
            }
        }
        for (k, r) in &state {
            let get = |n: &str| r.after.get(n).cloned().unwrap();
            c.exec(
                &format!("INSERT INTO {sc}.expected VALUES ($1, $2, $3, $4)"),
                &[Value::Int(*k), get("b"), get("v"), get("at")],
            )
            .unwrap();
        }
        let want = sum(&mut c, &format!("{sc}.expected"), "a, b");
        let registry = akit_sync_postgres::register(Registry::standard())
            .source_of("pgsink_mixed", |_, _| {
                Ok(Arc::new(Mixed(TOTAL)) as Arc<dyn Source>)
            });
        for mode in ["batch", "source"] {
            let table = format!("{sc}.{mode}");
            exec(&mut c, &format!("CREATE TABLE {table} {cols}"));
            let dir = TempDir::new(&unique("akit-pg-sink-kills", s));
            let cfg = sync_config(
                &dir.s(),
                &format!(
                    r#"{{"name": "p", "checkpoint_interval": "1ms", "queue": {{"max_records": 60}},
                    "source": {{"module": "pgsink_mixed", "params": {{"total": {TOTAL}}}}},
                    "sinks": [{{"name": "pg", "batch": {{"max_records": 25, "max_wait": "2ms"}},
                      "sink": {{"module": "postgres", "params": {}}}}}]}}"#,
                    s.sink_params(&format!(
                        r#", "table": "{table}", "transactions": "{mode}", "copy_min_rows": 8"#
                    ))
                ),
            );
            kill_rounds(&registry, &cfg, 12, 9, Duration::from_millis(100));
            let mut got = String::new();
            let ok = run_until(&registry, &cfg, || {
                got = sum(&mut c, &table, "a, b");
                got == want
            });
            assert!(ok, "{mode}: the table's checksum {got}, want {want}");
        }
    });
}

/// The mixed load's change `n` of the table `t`, as SQL: an upsert, or a delete for `n % 5 == 4`.
fn load_sql(t: &str, n: i64, mysql: bool) -> String {
    let k = n % 37;
    let b = format!("k{}", k % 3);
    if n % 5 == 4 {
        return format!("DELETE FROM {t} WHERE a = {k} AND b = '{b}'");
    }
    let at = 1_700_000_000 + n;
    if mysql {
        format!(
            "INSERT INTO {t} VALUES ({k}, '{b}', {n}, FROM_UNIXTIME({at})) ON DUPLICATE KEY UPDATE v = VALUES(v), at = VALUES(at)"
        )
    } else {
        format!(
            "INSERT INTO {t} VALUES ({k}, '{b}', {n}, to_timestamp({at})) ON CONFLICT (a, b) DO UPDATE SET v = EXCLUDED.v, at = EXCLUDED.at"
        )
    }
}

/// A source table on PostgreSQL, the source's publication and slot, dropped when it goes.
struct PgSource {
    s: Server,
    table: String,
    publ: String,
    slot: String,
}

impl Drop for PgSource {
    fn drop(&mut self) {
        let mut c = self.s.connect();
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
        let _ = c.simple_query(&format!("DROP TABLE IF EXISTS {}", self.table));
    }
}

/// Writes the mixed load's `total` changes on a thread, in transactions of three; `stop` ends
/// it early.
fn writer(
    total: i64,
    stop: Arc<AtomicBool>,
    mut exec_one: impl FnMut(&str) + Send + 'static,
    t: String,
    mysql: bool,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut n = 0;
        while n < total && !stop.load(Ordering::Relaxed) {
            exec_one(if mysql { "START TRANSACTION" } else { "BEGIN" });
            for _ in 0..3 {
                exec_one(&load_sql(&t, n, mysql));
                n += 1;
            }
            exec_one("COMMIT");
            if n % 60 == 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    })
}

/// PostgreSQL to PostgreSQL: the source `postgres` into the sink, killed and replayed, the copy
/// ending equal to the table by checksum.
#[test]
fn postgres_to_postgres() {
    each("postgres_to_postgres", |s| {
        const TOTAL: i64 = 1500;
        let mut c = s.connect();
        let suffix = unique("p2p", s);
        let src = PgSource {
            s: s.clone(),
            table: format!("public.src_{suffix}"),
            publ: format!("pub_{suffix}"),
            slot: format!("slot_{suffix}"),
        };
        let dst = format!("public.dst_{suffix}");
        let cols = "(a bigint, b text, v bigint, at timestamptz, PRIMARY KEY (a, b))";
        exec(&mut c, &format!("CREATE TABLE {} {cols}", src.table));
        exec(&mut c, &format!("CREATE TABLE {dst} {cols}"));
        let _drop_dst = DropTable(s.clone(), dst.clone());
        // Rows before the pipeline starts, which its snapshot reads.
        for n in 0..90 {
            exec(&mut c, &load_sql(&src.table, n, false));
        }
        let dir = TempDir::new(&unique("akit-pg-sink-p2p", s));
        let cfg = sync_config(
            &dir.s(),
            &format!(
                r#"{{"name": "p", "checkpoint_interval": "1ms", "queue": {{"max_records": 60}},
                "retry": {{"max_attempts": 1000, "backoff": "50ms", "max_backoff": "1s"}},
                "source": {{"module": "postgres", "params": {{"address": {:?}, "user": {:?}, "password_env": "AKIT_SYNC_POSTGRES_PASSWORD",
                  "database": "akit", "ca_file": {:?}, "publication": {:?}, "slot": {:?}, "create": true,
                  "tables": [{:?}], "status_interval": "100ms"}}}},
                "sinks": [{{"name": "pg", "batch": {{"max_records": 25, "max_wait": "2ms"}},
                  "sink": {{"module": "postgres", "params": {}}}}}]}}"#,
                s.addr,
                user(),
                ca(),
                src.publ,
                src.slot,
                src.table,
                s.sink_params(&format!(
                    r#", "table": "{dst}", "transactions": "source", "copy_min_rows": 8"#
                ))
            ),
        );
        let registry = akit_sync_postgres::register(Registry::standard());
        let stop = Arc::new(AtomicBool::new(false));
        let mut wc = s.connect();
        let w = writer(
            TOTAL,
            Arc::clone(&stop),
            move |sql| exec(&mut wc, sql),
            src.table.clone(),
            false,
        );
        // Started, killed at every crash point in turn and replayed, while the table changes.
        kill_rounds(&registry, &cfg, 6, 7, Duration::from_millis(400));
        w.join().unwrap();
        let want = sum(&mut c, &src.table, "a, b");
        let mut got = String::new();
        let ok = run_until(&registry, &cfg, || {
            got = sum(&mut c, &dst, "a, b");
            got == want
        });
        assert!(ok, "the copy's checksum {got}, want {want}");
        drop(src);
    });
}

/// A table dropped when it goes.
struct DropTable(Server, String);

impl Drop for DropTable {
    fn drop(&mut self) {
        let mut c = self.0.connect();
        let _ = c.simple_query(&format!("DROP TABLE IF EXISTS {}", self.1));
    }
}

/// MySQL to PostgreSQL: `akit-sync-mysql`'s source into the sink, killed and replayed, the copy
/// ending equal to the table row for row; only when both servers' sets are given.
#[test]
fn mysql_to_postgres() {
    use akio::tls::{ClientConfig, RootCerts};
    use akit_sync_mysql::wire::{Config as MyConfig, Conn as MyConn, Value as MyValue};

    if std::env::var("AKIT_SYNC_MYSQL")
        .unwrap_or_default()
        .is_empty()
    {
        eprintln!(
            "mysql_to_postgres: skipped, AKIT_SYNC_MYSQL is not set (tests/sync/mysql.sh sets it)"
        );
        return;
    }
    let Some(pgs) = servers("mysql_to_postgres") else {
        return;
    };
    let pg = pgs.last().unwrap().clone();
    let mysqls: Vec<(String, String)> = std::env::var("AKIT_SYNC_MYSQL")
        .unwrap()
        .split(',')
        .map(|kv| {
            let (n, a) = kv.split_once('=').unwrap();
            (n.to_owned(), a.to_owned())
        })
        .collect();
    let my_ca = std::env::var("AKIT_SYNC_MYSQL_CA").expect("AKIT_SYNC_MYSQL_CA is not set");
    let my_pw = std::env::var("AKIT_SYNC_MYSQL_PASSWORD").unwrap_or_default();
    let mut roots = RootCerts::empty();
    roots.add_pem(&std::fs::read(&my_ca).unwrap()).unwrap();
    std::thread::scope(|scope| {
        let hs: Vec<_> = mysqls
            .iter()
            .enumerate()
            .map(|(i, (name, addr))| {
                let (pg, roots, my_ca, my_pw) = (&pg, &roots, &my_ca, &my_pw);
                std::thread::Builder::new()
                    .name(format!("mysql_to_postgres-{name}"))
                    .spawn_scoped(scope, move || {
                        // MySQL 5.7, whose TLS akio-tls cannot speak.
                        let no_tls = name == "mysql57";
                        let dial = || {
                            let cfg = MyConfig {
                                address: addr.clone(),
                                user: "root".to_owned(),
                                password: my_pw.clone(),
                                timeout: Duration::from_secs(120),
                                tls: (!no_tls).then(|| {
                                    ClientConfig::builder().roots(roots.clone()).build().unwrap()
                                }),
                                ..MyConfig::default()
                            };
                            MyConn::dial(&net(), cfg, &Ctx::new())
                                .unwrap_or_else(|e| panic!("{name}: {e}"))
                        };
                        let pg_server = Server {
                            version: name.clone(),
                            addr: pg.addr.clone(),
                        };
                        let db = unique("m2p", &pg_server);
                        let mut my = dial();
                        let my_exec = |c: &mut MyConn, sql: &str| {
                            c.exec(sql, &[]).unwrap_or_else(|e| panic!("{sql}: {e}"));
                        };
                        my_exec(&mut my, &format!("DROP DATABASE IF EXISTS {db}"));
                        my_exec(&mut my, &format!("CREATE DATABASE {db} CHARACTER SET utf8mb4"));
                        my.use_database(&db).unwrap();
                        let t = format!("{db}.t");
                        my_exec(
                            &mut my,
                            &format!("CREATE TABLE {t} (a BIGINT NOT NULL, b VARCHAR(16) NOT NULL, v BIGINT, at DATETIME(6), PRIMARY KEY (a, b))"),
                        );
                        let mut c = pg.connect();
                        let dst = format!("public.dst_{db}");
                        exec(
                            &mut c,
                            &format!("CREATE TABLE {dst} (a bigint, b text, v bigint, at timestamp, PRIMARY KEY (a, b))"),
                        );
                        let _drop_dst = DropTable(pg.clone(), dst.clone());
                        for n in 0..90 {
                            my_exec(&mut my, &load_sql(&t, n, true));
                        }
                        let tls = if no_tls {
                            String::new()
                        } else {
                            format!(r#", "tls": true, "ca_file": {my_ca:?}"#)
                        };
                        let server_id = 30_000
                            + (std::process::id() % 1000) * 10
                            + u32::try_from(i).unwrap();
                        let dir = TempDir::new(&unique("akit-pg-sink-m2p", &pg_server));
                        let cfg = sync_config(
                            &dir.s(),
                            &format!(
                                r#"{{"name": "p", "checkpoint_interval": "1ms", "queue": {{"max_records": 60}},
                                "retry": {{"max_attempts": 1000, "backoff": "50ms", "max_backoff": "1s"}},
                                "source": {{"module": "mysql", "params": {{"address": {addr:?}, "username": "root",
                                  "password_env": "AKIT_SYNC_MYSQL_PASSWORD", "server_id": {server_id}, "heartbeat": "1s",
                                  "tables": [{t:?}]{tls}}}}},
                                "sinks": [{{"name": "pg", "batch": {{"max_records": 25, "max_wait": "2ms"}},
                                  "sink": {{"module": "postgres", "params": {}}}}}]}}"#,
                                pg.sink_params(&format!(
                                    r#", "table": "{dst}", "transactions": "source", "copy_min_rows": 8"#
                                ))
                            ),
                        );
                        let registry = akit_sync_mysql::register(akit_sync_postgres::register(
                            Registry::standard(),
                        ));
                        let stop = Arc::new(AtomicBool::new(false));
                        let mut wc = dial();
                        wc.use_database(&db).unwrap();
                        let w = writer(
                            1500,
                            Arc::clone(&stop),
                            move |sql| {
                                wc.exec(sql, &[]).unwrap_or_else(|e| panic!("{sql}: {e}"));
                            },
                            t.clone(),
                            true,
                        );
                        kill_rounds(&registry, &cfg, 6, 7, Duration::from_millis(400));
                        w.join().unwrap();
                        let want = {
                            let q = format!(
                                "SELECT CONCAT(a, '|', b, '|', v, '|', DATE_FORMAT(at, '%Y-%m-%d %H:%i:%s.%f')) FROM {t} ORDER BY a, b"
                            );
                            let mut rows = my.query(&q, &[]).unwrap_or_else(|e| panic!("{q}: {e}"));
                            let mut out = Vec::new();
                            while rows.next_row().unwrap() {
                                out.push(match rows.value(0) {
                                    Some(MyValue::Bytes(b)) => String::from_utf8_lossy(b).into_owned(),
                                    v => format!("{v:?}"),
                                });
                            }
                            rows.close().unwrap();
                            out.join(",")
                        };
                        let q = format!(
                            "SELECT coalesce(string_agg(a || '|' || b || '|' || v || '|' || to_char(at, 'YYYY-MM-DD HH24:MI:SS.US'), ',' ORDER BY a, b), '') FROM {dst}"
                        );
                        let mut got = String::new();
                        let ok = run_until(&registry, &cfg, || {
                            got = one(&mut c, &q)[0].clone().unwrap_or_default();
                            got == want
                        });
                        my_exec(&mut my, &format!("DROP DATABASE IF EXISTS {db}"));
                        assert!(ok, "{name}: the copy\n{got}\nwant\n{want}");
                    })
                    .unwrap()
            })
            .collect();
        let mut failed = Vec::new();
        for (h, (name, _)) in hs.into_iter().zip(&mysqls) {
            if h.join().is_err() {
                failed.push(name.clone());
            }
        }
        assert!(
            failed.is_empty(),
            "mysql_to_postgres failed against {failed:?}"
        );
    });
}

/// fit's `TestPostgresExactlyOnce` (I198): a stream into each PostgreSQL server with
/// `checkpoint: sink`, killed at random points, writes every record once, by a trigger that
/// counts each row written, runs of upserts copied (`COPY`) as well as inserted; with
/// `checkpoint: file` some twice.
#[test]
fn postgres_exactly_once() {
    each("postgres_exactly_once", |s| {
        let mut c = s.connect();
        for ck in ["sink", "file"] {
            let schema = Schema::new(&mut c, s, &format!("akit_xo_{ck}"));
            let n = &schema.name;
            exec(
                &mut c,
                &format!("CREATE TABLE {n}.dst (id bigint PRIMARY KEY, seq bigint NOT NULL)"),
            );
            exec(
                &mut c,
                &format!("CREATE TABLE {n}.writes (seq bigint NOT NULL)"),
            );
            exec(
                &mut c,
                &format!(
                    "CREATE FUNCTION {n}.count_write() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN INSERT INTO {n}.writes VALUES (NEW.seq); RETURN NEW; END$$"
                ),
            );
            exec(
                &mut c,
                &format!(
                    "CREATE TRIGGER count_write BEFORE INSERT ON {n}.dst FOR EACH ROW EXECUTE FUNCTION {n}.count_write()"
                ),
            );
            let sql = format!(
                "SELECT (SELECT count(*) FROM {n}.dst), count(*), count(DISTINCT seq) FROM {n}.writes"
            );
            let mut count = || {
                let row = one(&mut c, &sql);
                let v: Vec<i64> = row
                    .iter()
                    .map(|v| v.as_deref().unwrap_or("0").parse().unwrap())
                    .collect();
                (v[0], v[1], v[2])
            };
            let sink = format!(
                r#"{{"module": "postgres", "params": {}}}"#,
                s.sink_params(&format!(
                    r#", "table": "{n}.dst", "checkpoint": "{ck}", "checkpoint_table": "{n}._fit_sync_checkpoints", "transactions": "source", "copy_min_rows": 3"#
                ))
            );
            exactly_once::exactly_once(
                &format!("pg{}-{ck}", s.version),
                "stream",
                ck,
                ("x", 3000),
                &sink,
                &|r| akit_sync_postgres::register(r.engine(Arc::clone(net().engine()))),
                &mut count,
            );
        }
    });
}
