//! The source `tidb` against TiDB and TiCDC v8.5.3 with Kafka and PostgreSQL in Docker on the
//! benchmark host (I192b; fit's `test/sync/tidb_test.go` and `tidb_conn_test.go`): a TiDB table
//! synced into PostgreSQL 17 through each protocol, a snapshot of 300 rows then a changefeed's
//! changes from Kafka while a mixed load (inserts, updates, deletes, key changes in transactions)
//! writes on and the pipeline is killed at random points; the tables end equal by checksum.
//!
//! `tests/sync/tidb.sh` (after `crates/akit-sync-kafka/tests/kafka.sh`, and PostgreSQL kept by
//! `tests/sync/postgres.sh`) gives the environment: `AKIT_SYNC_TICDC_TIDB`,
//! `AKIT_SYNC_TICDC_CONTAINER`, `AKIT_SYNC_TICDC_KAFKA`, `AKIT_SYNC_KAFKA_BROKERS`,
//! `AKIT_SYNC_POSTGRES`, `AKIT_SYNC_POSTGRES_PASSWORD` and `AKIT_SYNC_POSTGRES_CA`. Without them
//! the test says why and passes, unless `AKIT_SYNC_INTEROP=required`. Every wait is bounded.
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
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_observe::Zone;
use akit_sync::{Ctx, Options, Point, Registry, Runtime};
use akit_sync_kafka::wire::{Client, Config as KafkaConfig, TopicSpec};
use akit_sync_mysql::wire::{self, Conn, DateTime, Param};
use akit_sync_net::Net;

/// How long a statement to TiDB is tried again: generous, as a host holding every server may
/// stall TiKV for a while (fit's `tidbRetryFor`).
const RETRY_FOR: Duration = Duration::from_secs(180);

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

fn net() -> Net {
    static NET: std::sync::OnceLock<Net> = std::sync::OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

/// A small generator of the test's own, seeded from the clock and printed.
struct Rnd(u64);

impl Rnd {
    fn n(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Whether TiDB answered something that may go through when tried again (fit's
/// `tidbRetryable`): its schema not loaded yet, a transaction to retry, PD or TiKV busy, a write
/// conflict, or a connection lost.
fn retryable(e: &wire::Error) -> bool {
    match e.server() {
        Some(s) => matches!(
            s.code,
            8002 | 8022 | 8027 | 8028 | 9001 | 9002 | 9003 | 9004 | 9005 | 9007
        ),
        None => true,
    }
}

/// A connection to TiDB that dials again after a broken connection and tries again what TiDB
/// says may be tried again (fit's `tidbConn`). Statements given to it must be idempotent.
struct TidbConn {
    cfg: wire::Config,
    setup: Vec<String>,
    c: Option<Conn>,
}

/// An owned parameter.
#[derive(Clone)]
enum P {
    Null,
    Int(i64),
    F(f64),
    S(String),
    B(Vec<u8>),
    D(DateTime),
}

fn params(args: &[P]) -> Vec<Param<'_>> {
    args.iter()
        .map(|a| match a {
            P::Null => Param::Null,
            P::Int(i) => Param::Int(*i),
            P::F(f) => Param::Double(*f),
            P::S(s) => Param::Str(s),
            P::B(b) => Param::Bytes(b),
            P::D(d) => Param::DateTime(*d),
        })
        .collect()
}

impl TidbConn {
    fn new(addr: &str, setup: &[String]) -> TidbConn {
        TidbConn {
            cfg: wire::Config {
                address: addr.to_owned(),
                user: "root".into(),
                timeout: Duration::from_secs(60),
                ..wire::Config::default()
            },
            setup: setup.to_vec(),
            c: None,
        }
    }

    fn close(&mut self) {
        if let Some(mut c) = self.c.take() {
            let _ = c.close();
        }
    }

    /// Runs `f` on a connection until it succeeds, fails for good, or [`RETRY_FOR`] passes.
    fn run<T>(&mut self, what: &str, mut f: impl FnMut(&mut Conn) -> Result<T, wire::Error>) -> T {
        let deadline = Instant::now() + RETRY_FOR;
        let mut backoff = Duration::from_millis(100);
        loop {
            let r = (|| {
                if self.c.is_none() {
                    let mut c = Conn::dial(&net(), self.cfg.clone(), &Ctx::new())?;
                    for q in &self.setup {
                        c.exec(q, &[])?;
                    }
                    self.c = Some(c);
                }
                f(self.c.as_mut().unwrap())
            })();
            match r {
                Ok(v) => return v,
                Err(e) if retryable(&e) && Instant::now() < deadline => {
                    if self.c.as_ref().is_some_and(|c| c.err().is_some()) || e.server().is_none() {
                        self.close();
                    }
                    std::thread::sleep(backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(2));
                }
                Err(e) => panic!("{what}: {e}"),
            }
        }
    }

    fn exec(&mut self, q: &str, args: &[P]) {
        self.run(q, |c| c.exec(q, &params(args)).map(|_| ()));
    }

    /// Statements in one transaction, rolled back and run again whole when TiDB says so.
    fn tx(&mut self, stmts: &[(&str, Vec<P>)]) {
        self.run("a transaction", |c| {
            c.exec("BEGIN", &[])?;
            for (q, args) in stmts {
                if let Err(e) = c.exec(q, &params(args)) {
                    if c.err().is_none() {
                        let _ = c.exec("ROLLBACK", &[]);
                    }
                    return Err(e);
                }
            }
            c.exec("COMMIT", &[]).map(|_| ())
        });
    }

    /// The table's checksum, as PostgreSQL's below writes it (fit's `cdcTiDBSum`).
    fn sum(&mut self) -> String {
        const SUM: &str = "SELECT COUNT(*), MD5(GROUP_CONCAT(CONCAT_WS('|', id, IFNULL(v,'~'), IFNULL(n,'~'),
            IFNULL(DATE_FORMAT(at,'%Y-%m-%d %H:%i:%s.%f'),'~'), IFNULL(DATE_FORMAT(d,'%Y-%m-%d'),'~'), IFNULL(CAST(j AS CHAR),'~'),
            IFNULL(HEX(b),'~'), IFNULL(e,'~'), IFNULL(f,'~')) ORDER BY id SEPARATOR ',')) FROM t";
        self.run("the checksum", |c| {
            let mut rows = c.query(SUM, &[])?;
            let mut out = String::new();
            if rows.next_row()? {
                let n = match rows.value(0) {
                    Some(wire::Value::Int(n)) => n.to_string(),
                    Some(wire::Value::Uint(n)) => n.to_string(),
                    Some(wire::Value::Bytes(b)) => String::from_utf8_lossy(b).into_owned(),
                    other => format!("{other:?}"),
                };
                let md5 = match rows.value(1) {
                    Some(wire::Value::Bytes(b)) => String::from_utf8_lossy(b).into_owned(),
                    _ => String::new(),
                };
                out = format!("{n}:{md5}");
            }
            rows.close()?;
            Ok(out)
        })
    }
}

impl Drop for TidbConn {
    fn drop(&mut self) {
        self.close();
    }
}

const COLUMNS: &str =
    "(id BIGINT PRIMARY KEY, v VARCHAR(40), n DECIMAL(12,4), at DATETIME(6), d DATE,
    j JSON, b VARBINARY(16), e ENUM('a','b','c'), f DOUBLE)";
const PG_COLUMNS: &str = "(id bigint PRIMARY KEY, v text, n numeric(12,4), at timestamp(6), d date,
    j jsonb, b bytea, e text, f double precision)";

/// Row `i`'s values, version `ver`, as a statement's arguments (fit's `cdcRow`).
fn cdc_row(i: i64, ver: i64) -> Vec<P> {
    if i % 7 == 3 {
        let mut r = vec![P::Int(i)];
        r.extend(std::iter::repeat_n(P::Null, 8));
        return r;
    }
    let base = akit_observe::time::days_from_civil(2026, 1, 2) * 86_400 + 3 * 3600 + 4 * 60 + 5;
    let us = i * 1000 + ver;
    let at = DateTime::from_unix(base + us / 1_000_000, (us % 1_000_000) as u32, &Zone::utc());
    let d = DateTime::from_unix(base + us / 1_000_000 + i * 86_400, 0, &Zone::utc());
    vec![
        P::Int(i),
        P::S(format!("row {i} v{ver} é")),
        P::S(format!("{ver}.{:04}", i % 10000)),
        P::D(at),
        P::D(d),
        P::S(format!(r#"{{"k": {ver}}}"#)),
        P::B(vec![i as u8, 0, 0xff, ver as u8]),
        P::S(["a", "b", "c"][((i + ver) % 3) as usize].to_owned()),
        P::F((i + ver) as f64 / 2.0),
    ]
}

/// TiCDC's changefeed cli in `container`, tried again while it fails within [`RETRY_FOR`]; `ok`
/// says an answer that counts as done although the cli failed (fit's `cdcCLI`).
fn cdc_cli(container: &str, ok: impl Fn(&str) -> bool, args: &[&str]) -> String {
    let deadline = Instant::now() + RETRY_FOR;
    loop {
        let out = Command::new("docker")
            .args(["exec", container, "/cdc", "cli", "changefeed"])
            .args(args)
            .arg("--server=http://127.0.0.1:8300")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if out.status.success() || ok(&text) {
            return text;
        }
        assert!(Instant::now() < deadline, "cdc {}: {text}", args.join(" "));
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// PostgreSQL's first server of `AKIT_SYNC_POSTGRES`.
fn pg_addr() -> String {
    let list = env("AKIT_SYNC_POSTGRES").unwrap();
    let first = list.split(',').next().unwrap();
    first.split_once('=').map_or(first, |(_, a)| a).to_owned()
}

fn pg_connect() -> akit_sync_postgres::wire::Conn {
    use akit_sync_postgres::wire::{Config, Conn, TlsOptions};
    let mut roots = akio::tls::RootCerts::empty();
    roots
        .add_pem(&std::fs::read(env("AKIT_SYNC_POSTGRES_CA").unwrap()).unwrap())
        .unwrap();
    let cfg = Config {
        address: pg_addr(),
        user: "akit".into(),
        password: env("AKIT_SYNC_POSTGRES_PASSWORD").unwrap_or_default(),
        database: "akit".into(),
        tls: TlsOptions {
            roots: Some(roots),
            ..TlsOptions::default()
        },
        params: vec![("TimeZone".into(), "UTC".into())],
        timeout: Duration::from_secs(120),
        ..Config::default()
    };
    Conn::connect(&net(), &Ctx::new(), cfg).unwrap()
}

fn pg_exec(c: &mut akit_sync_postgres::wire::Conn, sql: &str) {
    c.simple_query(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// The PostgreSQL table's checksum (fit's `cdcPGSum`).
fn pg_sum(c: &mut akit_sync_postgres::wire::Conn, schema: &str) -> String {
    let sql = format!(
        "SELECT count(*)::text || ':' || coalesce(md5(string_agg(concat_ws('|', id, coalesce(v,'~'), coalesce(n::text,'~'),
        coalesce(to_char(at,'YYYY-MM-DD HH24:MI:SS.US'),'~'), coalesce(to_char(d,'YYYY-MM-DD'),'~'), coalesce(j::text,'~'),
        coalesce(upper(encode(b,'hex')),'~'), coalesce(e,'~'), coalesce(f::text,'~')), ',' ORDER BY id)), '') FROM {schema}.t"
    );
    let res = c
        .simple_query(&sql)
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
    res.into_iter()
        .next()
        .and_then(|r| r.rows.into_iter().next())
        .and_then(|r| r.into_iter().next())
        .flatten()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// fit's `TestTiDBThroughTiCDCToPostgres`.
#[test]
fn tidb_through_ticdc_to_postgres() {
    let names = [
        "AKIT_SYNC_TICDC_TIDB",
        "AKIT_SYNC_TICDC_CONTAINER",
        "AKIT_SYNC_TICDC_KAFKA",
        "AKIT_SYNC_KAFKA_BROKERS",
        "AKIT_SYNC_POSTGRES",
        "AKIT_SYNC_POSTGRES_CA",
    ];
    if let Some(missing) = names.iter().find(|n| env(n).is_none()) {
        assert!(
            env("AKIT_SYNC_INTEROP").as_deref() != Some("required"),
            "{missing} is not set"
        );
        eprintln!("skipped: {missing} is not set (tests/sync/tidb.sh says how to set them)");
        return;
    }
    let addr = env("AKIT_SYNC_TICDC_TIDB").unwrap();
    let container = env("AKIT_SYNC_TICDC_CONTAINER").unwrap();
    let cdc_kafka = env("AKIT_SYNC_TICDC_KAFKA").unwrap();
    let brokers: Vec<String> = env("AKIT_SYNC_KAFKA_BROKERS")
        .unwrap()
        .split(',')
        .map(str::to_owned)
        .collect();
    let kc = Client::new(
        KafkaConfig {
            brokers: brokers.clone(),
            ..KafkaConfig::default()
        },
        net(),
    )
    .unwrap();
    for proto in ["canal-json", "simple"] {
        let seed = (now_nanos() as u64) | 1;
        eprintln!("{proto}: seed {seed}");
        let mut rnd = Rnd(seed);
        let name = format!("akit_cdc_{}", proto.replace('-', "_"));
        let mut setup = vec![
            "SET time_zone = '+00:00'".to_owned(),
            "SET SESSION group_concat_max_len = 1073741824".to_owned(),
        ];
        let mut c = TidbConn::new(&addr, &setup);
        for q in [
            format!("DROP DATABASE IF EXISTS {name}"),
            format!("CREATE DATABASE IF NOT EXISTS {name} CHARACTER SET utf8mb4"),
            format!("CREATE TABLE IF NOT EXISTS {name}.t {COLUMNS}"),
        ] {
            c.exec(&q, &[]);
        }
        setup.push(format!("USE {name}"));
        c.close();
        c.setup.clone_from(&setup);
        let ins = "REPLACE INTO t VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)";
        for i in 0..300 {
            c.exec(ins, &cdc_row(i, 0));
        }

        // The topic, and the changefeed, started before the snapshot is taken and running
        // before the load.
        let topic = format!("akit-cdc-{}-{}", proto, now_nanos());
        kc.create_topics(
            &Ctx::new(),
            Duration::from_secs(30),
            &[TopicSpec {
                name: topic.clone(),
                partitions: 3,
                replication_factor: 3,
                configs: BTreeMap::new(),
            }],
        )
        .unwrap();
        let mut uri = format!(
            "kafka://{}/{topic}?protocol={proto}&partition-num=3&replication-factor=3&max-message-bytes=1048576",
            cdc_kafka.split(',').next().unwrap()
        );
        if proto == "canal-json" {
            uri.push_str("&enable-tidb-extension=true");
        }
        let id = topic.replace('_', "-");
        cdc_cli(
            &container,
            |out| out.contains("already exists"),
            &[
                "create",
                &format!("--changefeed-id={id}"),
                &format!("--sink-uri={uri}"),
            ],
        );
        struct Remove(String, String);
        impl Drop for Remove {
            fn drop(&mut self) {
                let _ = Command::new("docker")
                    .args(["exec", &self.0, "/cdc", "cli", "changefeed", "remove"])
                    .arg(format!("--changefeed-id={}", self.1))
                    .arg("--server=http://127.0.0.1:8300")
                    .output();
            }
        }
        let _remove = Remove(container.clone(), id.clone());
        let deadline = Instant::now() + RETRY_FOR;
        loop {
            let out = cdc_cli(
                &container,
                |_| false,
                &["query", "-s", &format!("--changefeed-id={id}")],
            );
            if out.contains(r#""state": "normal""#) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the changefeed is not normal: {out}"
            );
            std::thread::sleep(Duration::from_secs(1));
        }

        let mut p = pg_connect();
        pg_exec(&mut p, &format!("DROP SCHEMA IF EXISTS {name} CASCADE"));
        pg_exec(&mut p, &format!("CREATE SCHEMA {name}"));
        pg_exec(&mut p, &format!("CREATE TABLE {name}.t {PG_COLUMNS}"));

        let dir = std::env::temp_dir().join(format!("akit-tidb-{}", now_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = akit_config::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{{"name": "p", "on_error": "stop", "checkpoint_interval": "1ms",
                "queue": {{"max_records": {q}}},
                "source": {{"module": "tidb", "params": {{"address": "{addr}", "tables": ["{name}.t"], "protocol": "{proto}",
                    "page_rows": {pr}, "kafka": {{"brokers": {b:?}, "topics": ["{topic}"], "max_wait": "100ms"}}}}}},
                "sinks": [{{"name": "pg", "batch": {{"max_records": {mr}, "max_wait": "5ms"}},
                    "sink": {{"module": "postgres", "params": {{"address": "{pg}", "user": "akit",
                        "password_env": "AKIT_SYNC_POSTGRES_PASSWORD", "database": "akit", "ca_file": {ca:?}}}}}}}]}}]}}}}"#,
                dir = dir.display().to_string(),
                q = 20 + rnd.n(300),
                pr = 1 + rnd.n(120),
                b = brokers,
                mr = 1 + rnd.n(80),
                pg = pg_addr(),
                ca = env("AKIT_SYNC_POSTGRES_CA").unwrap(),
            ),
            None,
        )
        .unwrap()
        .sync
        .unwrap();
        let registry = akit_sync_postgres::register(akit_sync_tidb::register(Registry::standard()));

        // The load, while the pipeline runs and is killed.
        let stop = Arc::new(AtomicBool::new(false));
        let (done_tx, done_rx) = mpsc::channel();
        let load = {
            let (addr, setup, stop) = (addr.clone(), setup.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut lc = TidbConn::new(&addr, &setup);
                let mut lr = Rnd(seed ^ 6);
                let mut next = 300i64;
                for n in 0..600i64 {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    match lr.n(10) {
                        k if k < 3 => {
                            lc.exec(ins, &cdc_row(next, 0));
                            next += 1;
                        }
                        k if k < 7 => {
                            let i = lr.n(next as u64) as i64;
                            let mut r = cdc_row(i, n + 1);
                            r.remove(0);
                            r.push(P::Int(i));
                            lc.exec(
                                "UPDATE t SET v = ?, n = ?, at = ?, d = ?, j = ?, b = ?, e = ?, f = ? WHERE id = ?",
                                &r,
                            );
                        }
                        k if k < 9 => {
                            let i = lr.n(next as u64) as i64;
                            lc.exec("DELETE FROM t WHERE id = ?", &[P::Int(i)]);
                        }
                        _ => {
                            // A key changed, in a transaction with an insert; run again whole, it
                            // changes nothing more.
                            let (i, moved) = (lr.n(next as u64) as i64, next + 100_000);
                            lc.tx(&[
                                (
                                    "UPDATE t SET id = ? WHERE id = ?",
                                    vec![P::Int(moved), P::Int(i)],
                                ),
                                (ins, cdc_row(next, 1)),
                            ]);
                            next += 1;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(lr.n(20)));
                }
                let _ = done_tx.send(());
            })
        };

        let mut kills = 0;
        for _ in 0..4 {
            let at = Point::ALL[rnd.n(Point::ALL.len() as u64) as usize];
            let nth = if matches!(at, Point::CheckpointWritten | Point::CheckpointSaved) {
                1 + rnd.n(5) as u32
            } else {
                1 + rnd.n(120) as u32
            };
            let seen = Arc::new(AtomicU32::new(0));
            let rt = Runtime::new(Options {
                registry: registry.clone(),
                crash: Some(Arc::new(move |_: &str, p: Point| {
                    p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
                })),
                log: Some(Arc::new(|_, _| {})),
                ..Options::default()
            });
            rt.apply(Some(&cfg)).unwrap();
            let ended = rt.wait(Duration::from_secs(30), |st| {
                st.iter().all(|s| matches!(s.state, "killed" | "stopped"))
            });
            let st = rt.pipeline("p").unwrap();
            assert_ne!(st.state, "stopped", "the pipeline stopped: {:?}", st.error);
            if ended {
                kills += 1;
            } else {
                eprintln!("not killed at {} #{nth}", at.name());
            }
            rt.close(Duration::from_secs(30));
        }
        let rt = Runtime::new(Options {
            registry: registry.clone(),
            log: Some(Arc::new(|_, _| {})),
            ..Options::default()
        });
        rt.apply(Some(&cfg)).unwrap();
        // A hang guard on the load.
        if done_rx.recv_timeout(Duration::from_secs(15 * 60)).is_err() {
            stop.store(true, Ordering::SeqCst);
            panic!("the load did not end");
        }
        load.join().unwrap();
        let want = c.sum();
        let deadline = Instant::now() + Duration::from_secs(240);
        let mut got = pg_sum(&mut p, &name);
        while got != want {
            assert!(
                Instant::now() < deadline,
                "PostgreSQL's table is {got}, TiDB's {want}: {:?}",
                rt.pipeline("p")
            );
            std::thread::sleep(Duration::from_millis(200));
            got = pg_sum(&mut p, &name);
        }
        rt.close(Duration::from_secs(30));
        eprintln!("{proto}: equal ({want}) across {kills} kills");
        pg_exec(&mut p, &format!("DROP SCHEMA IF EXISTS {name} CASCADE"));
        c.exec(&format!("DROP DATABASE IF EXISTS {name}"), &[]);
        let _ = kc.delete_topics(&Ctx::new(), Duration::from_secs(30), &[topic.as_str()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
