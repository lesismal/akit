//! The source `mysql` against MySQL 5.7, 8.0 and 8.4 and MariaDB 10.11 and 11 (I181; fit's
//! `test/sync/mysql_source_test.go`, the source's parts): inserts, updates, a key changed and
//! deletes across two tables, a DDL mid-stream and rows after it, a restart from a checkpoint,
//! the binlogs purged for real under a checkpoint (an error asking for a new snapshot), and the
//! connection test. `tests/sync/mysql.sh` starts the servers and runs it, with `interop.rs`,
//! with:
//!
//! - `AKIT_SYNC_MYSQL`: the servers, `mysql57=127.0.0.1:29210,mysql80=...`;
//! - `AKIT_SYNC_MYSQL_PASSWORD`: root's password, which the source reads as its
//!   `password_env`;
//! - `AKIT_SYNC_MYSQL_CA`: the CA every server's certificate chains to.
//!
//! Without them each test says why and passes, unless `AKIT_SYNC_INTEROP=required`. Every wait
//! is bounded.
//!
//! Left for later iterations, as fit has them: the pipeline MySQL to MySQL killed at random
//! points and across a server restart (`TestMySQLSourceAcrossKills`) needs the sink (I183); the
//! snapshot and the job (`TestMySQLSourceSnapshot`, `TestMySQLSourceJob`) are I182's. MySQL 5.7
//! is read without TLS: its image offers only RSA and DHE key exchanges, which akio-tls has not
//! (fit's `tls_rsa`, refused here).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    missing_docs
)]

use std::collections::BTreeSet;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use akio::tls::{ClientConfig, RootCerts};
use akit_sync::{Ctx, Op, Record, Registry, Run, Source, Stopped, append_plain};
use akit_sync_mysql::MysqlSource;
use akit_sync_mysql::wire::{Config, Conn, Value};
use akit_sync_net::Net;

/// One server of `AKIT_SYNC_MYSQL`.
#[derive(Clone)]
struct Server {
    name: String,
    addr: String,
    password: String,
    roots: RootCerts,
}

fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

/// The servers, or `None` (the test skipping) when none are given.
fn servers(test: &str) -> Option<Vec<Server>> {
    let list = std::env::var("AKIT_SYNC_MYSQL").unwrap_or_default();
    if list.is_empty() {
        assert!(
            std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
            "AKIT_SYNC_MYSQL is not set"
        );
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
    Some(
        list.split(',')
            .map(|kv| {
                let (name, addr) = kv
                    .split_once('=')
                    .unwrap_or_else(|| panic!("AKIT_SYNC_MYSQL: {kv:?} is not name=host:port"));
                Server {
                    name: name.to_owned(),
                    addr: addr.to_owned(),
                    password: password.clone(),
                    roots: roots.clone(),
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
                    .name(format!("{test}-{}", srv.name))
                    .spawn_scoped(s, move || f(srv))
                    .unwrap()
            })
            .collect();
        let mut failed = Vec::new();
        for (h, srv) in hs.into_iter().zip(&list) {
            if h.join().is_err() {
                failed.push(srv.name.clone());
            }
        }
        assert!(failed.is_empty(), "{test} failed against {failed:?}");
    });
}

impl Server {
    /// MySQL 5.7, whose TLS akio-tls cannot speak.
    fn no_tls(&self) -> bool {
        self.name == "mysql57"
    }

    /// Root, over TLS but on 5.7.
    fn root(&self) -> Conn {
        let cfg = Config {
            address: self.addr.clone(),
            user: "root".to_owned(),
            password: self.password.clone(),
            timeout: Duration::from_secs(120),
            tls: (!self.no_tls()).then(|| {
                ClientConfig::builder()
                    .roots(self.roots.clone())
                    .build()
                    .unwrap()
            }),
            ..Config::default()
        };
        Conn::dial(&net(), cfg, &Ctx::new())
            .unwrap_or_else(|e| panic!("{}: dial as root: {e}", self.name))
    }

    /// The source's params, as a config holds them, with `extra`'s members.
    fn source(&self, extra: &str) -> MysqlSource {
        // Unique enough among the servers' replicas: a second replica with the same ID would cut
        // the first one off.
        let id = 1000
            + (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos()
                % 1_000_000)
            + std::process::id() % 1000;
        let tls = if self.no_tls() {
            String::new()
        } else {
            let ca = std::env::var("AKIT_SYNC_MYSQL_CA").unwrap();
            format!(r#", "tls": true, "ca_file": "{ca}""#)
        };
        let doc = format!(
            r#"{{"sync": {{"state_dir": "/tmp/akit-sync-mysql-interop", "pipelines": [{{"name": "p",
			"source": {{"module": "mysql", "params": {{"address": "{}", "username": "root",
			  "password_env": "AKIT_SYNC_MYSQL_PASSWORD", "server_id": {id}, "heartbeat": "1s",
			  "snapshot": "never"{tls}{extra}}}}},
			"sinks": [{{"name": "m", "sink": {{"module": "memory"}}}}]}}]}}}}"#,
            self.addr
        );
        let c = akit_config::from_json(&doc, None).unwrap_or_else(|e| panic!("{e}"));
        let akit_config::sync::Source::Mysql(p) = &c.sync.unwrap().pipelines[0].source else {
            panic!("not the mysql source")
        };
        let reg = Registry::standard().engine(Arc::clone(net().engine()));
        MysqlSource::new(&reg, p).unwrap_or_else(|e| panic!("{}: {e}", self.name))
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

/// The first column of `sql`'s rows, as text.
fn column(c: &mut Conn, sql: &str) -> Vec<String> {
    let mut rows = c.query(sql, &[]).unwrap_or_else(|e| panic!("{sql}: {e}"));
    let mut out = Vec::new();
    while rows.next_row().unwrap() {
        out.push(match rows.value(0) {
            Some(Value::Bytes(b)) => String::from_utf8_lossy(b).into_owned(),
            Some(Value::Int(n)) => n.to_string(),
            Some(Value::Uint(n)) => n.to_string(),
            v => format!("{v:?}"),
        });
    }
    rows.close().unwrap();
    out
}

/// The IDs of the server's binlog dump threads, one per replica reading.
fn dump_threads(c: &mut Conn) -> BTreeSet<String> {
    column(
        c,
        "SELECT ID FROM information_schema.PROCESSLIST WHERE COMMAND LIKE 'Binlog Dump%'",
    )
    .into_iter()
    .collect()
}

/// Waits until a dump thread not among `before` runs: a source has read its start and asked for
/// the binlog.
fn wait_replica(c: &mut Conn, before: &BTreeSet<String>) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if dump_threads(c).iter().any(|id| !before.contains(id)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("no replica reads the binlog");
}

/// Purges the server's binlogs up to a new one, until `file` is gone: MariaDB keeps a file crash
/// recovery may still need.
fn purge_binlogs(c: &mut Conn, file: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        exec(c, "FLUSH BINARY LOGS");
        let names = column(c, "SHOW BINARY LOGS");
        if !names.iter().any(|n| n == file) {
            return;
        }
        assert!(Instant::now() < deadline, "{file} is not purged: {names:?}");
        let last = names.last().unwrap();
        exec(c, &format!("PURGE BINARY LOGS TO '{last}'"));
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The source run on a thread of its own, its records on a channel.
struct Running {
    recs: Receiver<Record>,
    done: Receiver<Result<(), String>>,
    ctx: Ctx,
    thread: Option<JoinHandle<()>>,
}

fn run_source(s: Arc<MysqlSource>, from: Option<String>) -> Running {
    let ctx = Ctx::new();
    let (rtx, recs) = mpsc::channel();
    let (dtx, done) = mpsc::channel();
    let c2 = ctx.clone();
    let thread = std::thread::spawn(move || {
        let emit = move |r: Record| rtx.send(r).map_err(|_| Stopped);
        let r = s.run(&c2, &Run::new(from, false, "p", &emit));
        let _ = dtx.send(r);
    });
    Running {
        recs,
        done,
        ctx,
        thread: Some(thread),
    }
}

impl Running {
    fn take(&self, n: usize) -> Vec<Record> {
        (0..n)
            .map(|i| {
                self.recs
                    .recv_timeout(Duration::from_secs(60))
                    .unwrap_or_else(|_| {
                        panic!("{i} of {n} records; the source: {:?}", self.done.try_recv())
                    })
            })
            .collect()
    }

    fn stop(mut self) -> Result<(), String> {
        self.ctx.cancel();
        let r = self
            .done
            .recv_timeout(Duration::from_secs(120))
            .expect("the source did not stop");
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
        r
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.ctx.cancel();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn plain(v: &akit_sync::Value) -> String {
    let mut b = String::new();
    append_plain(&mut b, v).unwrap();
    b
}

/// A record as `op namespace key row`, the row after, or before for a delete.
fn rec_line(r: &Record) -> String {
    if r.op == Some(Op::Ddl) {
        let s = r.after.get("statement").map_or("", |v| v.text());
        return format!("ddl {} {s}", r.namespace);
    }
    let row = if r.op == Some(Op::Delete) {
        &r.before
    } else {
        &r.after
    };
    format!(
        "{} {} {} {}",
        r.op.map_or("", Op::name),
        r.namespace,
        plain(&r.key),
        plain(row)
    )
}

/// fit's `TestMySQLSourceStream`: each server followed, inserts, updates, a key changed and
/// deletes across two tables, a DDL mid-stream, a restart from a checkpoint, and a checkpoint
/// whose binlogs are purged.
#[test]
fn mysql_source_stream() {
    each("mysql_source_stream", |s| {
        let mut c = s.root();
        database(&mut c, "akit_src1");
        exec(
            &mut c,
            "CREATE TABLE a (id INT PRIMARY KEY, v VARCHAR(20), u INT UNSIGNED, e ENUM('x','y'), d DECIMAL(6,2), bin VARBINARY(4))",
        );
        exec(
            &mut c,
            "CREATE TABLE b (k1 INT, k2 VARCHAR(10), w INT, PRIMARY KEY (k1, k2))",
        );
        let src = Arc::new(s.source(r#", "tables": ["akit_src1.*"]"#));
        let before = dump_threads(&mut c);
        let run = run_source(Arc::clone(&src), None);
        wait_replica(&mut c, &before);

        let mut step = |n: usize, want: &[&str], stmts: &[&str]| -> Vec<Record> {
            for q in stmts {
                exec(&mut c, q);
            }
            let recs = run.take(n);
            for (i, r) in recs.iter().enumerate() {
                assert_eq!(rec_line(r), want[i], "{}: record {i}", s.name);
            }
            recs
        };
        let row = r#""u":4294967295,"e":"y","d":1.50,"bin":"AP8=""#;
        let tx1 = step(
            2,
            &[
                &format!(r#"insert akit_src1.a {{"id":1}} {{"id":1,"v":"a",{row}}}"#),
                r#"insert akit_src1.b {"k1":1,"k2":"k"} {"k1":1,"k2":"k","w":7}"#,
            ],
            &[
                "BEGIN",
                "INSERT INTO a VALUES (1, 'a', 4294967295, 'y', 1.50, 0x00ff)",
                "INSERT INTO b VALUES (1, 'k', 7)",
                "COMMIT",
            ],
        );
        assert!(
            tx1[0].tx.first
                && !tx1[0].tx.last
                && tx1[1].tx.last
                && tx1[0].tx.id == tx1[1].tx.id
                && tx1[1].position.is_some()
                && tx1[0].position.is_none(),
            "{}: the transaction: {:?} {:?}",
            s.name,
            tx1[0].tx,
            tx1[1].tx
        );
        step(
            1,
            &[&format!(
                r#"update akit_src1.a {{"id":1}} {{"id":1,"v":"A",{row}}}"#
            )],
            &["UPDATE a SET v = 'A' WHERE id = 1"],
        );
        let tx3 = step(
            2,
            &[
                &format!(r#"delete akit_src1.a {{"id":1}} {{"id":1,"v":"A",{row}}}"#),
                &format!(r#"insert akit_src1.a {{"id":2}} {{"id":2,"v":"A",{row}}}"#),
            ],
            &["UPDATE a SET id = 2 WHERE id = 1"],
        );
        step(
            1,
            &["ddl akit_src1.a ALTER TABLE a ADD COLUMN w INT"],
            &["ALTER TABLE a ADD COLUMN w INT"],
        );
        step(
            1,
            &[
                r#"insert akit_src1.a {"id":3} {"id":3,"v":"c","u":0,"e":"x","d":0.00,"bin":null,"w":9}"#,
            ],
            &["INSERT INTO a VALUES (3, 'c', 0, 'x', 0, NULL, 9)"],
        );
        step(
            1,
            &[r#"delete akit_src1.b {"k1":1,"k2":"k"} {"k1":1,"k2":"k","w":7}"#],
            &["DELETE FROM b WHERE k1 = 1"],
        );
        assert_eq!(run.stop().unwrap_err(), Stopped.to_string());

        // Again from the key change's checkpoint: the DDL comes next.
        let again = run_source(Arc::clone(&src), tx3[1].position.clone());
        let r = &again.take(1)[0];
        assert_eq!(
            r.op,
            Some(Op::Ddl),
            "{}: after the checkpoint: {}",
            s.name,
            rec_line(r)
        );
        let _ = again.stop();

        // The binlogs from the first transaction purged: a new snapshot is needed.
        let pos = tx1[1].position.clone().unwrap();
        let file = pos
            .split(r#""file":""#)
            .nth(1)
            .and_then(|r| r.split('"').next())
            .unwrap()
            .to_owned();
        purge_binlogs(&mut c, &file);
        let purged = run_source(src, Some(pos));
        match purged.done.recv_timeout(Duration::from_secs(120)) {
            Ok(Err(e)) => assert!(e.contains("new snapshot"), "{}: {e}", s.name),
            other => panic!("{}: no error from a purged binlog: {other:?}", s.name),
        }
        assert!(
            purged.recs.try_recv().is_err(),
            "{}: a record from a purged binlog",
            s.name
        );
    });
}

/// fit's `TestMySQLSourceTest`: the source's connection test.
#[test]
fn mysql_source_test() {
    each("mysql_source_test", |s| {
        s.source("")
            .test(&Ctx::new())
            .unwrap_or_else(|e| panic!("{}: {e}", s.name));
    });
}
