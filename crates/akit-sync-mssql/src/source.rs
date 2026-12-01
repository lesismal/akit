//! The source `mssql` (fit's `sync/mssql/source.go`, I207; fit's I216): a snapshot of the tables
//! read by key without locks (in snapshot isolation where the database allows it), then their
//! changes from CDC's change tables, polled by LSN from the checkpoint, each transaction's changes
//! together in the order the server made them; or, with `mode` `change_tracking`, the keys change
//! tracking reports, their rows read back. Each row inserted, updated or deleted is a record of
//! namespace `schema.table`, its key the primary key's columns (or `keys`'), a DDL CDC saw a `ddl`
//! record. A table CDC starts to capture is read whole, then followed. A position the server no
//! longer has (its changes cleaned up) is an error saying a new snapshot is needed; CDC or change
//! tracking off is an error with the SQL that turns it on.
//!
//! The source runs on the pipeline's thread, its connection blocking there ([`crate::wire`]),
//! never on an I/O thread; it waits `poll_interval` between polls with [`Ctx::wait`].
//!
//! - [`MssqlSource`]: the params checked, discovery (the database, the tables, their capture
//!   instances and keys), [`Source::run`] and the connection test.
//! - `snapshot.rs`: the snapshot, table by table in batches of keys, and the [`Chunker`] of a
//!   job's snapshot by ranges of each table's key.
//! - `cdc.rs`: CDC's changes, in windows of transactions of `cdc.lsn_time_mapping`.
//! - `ct.rs`: change tracking's.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use akit_config::medialib::path_match;
use akit_config::sync::MssqlSource as Params;
use akit_sync::json::append_string;
use akit_sync::{Chunker, Ctx, Record, Registry, Run, Source, Stopped, Time, Value};
use akit_sync_net::Net;

use crate::conn::{dial, net, wire_config};
use crate::values::{Lsn, quote_name};
use crate::wire::{self, Column, Param};

/// A result set whole: its columns and rows.
pub(crate) type ResultSet = (Vec<Column>, Vec<Vec<wire::Value>>);

/// Takes a row of a result set.
pub(crate) type RowFn<'a> = dyn FnMut(&[Column], Vec<wire::Value>) -> Result<(), String> + 'a;

/// What the source asks of a connection (fit's `conn`): the client's [`wire::Conn`], or a fake
/// in the tests.
pub(crate) trait Db: Send {
    /// A query's first result set, whole.
    fn query_all(&mut self, ctx: &Ctx, sql: &str, args: &[Param]) -> Result<ResultSet, String>;

    /// Hands each row of a query's first result set to `f`, in order, as it reads it; an error
    /// of `f` ends the query and is returned.
    fn each(
        &mut self,
        ctx: &Ctx,
        sql: &str,
        args: &[Param],
        f: &mut RowFn<'_>,
    ) -> Result<(), String>;

    /// Begins a transaction at `isolation`.
    fn begin(&mut self, ctx: &Ctx, isolation: &str) -> Result<(), String>;

    /// Commits it.
    fn commit(&mut self, ctx: &Ctx) -> Result<(), String>;

    /// Rolls it back.
    fn rollback(&mut self, ctx: &Ctx);
}

impl Db for wire::Conn {
    fn query_all(&mut self, ctx: &Ctx, sql: &str, args: &[Param]) -> Result<ResultSet, String> {
        wire::Conn::query_all(self, ctx, sql, args).map_err(|e| e.to_string())
    }

    fn each(
        &mut self,
        ctx: &Ctx,
        sql: &str,
        args: &[Param],
        f: &mut RowFn<'_>,
    ) -> Result<(), String> {
        let mut rows = self.query(ctx, sql, args).map_err(|e| e.to_string())?;
        while let Some(r) = rows.next_row().map_err(|e| e.to_string())? {
            if let Err(e) = f(rows.columns(), r) {
                // The rest of the answer is cancelled; f's error is the call's.
                drop(rows.close());
                return Err(e);
            }
        }
        rows.close().map_err(|e| e.to_string())
    }

    fn begin(&mut self, ctx: &Ctx, isolation: &str) -> Result<(), String> {
        wire::Conn::begin(self, ctx, isolation).map_err(|e| e.to_string())
    }

    fn commit(&mut self, ctx: &Ctx) -> Result<(), String> {
        wire::Conn::commit(self, ctx).map_err(|e| e.to_string())
    }

    fn rollback(&mut self, ctx: &Ctx) {
        drop(wire::Conn::rollback(self, ctx));
    }
}

/// Dials a connection.
pub(crate) type Dialer = Arc<dyn Fn(&Ctx) -> Result<Box<dyn Db>, String> + Send + Sync>;
/// Waits between polls: `Err` once the context is done.
pub(crate) type Sleeper = Arc<dyn Fn(&Ctx, Duration) -> Result<(), String> + Send + Sync>;

/// How much a message the source logs matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    /// What it does: a snapshot begins.
    Info,
    /// What passes but loses data, or a table no longer read.
    Warn,
}

/// Takes the source's log messages.
pub type LogFn = Arc<dyn Fn(LogLevel, &str) + Send + Sync>;

/// The error of a position the server no longer has.
pub(crate) const NEED_SNAPSHOT: &str =
    "a new snapshot is needed (the pipeline's snapshot, or a reset of its checkpoint)";

/// The rows a job's chunk holds (fit's mysql `DefaultChunkRows`).
pub const CHUNK_ROWS: i64 = 100_000;

/// How long the source waits for CDC's capture instances to begin to capture before it reads
/// where the changes are (see `Reader::head`).
pub(crate) const CAPTURE_START_WAIT: Duration = Duration::from_secs(120);

/// The source `mssql`.
pub struct MssqlSource {
    pub(crate) p: Params,
    pub(crate) cfg: wire::Config,
    pub(crate) dial: Dialer,
    pub(crate) sleep: Sleeper,
    pub(crate) log: LogFn,
    /// The rows of a job's chunk: [`CHUNK_ROWS`].
    pub(crate) chunk_rows: i64,
}

impl fmt::Debug for MssqlSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MssqlSource")
            .field("params", &self.p)
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

/// The stopping error, as the source returns it.
pub(crate) fn stopped() -> String {
    Stopped.to_string()
}

fn wait(ctx: &Ctx, d: Duration) -> Result<(), String> {
    if ctx.wait(d) { Err(stopped()) } else { Ok(()) }
}

impl MssqlSource {
    /// The source its params `p` set: the connection's params checked (the password read from
    /// the environment, the CA file), the tables' globs and keys checked; nothing is sent until
    /// it runs. Its connections are dialled on the registry's engine, or one of its own.
    ///
    /// # Errors
    ///
    /// Every param that is wrong.
    pub fn new(registry: &Registry, p: &Params) -> Result<MssqlSource, String> {
        let net = net(registry)?;
        let cfg = check(p, &net)?;
        let dcfg = cfg.clone();
        let dial: Dialer =
            Arc::new(move |ctx: &Ctx| dial(&net, &dcfg, ctx).map(|c| Box::new(c) as Box<dyn Db>));
        Ok(MssqlSource::with_dialer(p.clone(), cfg, dial))
    }

    pub(crate) fn with_dialer(p: Params, cfg: wire::Config, dial: Dialer) -> MssqlSource {
        MssqlSource {
            p,
            cfg,
            dial,
            sleep: Arc::new(wait),
            log: Arc::new(|_, _| {}),
            chunk_rows: CHUNK_ROWS,
        }
    }

    /// The source, its messages (the snapshot's start, the columns CDC loses characters of)
    /// handed to `log`; without one they are dropped.
    #[must_use]
    pub fn with_log(mut self, log: LogFn) -> MssqlSource {
        self.log = log;
        self
    }

    pub(crate) fn tracking(&self) -> bool {
        self.p.change_tracking()
    }

    pub(crate) fn batch_size(&self) -> usize {
        self.p.batch_size()
    }

    /// Whether the source reads the table `ns`, `schema.table`.
    pub(crate) fn included(&self, ns: &str) -> bool {
        let m = |g: &String| path_match(g, ns).unwrap_or(false);
        (self.p.tables.is_empty() || self.p.tables.iter().any(m)) && !self.p.exclude.iter().any(m)
    }

    /// Connects and checks that CDC (or change tracking) is on for the database and the tables
    /// named (fit's `Test`).
    ///
    /// # Errors
    ///
    /// The connection's error, or what is off, with the SQL that turns it on.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        self.test_warnings(ctx).map(|_| ())
    }

    /// Tests as [`test`](MssqlSource::test) does, and returns what passes but loses data: the
    /// columns read through CDC whose non-ASCII characters reach the sinks as question marks.
    ///
    /// # Errors
    ///
    /// As [`test`](MssqlSource::test)'s.
    pub fn test_warnings(&self, ctx: &Ctx) -> Result<Vec<String>, String> {
        let mut c = (self.dial)(ctx)?;
        let (srv, tables) = self.discover(ctx, c.as_mut())?;
        let mut out = Vec::new();
        for t in &tables {
            for col in t.lossy.keys() {
                out.push(lossy_warning(&srv, t, col));
            }
        }
        Ok(out)
    }

    pub(crate) fn logf(&self, level: LogLevel, msg: &str) {
        (self.log)(level, msg);
    }
}

/// The params checked, and the client's config of them.
pub(crate) fn check(p: &Params, net: &Net) -> Result<wire::Config, String> {
    let mut errs = Vec::new();
    for (name, globs) in [("tables", &p.tables), ("exclude", &p.exclude)] {
        for (i, g) in globs.iter().enumerate() {
            if path_match(g, "").is_err() || g.matches('.').count() != 1 {
                errs.push(format!("{name}[{i}]: {g:?} is not a schema.table glob"));
            }
        }
    }
    for (ns, cols) in &p.keys {
        if ns.matches('.').count() != 1 || cols.is_empty() {
            errs.push(format!(
                "keys: {ns:?}: a key is a schema.table and its columns"
            ));
        }
    }
    let cfg = wire_config(&p.conn, net);
    match cfg {
        Ok(c) if errs.is_empty() => Ok(c),
        Ok(_) => Err(format!("mssql: {}", errs.join("; "))),
        Err(e) if errs.is_empty() => Err(e),
        Err(e) => Err(format!("{e}; {}", errs.join("; "))),
    }
}

/// That CDC loses the non-ASCII characters of column `col` of table `t`, its collation's code
/// page neither UTF-8's nor the database's (fit's I215 decision 14).
pub(crate) fn lossy_warning(srv: &Server, t: &Table, col: &str) -> String {
    format!(
        "the column {col} of {} is of the collation {}, not the database's {}: CDC writes those of its non-ASCII characters the database's code page lacks into the change table as question marks, so they reach the sinks as ? in the changes (a snapshot reads the table and keeps them); keep the column in the database's collation or a UTF-8 one, or read the table with mode change_tracking",
        t.ns(),
        t.lossy.get(col).map_or("", String::as_str),
        srv.collation
    )
}

/// What the source learns of the database.
#[derive(Debug, Clone, Default)]
pub(crate) struct Server {
    /// The database allows snapshot isolation.
    pub(crate) snapshot_iso: bool,
    /// The server's offset from UTC in seconds, which CDC's commit times are in.
    pub(crate) offset: i64,
    /// The database's collation.
    pub(crate) collation: String,
}

/// A CDC capture instance of a table.
#[derive(Debug, Clone, Default)]
pub(crate) struct Instance {
    pub(crate) name: String,
    /// Its lowest LSN still in its change table.
    pub(crate) start: Lsn,
    /// When it was made.
    pub(crate) created: Option<Time>,
    pub(crate) cols: Vec<String>,
    /// The columns read as nvarchar, and their lengths.
    pub(crate) casts: BTreeMap<String, String>,
}

/// A table the source reads.
#[derive(Debug, Clone, Default)]
pub(crate) struct Table {
    pub(crate) schema: String,
    pub(crate) name: String,
    /// The columns read: the newest capture instance's, or every column with change tracking.
    pub(crate) cols: Vec<String>,
    /// The columns read as nvarchar, and their lengths.
    pub(crate) casts: BTreeMap<String, String>,
    /// The columns, of any of its capture instances, whose collation's code page is neither
    /// UTF-8's nor the database's, and their collations. None with change tracking.
    pub(crate) lossy: BTreeMap<String, String>,
    pub(crate) key: Vec<String>,
    /// Its capture instances, the oldest first.
    pub(crate) instances: Vec<Instance>,
}

impl Table {
    pub(crate) fn ns(&self) -> String {
        format!("{}.{}", self.schema, self.name)
    }

    pub(crate) fn from(&self) -> String {
        format!("{}.{}", quote_name(&self.schema), quote_name(&self.name))
    }

    /// When its oldest capture instance was made.
    pub(crate) fn created(&self) -> Option<Time> {
        self.instances.first().and_then(|i| i.created)
    }
}

/// Whether `a` is after `b`, `None` the zero time, before every other.
pub(crate) fn later(a: Option<Time>, b: Option<Time>) -> bool {
    let k = |t: Option<Time>| t.map(|t| (t.secs, t.nanos));
    k(a) > k(b)
}

/// A value's text, empty when it is not a string.
pub(crate) fn text(v: Option<&wire::Value>) -> String {
    match v {
        Some(wire::Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn first_row(rows: &[Vec<wire::Value>]) -> &[wire::Value] {
    rows.first().map_or(&[], Vec::as_slice)
}

/// The query of the database's settings.
const DATABASE_SQL: &str = "SELECT is_cdc_enabled, snapshot_isolation_state, DATEPART(TZOFFSET, SYSDATETIMEOFFSET()),
CONVERT(nvarchar(128), DATABASEPROPERTYEX(DB_NAME(), 'Collation')) FROM sys.databases WHERE name = DB_NAME()";

impl MssqlSource {
    /// Checks the database and reads the tables the source reads, in name order.
    pub(crate) fn discover(
        &self,
        ctx: &Ctx,
        c: &mut dyn Db,
    ) -> Result<(Server, Vec<Table>), String> {
        let (_, rows) = c.query_all(ctx, DATABASE_SQL, &[])?;
        let Some(r) = rows.first() else {
            return Err(format!(
                "mssql: the database {} is not in sys.databases",
                self.p.conn.database
            ));
        };
        let srv = Server {
            snapshot_iso: r.get(1) == Some(&wire::Value::Int(1)),
            offset: match r.get(2) {
                Some(wire::Value::Int(m)) => m.saturating_mul(60),
                _ => 0,
            },
            collation: text(r.get(3)),
        };
        let cdc_on = r.first() == Some(&wire::Value::Bool(true));
        let db = quote_name(&self.p.conn.database);
        let mut tracked = if self.tracking() {
            let (_, ok) = c.query_all(
                ctx,
                "SELECT 1 FROM sys.change_tracking_databases WHERE database_id = DB_ID()",
                &[],
            )?;
            if ok.is_empty() {
                return Err(format!(
                    "mssql: change tracking is off for the database {}; turn it on with: ALTER DATABASE {db} SET CHANGE_TRACKING = ON (CHANGE_RETENTION = 2 DAYS, AUTO_CLEANUP = ON)",
                    self.p.conn.database
                ));
            }
            self.tracked_tables(ctx, c)?
        } else {
            if !cdc_on {
                return Err(format!(
                    "mssql: CDC is off for the database {}; turn it on with: USE {db}; EXEC sys.sp_cdc_enable_db (and run SQL Server Agent, whose jobs capture the changes)",
                    self.p.conn.database
                ));
            }
            self.captured_tables(ctx, c)?
        };
        // A table named whole must be followed; a glob matches the tables that are, so that a
        // table added later is picked up once it is.
        let mut missing = Vec::new();
        for ns in &self.p.tables {
            if ns.contains(['*', '?', '[', '\\'])
                || !self.included(ns)
                || tracked.contains_key(ns.as_str())
            {
                continue;
            }
            let (schema, name) = ns.split_once('.').unwrap_or((ns.as_str(), ""));
            if self.tracking() {
                missing.push(format!(
                    "ALTER TABLE {}.{} ENABLE CHANGE_TRACKING",
                    quote_name(schema),
                    quote_name(name)
                ));
            } else {
                missing.push(format!(
                    "EXEC sys.sp_cdc_enable_table @source_schema = N'{}', @source_name = N'{}', @role_name = NULL",
                    schema.replace('\'', "''"),
                    name.replace('\'', "''")
                ));
            }
        }
        if !missing.is_empty() {
            let what = if self.tracking() {
                "change tracking does not follow"
            } else {
                "CDC does not capture"
            };
            return Err(format!(
                "mssql: {what} {} of the tables named (or they do not exist); turn it on with: {}",
                missing.len(),
                missing.join("; ")
            ));
        }
        let mut out = Vec::with_capacity(tracked.len());
        for (ns, mut t) in std::mem::take(&mut tracked) {
            match self.p.keys.get(&ns) {
                Some(cols) if !cols.is_empty() => t.key.clone_from(cols),
                _ => {
                    let pk = index_columns(ctx, c, &t, "i.is_primary_key = 1", None)?;
                    if !pk.is_empty() {
                        t.key = pk;
                    }
                }
            }
            out.push(t);
        }
        if out.is_empty() {
            return Err("mssql: no table to read: none of the tables named is captured".to_owned());
        }
        // A BTreeMap's order is the names'.
        Ok((srv, out))
    }

    /// CDC's capture instances and their columns.
    fn captured_tables(
        &self,
        ctx: &Ctx,
        c: &mut dyn Db,
    ) -> Result<BTreeMap<String, Table>, String> {
        let (_, rows) = c.query_all(
            ctx,
            "SELECT s.name, t.name, ct.capture_instance, ct.start_lsn, ct.create_date, ct.index_name
FROM cdc.change_tables ct JOIN sys.tables t ON t.object_id = ct.source_object_id JOIN sys.schemas s ON s.schema_id = t.schema_id
ORDER BY s.name, t.name, ct.create_date",
            &[],
        )?;
        let mut out: BTreeMap<String, Table> = BTreeMap::new();
        for r in &rows {
            let (schema, name) = (text(r.first()), text(r.get(1)));
            let ns = format!("{schema}.{name}");
            if !self.included(&ns) {
                continue;
            }
            let t = out.entry(ns).or_insert_with(|| Table {
                schema,
                name,
                ..Table::default()
            });
            let mut inst = Instance {
                name: text(r.get(2)),
                start: r.get(3).map(Lsn::of).unwrap_or_default(),
                created: match r.get(4) {
                    Some(wire::Value::DateTime(t)) => Some(*t),
                    _ => None,
                },
                ..Instance::default()
            };
            // The change table's columns have the table's types and collations; whether CDC
            // loses a column's characters is read of the table's own column (sc).
            let sql = format!(
                "SELECT cc.column_name, {}, {} FROM cdc.captured_columns cc
LEFT JOIN sys.columns c ON c.object_id = cc.object_id AND c.name = cc.column_name
LEFT JOIN sys.columns sc ON sc.object_id = OBJECT_ID(@p2) AND sc.name = cc.column_name
WHERE cc.object_id = OBJECT_ID(@p1) ORDER BY cc.column_ordinal",
                cast_length("c."),
                lossy_collation("sc.")
            );
            let args = [
                str_param(&format!("cdc.{}", quote_name(&format!("{}_CT", inst.name)))),
                str_param(&t.from()),
            ];
            let (_, cols) = c.query_all(ctx, &sql, &args)?;
            let (names, casts, lossy) = columns_of(&cols);
            inst.cols = names;
            inst.casts = casts;
            t.lossy.extend(lossy);
            t.cols.clone_from(&inst.cols);
            t.casts.clone_from(&inst.casts);
            t.instances.push(inst);
            let idx = text(r.get(5));
            if !idx.is_empty() && t.key.is_empty() {
                t.key = index_columns(ctx, c, t, "i.name = @p2", Some(&idx))?;
            }
        }
        Ok(out)
    }

    /// The tables change tracking follows, and their columns.
    fn tracked_tables(&self, ctx: &Ctx, c: &mut dyn Db) -> Result<BTreeMap<String, Table>, String> {
        let (_, rows) = c.query_all(
            ctx,
            "SELECT s.name, t.name FROM sys.change_tracking_tables ctt JOIN sys.tables t ON t.object_id = ctt.object_id
JOIN sys.schemas s ON s.schema_id = t.schema_id ORDER BY s.name, t.name",
            &[],
        )?;
        let mut out = BTreeMap::new();
        for r in &rows {
            let mut t = Table {
                schema: text(r.first()),
                name: text(r.get(1)),
                ..Table::default()
            };
            if !self.included(&t.ns()) {
                continue;
            }
            let sql = format!(
                "SELECT name, {} FROM sys.columns WHERE object_id = OBJECT_ID(@p1) AND is_computed = 0 ORDER BY column_id",
                cast_length("")
            );
            let (_, cols) = c.query_all(ctx, &sql, &[str_param(&t.from())])?;
            let (names, casts, _) = columns_of(&cols);
            t.cols = names;
            t.casts = casts;
            out.insert(t.ns(), t);
        }
        Ok(out)
    }
}

/// A string parameter.
pub(crate) fn str_param(s: &str) -> Param {
    Param::value(wire::Value::String(s.to_owned()))
}

/// Rows of a column's name, when it is cast the length it is cast to ([`cast_length`]), and when
/// CDC loses its characters its collation ([`lossy_collation`]).
#[allow(clippy::type_complexity)]
pub(crate) fn columns_of(
    rows: &[Vec<wire::Value>],
) -> (
    Vec<String>,
    BTreeMap<String, String>,
    BTreeMap<String, String>,
) {
    let (mut cols, mut casts, mut lossy) = (Vec::new(), BTreeMap::new(), BTreeMap::new());
    for r in rows {
        let name = text(r.first());
        let cast = text(r.get(1));
        if !cast.is_empty() {
            casts.insert(name.clone(), cast);
        }
        let coll = text(r.get(2));
        if !coll.is_empty() {
            lossy.insert(name.clone(), coll);
        }
        cols.push(name);
    }
    (cols, casts, lossy)
}

/// The SELECT expression, over `sys.columns`' columns each with `prefix`, of the length a column
/// is cast to as nvarchar: n or max for a varchar, char or text column whose collation's code page
/// is neither 1252 nor UTF-8's, NULL for any other (fit's I215 decision 5).
pub(crate) fn cast_length(prefix: &str) -> String {
    format!(
        "CASE WHEN {prefix}system_type_id IN (35, 167, 175) AND {prefix}collation_name IS NOT NULL
AND COLLATIONPROPERTY({prefix}collation_name, 'CodePage') NOT IN (1252, 65001)
THEN CASE WHEN {prefix}max_length = -1 OR {prefix}max_length > 4000 OR {prefix}system_type_id = 35 THEN 'max' ELSE CAST({prefix}max_length AS varchar(4)) END END"
    )
}

/// The SELECT expression, over `sys.columns`' columns each with `prefix`, of the collation of a
/// varchar, char or text column whose collation's code page is neither UTF-8's nor the
/// database's, NULL for any other: CDC writes such a column's non-ASCII characters into its change
/// table as question marks (fit's I215 decision 14).
pub(crate) fn lossy_collation(prefix: &str) -> String {
    format!(
        "CASE WHEN {prefix}system_type_id IN (35, 167, 175) AND {prefix}collation_name IS NOT NULL
AND COLLATIONPROPERTY({prefix}collation_name, 'CodePage') NOT IN (65001,
COLLATIONPROPERTY(CONVERT(nvarchar(128), DATABASEPROPERTYEX(DB_NAME(), 'Collation')), 'CodePage'))
THEN {prefix}collation_name END"
    )
}

/// The columns of an index of `t` that `cond` picks, in key order.
fn index_columns(
    ctx: &Ctx,
    c: &mut dyn Db,
    t: &Table,
    cond: &str,
    arg: Option<&str>,
) -> Result<Vec<String>, String> {
    let sql = format!(
        "SELECT c.name FROM sys.indexes i
JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id
JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id
WHERE i.object_id = OBJECT_ID(@p1) AND {cond} AND ic.key_ordinal > 0 ORDER BY ic.key_ordinal"
    );
    let mut args = vec![str_param(&t.from())];
    if let Some(a) = arg {
        args.push(str_param(a));
    }
    let (_, rows) = c.query_all(ctx, &sql, &args)?;
    Ok(rows.iter().map(|r| text(r.first())).collect())
}

/// The source's checkpoint: the LSN of the last transaction read whole (cdc) or the change
/// tracking version read up to, fit's JSON.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Position {
    pub(crate) lsn: Lsn,
    pub(crate) version: i64,
    /// When the tables read were last found, in the server's clock: a table whose capture
    /// instances are all younger is new to the source, which reads it whole before its changes.
    pub(crate) since: Option<Time>,
    /// Where a snapshot is, while it is read; the position is then where the changes start.
    pub(crate) snapshot: Option<SnapPos>,
}

/// Where a snapshot is: the table being read, and the last key read in it (its canonical JSON);
/// `added` says it is of the tables new since the position's `since`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SnapPos {
    pub(crate) table: String,
    pub(crate) key: Option<String>,
    pub(crate) added: bool,
}

/// `t` as Go's `time.RFC3339Nano`.
pub(crate) fn time_text(t: &Time) -> String {
    let j = Value::Time(*t).to_json().unwrap_or_default();
    // {"time":"..."}: the string's quotes kept.
    j.strip_prefix("{\"time\":")
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or("\"\"")
        .to_owned()
}

fn parse_time(s: &str) -> Result<Time, String> {
    let mut j = String::from("{\"time\":");
    append_string(&mut j, s);
    j.push('}');
    match Value::from_json(&j)? {
        Value::Time(t) => Ok(t),
        _ => Err(format!("{s:?} is not a time")),
    }
}

/// A JSON value written compactly.
fn compact(v: &akit_config::value::Value, b: &mut String) {
    use akit_config::value::Value as J;
    match v {
        J::Null => b.push_str("null"),
        J::Bool(x) => b.push_str(if *x { "true" } else { "false" }),
        J::Number(n) => b.push_str(n),
        J::String(s) => append_string(b, s),
        J::Array(a) => {
            b.push('[');
            for (i, e) in a.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                compact(e, b);
            }
            b.push(']');
        }
        J::Object(ms) => {
            b.push('{');
            for (i, (k, e)) in ms.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                append_string(b, k);
                b.push(':');
                compact(e, b);
            }
            b.push('}');
        }
    }
}

impl Position {
    /// The position's JSON, as fit's `encoding/json` writes it.
    pub(crate) fn marshal(&self) -> String {
        let mut b = String::from("{");
        let sep = |b: &mut String| {
            if b.len() > 1 {
                b.push(',');
            }
        };
        if !self.lsn.is_empty() {
            sep(&mut b);
            b.push_str("\"lsn\":");
            append_string(&mut b, &self.lsn.0);
        }
        if self.version != 0 {
            sep(&mut b);
            let _ = write!(b, "\"version\":{}", self.version);
        }
        if let Some(t) = &self.since {
            sep(&mut b);
            b.push_str("\"since\":");
            b.push_str(&time_text(t));
        }
        if let Some(s) = &self.snapshot {
            sep(&mut b);
            b.push_str("\"snapshot\":{");
            let mut first = true;
            let mut sep2 = |b: &mut String| {
                if !first {
                    b.push(',');
                }
                first = false;
            };
            if !s.table.is_empty() {
                sep2(&mut b);
                b.push_str("\"table\":");
                append_string(&mut b, &s.table);
            }
            if let Some(k) = &s.key {
                sep2(&mut b);
                b.push_str("\"key\":");
                b.push_str(k);
            }
            if s.added {
                sep2(&mut b);
                b.push_str("\"added\":true");
            }
            b.push('}');
        }
        b.push('}');
        b
    }

    /// A position from its JSON.
    pub(crate) fn parse(s: &str) -> Result<Position, String> {
        use akit_config::value::Value as J;
        let v = akit_config::value::parse(s).map_err(|e| e.to_string())?;
        let J::Object(ms) = v else {
            return Err("not a JSON object".to_owned());
        };
        let mut p = Position::default();
        for (k, v) in &ms {
            match (k.as_str(), v) {
                (_, J::Null) => {}
                ("lsn", J::String(l)) => p.lsn = Lsn(l.clone()),
                ("version", J::Number(n)) => {
                    p.version = n
                        .parse()
                        .map_err(|_| format!("version {n} is not an int"))?;
                }
                ("since", J::String(t)) => p.since = Some(parse_time(t)?),
                ("snapshot", J::Object(sm)) => {
                    let mut sp = SnapPos::default();
                    for (k, v) in sm {
                        match (k.as_str(), v) {
                            ("table", J::String(t)) => sp.table.clone_from(t),
                            ("key", J::Null) => {}
                            ("key", v) => {
                                let mut b = String::new();
                                compact(v, &mut b);
                                sp.key = Some(b);
                            }
                            ("added", J::Bool(a)) => sp.added = *a,
                            ("table" | "added", _) => {
                                return Err(format!("snapshot.{k}: wrong type"));
                            }
                            _ => {}
                        }
                    }
                    p.snapshot = Some(sp);
                }
                ("lsn" | "version" | "since" | "snapshot", _) => {
                    return Err(format!("{k}: wrong type"));
                }
                _ => {}
            }
        }
        Ok(p)
    }
}

impl Source for MssqlSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test_warnings(ctx))
    }

    /// Reads the snapshot, when the checkpoint is inside one or `snapshot` says so, then the
    /// changes from the checkpoint, from the snapshot's start, or from now.
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut from = match &run.from {
            Some(f) => {
                let p =
                    Position::parse(f).map_err(|e| format!("mssql: the checkpoint {f}: {e}"))?;
                if !self.tracking() && !Lsn::valid(&p.lsn.0) {
                    return Err(format!("mssql: the checkpoint {f} has no LSN"));
                }
                Some(p)
            }
            None => None,
        };
        let c = (self.dial)(ctx)?;
        let mut rd = Reader::new(self, run, c);
        let resume = from.as_ref().is_some_and(|f| f.snapshot.is_some());
        let mode = self.p.snapshot();
        let snap = !resume && ((from.is_none() && mode != "never") || mode == "always");
        let mut head = Position::default();
        if from.is_none() || snap {
            // Where the changes are, read before the tables are found and read, so that what
            // changes while they are comes again.
            head = rd.head(ctx)?;
        }
        let (srv, tables) = self.discover(ctx, rd.c.as_mut())?;
        rd.srv = srv;
        rd.tables = tables;
        rd.warn_lossy();
        for t in &rd.tables {
            if head.since.is_some() && later(t.created(), head.since) {
                head.since = t.created();
            }
        }
        let from = match from.take() {
            Some(mut f) if resume => {
                let at = f.snapshot.take();
                rd.snapshot(ctx, f, at)?
            }
            f if snap => {
                if f.is_none() {
                    // The changes' start with the snapshot not begun is the pipeline's
                    // checkpoint before its first record: a run killed before any is
                    // acknowledged reads the snapshot again and the changes from this start,
                    // not from a later one, which would lose those made in between.
                    let at = Position {
                        snapshot: Some(SnapPos::default()),
                        ..head.clone()
                    };
                    run.save_start(&at.marshal())?;
                }
                rd.snapshot(ctx, head, None)?
            }
            Some(f) => f,
            None => {
                run.save_start(&head.marshal())?;
                head
            }
        };
        if self.tracking() {
            rd.track(ctx, from)
        } else {
            rd.follow(ctx, from)
        }
    }

    fn chunker(&self) -> Option<&dyn Chunker> {
        Some(self)
    }
}

/// A run of the source.
pub(crate) struct Reader<'a, 'r> {
    pub(crate) s: &'a MssqlSource,
    pub(crate) run: &'a Run<'r>,
    pub(crate) c: Box<dyn Db>,
    pub(crate) srv: Server,
    pub(crate) tables: Vec<Table>,
    /// The columns [`warn_lossy`](Reader::warn_lossy) logged, as `schema.table.column collation`.
    warned: HashSet<String>,
    /// When the lag was last counted.
    pub(crate) lag_at: Option<Instant>,
}

impl<'a, 'r> Reader<'a, 'r> {
    pub(crate) fn new(s: &'a MssqlSource, run: &'a Run<'r>, c: Box<dyn Db>) -> Reader<'a, 'r> {
        Reader {
            s,
            run,
            c,
            srv: Server::default(),
            tables: Vec::new(),
            warned: HashSet::new(),
            lag_at: None,
        }
    }

    /// Hands a record on.
    pub(crate) fn emit(&self, r: Record) -> Result<(), String> {
        self.run.emit(r).map_err(|e| e.to_string())
    }

    /// Logs, once per column in the run, each column of the tables read through CDC whose
    /// non-ASCII characters CDC writes as question marks (fit's I215 decision 14).
    pub(crate) fn warn_lossy(&mut self) {
        for t in &self.tables {
            for (col, coll) in &t.lossy {
                let k = format!("{}.{col} {coll}", t.ns());
                if self.warned.insert(k) {
                    self.s.logf(
                        LogLevel::Warn,
                        &format!("sync mssql: {}", lossy_warning(&self.srv, t, col)),
                    );
                }
            }
        }
    }

    /// Where the changes are now: CDC's highest LSN, or change tracking's current version, and
    /// the server's clock.
    ///
    /// With CDC, not before every capture instance has begun to capture (its `start_lsn` set,
    /// and CDC's highest LSN at it or past it): until the first has, `cdc.lsn_time_mapping`
    /// holds a row of the capture job's own that SQL Server removes when it begins, so that a
    /// position read from it would be older than every row kept, and taken for changes cleaned
    /// up. Up to [`CAPTURE_START_WAIT`], a
    /// `poll_interval` at a time. With no capture instance at all, the position is the start
    /// (zero), not that row.
    pub(crate) fn head(&mut self, ctx: &Ctx) -> Result<Position, String> {
        let q = if self.s.tracking() {
            "SELECT CHANGE_TRACKING_CURRENT_VERSION(), GETDATE()"
        } else {
            "WITH m AS (SELECT sys.fn_cdc_get_max_lsn() AS l) SELECT m.l, GETDATE(), (SELECT COUNT_BIG(*) FROM cdc.change_tables WHERE start_lsn IS NULL OR m.l IS NULL OR start_lsn > m.l), (SELECT COUNT_BIG(*) FROM cdc.change_tables) FROM m"
        };
        let poll = self.s.p.poll_interval().as_millis().max(1);
        let mut tries = CAPTURE_START_WAIT
            .as_millis()
            .checked_div(poll)
            .unwrap_or(1)
            .max(1);
        let rows = loop {
            let (_, rows) = self.c.query_all(ctx, q, &[])?;
            let waiting = match first_row(&rows).get(2) {
                Some(wire::Value::Int(n)) => *n,
                _ => 0,
            };
            if waiting <= 0 {
                break rows;
            }
            tries = tries.saturating_sub(1);
            if tries == 0 {
                return Err(format!(
                    "mssql: {waiting} of CDC's capture instances have not begun to capture after {}s: is SQL Server Agent running, and the database's capture job?",
                    CAPTURE_START_WAIT.as_secs()
                ));
            }
            self.sleep(ctx)?;
        };
        let r = first_row(&rows);
        let mut p = Position {
            since: match r.get(1) {
                Some(wire::Value::DateTime(t)) => Some(*t),
                _ => None,
            },
            ..Position::default()
        };
        if self.s.tracking() {
            if let Some(wire::Value::Int(v)) = r.first() {
                p.version = *v;
            }
        } else {
            // No capture instance yet: CDC has no changes, and the row the capture job keeps
            // meanwhile goes when the first begins; the changes start at the beginning.
            let instances = match r.get(3) {
                Some(wire::Value::Int(n)) => *n,
                _ => 1,
            };
            p.lsn = if instances > 0 {
                r.first().map(Lsn::of).unwrap_or_default()
            } else {
                Lsn::default()
            };
            if p.lsn.is_empty() {
                p.lsn = Lsn::zero();
            }
        }
        Ok(p)
    }

    /// Waits `poll_interval`.
    pub(crate) fn sleep(&self, ctx: &Ctx) -> Result<(), String> {
        (self.s.sleep)(ctx, self.s.p.poll_interval())
    }
}
