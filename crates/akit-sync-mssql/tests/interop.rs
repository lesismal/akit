//! fit's SQL Server interop tests (`test/sync/mssql_test.go`, `mssql_source_test.go`,
//! `mssql_sink_test.go`, `mssql_codepage_test.go` and `mssql_kerberos_test.go`), ported: the client, the source and the
//! sink against real servers, SQL Server 2022 and 2019 (and 2025 for TDS 8's strict
//! encryption), started by `tests/mssql.sh` on the benchmark host.
//!
//! The servers are named by `AKIT_SYNC_MSSQL` (`version=host:port`, comma separated), sa's
//! password by `AKIT_SYNC_MSSQL_PASSWORD`, the CA of their certificate by `AKIT_SYNC_MSSQL_CA`,
//! and those taking strict by `AKIT_SYNC_MSSQL_STRICT`; the Kerberos tests' KDC by
//! `AKIT_SYNC_KRB5_KDC`, its keytabs' directory by `AKIT_SYNC_KRB5_KEYTABS`, and the server
//! holding its SPN's keytab by `AKIT_SYNC_MSSQL_KRB5`. The connectors read the password from
//! the variable `password_env` names, `AKIT_SYNC_MSSQL_PASSWORD` itself: a test cannot set one
//! (`set_var` is unsafe). Without the variables each test passes at once, saying why; with
//! `AKIT_SYNC_INTEROP=required` it fails instead.
//!
//! Each test runs the servers in turn, within a hang guard, on databases of its own
//! (`akit_<test>_<pid>_<version>`, CDC and change tracking on as it needs) dropped at its end.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

#[path = "interop/codepage.rs"]
mod codepage;
#[path = "../../../tests/sync/exactly_once.rs"]
mod exactly_once;
#[path = "interop/kerberos.rs"]
mod kerberos;
#[path = "interop/sink.rs"]
mod sink;
#[path = "interop/source.rs"]
mod source;
#[path = "interop/wire.rs"]
mod wire;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_config::sync::MssqlConn;
use akit_sync::{Ctx, Op, Options, Point, Record, Registry, Runtime, Time};
use akit_sync_mssql::wire::{BulkOptions, Config, Conn, Encrypt, Param, Value};
use akit_sync_net::{Net, TlsFiles};

/// The variable the password is in, which the source's and the sink's `password_env` name.
pub(crate) const PASSWORD_ENV: &str = "AKIT_SYNC_MSSQL_PASSWORD";

/// A server under test: `2022`, its address, sa's password and the CA file of its certificate.
#[derive(Debug, Clone)]
pub(crate) struct Server {
    pub(crate) name: String,
    pub(crate) addr: String,
    pub(crate) password: String,
    pub(crate) ca: String,
}

fn required() -> bool {
    std::env::var("AKIT_SYNC_INTEROP").is_ok_and(|v| v == "required")
}

/// Passes the test, saying why, or fails it when the interop tests are required.
pub(crate) fn skip(test: &str, why: &str) {
    assert!(!required(), "{test}: {why}");
    eprintln!("{test}: skipped: {why}");
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// The tests run one at a time, as fit's do: the servers' CDC jobs and the kills' loads are
/// shared.
static SERIAL: Mutex<()> = Mutex::new(());

/// Holds [`SERIAL`] while the test runs, through its servers.
#[derive(Debug)]
pub(crate) struct Serial(#[allow(dead_code)] MutexGuard<'static, ()>);

/// `version=host:port,...` read as servers, with the password and the CA.
fn parse_servers(var: &str, list: &str, password: &str, ca: &str) -> Vec<Server> {
    list.split(',')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let (name, addr) = s
                .split_once('=')
                .unwrap_or_else(|| panic!("{var}: {s:?} is not version=host:port"));
            Server {
                name: name.to_owned(),
                addr: addr.to_owned(),
                password: password.to_owned(),
                ca: ca.to_owned(),
            }
        })
        .collect()
}

/// The servers of `AKIT_SYNC_MSSQL`, in their order, and the lock the test holds while it
/// runs them; none, and the test is skipped.
pub(crate) fn servers(test: &str) -> (Serial, Vec<Server>) {
    let lock = Serial(SERIAL.lock().unwrap_or_else(PoisonError::into_inner));
    let Some(list) = env("AKIT_SYNC_MSSQL") else {
        skip(
            test,
            "no SQL Server: AKIT_SYNC_MSSQL is not set (crates/akit-sync-mssql/tests/mssql.sh prints it)",
        );
        return (lock, Vec::new());
    };
    let Some(password) = env(PASSWORD_ENV) else {
        skip(
            test,
            "AKIT_SYNC_MSSQL_PASSWORD is not set (sa's password: the tests and the connectors' password_env read it)",
        );
        return (lock, Vec::new());
    };
    let Some(ca) = env("AKIT_SYNC_MSSQL_CA") else {
        skip(
            test,
            "AKIT_SYNC_MSSQL_CA is not set (the CA of the servers' certificate, mssql.sh's)",
        );
        return (lock, Vec::new());
    };
    (
        lock,
        parse_servers("AKIT_SYNC_MSSQL", &list, &password, &ca),
    )
}

/// The servers of `AKIT_SYNC_MSSQL_STRICT`, taking TDS 8's strict encryption: none, and the
/// test is skipped; the password and the CA are `AKIT_SYNC_MSSQL`'s servers'.
pub(crate) fn strict_servers(test: &str) -> (Serial, Vec<Server>) {
    let (lock, all) = servers(test);
    let Some(first) = all.first() else {
        return (lock, all);
    };
    let Some(list) = env("AKIT_SYNC_MSSQL_STRICT") else {
        skip(
            test,
            "no SQL Server taking strict: AKIT_SYNC_MSSQL_STRICT is not set (crates/akit-sync-mssql/tests/mssql.sh prints it)",
        );
        return (lock, Vec::new());
    };
    let s = parse_servers("AKIT_SYNC_MSSQL_STRICT", &list, &first.password, &first.ca);
    (lock, s)
}

/// A context cancelled after `d`: a hang guard, or a call's deadline. It stops every call
/// made with it, or with a child of it.
pub(crate) fn guard(d: Duration) -> Ctx {
    cancel_after(&Ctx::new(), d)
}

/// A child of `parent` cancelled after `d`.
pub(crate) fn cancel_after(parent: &Ctx, d: Duration) -> Ctx {
    let ctx = parent.child();
    let c = ctx.clone();
    std::thread::spawn(move || {
        if !c.wait(d) {
            c.cancel();
        }
    });
    ctx
}

impl Server {
    /// The client's config for `database`, encrypted as `encrypt`, the certificate checked
    /// against the CA for `localhost`.
    pub(crate) fn config(&self, database: &str, encrypt: Encrypt) -> Config {
        Config {
            address: self.addr.clone(),
            user: "sa".to_owned(),
            password: self.password.clone(),
            database: database.to_owned(),
            encrypt,
            server_name: "localhost".to_owned(),
            tls: if encrypt == Encrypt::Off {
                TlsFiles::default()
            } else {
                TlsFiles {
                    ca_file: self.ca.clone(),
                    ..TlsFiles::default()
                }
            },
            timeout: Duration::from_secs(60),
            ..Config::default()
        }
    }

    /// A connection to `database`, failing the test when there is none.
    pub(crate) fn dial(&self, ctx: &Ctx, database: &str, encrypt: Encrypt) -> Conn {
        let cfg = self.config(database, encrypt);
        Conn::dial(&Net::own().unwrap(), &cfg, ctx)
            .unwrap_or_else(|e| panic!("{}: dial {database}: {e}", self.name))
    }

    /// The connectors' params for `database`: sa, the password from [`PASSWORD_ENV`], the CA.
    pub(crate) fn conn(&self, database: &str) -> MssqlConn {
        MssqlConn {
            address: self.addr.clone(),
            username: "sa".to_owned(),
            password_env: PASSWORD_ENV.to_owned(),
            database: database.to_owned(),
            ca_file: self.ca.clone(),
            server_name: "localhost".to_owned(),
            ..MssqlConn::default()
        }
    }

    /// [`conn`](Server::conn) as a pipeline's JSON params (without the closing brace), to add
    /// fields to.
    pub(crate) fn conn_json(&self, database: &str) -> String {
        let c = self.conn(database);
        format!(
            "{{\"address\": {:?}, \"username\": {:?}, \"password_env\": {:?}, \"database\": {:?}, \"ca_file\": {:?}, \"server_name\": {:?}",
            c.address, c.username, c.password_env, c.database, c.ca_file, c.server_name
        )
    }
}

/// Runs `sql` with `args`, failing the test on an error.
pub(crate) fn exec(c: &mut Conn, ctx: &Ctx, sql: &str, args: &[Param]) -> u64 {
    c.exec(ctx, sql, args)
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

/// The rows of `sql`, failing the test on an error.
pub(crate) fn query(c: &mut Conn, ctx: &Ctx, sql: &str, args: &[Param]) -> Vec<Vec<Value>> {
    c.query_all(ctx, sql, args)
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .1
}

/// An argument of `v`.
pub(crate) fn arg(v: Value) -> Param {
    Param::value(v)
}

/// A name quoted as QUOTENAME does.
fn quote(s: &str) -> String {
    format!("[{}]", s.replace(']', "]]"))
}

/// What a test's database has on.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DbOpts {
    /// CDC, its capture job polling every second (the default is five).
    pub(crate) cdc: bool,
    /// Change tracking.
    pub(crate) ct: bool,
    /// The database's collation; the server's when `None`.
    pub(crate) collation: Option<&'static str>,
}

/// A database of the test's own on a server, `akit_<test>_<pid>_<version>`, snapshot
/// isolation allowed, dropped when dropped (CDC turned off first, which removes its jobs).
#[derive(Debug)]
pub(crate) struct Db {
    pub(crate) name: String,
    server: Server,
}

/// Drops the database `name`, if it is there, its sessions rolled back.
fn drop_db(c: &mut Conn, ctx: &Ctx, name: &str) {
    let lit = name.replace('\'', "''");
    let q = quote(name);
    // In the database: CDC off, its capture and cleanup jobs with it.
    let _ = c.exec(
        ctx,
        &format!(
            "IF DB_ID(N'{lit}') IS NOT NULL AND (SELECT is_cdc_enabled FROM sys.databases WHERE name = N'{lit}') = 1 EXEC {q}.sys.sp_cdc_disable_db"
        ),
        &[],
    );
    exec(
        c,
        ctx,
        &format!(
            "IF DB_ID(N'{lit}') IS NOT NULL BEGIN ALTER DATABASE {q} SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE {q}; END"
        ),
        &[],
    );
}

impl Db {
    /// Makes the database of `test` on `server`, as `opts` says, dropping one left over first.
    pub(crate) fn new(server: &Server, test: &str, opts: DbOpts) -> Db {
        let name = format!("akit_{test}_{}_{}", std::process::id(), server.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let mut c = server.dial(&ctx, "master", Encrypt::On);
        drop_db(&mut c, &ctx, &name);
        let q = quote(&name);
        let coll = opts
            .collation
            .map_or(String::new(), |c| format!(" COLLATE {c}"));
        exec(&mut c, &ctx, &format!("CREATE DATABASE {q}{coll}"), &[]);
        let db = Db {
            name: name.clone(),
            server: server.clone(),
        };
        exec(
            &mut c,
            &ctx,
            &format!("ALTER DATABASE {q} SET ALLOW_SNAPSHOT_ISOLATION ON"),
            &[],
        );
        if opts.ct {
            exec(
                &mut c,
                &ctx,
                &format!(
                    "ALTER DATABASE {q} SET CHANGE_TRACKING = ON (CHANGE_RETENTION = 2 DAYS, AUTO_CLEANUP = ON)"
                ),
                &[],
            );
        }
        if opts.cdc {
            exec(
                &mut c,
                &ctx,
                &format!("USE {q}; EXEC sys.sp_cdc_enable_db"),
                &[],
            );
            // The capture job made now, polling every second (fit changes the job made by the
            // first sp_cdc_enable_table, then restarts it); sp_cdc_enable_table keeps it.
            exec(
                &mut c,
                &ctx,
                "EXEC sys.sp_cdc_add_job @job_type = N'capture', @pollinginterval = 1, @start_job = 1",
                &[],
            );
        }
        c.close();
        db
    }

    /// A connection to the database.
    pub(crate) fn dial(&self, ctx: &Ctx, encrypt: Encrypt) -> Conn {
        self.server.dial(ctx, &self.name, encrypt)
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        let ctx = guard(Duration::from_secs(2 * 60));
        let cfg = self.server.config("master", Encrypt::On);
        match Net::own()
            .map_err(|e| e.to_string())
            .and_then(|n| Conn::dial(&n, &cfg, &ctx).map_err(|e| e.to_string()))
        {
            Ok(mut c) => {
                let lit = self.name.replace('\'', "''");
                let q = quote(&self.name);
                let _ = c.exec(
                    &ctx,
                    &format!(
                        "IF (SELECT is_cdc_enabled FROM sys.databases WHERE name = N'{lit}') = 1 EXEC {q}.sys.sp_cdc_disable_db"
                    ),
                    &[],
                );
                let r = c.exec(
                    &ctx,
                    &format!(
                        "IF DB_ID(N'{lit}') IS NOT NULL BEGIN ALTER DATABASE {q} SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE {q}; END"
                    ),
                    &[],
                );
                if let Err(e) = r {
                    eprintln!("dropping the database {}: {e}", self.name);
                }
                c.close();
            }
            Err(e) => eprintln!("dropping the database {}: {e}", self.name),
        }
    }
}

/// CDC on for `dbo.table`.
pub(crate) fn capture(c: &mut Conn, ctx: &Ctx, table: &str) {
    exec(
        c,
        ctx,
        "EXEC sys.sp_cdc_enable_table @source_schema = N'dbo', @source_name = @p1, @role_name = NULL",
        &[arg(Value::String(table.to_owned()))],
    );
}

/// The registry of the pipelines: the standard modules and `mssql`'s.
pub(crate) fn registry() -> Registry {
    akit_sync_mssql::register(Registry::standard())
}

/// A directory of the test's own, removed when dropped.
#[derive(Debug)]
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(name: &str) -> TempDir {
        let d = std::env::temp_dir().join(format!(
            "akit-sync-mssql-interop-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A sync config of the JSON pipeline `p`, its state in `dir`.
pub(crate) fn sync_config(dir: &Path, p: &str) -> akit_config::sync::Sync {
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{p}]}}}}"#,
        dir.to_string_lossy()
    );
    akit_config::from_json(&src, None)
        .unwrap_or_else(|e| panic!("{e:?}\n{src}"))
        .sync
        .unwrap()
}

/// SplitMix64: the tests' random numbers, from a seed they print.
#[derive(Debug)]
pub(crate) struct Rand(u64);

impl Rand {
    pub(crate) fn new(seed: u64) -> Rand {
        Rand(seed)
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n`.
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// A seed of the time.
pub(crate) fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
        ^ u64::from(std::process::id())
}

/// Days from 1970-01-01 to the date (Howard Hinnant's `days_from_civil`).
pub(crate) fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The instant of a UTC date and clock.
pub(crate) fn utc(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64, nanos: u32) -> Time {
    Time::utc(days(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s, nanos)
}

/// The columns of fit's load tables.
pub(crate) const LOAD_COLUMNS: &str = "(id int PRIMARY KEY, v nvarchar(50) NULL, n decimal(10,2) NULL, at datetime2(3) NULL, b varbinary(20) NULL)";

/// A row's values as the comparison writes them (fit's `mssqlRow`).
pub(crate) fn row_text(
    id: i64,
    v: Option<&str>,
    n: Option<&str>,
    at: Option<Time>,
    b: &[u8],
) -> String {
    let mut s = format!("{id}|{}|{}|", v.unwrap_or("<nil>"), n.unwrap_or_default());
    if let Some(t) = at {
        let _ = write!(s, "{}.{:09}", t.secs, t.nanos);
    }
    s.push('|');
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

/// A load table's rows, by key (fit's `mssqlRows`).
pub(crate) fn table_rows(c: &mut Conn, ctx: &Ctx, table: &str) -> BTreeMap<i64, String> {
    let mut out = BTreeMap::new();
    for r in query(
        c,
        ctx,
        &format!("SELECT id, v, n, at, b FROM dbo.{table}"),
        &[],
    ) {
        let Value::Int(id) = r[0] else {
            panic!("id {:?}", r[0])
        };
        let v = match &r[1] {
            Value::String(s) => Some(s.as_str()),
            _ => None,
        };
        let n = match &r[2] {
            Value::Decimal(s) => Some(s.as_str()),
            _ => None,
        };
        let at = match &r[3] {
            Value::DateTime(t) => Some(*t),
            _ => None,
        };
        let b = match &r[4] {
            Value::Bytes(b) => b.as_slice(),
            _ => &[],
        };
        out.insert(id, row_text(id, v, n, at, b));
    }
    out
}

/// A memory store's records of `dbo.table` applied to an empty table, by key (fit's
/// `replay`).
pub(crate) fn replay(recs: &[Arc<Record>], table: &str) -> BTreeMap<i64, String> {
    use akit_sync::Value as V;
    let ns = format!("dbo.{table}");
    let mut out = BTreeMap::new();
    for r in recs {
        if r.namespace != ns || r.op == Some(Op::Ddl) {
            continue;
        }
        let id = r.key.get("id").map_or(0, V::as_int);
        if r.op == Some(Op::Update)
            && let V::Map(_) = &r.before
            && let Some(old) = r.before.get("id")
            && old.as_int() != id
        {
            out.remove(&old.as_int());
        }
        if r.op == Some(Op::Delete) {
            out.remove(&id);
            continue;
        }
        let get = |name: &str| r.after.get(name).filter(|v| !v.is_null());
        let v = get("v").map(V::text);
        let n = get("n").map(V::text);
        let at = match get("at") {
            Some(V::Time(t)) => Some(*t),
            _ => None,
        };
        let b = match get("b") {
            Some(V::Bytes(b)) => b.as_slice(),
            _ => &[],
        };
        out.insert(id, row_text(id, v, n, at, b));
    }
    out
}

/// Waits until `want` (a table's rows) equals `got` (the copy's), failing after a hang guard
/// with the differences and the runtime's status.
pub(crate) fn wait_equal(
    what: &str,
    rt: &Runtime,
    mut read: impl FnMut() -> (BTreeMap<i64, String>, BTreeMap<i64, String>),
) {
    let deadline = Instant::now() + Duration::from_secs(3 * 60);
    loop {
        let (want, got) = read();
        if want == got {
            return;
        }
        if Instant::now() > deadline {
            let mut diff: Vec<String> = want
                .iter()
                .filter(|(id, w)| got.get(*id) != Some(*w))
                .map(|(id, w)| format!("{id}: {w:?}, copied {:?}", got.get(id)))
                .collect();
            diff.extend(
                got.iter()
                    .filter(|(id, _)| !want.contains_key(*id))
                    .map(|(id, g)| format!("{id}: absent, copied {g:?}")),
            );
            panic!(
                "{what}: {} rows, {} copied, {} differ: {}; {:?}",
                want.len(),
                got.len(),
                diff.len(),
                diff[..diff.len().min(10)].join("; "),
                rt.status()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Random transactions on a load table: inserts, updates, deletes and key changes, several in
/// a transaction now and then (fit's `mssqlWriter`).
#[derive(Debug)]
pub(crate) struct Writer {
    pub(crate) table: String,
    rnd: Rand,
    next: i64,
    pub(crate) ids: Vec<i64>,
    pub(crate) n: usize,
}

impl Writer {
    pub(crate) fn new(table: &str, seed: u64) -> Writer {
        Writer {
            table: table.to_owned(),
            rnd: Rand::new(seed),
            next: 0,
            ids: Vec::new(),
            n: 0,
        }
    }

    fn stmt(&mut self) -> String {
        let ms = self.rnd.below(1_000_000);
        let at = format!(
            "2026-11-10T{:02}:{:02}:{:02}.{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        );
        let t = &self.table;
        let k = self.rnd.below(10);
        if k < 4 || self.ids.len() < 5 {
            self.next += 1;
            self.ids.push(self.next);
            let n = self.next;
            let (a, b, x) = (
                self.rnd.below(1000),
                self.rnd.below(100),
                self.rnd.below(256),
            );
            format!(
                "INSERT INTO dbo.{t} (id, v, n, at, b) VALUES ({n}, N'ü-{n}', {a}.{b:02}, '{at}', 0x{x:02x})"
            )
        } else if k < 7 {
            let id = self.ids[self.rnd.below(self.ids.len() as u64) as usize];
            let u = self.rnd.below(1_000_000);
            format!("UPDATE dbo.{t} SET v = N'u-{u}', n = NULL, at = '{at}' WHERE id = {id}")
        } else if k < 9 {
            let i = self.rnd.below(self.ids.len() as u64) as usize;
            let id = self.ids.remove(i);
            format!("DELETE FROM dbo.{t} WHERE id = {id}")
        } else {
            let i = self.rnd.below(self.ids.len() as u64) as usize;
            self.next += 1;
            let old = self.ids[i];
            self.ids[i] = self.next;
            format!("UPDATE dbo.{t} SET id = {} WHERE id = {old}", self.next)
        }
    }

    /// Writes `txs` transactions of one to four statements.
    pub(crate) fn write(&mut self, c: &mut Conn, ctx: &Ctx, txs: usize) -> Result<(), String> {
        for _ in 0..txs {
            let n = 1 + self.rnd.below(4);
            let stmts: Vec<String> = (0..n).map(|_| self.stmt()).collect();
            let sql = format!(
                "BEGIN TRANSACTION; {}; COMMIT TRANSACTION",
                stmts.join("; ")
            );
            c.exec(ctx, &sql, &[]).map_err(|e| format!("{sql}: {e}"))?;
            self.n += 1;
        }
        Ok(())
    }

    /// Writes `n` rows, by a bulk load.
    pub(crate) fn fill(&mut self, c: &mut Conn, ctx: &Ctx, n: usize) {
        let at = utc(2026, 11, 9, 1, 2, 3, 456_000_000);
        let mut rows = Vec::new();
        for _ in 0..n {
            self.next += 1;
            self.ids.push(self.next);
            rows.push(vec![
                Value::Int(self.next),
                Value::String(format!("fill-{}", self.next)),
                Value::Decimal("1.25".into()),
                Value::DateTime(at),
                Value::Bytes(vec![self.next as u8]),
            ]);
        }
        c.bulk_insert(
            ctx,
            &format!("dbo.{}", self.table),
            &["id", "v", "n", "at", "b"],
            &BulkOptions::default(),
            rows,
        )
        .unwrap();
    }
}

/// Runs `cfg` until the crash hook kills it at a random point, or for at most `wait`; whether
/// it was killed (fit's `crashRuntime`).
pub(crate) fn crash_runtime(cfg: &akit_config::sync::Sync, rnd: &mut Rand, wait: Duration) -> bool {
    let at = Point::ALL[rnd.below(Point::ALL.len() as u64) as usize];
    let nth = 1 + rnd.below(200) as i32;
    let hits = Arc::new(AtomicI32::new(0));
    let rt = Runtime::new(Options {
        registry: registry(),
        crash: Some(Arc::new(move |_, p| {
            p == at && hits.fetch_add(1, Ordering::AcqRel) + 1 == nth
        })),
        ..Options::default()
    });
    rt.apply(Some(cfg)).unwrap();
    rt.wait(wait, |st| {
        st.iter()
            .any(|s| s.state == "killed" || s.state == "finished")
    });
    let killed = rt.status().iter().any(|s| s.state == "killed");
    rt.close(Duration::from_secs(30));
    killed
}

/// A runtime of `cfg`, without kills.
pub(crate) fn runtime(cfg: &akit_config::sync::Sync) -> Runtime {
    let rt = Runtime::new(Options {
        registry: registry(),
        ..Options::default()
    });
    rt.apply(Some(cfg)).unwrap();
    rt
}
