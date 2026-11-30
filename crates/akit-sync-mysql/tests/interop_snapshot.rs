//! The source `mysql`'s snapshot and its hand-over to the binlog against MySQL 5.7, 8.0 and 8.4
//! and MariaDB 10.11 and 11 (I182; fit's `test/sync/mysql_source_test.go`, its I175 parts and
//! `TestMySQLSourceAcrossKills`): a table of 3,000 rows written to by a mixed load while its
//! snapshot is read 50 rows a page, the pipeline killed at random points (inside the snapshot
//! too) and started again; a job of 2,000 rows in chunks of 300 read four at a time, killed and
//! finished on its restart, resuming at its next chunk; and a stream copied across kills. Each
//! ends with the copy equal to the table, row by row as the server writes it (fit compares a
//! server-side checksum of the same text).
//!
//! fit copies into a table through its sink `mysql`, which akit has not yet (I183): here the
//! pipelines write to a `memory` sink, and the records it took, applied in order (an insert or
//! an update keeps the row, a delete drops it), are the copy. `tests/sync/mysql.sh` starts the
//! servers and runs it with `AKIT_SYNC_MYSQL`, `AKIT_SYNC_MYSQL_PASSWORD` and
//! `AKIT_SYNC_MYSQL_CA` (see `interop_source.rs`); without them each test says why and passes,
//! unless `AKIT_SYNC_INTEROP=required`. Every wait is bounded. fit's server restart under the
//! pipeline (`FIT_SYNC_MYSQL_PREFIX`) is left out.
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

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akio::tls::{ClientConfig, RootCerts};
use akit_observe::Zone;
use akit_sync::testconn::{MemStore, memory_store};
use akit_sync::{Ctx, Op, Options, Point, Registry, Runtime, Value, run_pipeline};
use akit_sync_mysql::wire::{Config, Conn, DateTime, Param, Value as WValue};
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

/// A replica's server ID of its own: two replicas with one ID cut each other off.
fn server_id() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let base = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
        % 1_000_000;
    20_000 + base + (std::process::id() % 1000) * 1000 + NEXT.fetch_add(1, Ordering::SeqCst)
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

    /// The source's params, with `extra`'s members.
    fn params(&self, extra: &str) -> String {
        let tls = if self.no_tls() {
            String::new()
        } else {
            let ca = std::env::var("AKIT_SYNC_MYSQL_CA").unwrap();
            format!(r#", "tls": true, "ca_file": "{ca}""#)
        };
        format!(
            r#"{{"address": "{}", "username": "root", "password_env": "AKIT_SYNC_MYSQL_PASSWORD",
			  "server_id": {}, "heartbeat": "1s"{tls}{extra}}}"#,
            self.addr,
            server_id()
        )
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
            Some(WValue::Bytes(b)) => String::from_utf8_lossy(b).into_owned(),
            Some(WValue::Int(n)) => n.to_string(),
            Some(WValue::Uint(n)) => n.to_string(),
            v => format!("{v:?}"),
        });
    }
    rows.close().unwrap();
    out
}

/// fit's load table (`loadColumns`).
const LOAD_COLUMNS: &str = "(id BIGINT NOT NULL, v VARCHAR(64) NOT NULL, n DECIMAL(10,2), at DATETIME(6), j JSON, b VARBINARY(16), PRIMARY KEY (id))";

/// A table's rows as the server writes them, in key order (fit's `loadChecksum`, before the
/// sum of their CRC32s).
fn table_rows(c: &mut Conn, table: &str) -> Vec<String> {
    column(
        c,
        &format!(
            "SELECT CONCAT_WS('|', id, v, COALESCE(n, '-'), COALESCE(at, '-'), COALESCE(CAST(j AS CHAR), '-'), \
             COALESCE(HEX(b), '-')) FROM {table} ORDER BY id"
        ),
    )
}

/// A value of a record's row as the server writes the column's in `table_rows`.
fn text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "-".to_owned(),
        Some(Value::Int(n)) => n.to_string(),
        Some(Value::Uint(n)) => n.to_string(),
        Some(Value::Bytes(b)) => b.iter().fold(String::new(), |mut s, x| {
            let _ = write!(s, "{x:02X}");
            s
        }),
        Some(Value::Time(t)) => {
            let d = DateTime::from_unix(t.secs, t.nanos / 1000, &Zone::utc());
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:06}",
                d.year, d.month, d.day, d.hour, d.minute, d.second, d.microsecond
            )
        }
        Some(v) => v.text().to_owned(),
    }
}

/// The copy: the memory sink's records applied in order, each row as `table_rows` writes it.
fn copy_rows(mem: &MemStore) -> Vec<String> {
    let mut rows: BTreeMap<i64, String> = BTreeMap::new();
    for r in mem.records() {
        let Some(id) = r.key.get("id").map(Value::as_int) else {
            continue;
        };
        match r.op {
            Some(Op::Delete) => {
                rows.remove(&id);
            }
            Some(Op::Insert | Op::Update) => {
                let line = ["id", "v", "n", "at", "j", "b"]
                    .iter()
                    .map(|c| text(r.after.get(c)))
                    .collect::<Vec<_>>()
                    .join("|");
                rows.insert(id, line);
            }
            _ => {}
        }
    }
    rows.into_values().collect()
}

/// Waits, `guard` at most, until the copy equals the table.
fn equal(c: &mut Conn, table: &str, mem: &MemStore, guard: Duration) -> Result<(), String> {
    let deadline = Instant::now() + guard;
    loop {
        let (want, got) = (table_rows(c, table), copy_rows(mem));
        if want == got {
            return Ok(());
        }
        if Instant::now() > deadline {
            let diff: Vec<String> = want
                .iter()
                .zip(&got)
                .filter(|(a, b)| a != b)
                .take(3)
                .map(|(a, b)| format!("{a} != {b}"))
                .collect();
            return Err(format!(
                "{} rows, {} in the copy; first differences: {diff:?}",
                want.len(),
                got.len()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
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

/// fit's `mysqlWriter`: a mixed load in transactions of one to six inserts, updates, key changes
/// and deletes over `space` keys.
struct Writer {
    table: String,
    rnd: Rnd,
    rows: BTreeSet<i64>,
    n: usize,
    space: i64,
}

impl Writer {
    fn new(table: &str, seed: u64, space: i64) -> Writer {
        Writer {
            table: table.to_owned(),
            rnd: Rnd(seed),
            rows: BTreeSet::new(),
            n: 0,
            space,
        }
    }

    fn write(&mut self, c: &mut Conn, txs: usize) {
        // 2026-11-09T00:00:00Z.
        const BASE: i64 = 1_794_182_400;
        for _ in 0..txs {
            self.n += 1;
            exec(c, "BEGIN");
            for k in 0..1 + self.rnd.n(6) {
                let id = self.rnd.n(self.space as usize) as i64;
                let v = format!("t{}-{k}", self.n);
                let n = format!("{}.{:02}", self.rnd.n(10000), self.rnd.n(100));
                let us = (self.rnd.0 % 1_000_000_000_000) as i64;
                let at = DateTime::from_unix(
                    BASE + us / 1_000_000,
                    (us % 1_000_000) as u32,
                    &Zone::utc(),
                );
                let j = format!(r#"{{"t": {}, "k": [{k}]}}"#, self.n);
                let b = [self.n as u8, k as u8, 0, 0xff];
                let b = if self.rnd.n(3) > 0 {
                    Param::Bytes(&b)
                } else {
                    Param::Null
                };
                let t = &self.table;
                let r = self.rnd.n(10);
                let (q, args): (String, Vec<Param<'_>>) = if !self.rows.contains(&id) {
                    self.rows.insert(id);
                    (
                        format!("INSERT INTO {t} (id, v, n, at, j, b) VALUES (?, ?, ?, ?, ?, ?)"),
                        vec![
                            Param::Int(id),
                            Param::Str(&v),
                            Param::Str(&n),
                            Param::DateTime(at),
                            Param::Bytes(j.as_bytes()),
                            b,
                        ],
                    )
                } else if r < 2 {
                    self.rows.remove(&id);
                    (
                        format!("DELETE FROM {t} WHERE id = ?"),
                        vec![Param::Int(id)],
                    )
                } else if r < 3 {
                    let mut to = id;
                    while self.rows.contains(&to) {
                        to = self.space + self.rnd.n(1000) as i64;
                    }
                    self.rows.remove(&id);
                    self.rows.insert(to);
                    (
                        format!("UPDATE {t} SET id = ?, v = ? WHERE id = ?"),
                        vec![Param::Int(to), Param::Str(&v), Param::Int(id)],
                    )
                } else {
                    (
                        format!("UPDATE {t} SET v = ?, n = ?, at = ?, j = ?, b = ? WHERE id = ?"),
                        vec![
                            Param::Str(&v),
                            Param::Str(&n),
                            Param::DateTime(at),
                            Param::Bytes(j.as_bytes()),
                            b,
                            Param::Int(id),
                        ],
                    )
                };
                c.exec(&q, &args).unwrap_or_else(|e| panic!("{q}: {e}"));
            }
            exec(c, "COMMIT");
        }
    }
}

/// fit's `mysqlFill`: `n` rows of the load's columns, ids 0 to n-1.
fn fill(c: &mut Conn, table: &str, n: i64, w: &mut Writer) {
    let at = DateTime {
        year: 2026,
        month: 11,
        day: 9,
        hour: 1,
        minute: 2,
        second: 3,
        microsecond: 456_000,
    };
    let texts: Vec<(String, [u8; 1])> = (0..n)
        .map(|id| (format!("fill-{id}"), [id as u8]))
        .collect();
    let rows: Vec<Vec<Param<'_>>> = texts
        .iter()
        .enumerate()
        .map(|(id, (v, b))| {
            vec![
                Param::Int(id as i64),
                Param::Str(v),
                Param::Str("1.25"),
                Param::DateTime(at),
                Param::Bytes(br#"{"fill": true}"#),
                Param::Bytes(b),
            ]
        })
        .collect();
    for chunk in rows.chunks(500) {
        c.insert_rows_text(
            &format!("INSERT INTO {table} (id, v, n, at, j, b) VALUES"),
            chunk,
            "",
        )
        .unwrap_or_else(|e| panic!("filling {table}: {e}"));
    }
    w.rows.extend(0..n);
}

/// A pipeline from the source to the memory store `store`, as fit's `mysqlCopyConfig`.
fn copy_config(
    s: &Server,
    rnd: &mut Rnd,
    state_dir: &str,
    store: &str,
    src_extra: &str,
    extra: &str,
) -> akit_config::sync::Sync {
    let pipeline = format!(
        r#"{{"name": "p", "on_error": "stop", "checkpoint_interval": "1ms",
		"retry": {{"max_attempts": 1000, "backoff": "50ms", "max_backoff": "1s"}},
		"queue": {{"max_records": {}}},
		"source": {{"module": "mysql", "params": {}}},
		"sinks": [{{"name": "m", "batch": {{"max_records": {}, "max_wait": "1ms"}},
		  "sink": {{"module": "memory", "params": {{"store": {store:?}}}}}}}]{extra}}}"#,
        20 + rnd.n(300),
        s.params(src_extra),
        1 + rnd.n(60)
    );
    let src = format!(r#"{{"sync": {{"state_dir": {state_dir:?}, "pipelines": [{pipeline}]}}}}"#);
    akit_config::from_json(&src, None)
        .unwrap_or_else(|e| panic!("{e}\n{src}"))
        .sync
        .unwrap()
}

fn options(crash: Option<akit_sync::CrashHook>) -> Options {
    Options {
        registry: akit_sync_mysql::register(
            Registry::standard().engine(Arc::clone(net().engine())),
        ),
        crash,
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    }
}

fn state(rt: &Runtime) -> &'static str {
    rt.status().first().map_or("", |s| s.state)
}

/// fit's `crashRuntime`: runs `cfg` until the crash hook kills it at a random point, or for
/// `wait` at most; whether it was killed.
fn crash_runtime(cfg: &akit_config::sync::Sync, rnd: &mut Rnd, wait: Duration) -> bool {
    let at = Point::ALL[rnd.n(Point::ALL.len())];
    let nth = 1 + rnd.n(200) as u32;
    let seen = Arc::new(AtomicU32::new(0));
    let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
        p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
    }))));
    rt.apply(Some(cfg)).unwrap();
    rt.wait(wait, |all| {
        all.iter()
            .any(|s| s.state == "killed" || s.state == "finished")
    });
    let killed = state(&rt) == "killed";
    rt.close(Duration::from_secs(30));
    killed
}

/// A state directory and a memory store of the test's own.
struct Scratch {
    dir: std::path::PathBuf,
    store: String,
    mem: Arc<MemStore>,
}

impl Scratch {
    fn new(test: &str, s: &Server) -> Scratch {
        let tag = format!(
            "{test}-{}-{}-{}",
            s.name,
            std::process::id(),
            seed() % 1_000_000
        );
        let dir = std::env::temp_dir().join(format!("akit-mysql-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        let store = format!("mysql-{tag}");
        let mem = memory_store(&store);
        mem.reset();
        Scratch { dir, store, mem }
    }

    fn dir(&self) -> String {
        self.dir.to_string_lossy().into_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.mem.reset();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// fit's `TestMySQLSourceSnapshot`: a table of 3,000 rows written to while its snapshot is read,
/// a page of 50 rows at a time, the pipeline killed at random points, inside the snapshot too:
/// the copy ends equal to the table.
#[test]
fn mysql_source_snapshot() {
    each("mysql_source_snapshot", |s| {
        let seed = seed();
        eprintln!("{}: seed {seed}", s.name);
        let mut rnd = Rnd(seed);
        let db = format!("akit_snap_{}", s.name);
        let mut c = s.root();
        database(&mut c, &db);
        exec(&mut c, &format!("CREATE TABLE t {LOAD_COLUMNS}"));
        let table = format!("{db}.t");
        let mut w = Writer::new(&table, seed ^ 7, 3000);
        fill(&mut c, &table, 3000, &mut w);
        let sc = Scratch::new("snapshot", s);
        let cfg = copy_config(
            s,
            &mut rnd,
            &sc.dir(),
            &sc.store,
            &format!(r#", "tables": ["{table}"], "batch_size": 50"#),
            "",
        );
        // The load written meanwhile, on a connection of its own.
        let mut wc = s.root();
        let writer = std::thread::spawn(move || {
            w.write(&mut wc, 300);
            w
        });
        let mut kills = 0;
        for _ in 0..6 {
            if crash_runtime(&cfg, &mut rnd, Duration::from_secs(2)) {
                kills += 1;
            }
        }
        let w = writer.join().unwrap();
        let rt = Runtime::new(options(None));
        rt.apply(Some(&cfg)).unwrap();
        let r = equal(&mut c, &table, &sc.mem, Duration::from_secs(180));
        let st = rt.status();
        rt.close(Duration::from_secs(30));
        if let Err(e) = r {
            panic!("{}: the copy differs: {e}; {st:?}", s.name);
        }
        eprintln!(
            "{}: {} rows after {} transactions during the snapshot, equal across {kills} kills",
            s.name,
            w.rows.len(),
            w.n
        );
        exec(&mut c, &format!("DROP DATABASE {db}"));
    });
}

/// fit's `TestMySQLSourceJob`: a table of 2,000 rows copied in a job, chunks of 300 rows read
/// four at a time, killed and finished on its restart, which reads the chunks not done.
#[test]
fn mysql_source_job() {
    each("mysql_source_job", |s| {
        let seed = seed();
        eprintln!("{}: seed {seed}", s.name);
        let mut rnd = Rnd(seed);
        let db = format!("akit_job_{}", s.name);
        let mut c = s.root();
        database(&mut c, &db);
        exec(&mut c, &format!("CREATE TABLE t {LOAD_COLUMNS}"));
        let table = format!("{db}.t");
        fill(&mut c, &table, 2000, &mut Writer::new(&table, seed, 300));
        exec(&mut c, "ANALYZE TABLE t");
        let sc = Scratch::new("job", s);
        let cfg = copy_config(
            s,
            &mut rnd,
            &sc.dir(),
            &sc.store,
            &format!(r#", "tables": ["{table}"], "batch_size": 100, "chunk_rows": 300"#),
            r#", "mode": "once", "job": {"max_parallel": 4}"#,
        );
        let killed = crash_runtime(&cfg, &mut rnd, Duration::from_secs(180));
        // A hang guard.
        let ctx = Ctx::new();
        let guard = ctx.clone();
        let watchdog = std::thread::spawn(move || {
            if !guard.wait(Duration::from_secs(300)) {
                guard.cancel();
            }
        });
        let st = run_pipeline(&cfg, "p", options(None), &ctx);
        ctx.cancel();
        watchdog.join().unwrap();
        let st = st.unwrap_or_else(|e| panic!("{}: {e}", s.name));
        assert!(
            st.state == "finished" && st.job.is_some(),
            "{}: {st:?}",
            s.name
        );
        if let Err(e) = equal(&mut c, &table, &sc.mem, Duration::from_secs(10)) {
            panic!("{}: the copy differs: {e}", s.name);
        }
        let chunks = st.job.as_ref().map_or(0, |j| j.chunks.len());
        assert_eq!(chunks, 7, "{}: 2,000 rows in chunks of 300", s.name);
        eprintln!("{}: 2,000 rows in {chunks} chunks, killed {killed}", s.name);
        exec(&mut c, &format!("DROP DATABASE {db}"));
    });
}

/// fit's `TestMySQLSourceAcrossKills`: a table written to by a mixed load copied while the
/// pipeline is killed at random points and started again from its checkpoint: the copy ends
/// equal to the table.
#[test]
fn mysql_source_across_kills() {
    each("mysql_source_across_kills", |s| {
        let seed = seed();
        eprintln!("{}: seed {seed}", s.name);
        let mut rnd = Rnd(seed);
        let db = format!("akit_kills_{}", s.name);
        let mut c = s.root();
        database(&mut c, &db);
        exec(&mut c, &format!("CREATE TABLE t {LOAD_COLUMNS}"));
        let table = format!("{db}.t");
        let mut w = Writer::new(&table, seed ^ 7, 300);
        let sc = Scratch::new("kills", s);
        let cfg = copy_config(
            s,
            &mut rnd,
            &sc.dir(),
            &sc.store,
            &format!(r#", "tables": ["{table}"]"#),
            "",
        );
        // A first run, until its checkpoint holds a transaction.
        let rt = Runtime::new(options(None));
        rt.apply(Some(&cfg)).unwrap();
        assert!(
            rt.wait(Duration::from_secs(60), |all| all
                .iter()
                .any(|s| s.checkpoint.is_some())),
            "{}: no start saved: {:?}",
            s.name,
            rt.status()
        );
        w.write(&mut c, 1);
        if let Err(e) = equal(&mut c, &table, &sc.mem, Duration::from_secs(60)) {
            panic!("{}: the first transaction is not copied: {e}", s.name);
        }
        rt.close(Duration::from_secs(30));
        let mut kills = 0;
        for _ in 0..8 {
            let at = Point::ALL[rnd.n(Point::ALL.len())];
            let nth = 1 + rnd.n(60) as u32;
            let seen = Arc::new(AtomicU32::new(0));
            let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
                p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
            }))));
            rt.apply(Some(&cfg)).unwrap();
            w.write(&mut c, 40);
            if rt.wait(Duration::from_secs(2), |all| {
                all.iter().any(|s| s.state == "killed")
            }) {
                kills += 1;
            }
            rt.close(Duration::from_secs(30));
        }
        let rt = Runtime::new(options(None));
        rt.apply(Some(&cfg)).unwrap();
        let r = equal(&mut c, &table, &sc.mem, Duration::from_secs(180));
        let st = rt.status();
        rt.close(Duration::from_secs(30));
        if let Err(e) = r {
            panic!("{}: the copy differs: {e}; {st:?}", s.name);
        }
        eprintln!(
            "{}: {} rows of {} transactions, equal across {kills} kills",
            s.name,
            w.rows.len(),
            w.n
        );
        exec(&mut c, &format!("DROP DATABASE {db}"));
    });
}
