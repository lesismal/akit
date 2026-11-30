//! The sink `mysql` (fit's `sync/mysql/sink.go`, I183; fit's I176): records written to MySQL
//! 5.7 and later, MariaDB 10.11 and later, and TiDB.
//!
//! Inserts, updates and messages are upserts of the record's row, as `INSERT ... ON DUPLICATE
//! KEY UPDATE c=VALUES(c), ...` (the one form MySQL 5.7, 8, MariaDB and TiDB all take); deletes
//! are `DELETE`s by the record's key, `k IN (?, ...)` or `(a, b) IN ((?, ?), ...)`, up to
//! [`MAX_DELETE_KEYS`] keys a statement; an update that changed the key deletes the row of the
//! key it had first. Each run of a batch's records for one table and one set of columns is one
//! multi-row statement, or as few as the client's `max_allowed_packet` and placeholder bounds
//! allow, its values written as literals (one round trip a statement).
//!
//! Each source transaction is written as one of the server's (`transactions: source`), or
//! several together (`transactions: batch`); either way a source transaction is never committed
//! in part, unless it holds more than `max_transaction_bytes` (when left out, 16 MiB against
//! TiDB and 256 MiB against MySQL and MariaDB, where fit has no bound: what is held open is kept
//! in memory, which akit bounds), when it is committed in parts with a warning. A batch that ends inside a source
//! transaction leaves the server's open and acknowledges its records: a new connection, should
//! the old one break, writes them again before the next batch. A statement the server refuses
//! for good (a value, a constraint, a table missing) is written again a row at a time to find
//! the record at fault, which fails alone, those before it committed. Writing the same records
//! again leaves the same rows.
//!
//! The session writes times in UTC (`time_zone = '+00:00'`) and keeps a key of 0 as 0
//! (`NO_AUTO_VALUE_ON_ZERO`); against TiDB (its version says `TiDB`), `AUTO_RANDOM` keys take the
//! source's values (`allow_auto_random_explicit_insert`).
//!
//! The sink writes on several threads at once ([`Sink::parallel_writes`]), each writer with a
//! connection of its own; a stream's one writer keeps its connection and its open transaction
//! across batches. A writer runs on the pipeline's writer thread, never an akio I/O thread: the
//! client waits on its connection within `timeout`.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use akit_config::sync::MysqlSink as Conf;
use akit_observe::Zone;
use akit_sync::{
    Ctx, Field, Op, Record, Registry, Sink, Value as RValue, WriteError, append_plain,
};
use akit_sync_net::Net;

use crate::conn::{Env, process_env, wire_config};
use crate::source::LogLevel;
use crate::wire::{self, DateTime, Error, MAX_PLACEHOLDERS, Param, Value};

/// The most keys of one `DELETE`.
pub const MAX_DELETE_KEYS: usize = 1000;

/// What the sink asks of a connection: [`wire::Conn`], or a fake in the tests (fit's `db`).
pub(crate) trait SinkConn: Send {
    /// Runs a statement, with `args` for its placeholders.
    fn exec(&mut self, sql: &str, args: &[Param<'_>]) -> Result<(), Error>;
    /// `head`, the rows, then `tail`, as multi-row inserts of literals.
    fn insert_rows(&mut self, head: &str, rows: &[Vec<Param<'_>>], tail: &str)
    -> Result<(), Error>;
    /// The first row of a query, as text, `None` when there is none.
    fn query_row(&mut self, sql: &str, args: &[Param<'_>]) -> Result<Option<Vec<String>>, Error>;
    /// The server's version.
    fn server_version(&self) -> &str;
    /// Whether the connection broke, and takes no more calls.
    fn broken(&self) -> bool;
    /// Closes the connection, which rolls back a transaction left open.
    fn close(&mut self);
}

impl SinkConn for wire::Conn {
    fn exec(&mut self, sql: &str, args: &[Param<'_>]) -> Result<(), Error> {
        wire::Conn::exec(self, sql, args).map(|_| ())
    }

    fn insert_rows(
        &mut self,
        head: &str,
        rows: &[Vec<Param<'_>>],
        tail: &str,
    ) -> Result<(), Error> {
        self.insert_rows_text(head, rows, tail).map(|_| ())
    }

    fn query_row(&mut self, sql: &str, args: &[Param<'_>]) -> Result<Option<Vec<String>>, Error> {
        let mut rows = self.query(sql, args)?;
        let mut out = None;
        if rows.next_row()? {
            out = Some(rows.values().map(|v| value_text(&v)).collect());
        }
        rows.close()?;
        Ok(out)
    }

    fn server_version(&self) -> &str {
        wire::Conn::server_version(self)
    }

    fn broken(&self) -> bool {
        self.err().is_some()
    }

    fn close(&mut self) {
        let _ = wire::Conn::close(self);
    }
}

/// A value read back as text.
fn value_text(v: &Value<'_>) -> String {
    match v {
        Value::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        Value::Int(n) => n.to_string(),
        Value::Uint(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Makes a connection, logged in, whose calls end once the `Ctx` is done.
pub(crate) type Dial = Arc<dyn Fn(&Ctx) -> Result<Box<dyn SinkConn>, Error> + Send + Sync>;

/// The sink's messages: a DDL reported, a transaction committed in parts.
pub(crate) type LogFn = Arc<dyn Fn(LogLevel, &str) + Send + Sync>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A part of the `table` template: text, or the record's namespace.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Namespace,
}

/// What every writer shares: the params as the sink writes by them.
struct Shared {
    dial: Dial,
    log: LogFn,
    table: Vec<Part>,
    batch: bool,
    stop: bool,
    conf: Conf,
    /// `max_transaction_bytes` against MySQL and MariaDB when left out (smaller in the tests).
    mysql_tx: u64,
    /// `checkpoint_table`, quoted, with `checkpoint: sink`.
    ck_table: Option<String>,
}

/// The sink `mysql`.
pub struct MysqlSink {
    s: Shared,
    /// The writers not writing, each with its connection and the transaction it holds open; a
    /// write takes one, or makes one, and gives it back. A pipeline's one writer thread keeps
    /// one, its transaction open across batches.
    idle: Mutex<Vec<Writer>>,
    /// The pipeline and lineage each commit writes the checkpoint of, in `checkpoint_table`,
    /// once [`read_checkpoint`](MysqlSink::read_checkpoint) has set them.
    ck: Mutex<Option<Ck>>,
}

impl fmt::Debug for MysqlSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MysqlSink")
            .field("table", &self.s.table)
            .field("batch", &self.s.batch)
            .field("stop", &self.s.stop)
            .field("ck_table", &self.s.ck_table)
            .finish_non_exhaustive()
    }
}

impl MysqlSink {
    /// The sink its params `p` set, dialling on the registry's engine (or one of its own); the
    /// password and the TLS files are read now, and nothing is sent until the first write or
    /// [`test`](MysqlSink::test).
    ///
    /// # Errors
    ///
    /// The connection params refused (the password's environment variable, the TLS files), a
    /// `table` with a brace other than `{namespace}`'s.
    pub fn new(registry: &Registry, p: &Conf) -> Result<MysqlSink, String> {
        Self::new_with_env(&Net::of(registry)?, p, &process_env)
    }

    pub(crate) fn new_with_env(net: &Net, p: &Conf, env: &Env) -> Result<MysqlSink, String> {
        let cfg = wire_config(&p.conn, env)?;
        let net = net.clone();
        let dial: Dial = Arc::new(move |ctx: &Ctx| {
            wire::Conn::dial(&net, cfg.clone(), ctx).map(|c| Box::new(c) as Box<dyn SinkConn>)
        });
        MysqlSink::with_dial(p, dial)
    }

    /// The sink of `p`, its connections made by `dial`.
    pub(crate) fn with_dial(p: &Conf, dial: Dial) -> Result<MysqlSink, String> {
        let tmpl = p.table().replace("{$namespace}", "{namespace}");
        if tmpl.replace("{namespace}", "").contains(['{', '}']) {
            return Err(format!(
                "mysql: table: {:?} has a brace other than {{namespace}}'s (or {{$namespace}}'s)",
                p.table
            ));
        }
        let mut table = Vec::new();
        let mut rest = tmpl.as_str();
        while !rest.is_empty() {
            match rest.split_once("{namespace}") {
                Some((before, after)) => {
                    if !before.is_empty() {
                        table.push(Part::Text(before.to_owned()));
                    }
                    table.push(Part::Namespace);
                    rest = after;
                }
                None => {
                    table.push(Part::Text(rest.to_owned()));
                    break;
                }
            }
        }
        let ck_table = p
            .checkpoint_in_sink()
            .then(|| quote_name(p.checkpoint_table()));
        Ok(MysqlSink {
            s: Shared {
                dial,
                log: Arc::new(|_, _| {}),
                table,
                batch: p.batch_transactions(),
                stop: p.ddl_stops(),
                conf: p.clone(),
                mysql_tx: p.max_transaction_bytes(false),
                ck_table,
            },
            idle: Mutex::new(Vec::new()),
            ck: Mutex::new(None),
        })
    }

    /// The sink, its messages (a DDL reported and not applied, a source transaction committed
    /// in parts) handed to `log`; without one they are dropped.
    #[must_use]
    pub fn with_log(mut self, log: LogFn) -> MysqlSink {
        self.s.log = log;
        self
    }

    /// The connection test (fit's `Test`): connects and logs in on a connection of its own,
    /// runs `SELECT 1`, and closes it.
    ///
    /// # Errors
    ///
    /// Why the server cannot be reached, or refuses the login or the query.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c = (self.s.dial)(ctx).map_err(|e| e.to_string())?;
        let r = c.exec("SELECT 1", &[]);
        c.close();
        r.map_err(|e| e.to_string())
    }

    /// Whether `checkpoint` is `sink`: the checkpoint kept in `checkpoint_table` too, written in
    /// the transaction of the records it covers.
    #[must_use]
    pub fn keeps_checkpoint(&self) -> bool {
        self.s.ck_table.is_some()
    }

    /// With `checkpoint: sink`, makes `checkpoint_table` when missing and reads `pipeline`'s row:
    /// its position and the lineage it was written with, `None` when there is none (or the
    /// checkpoint is not kept here). From then on each commit writes the position of its last
    /// record that ends a source transaction there, with `lineage`, in the same transaction
    /// (fit's `ReadCheckpoint`, I191). What the writers held from an earlier run, a source
    /// transaction open, is dropped: the run starts before it.
    ///
    /// # Errors
    ///
    /// Why the table cannot be made or read.
    pub fn read_checkpoint(
        &self,
        ctx: &Ctx,
        pipeline: &str,
        lineage: &str,
    ) -> Result<Option<(String, String)>, String> {
        let Some(ck) = &self.s.ck_table else {
            return Ok(None);
        };
        // Dropped, their connections closed, which rolls back what they held open.
        lock(&self.idle).clear();
        let mut w = Writer::default();
        w.connect(&self.s, ctx).map_err(|e| e.to_string())?;
        let row = w.read_checkpoint(ck, pipeline).map_err(|e| e.to_string())?;
        *lock(&self.ck) = Some(Ck {
            table: ck.clone(),
            pipeline: pipeline.to_owned(),
            lineage: lineage.to_owned(),
        });
        lock(&self.idle).push(w);
        Ok(row.and_then(|r| match r.as_slice() {
            [lin, pos, ..] => Some((pos.clone(), lin.clone())),
            _ => None,
        }))
    }

    /// The sink, `max_transaction_bytes` against MySQL and MariaDB `n` when left out.
    #[cfg(test)]
    pub(crate) fn with_mysql_default_tx(mut self, n: u64) -> MysqlSink {
        if self.s.conf.max_transaction_bytes == 0 {
            self.s.mysql_tx = n;
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn writers(&self) -> MutexGuard<'_, Vec<Writer>> {
        lock(&self.idle)
    }
}

impl Sink for MysqlSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut w = lock(&self.idle).pop().unwrap_or_default();
        let ck = lock(&self.ck).clone();
        let r = w.write(&self.s, ck.as_ref(), ctx, batch);
        lock(&self.idle).push(w);
        r
    }

    fn parallel_writes(&self) -> bool {
        true
    }

    /// `checkpoint: sink` (I198, fit's `CheckpointSink`): the pipeline starts from what
    /// `checkpoint_table` holds when every sink keeps the same position.
    fn keeps_checkpoint(&self) -> bool {
        MysqlSink::keeps_checkpoint(self)
    }

    fn read_checkpoint(
        &self,
        ctx: &Ctx,
        pipeline: &str,
        lineage: &str,
    ) -> Result<Option<(String, String)>, String> {
        MysqlSink::read_checkpoint(self, ctx, pipeline, lineage)
    }
}

/// A name quoted as MySQL does, in backticks.
pub(crate) fn quote_ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// A table's name quoted, `db.table` as two names (split at the first dot).
pub(crate) fn quote_name(name: &str) -> String {
    match name.split_once('.') {
        Some((db, table)) => format!("{}.{}", quote_ident(db), quote_ident(table)),
        None => quote_ident(name),
    }
}

/// A value as the sink sends it, owned (fit's `arg`'s results).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Arg {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Double(f64),
    /// Text: a string, a decimal, JSON.
    Text(String),
    Bytes(Vec<u8>),
    DateTime(DateTime),
}

impl Arg {
    /// The client's parameter of it.
    pub(crate) fn param(&self) -> Param<'_> {
        match self {
            Arg::Null => Param::Null,
            Arg::Bool(b) => Param::Bool(*b),
            Arg::Int(n) => Param::Int(*n),
            Arg::Uint(n) => Param::Uint(*n),
            Arg::Double(f) => Param::Double(*f),
            Arg::Text(s) => Param::Str(s),
            Arg::Bytes(b) => Param::Bytes(b),
            Arg::DateTime(d) => Param::DateTime(*d),
        }
    }

    /// What it is reckoned to take (fit's `argSize`).
    pub(crate) fn size(&self) -> u64 {
        match self {
            Arg::Text(s) => u64::try_from(s.len()).unwrap_or(u64::MAX).saturating_add(1),
            Arg::Bytes(b) => u64::try_from(b.len()).unwrap_or(u64::MAX).saturating_add(1),
            _ => 8,
        }
    }
}

/// `v` as the client's parameter (fit's `arg`): times in UTC, which the session's `time_zone`
/// is, so that a `TIMESTAMP` holds the instant and a `DATETIME` its UTC wall clock, to the
/// microsecond; a date as a `DATE`; decimals as their text; JSON, arrays and maps as JSON text.
///
/// # Errors
///
/// A float that is not finite, a date or time whose year `DATETIME` cannot hold.
pub(crate) fn arg(v: &RValue) -> Result<Arg, String> {
    Ok(match v {
        RValue::Null => Arg::Null,
        RValue::Bool(b) => Arg::Bool(*b),
        RValue::Int(n) => Arg::Int(*n),
        RValue::Uint(n) => Arg::Uint(*n),
        RValue::Float(f) => {
            if !f.is_finite() {
                return Err(format!("{f} has no column type to go in"));
            }
            Arg::Double(*f)
        }
        RValue::Decimal(s) | RValue::String(s) | RValue::Json(s) => Arg::Text(s.clone()),
        RValue::Bytes(b) => Arg::Bytes(b.clone()),
        RValue::Time(t) => {
            let d = DateTime::from_unix(t.secs, t.nanos / 1000, &Zone::utc());
            // from_unix clamps what is out of range: refused rather than written as another time.
            let back = d.to_unix(&Zone::utc());
            if back.0 != t.secs || d.year > 9999 {
                return Err(format!("{t:?} is out of DATETIME's range"));
            }
            Arg::DateTime(d)
        }
        RValue::Date(d) => {
            let (Ok(year), Ok(month), Ok(day)) = (
                u16::try_from(d.year),
                u8::try_from(d.month),
                u8::try_from(d.day),
            ) else {
                return Err(format!("{d:?} is out of DATE's range"));
            };
            if year > 9999 {
                return Err(format!("{d:?} is out of DATE's range"));
            }
            Arg::DateTime(DateTime {
                year,
                month,
                day,
                ..DateTime::default()
            })
        }
        RValue::Array(_) | RValue::Map(_) => {
            let mut s = String::new();
            append_plain(&mut s, v)?;
            Arg::Text(s)
        }
    })
}

/// Whether writing the statement again cannot cure `e` (fit's `permanent`): a value the column
/// refuses, a constraint, a table or column missing, a statement or access refused. A deadlock,
/// a lock wait timed out, TiDB's conflicts at commit and a connection's errors pass.
pub(crate) fn permanent(e: &Error) -> bool {
    let Some(se) = e.server() else {
        return false;
    };
    match se.code {
        1205 | 1213 | 8002 | 8022 | 9007 => false,
        1300 | 1364 | 1366 | 1411 | 3140 => true,
        _ => ["22", "23", "42"].iter().any(|c| se.state.starts_with(c)),
    }
}

/// A statement's part: a row upserted or a key deleted.
#[derive(Debug)]
pub(crate) struct Row {
    /// The record's index in its batch.
    rec: usize,
    /// The table, quoted.
    table: String,
    del: bool,
    /// The row's columns, or the key's, quoted, and their values.
    cols: Vec<String>,
    vals: Vec<Arg>,
    /// What its values take.
    size: u64,
}

impl Row {
    fn same(&self, o: &Row) -> bool {
        self.table == o.table && self.del == o.del && self.cols == o.cols
    }

    fn new(rec: usize, table: &str, del: bool, n: usize) -> Row {
        Row {
            rec,
            table: table.to_owned(),
            del,
            cols: Vec::with_capacity(n),
            vals: Vec::with_capacity(n),
            size: 0,
        }
    }

    fn push(&mut self, col: &str, v: Arg) {
        self.size = self.size.saturating_add(v.size());
        self.cols.push(quote_ident(col));
        self.vals.push(v);
    }
}

/// A record as the sink writes it.
#[derive(Debug, Default)]
struct Item {
    rows: Vec<Arc<Row>>,
    err: Option<String>,
    unit: String,
    /// The record ends its source transaction, or has none.
    ends: bool,
    /// The record's position, when it ends one.
    pos: Option<String>,
}

/// An open transaction of the server's, as a writer writes it.
#[derive(Debug, Clone, Default)]
struct TxState {
    open: bool,
    /// The source transaction it holds, with `transactions: source`.
    unit: String,
    /// The bytes of values it holds.
    bytes: u64,
    /// The source transaction of the last record written, what that transaction holds, and
    /// whether the record ended it.
    cur: String,
    cur_bytes: u64,
    cur_ended: bool,
    /// The position of the last record written that ends a source transaction, which the commit
    /// writes as the checkpoint.
    pos: Option<String>,
}

/// Why writing failed.
#[derive(Debug)]
enum Fault {
    /// The server's, or the connection's.
    Wire(Error),
    /// A record whose statement the server refuses for good.
    Bad { rec: usize, err: String },
}

impl From<Error> for Fault {
    fn from(e: Error) -> Fault {
        Fault::Wire(e)
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Wire(e) => e.fmt(f),
            Fault::Bad { err, .. } => f.write_str(err),
        }
    }
}

/// Where each commit writes the checkpoint (`checkpoint: sink`).
#[derive(Debug, Clone)]
struct Ck {
    /// `checkpoint_table`, quoted.
    table: String,
    pipeline: String,
    lineage: String,
}

/// A writer: its connection and the transaction it holds.
#[derive(Default)]
pub(crate) struct Writer {
    conn: Option<Box<dyn SinkConn>>,
    /// What the connection's calls end with: it is dialled again once this is done.
    ctx: Option<Ctx>,
    /// `max_transaction_bytes` against this server.
    max_tx: u64,
    /// The server's transaction as the writer writes it, and the rows it holds, in order.
    tx: TxState,
    tx_rows: Vec<Arc<Row>>,
    /// It as the last write left it, every record in it acknowledged, which a new connection
    /// writes again.
    acked: TxState,
    acked_rows: Vec<Arc<Row>>,
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.close();
    }
}

/// What one write goes through, for its errors.
struct Run<'a> {
    ck: Option<&'a Ck>,
    items: &'a [Item],
    /// The transaction's checkpoint as the write found it.
    start: Option<String>,
}

impl Writer {
    /// The rows the acknowledged transaction holds.
    #[cfg(test)]
    pub(crate) fn acked_rows(&self) -> usize {
        self.acked_rows.len()
    }

    /// `max_transaction_bytes` as the writer's server takes it.
    #[cfg(test)]
    pub(crate) fn max_tx(&self) -> u64 {
        self.max_tx
    }

    fn conn(&mut self) -> Result<&mut Box<dyn SinkConn>, Error> {
        self.conn.as_mut().ok_or(Error::Closed)
    }

    /// Closes the connection, which rolls back a transaction left open.
    fn close(&mut self) {
        if let Some(mut c) = self.conn.take() {
            c.close();
        }
        self.ctx = None;
    }

    fn read_checkpoint(&mut self, ck: &str, pipeline: &str) -> Result<Option<Vec<String>>, Error> {
        let c = self.conn()?;
        c.exec(
            &format!(
                "CREATE TABLE IF NOT EXISTS {ck} (`pipeline` VARCHAR(191) NOT NULL PRIMARY KEY, \
                 `lineage` VARCHAR(64) NOT NULL, `position` LONGTEXT NOT NULL, `updated` DATETIME(6) NOT NULL)"
            ),
            &[],
        )?;
        c.query_row(
            &format!("SELECT `lineage`, `position` FROM {ck} WHERE `pipeline` = ?"),
            &[Param::Str(pipeline)],
        )
    }

    /// Writes the batch in order, in the server's transactions as `transactions` says. `Ok`
    /// once every record is written, in a transaction committed or, when the batch ends inside a
    /// source transaction, still open, which the next write goes on with (or writes again on a
    /// new connection, should this one fail); an error at a record the server refuses for good,
    /// those before it committed; any other error once the connection is closed, for the batch
    /// to be written again whole.
    fn write(
        &mut self,
        s: &Shared,
        ck: Option<&Ck>,
        ctx: &Ctx,
        batch: &[Arc<Record>],
    ) -> Result<(), WriteError> {
        let items: Vec<Item> = batch
            .iter()
            .enumerate()
            .map(|(i, r)| s.build(i, r))
            .collect();
        if let Err(e) = self.connect(s, ctx) {
            return Err(WriteError::whole(e.to_string()));
        }
        // With transactions batch, the server's transaction is committed at the batch's last
        // record that ends a source transaction: one left open across batches holds a part of a
        // single source transaction, whose end is not acknowledged, so that the checkpoint never
        // passes a record the server could still roll back.
        let last_end = items.iter().rposition(|it| it.ends);
        let mut g: Vec<Arc<Row>> = Vec::new();
        let mut run = Run {
            ck,
            items: &items,
            start: self.tx.pos.clone(),
        };
        for (i, it) in items.iter().enumerate() {
            if let Some(err) = &it.err {
                if let Err(f) = self.flush(&mut g) {
                    return Err(self.fail(&mut run, f));
                }
                return Err(self.refuse_at(&mut run, i, err.clone()));
            }
            if !s.batch && self.tx.open && it.unit != self.tx.unit {
                if let Err(f) = self.flush(&mut g) {
                    return Err(self.fail(&mut run, f));
                }
                if let Err(e) = self.commit(ck) {
                    return Err(self.fail(&mut run, e.into()));
                }
            }
            if self.tx.cur_ended || it.unit != self.tx.cur || it.unit.is_empty() {
                self.tx.cur.clone_from(&it.unit);
                self.tx.cur_bytes = 0;
            }
            self.tx.cur_ended = it.ends;
            for o in &it.rows {
                if !self.tx.open {
                    if let Err(e) = self.conn().and_then(|c| c.exec("START TRANSACTION", &[])) {
                        return Err(self.fail(&mut run, e.into()));
                    }
                    self.tx.open = true;
                    self.tx.unit.clone_from(&it.unit);
                }
                if g.first().is_some_and(|f| !f.same(o)) {
                    if let Err(f) = self.flush(&mut g) {
                        return Err(self.fail(&mut run, f));
                    }
                }
                g.push(Arc::clone(o));
                self.tx.bytes = self.tx.bytes.saturating_add(o.size);
                self.tx.cur_bytes = self.tx.cur_bytes.saturating_add(o.size);
            }
            if it.pos.is_some() {
                self.tx.pos.clone_from(&it.pos);
            }
            if !self.tx.open {
                continue;
            }
            let bounded = self.max_tx > 0;
            let split = bounded && !it.ends && self.tx.cur_bytes >= self.max_tx;
            let ended =
                it.ends && (s.batch && Some(i) == last_end || !s.batch && !it.unit.is_empty());
            if ended || bounded && it.ends && self.tx.bytes >= self.max_tx || split {
                if let Err(f) = self.flush(&mut g) {
                    return Err(self.fail(&mut run, f));
                }
                if split {
                    (s.log)(
                        LogLevel::Warn,
                        &format!(
                            "source transaction {} holds more than max_transaction_bytes ({}): it is committed in parts",
                            it.unit, self.max_tx
                        ),
                    );
                    self.tx.cur_bytes = 0;
                }
                if let Err(e) = self.commit(ck) {
                    return Err(self.fail(&mut run, e.into()));
                }
            }
        }
        if let Err(f) = self.flush(&mut g) {
            return Err(self.fail(&mut run, f));
        }
        if self.tx.open && !s.batch && items.last().is_some_and(|it| it.unit.is_empty()) {
            // Records without a source transaction, a run of them at the batch's end.
            if let Err(e) = self.commit(ck) {
                return Err(self.fail(&mut run, e.into()));
            }
        }
        self.ack();
        Ok(())
    }

    /// The acknowledged transaction made the one written: the rows only appended to since are
    /// appended to it, rather than copied whole, which would cost a long transaction its square.
    fn ack(&mut self) {
        self.acked = self.tx.clone();
        let n = self.acked_rows.len();
        let prefix = n <= self.tx_rows.len()
            && match (self.acked_rows.last(), n.checked_sub(1)) {
                (Some(a), Some(i)) => self.tx_rows.get(i).is_some_and(|b| Arc::ptr_eq(a, b)),
                _ => true,
            };
        if prefix {
            self.acked_rows
                .extend(self.tx_rows.iter().skip(n).map(Arc::clone));
        } else {
            self.acked_rows.clone_from(&self.tx_rows);
        }
    }

    /// The error of `f`: a record refused for good commits what came before it; any other
    /// closes the connection.
    fn fail(&mut self, run: &mut Run<'_>, f: Fault) -> WriteError {
        if let Fault::Bad { rec, err } = f {
            return self.refuse_at(run, rec, err);
        }
        self.reset();
        WriteError::whole(f.to_string())
    }

    /// Refuses record `i`: the checkpoint the commit writes is the last record's before it.
    fn refuse_at(&mut self, run: &mut Run<'_>, i: usize, err: String) -> WriteError {
        self.tx.pos = run
            .items
            .iter()
            .take(i)
            .rev()
            .find_map(|it| it.pos.clone())
            .or_else(|| run.start.clone());
        self.refuse(run.ck, i, err)
    }

    /// Commits what is written before record `i`, which the server refuses for good, and
    /// returns the error that says so: the records before it acknowledged, even a part of a
    /// source transaction, which `on_error: stop` writes again from the checkpoint.
    fn refuse(&mut self, ck: Option<&Ck>, i: usize, err: String) -> WriteError {
        if self.tx.open {
            if let Err(e) = self.commit(ck) {
                self.reset();
                return WriteError::whole(e.to_string());
            }
        }
        self.acked = TxState::default();
        self.acked_rows.clear();
        self.tx = TxState::default();
        self.tx_rows.clear();
        WriteError::at(i, err).permanent()
    }

    /// Makes the connection when there is none, it broke or its `Ctx` is done, sets the
    /// session up, and writes again what the transaction the last write left open held.
    fn connect(&mut self, s: &Shared, ctx: &Ctx) -> Result<(), Fault> {
        if self.conn.as_ref().is_some_and(|c| !c.broken())
            && self.ctx.as_ref().is_some_and(|c| !c.is_done())
        {
            return Ok(());
        }
        self.close();
        let mut c = (s.dial)(ctx)?;
        let tidb = c.server_version().contains("TiDB");
        // Times in UTC; a key of 0 written as 0, not a new AUTO_INCREMENT or AUTO_RANDOM value.
        let mut setup = vec![
            "SET time_zone = '+00:00'",
            "SET sql_mode = CONCAT_WS(',', NULLIF(@@sql_mode, ''), 'NO_AUTO_VALUE_ON_ZERO')",
        ];
        if tidb {
            // The source's values go in AUTO_RANDOM columns as they are.
            setup.push("SET @@session.allow_auto_random_explicit_insert = 1");
        }
        for q in setup {
            if let Err(e) = c.exec(q, &[]) {
                c.close();
                return Err(e.into());
            }
        }
        self.conn = Some(c);
        self.ctx = Some(ctx.clone());
        self.max_tx = if tidb {
            s.conf.max_transaction_bytes(true)
        } else {
            s.mysql_tx
        };
        self.tx = self.acked.clone();
        self.tx.open = false;
        self.tx_rows.clear();
        if !self.acked.open {
            return Ok(());
        }
        let rows = self.acked_rows.clone();
        if let Err(e) = self.reopen(&rows) {
            self.reset();
            return Err(e);
        }
        Ok(())
    }

    /// Begins a transaction and writes `rows` in it again.
    fn reopen(&mut self, rows: &[Arc<Row>]) -> Result<(), Fault> {
        self.conn()?.exec("START TRANSACTION", &[])?;
        self.tx.open = true;
        let mut rest = rows;
        while let Some(first) = rest.first() {
            let n = rest
                .iter()
                .skip(1)
                .take_while(|o| first.same(o))
                .count()
                .saturating_add(1);
            let (run, after) = rest.split_at(n.min(rest.len()));
            self.exec(run)?;
            rest = after;
        }
        self.tx_rows = rows.to_vec();
        Ok(())
    }

    /// Closes the connection after an error, which rolls back the transaction open: the next
    /// write connects again and writes what was acknowledged in it again.
    fn reset(&mut self) {
        self.close();
        self.tx = self.acked.clone();
        self.tx_rows.clone_from(&self.acked_rows);
    }

    fn commit(&mut self, ck: Option<&Ck>) -> Result<(), Error> {
        let pos = self.tx.pos.clone();
        let c = self.conn()?;
        if let (Some(ck), Some(pos)) = (ck, pos) {
            let now = DateTime::from_system_time(std::time::SystemTime::now(), &Zone::utc());
            c.insert_rows(
                &format!(
                    "INSERT INTO {} (`pipeline`,`lineage`,`position`,`updated`) VALUES",
                    ck.table
                ),
                &[vec![
                    Param::Str(&ck.pipeline),
                    Param::Str(&ck.lineage),
                    Param::Str(&pos),
                    Param::DateTime(now),
                ]],
                "ON DUPLICATE KEY UPDATE `lineage`=VALUES(`lineage`),`position`=VALUES(`position`),`updated`=VALUES(`updated`)",
            )?;
        }
        c.exec("COMMIT", &[])?;
        self.tx = TxState {
            cur: std::mem::take(&mut self.tx.cur),
            cur_bytes: self.tx.cur_bytes,
            cur_ended: self.tx.cur_ended,
            ..TxState::default()
        };
        self.tx_rows.clear();
        Ok(())
    }

    /// Writes `g`, rows of one table and columns, as one statement or a few, and empties it; on
    /// an error the server gives for good, the statement undone, it writes them one at a time to
    /// find the record at fault.
    fn flush(&mut self, g: &mut Vec<Arc<Row>>) -> Result<(), Fault> {
        let r = self.flush_rows(g);
        g.clear();
        r
    }

    fn flush_rows(&mut self, g: &[Arc<Row>]) -> Result<(), Fault> {
        let Some(first) = g.first() else {
            return Ok(());
        };
        let err = match self.exec(g) {
            Ok(()) => {
                self.tx_rows.extend(g.iter().map(Arc::clone));
                return Ok(());
            }
            Err(Fault::Wire(e)) if permanent(&e) => e,
            Err(f) => return Err(f),
        };
        if g.len() == 1 {
            return Err(Fault::Bad {
                rec: first.rec,
                err: err.to_string(),
            });
        }
        for o in g {
            match self.exec(std::slice::from_ref(o)) {
                Ok(()) => self.tx_rows.push(Arc::clone(o)),
                Err(Fault::Wire(e)) if permanent(&e) => {
                    return Err(Fault::Bad {
                        rec: o.rec,
                        err: e.to_string(),
                    });
                }
                Err(f) => return Err(f),
            }
        }
        Ok(())
    }

    /// Runs `rows` of one table and columns: upserts as multi-row INSERTs, deletes as DELETEs of
    /// up to [`MAX_DELETE_KEYS`] keys.
    fn exec(&mut self, rows: &[Arc<Row>]) -> Result<(), Fault> {
        let Some(o) = rows.first() else {
            return Ok(());
        };
        let cols = o.cols.join(",");
        let c = self.conn()?;
        if !o.del {
            let set: Vec<String> = o.cols.iter().map(|c| format!("{c}=VALUES({c})")).collect();
            let params: Vec<Vec<Param<'_>>> = rows
                .iter()
                .map(|p| p.vals.iter().map(Arg::param).collect())
                .collect();
            c.insert_rows(
                &format!("INSERT INTO {} ({cols}) VALUES", o.table),
                &params,
                &format!("ON DUPLICATE KEY UPDATE {}", set.join(",")),
            )?;
            return Ok(());
        }
        let n = o.cols.len().max(1);
        let per = MAX_PLACEHOLDERS
            .checked_div(n)
            .unwrap_or(1)
            .clamp(1, MAX_DELETE_KEYS);
        let (target, tuple) = if n > 1 {
            (
                format!("({cols})"),
                format!("({}?)", "?,".repeat(n.saturating_sub(1))),
            )
        } else {
            (cols, "?".to_owned())
        };
        for chunk in rows.chunks(per) {
            let mut q = format!("DELETE FROM {} WHERE {target} IN (", o.table);
            let mut args = Vec::with_capacity(chunk.len().saturating_mul(n));
            for (i, p) in chunk.iter().enumerate() {
                if i > 0 {
                    q.push(',');
                }
                q.push_str(&tuple);
                args.extend(p.vals.iter().map(Arg::param));
            }
            q.push(')');
            c.exec(&q, &args)?;
        }
        Ok(())
    }
}

impl Shared {
    fn table_of(&self, r: &Record) -> String {
        let mut b = String::new();
        for p in &self.table {
            match p {
                Part::Text(t) => b.push_str(t),
                Part::Namespace => b.push_str(&r.namespace),
            }
        }
        b
    }

    /// The item of `r`, the record at index `i` of its batch.
    fn build(&self, i: usize, r: &Record) -> Item {
        let ends = r.tx.id.is_empty() || r.tx.last;
        let mut it = Item {
            unit: r.tx.id.clone(),
            ends,
            pos: if ends { r.position.clone() } else { None },
            ..Item::default()
        };
        if let Err(e) = self.rows(i, r, &mut it.rows) {
            it.err = Some(e);
        }
        it
    }

    fn rows(&self, i: usize, r: &Record, out: &mut Vec<Arc<Row>>) -> Result<(), String> {
        match r.op {
            Some(Op::Ddl) => {
                let mut what = String::new();
                // A value that is not plain is shown as far as it is.
                let _ = append_plain(&mut what, &r.after);
                if what.len() > 200 {
                    let mut n = 200;
                    while !what.is_char_boundary(n) {
                        n = n.saturating_sub(1);
                    }
                    what.truncate(n);
                    what.push_str("...");
                }
                if self.stop {
                    return Err(format!(
                        "a DDL of {}, which ddl stop does not go past: {what}",
                        r.namespace
                    ));
                }
                (self.log)(
                    LogLevel::Info,
                    &format!("a DDL of {} is not applied: {what}", r.namespace),
                );
                return Ok(());
            }
            Some(Op::Insert | Op::Update | Op::Message | Op::Delete) => {}
            None => return Err("a record without an operation".to_owned()),
        }
        let table = self.table_of(r);
        if table.is_empty() {
            return Err("the record's table is empty".to_owned());
        }
        let table = quote_name(&table);
        if r.op == Some(Op::Delete) {
            let o = key_row(i, &table, &r.key).map_err(|e| format!("a delete: {e}"))?;
            out.push(Arc::new(o));
            return Ok(());
        }
        let op = r.op.map_or("", Op::name);
        let fields = match &r.after {
            RValue::Map(f) if !f.is_empty() => f,
            a => {
                return Err(format!(
                    "an {op}'s row is a {}, not a map of columns",
                    a.kind()
                ));
            }
        };
        let mut up = Row::new(i, &table, false, fields.len());
        for f in fields {
            let v = arg(&f.value).map_err(|e| format!("column {}: {e}", f.name))?;
            up.push(&f.name, v);
        }
        // An update that changed the key deletes the row of the key it had.
        if r.op == Some(Op::Update) {
            if let (RValue::Map(key), RValue::Map(_)) = (&r.key, &r.before) {
                let mut old = Vec::with_capacity(key.len());
                let mut changed = false;
                for f in key {
                    let Some(v) = r.before.get(&f.name) else {
                        old.clear();
                        break;
                    };
                    old.push(Field::new(f.name.clone(), v.clone()));
                    changed = changed || *v != f.value;
                }
                if changed && !old.is_empty() {
                    let o = key_row(i, &table, &RValue::Map(old))
                        .map_err(|e| format!("an update's key as it was: {e}"))?;
                    out.push(Arc::new(o));
                }
            }
        }
        out.push(Arc::new(up));
        Ok(())
    }
}

/// The delete of `key`'s row, in `table` (quoted).
fn key_row(i: usize, table: &str, key: &RValue) -> Result<Row, String> {
    let fields = match key {
        RValue::Map(f) if !f.is_empty() => f,
        k => {
            return Err(format!(
                "the key is a {}, not a map of columns to delete by",
                k.kind()
            ));
        }
    };
    let mut o = Row::new(i, table, true, fields.len());
    for f in fields {
        if f.value.is_null() {
            return Err(format!("the key's {} is null", f.name));
        }
        let v = arg(&f.value).map_err(|e| format!("the key's {}: {e}", f.name))?;
        o.push(&f.name, v);
    }
    Ok(o)
}
