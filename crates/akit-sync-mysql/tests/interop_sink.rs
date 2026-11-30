//! The sink `mysql` against MySQL 5.7, 8.0 and 8.4, MariaDB 10.11 and 11, and TiDB (I183; fit's
//! `test/sync/mysql_sink_test.go`, `TestMySQLSinkAcrossKills`): a mixed write load in
//! transactions (one to six inserts, updates, key changes and deletes over 300 keys, 0 among
//! them) runs into each server through the runtime, killed at random points by the crash hook
//! and started again from its checkpoint, then replayed whole from no checkpoint; the table (an
//! `AUTO_INCREMENT` key, `AUTO_RANDOM` on TiDB, with `DECIMAL`, `DATETIME(6)`, `JSON` and
//! `VARBINARY` columns) ends equal, by a server-side checksum, to one the expected rows were
//! written to directly, with `transactions` `source` and `batch`. The MySQL-to-MySQL copy through
//! the source `mysql` is `interop_snapshot.rs`'s.
//!
//! `tests/sync/mysql.sh` starts the servers and runs it with `AKIT_SYNC_MYSQL`,
//! `AKIT_SYNC_MYSQL_PASSWORD` and `AKIT_SYNC_MYSQL_CA` (see `interop_source.rs`) and
//! `AKIT_SYNC_TIDB` (`host:port`, root without a password or TLS; `none` when the script runs
//! with `TIDB=0`). Without them each test says why and passes, unless
//! `AKIT_SYNC_INTEROP=required`. Every wait is bounded. `mysql_exactly_once` is fit's
//! `TestMySQLExactlyOnce` (I198): with `checkpoint: sink`, a trigger counting every row written
//! sees each record written once across kills. MySQL 5.7 is written without TLS:
//! akio-tls has none of the key exchanges its image offers (fit's `tls_rsa`, refused here).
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

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akio::tls::{ClientConfig, RootCerts};
use akit_observe::Zone;
use akit_sync::{
    Ctx, Field, Op, Options, Point, Record, Registry, Run, Runtime, Source, Time, Tx, Value,
    run_pipeline,
};
use akit_sync_mysql::wire::{Config, Conn, DateTime, Param, Value as WValue};
use akit_sync_net::Net;

#[path = "../../../tests/sync/exactly_once.rs"]
mod exactly_once;

/// A server the sink writes to: one of `AKIT_SYNC_MYSQL`, or TiDB.
#[derive(Clone)]
struct Target {
    name: String,
    addr: String,
    password: String,
    roots: Option<RootCerts>,
    tidb: bool,
}

fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

fn required() -> bool {
    std::env::var("AKIT_SYNC_INTEROP").as_deref() == Ok("required")
}

/// The servers, or `None` (the test skipping) when none are given.
fn targets(test: &str) -> Option<Vec<Target>> {
    let list = std::env::var("AKIT_SYNC_MYSQL").unwrap_or_default();
    if list.is_empty() {
        assert!(!required(), "AKIT_SYNC_MYSQL is not set");
        eprintln!(
            "{test}: skipped, no MySQL: AKIT_SYNC_MYSQL is not set (tests/sync/mysql.sh sets it)"
        );
        return None;
    }
    let ca = std::env::var("AKIT_SYNC_MYSQL_CA").expect("AKIT_SYNC_MYSQL_CA is not set");
    let pem = std::fs::read(&ca).unwrap_or_else(|e| panic!("{ca}: {e}"));
    let mut roots = RootCerts::empty();
    assert!(
        matches!(roots.add_pem(&pem), Ok(n) if n > 0),
        "no certificate in {ca}"
    );
    let password = std::env::var("AKIT_SYNC_MYSQL_PASSWORD").unwrap_or_default();
    let mut out: Vec<Target> = list
        .split(',')
        .map(|kv| {
            let (name, addr) = kv
                .split_once('=')
                .unwrap_or_else(|| panic!("AKIT_SYNC_MYSQL: {kv:?} is not name=host:port"));
            Target {
                name: name.to_owned(),
                addr: addr.to_owned(),
                password: password.clone(),
                // MySQL 5.7, whose TLS akio-tls cannot speak.
                roots: (name != "mysql57").then(|| roots.clone()),
                tidb: false,
            }
        })
        .collect();
    match std::env::var("AKIT_SYNC_TIDB").unwrap_or_default().as_str() {
        "" => {
            assert!(!required(), "AKIT_SYNC_TIDB is not set");
            eprintln!("{test}: TiDB left out: AKIT_SYNC_TIDB is not set");
        }
        "none" => eprintln!("{test}: TiDB left out (TIDB=0)"),
        addr => out.push(Target {
            name: "tidb".to_owned(),
            addr: addr.to_owned(),
            password: String::new(),
            roots: None,
            tidb: true,
        }),
    }
    Some(out)
}

/// Runs `f` against every server, in parallel; a failure names its server.
fn each(test: &str, f: impl Fn(&Target) + Sync) {
    let Some(list) = targets(test) else { return };
    std::thread::scope(|s| {
        let hs: Vec<_> = list
            .iter()
            .map(|t| {
                let f = &f;
                std::thread::Builder::new()
                    .name(format!("{test}-{}", t.name))
                    .spawn_scoped(s, move || f(t))
                    .unwrap()
            })
            .collect();
        let mut failed = Vec::new();
        for (h, t) in hs.into_iter().zip(&list) {
            if h.join().is_err() {
                failed.push(t.name.clone());
            }
        }
        assert!(failed.is_empty(), "{test} failed against {failed:?}");
    });
}

impl Target {
    /// Root's connection.
    fn root(&self) -> Conn {
        let cfg = Config {
            address: self.addr.clone(),
            user: "root".to_owned(),
            password: self.password.clone(),
            timeout: Duration::from_secs(120),
            tls: self
                .roots
                .as_ref()
                .map(|r| ClientConfig::builder().roots(r.clone()).build().unwrap()),
            ..Config::default()
        };
        Conn::dial(&net(), cfg, &Ctx::new())
            .unwrap_or_else(|e| panic!("{}: dial as root: {e}", self.name))
    }

    /// The sink's params, with `extra`'s members.
    fn params(&self, extra: &str) -> String {
        let mut p = format!(r#"{{"address": "{}", "username": "root""#, self.addr);
        if !self.tidb {
            p.push_str(r#", "password_env": "AKIT_SYNC_MYSQL_PASSWORD""#);
        }
        if self.roots.is_some() {
            let ca = std::env::var("AKIT_SYNC_MYSQL_CA").unwrap();
            p.push_str(&format!(r#", "tls": true, "ca_file": "{ca}""#));
        }
        p.push_str(extra);
        p.push('}');
        p
    }
}

fn exec(c: &mut Conn, sql: &str) {
    c.exec(sql, &[]).unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// A database of the test's own, the connection's default.
fn database(c: &mut Conn, name: &str) {
    exec(c, &format!("DROP DATABASE IF EXISTS {name}"));
    exec(c, &format!("CREATE DATABASE {name} CHARACTER SET utf8mb4"));
    c.use_database(name).unwrap();
}

/// fit's `loadColumns`, the key's attribute (`AUTO_INCREMENT`, `AUTO_RANDOM` or none) in `{}`.
fn load_columns(auto: &str) -> String {
    format!(
        "(id BIGINT NOT NULL {auto}, v VARCHAR(64) NOT NULL, n DECIMAL(10,2), at DATETIME(6), j JSON, b VARBINARY(16), PRIMARY KEY (id))"
    )
}

/// fit's `loadChecksum`: a table's rows reckoned by the server, their count and a sum of each
/// one's CRC32.
fn checksum(c: &mut Conn, table: &str) -> String {
    let q = format!(
        "SELECT COUNT(*), COALESCE(SUM(CRC32(CONCAT_WS('|', id, v, COALESCE(n, '-'), COALESCE(at, '-'), \
         COALESCE(CAST(j AS CHAR), '-'), COALESCE(HEX(b), '-')))), 0) FROM {table}"
    );
    let mut rows = c.query(&q, &[]).unwrap_or_else(|e| panic!("{q}: {e}"));
    let mut out = Vec::new();
    while rows.next_row().unwrap() {
        for v in rows.values() {
            out.push(match v {
                WValue::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
                WValue::Int(n) => n.to_string(),
                WValue::Uint(n) => n.to_string(),
                v => format!("{v:?}"),
            });
        }
    }
    rows.close().unwrap();
    out.join(",")
}

/// A little random generator of the test's own (a seed logged).
struct Rnd(u64);

impl Rnd {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
        | 1
}

/// A row of the load's table (fit's `loadRow`).
#[derive(Clone)]
struct LoadRow {
    v: String,
    n: String,
    /// Microseconds after 2026-11-08T00:00:00Z.
    at: i64,
    j: String,
    b: Option<Vec<u8>>,
}

/// 2026-11-08T00:00:00Z.
const BASE: i64 = 1_794_096_000;

impl LoadRow {
    fn value(&self, id: i64) -> Value {
        Value::Map(vec![
            Field::new("id", Value::Int(id)),
            Field::new("v", Value::String(self.v.clone())),
            Field::new("n", Value::Decimal(self.n.clone())),
            Field::new(
                "at",
                Value::Time(Time {
                    secs: BASE + self.at / 1_000_000,
                    nanos: (self.at % 1_000_000) as u32 * 1000,
                    offset: 0,
                }),
            ),
            Field::new("j", Value::Json(self.j.clone())),
            Field::new("b", self.b.clone().map_or(Value::Null, Value::Bytes)),
        ])
    }

    fn at(&self) -> DateTime {
        DateTime::from_unix(
            BASE + self.at / 1_000_000,
            (self.at % 1_000_000) as u32,
            &Zone::utc(),
        )
    }
}

/// fit's `mysqlLoadRecords`: the load's records, each with its position, and the rows it
/// leaves.
fn load_records(ns: &str, txs: usize, seed: u64) -> (Vec<Record>, BTreeMap<i64, LoadRow>) {
    let mut rnd = Rnd(seed ^ 11);
    let mut rows: BTreeMap<i64, LoadRow> = BTreeMap::new();
    let mut recs = Vec::new();
    let key = |id: i64| Value::Map(vec![Field::new("id", Value::Int(id))]);
    for t in 0..txs {
        let mut tx = Vec::new();
        for k in 0..1 + rnd.n(6) {
            let id = rnd.n(300) as i64;
            let w = LoadRow {
                v: format!("t{t}-{k}"),
                n: format!("{}.{:02}", rnd.n(10000), rnd.n(100)),
                at: (rnd.0 % 1_000_000_000_000) as i64,
                j: format!(r#"{{"t": {t}, "k": [{k}]}}"#),
                b: (rnd.n(3) > 0).then(|| vec![t as u8, k as u8, 0, 0xff]),
            };
            let mut r = Record::default();
            ns.clone_into(&mut r.namespace);
            r.key = key(id);
            let c = rnd.n(10);
            match rows.get(&id).cloned() {
                None => {
                    r.op = Some(Op::Insert);
                    r.after = w.value(id);
                    rows.insert(id, w);
                }
                Some(old) if c < 2 => {
                    r.op = Some(Op::Delete);
                    r.before = old.value(id);
                    rows.remove(&id);
                }
                Some(old) if c < 3 => {
                    // The key changes to one not taken.
                    let mut to = id;
                    while rows.contains_key(&to) {
                        to = 300 + rnd.n(1000) as i64;
                    }
                    r.op = Some(Op::Update);
                    r.key = key(to);
                    r.before = old.value(id);
                    r.after = w.value(to);
                    rows.remove(&id);
                    rows.insert(to, w);
                }
                Some(old) => {
                    r.op = Some(Op::Update);
                    r.before = old.value(id);
                    r.after = w.value(id);
                    rows.insert(id, w);
                }
            }
            tx.push(r);
        }
        let n = tx.len();
        for (i, mut r) in tx.into_iter().enumerate() {
            if n > 1 {
                r.tx = Tx {
                    id: format!("tx{t}"),
                    first: i == 0,
                    last: i + 1 == n,
                };
            }
            r.position = Some(format!(r#"{{"n":{}}}"#, recs.len()));
            recs.push(r);
        }
    }
    (recs, rows)
}

/// fit's `mysqlLoad`: the load as a source, the same for a seed every time it runs, resumed
/// after the checkpoint's record.
struct Load(Arc<Vec<Record>>);

impl Source for Load {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let start = match &run.from {
            None => 0,
            Some(p) => {
                let n: usize = p
                    .strip_prefix(r#"{"n":"#)
                    .and_then(|s| s.strip_suffix('}'))
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("{p:?} is not the load's position"))?;
                n + 1
            }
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

fn options(recs: &Arc<Vec<Record>>, crash: Option<akit_sync::CrashHook>) -> Options {
    let recs = Arc::clone(recs);
    Options {
        registry: akit_sync_mysql::register(
            Registry::standard()
                .engine(Arc::clone(net().engine()))
                .source("mysqlload", move |_| {
                    Ok(Arc::new(Load(Arc::clone(&recs))) as Arc<dyn Source>)
                }),
        ),
        crash,
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    }
}

fn state(rt: &Runtime) -> &'static str {
    rt.status().first().map_or("", |s| s.state)
}

/// fit's `TestMySQLSinkAcrossKills`.
#[test]
fn mysql_sink_across_kills() {
    each("mysql_sink_across_kills", |m| {
        for mode in ["source", "batch"] {
            across_kills(m, mode);
        }
    });
}

fn across_kills(m: &Target, mode: &str) {
    let seed = seed();
    eprintln!("{} {mode}: seed {seed}", m.name);
    let mut rnd = Rnd(seed ^ 3);
    let mut c = m.root();
    let db = format!("akit_sink_{mode}");
    database(&mut c, &db);
    let auto = if m.tidb {
        "AUTO_RANDOM"
    } else {
        "AUTO_INCREMENT"
    };
    exec(&mut c, &format!("CREATE TABLE dst {}", load_columns(auto)));
    exec(&mut c, &format!("CREATE TABLE want {}", load_columns("")));
    const TXS: usize = 1500;
    let (recs, rows) = load_records(&format!("{db}.dst"), TXS, seed);
    let ats: Vec<DateTime> = rows.values().map(LoadRow::at).collect();
    let args: Vec<Vec<Param<'_>>> = rows
        .iter()
        .zip(&ats)
        .map(|((id, w), at)| {
            vec![
                Param::Int(*id),
                Param::Str(&w.v),
                Param::Str(&w.n),
                Param::DateTime(*at),
                Param::Str(&w.j),
                w.b.as_deref().map_or(Param::Null, Param::Bytes),
            ]
        })
        .collect();
    exec(&mut c, "SET time_zone = '+00:00'");
    for chunk in args.chunks(200) {
        c.insert_rows("INSERT INTO want (id, v, n, at, j, b) VALUES", chunk, "")
            .unwrap_or_else(|e| panic!("{}: the expected rows: {e}", m.name));
    }
    let recs = Arc::new(recs);
    let dir = std::env::temp_dir().join(format!(
        "akit-mysql-sink-{}-{mode}-{}-{}",
        m.name,
        std::process::id(),
        seed % 1_000_000
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let pipeline = format!(
        r#"{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
		"queue": {{"max_records": {}}},
		"source": {{"module": "mysqlload"}},
		"sinks": [{{"name": "my", "batch": {{"max_records": {}, "max_wait": "1ms"}},
		  "sink": {{"module": "mysql", "params": {}}}}}]}}"#,
        20 + rnd.n(300),
        1 + rnd.n(60),
        m.params(&format!(r#", "transactions": "{mode}""#))
    );
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{pipeline}]}}}}"#,
        dir.to_string_lossy()
    );
    let cfg = akit_config::from_json(&src, None)
        .unwrap_or_else(|e| panic!("{e}\n{src}"))
        .sync
        .unwrap();
    let mut kills = 0;
    for _ in 0..8 {
        let at = Point::ALL[rnd.n(Point::ALL.len())];
        let nth = 1 + rnd.n(60) as u32;
        let seen = Arc::new(AtomicU32::new(0));
        let rt = Runtime::new(options(
            &recs,
            Some(Arc::new(move |_: &str, p: Point| {
                p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
            })),
        ));
        rt.apply(Some(&cfg)).unwrap();
        // A hang guard.
        let ended = rt.wait(Duration::from_secs(180), |all| {
            all.iter()
                .any(|s| s.state == "killed" || s.state == "finished")
        });
        assert!(
            ended,
            "{} {mode}: the pipeline is {:?}",
            m.name,
            rt.status()
        );
        if state(&rt) == "killed" {
            kills += 1;
        }
        rt.close(Duration::from_secs(30));
    }
    for again in [false, true] {
        if again {
            // A replay of everything.
            std::fs::remove_file(dir.join("p.json")).unwrap();
        }
        let ctx = Ctx::new();
        let guard = ctx.clone();
        let watchdog = std::thread::spawn(move || {
            if !guard.wait(Duration::from_secs(300)) {
                guard.cancel();
            }
        });
        let st = run_pipeline(&cfg, "p", options(&recs, None), &ctx);
        ctx.cancel();
        watchdog.join().unwrap();
        let st = st.unwrap_or_else(|e| panic!("{} {mode}: {e}", m.name));
        assert_eq!(st.state, "finished", "{} {mode}: {st:?}", m.name);
        let (got, want) = (checksum(&mut c, "dst"), checksum(&mut c, "want"));
        assert_eq!(
            got, want,
            "{} {mode}: the table's checksum (replay {again})",
            m.name
        );
    }
    eprintln!(
        "{} {mode}: {} rows of {TXS} transactions, equal across {kills} kills and a replay",
        m.name,
        rows.len()
    );
    exec(&mut c, &format!("DROP DATABASE {db}"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The first row of `sql`, as numbers.
fn numbers(c: &mut Conn, sql: &str) -> Vec<i64> {
    let mut rows = c.query(sql, &[]).unwrap_or_else(|e| panic!("{sql}: {e}"));
    let mut out = Vec::new();
    while rows.next_row().unwrap() {
        for v in rows.values() {
            out.push(match v {
                WValue::Bytes(b) => String::from_utf8_lossy(b).parse().unwrap(),
                WValue::Int(n) => n,
                WValue::Uint(n) => i64::try_from(n).unwrap(),
                v => panic!("{v:?}"),
            });
        }
    }
    rows.close().unwrap();
    out
}

/// fit's `TestMySQLExactlyOnce` (I198): a pipeline into each MySQL and MariaDB server with
/// `checkpoint: sink`, killed at random points, writes every record once, by a trigger that
/// counts each row written; with `checkpoint: file` it writes some twice. TiDB has no triggers
/// to count with.
#[test]
fn mysql_exactly_once() {
    each("mysql_exactly_once", |m| {
        if m.tidb {
            return;
        }
        let mut c = m.root();
        for ck in ["sink", "file"] {
            let db = format!("akit_xo_{ck}");
            database(&mut c, &db);
            exec(
                &mut c,
                "CREATE TABLE dst (id BIGINT NOT NULL PRIMARY KEY, seq BIGINT NOT NULL)",
            );
            exec(&mut c, "CREATE TABLE writes (seq BIGINT NOT NULL)");
            exec(
                &mut c,
                "CREATE TRIGGER dst_writes BEFORE INSERT ON dst FOR EACH ROW INSERT INTO writes VALUES (NEW.seq)",
            );
            for tx in ["source", "batch"] {
                exec(&mut c, "DELETE FROM dst");
                exec(&mut c, "DELETE FROM writes");
                exec(&mut c, "DROP TABLE IF EXISTS _fit_sync_checkpoints");
                let mut count = || {
                    let n = numbers(
                        &mut c,
                        "SELECT (SELECT COUNT(*) FROM dst), COUNT(*), COUNT(DISTINCT seq) FROM writes",
                    );
                    (n[0], n[1], n[2])
                };
                let sink = format!(
                    r#"{{"module": "mysql", "params": {}}}"#,
                    m.params(&format!(
                        r#", "table": "{db}.dst", "database": "{db}", "transactions": "{tx}", "checkpoint": "{ck}""#
                    ))
                );
                exactly_once::exactly_once(
                    &format!("{}-{ck}-{tx}", m.name),
                    "once",
                    ck,
                    ("x", 3000),
                    &sink,
                    &|r| akit_sync_mysql::register(r.engine(Arc::clone(net().engine()))),
                    &mut count,
                );
            }
        }
    });
}
