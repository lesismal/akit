//! The sink `mssql` (fit's `sync/mssql/sink.go`, I208; fit's I217): records written to SQL
//! Server, 2016 and later.
//!
//! Inserts, updates and messages are upserts by the record's key, as `MERGE ... WITH
//! (HOLDLOCK)` of a run's rows (or, with `upsert: update_insert`, an `UPDATE` by the key and an
//! `INSERT` when it found no row); deletes are `DELETE`s by the key; an update that changed the
//! key deletes the row of the key it had. Each run of a batch's records for one table and one
//! set of columns is one statement, each row in it once (a key again starts the next), at most
//! [`MAX_ROWS`] rows and [`MAX_PARAMS`] parameters. A run of at least `bulk_rows` inserts
//! without a source transaction (a snapshot's, a job's) is bulk loaded into the session's
//! temporary table and merged from it, so that a replayed snapshot converges.
//!
//! Each source transaction is written as one of the server's (`transactions: source`), or
//! several together (`transactions: batch`); either way a source transaction is never committed
//! in part, and one left open at a batch's end is written again on a new connection should the
//! old one break. The session runs with `XACT_ABORT ON`: after a statement the server refuses,
//! `XACT_STATE()` says whether the transaction is begun again and its statements written again,
//! and the record at fault is found one statement at a time. NULLs are sent as their columns'
//! types, read once a table and connection. Writing the same records again leaves the same rows.
//!
//! The sink writes on several threads at once ([`Sink::parallel_writes`]), each writer with a
//! connection of its own.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use akit_config::sync::MssqlSink as Conf;
use akit_sync::{
    Ctx, Op, Record, Registry, Sink, Time, Value as RValue, WriteError, append_plain, text_of,
};

use crate::wire::bulk::quote_name;
use crate::wire::{self, BulkOptions, Column, Error, Param, Value};

/// The most parameters of a statement, below the 2,100 an RPC takes.
pub const MAX_PARAMS: usize = 2000;

/// The most rows of a statement, as a table value constructor's.
pub const MAX_ROWS: usize = 1000;

/// The session's temporary table bulk loads go through.
pub const STAGE_TABLE: &str = "#akit_stage";

/// The server's error numbers that writing the statement again cannot cure: syntax, a table or
/// column missing, a value its column refuses (conversions, truncation, a NULL into NOT NULL),
/// constraints, an `IDENTITY` column written, a bulk load's columns (fit's I217 decision 7).
const PERMANENT: [i32; 29] = [
    102, 156, 206, 207, 208, 213, 220, 241, 242, 245, 257, 295, 515, 544, 547, 1934, 2601, 2627,
    2628, 4145, 4815, 4864, 8102, 8114, 8115, 8152, 8169, 9455, 9809,
];

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the sink asks of a connection: [`wire::Conn`], or a fake in the tests.
pub(crate) trait SinkConn: Send {
    fn exec(&mut self, ctx: &Ctx, sql: &str, args: &[Param]) -> Result<u64, Error>;
    fn query_all(
        &mut self,
        ctx: &Ctx,
        sql: &str,
        args: &[Param],
    ) -> Result<(Vec<Column>, Vec<Vec<Value>>), Error>;
    fn begin(&mut self, ctx: &Ctx) -> Result<(), Error>;
    fn commit(&mut self, ctx: &Ctx) -> Result<(), Error>;
    fn rollback(&mut self, ctx: &Ctx) -> Result<(), Error>;
    /// Bulk loads `rows` into `table`'s `columns` (by name).
    fn bulk(
        &mut self,
        ctx: &Ctx,
        table: &str,
        columns: &[&str],
        rows: &mut dyn Iterator<Item = Vec<Value>>,
    ) -> Result<u64, BulkError>;
    /// Whether the connection broke, and takes no more calls.
    fn broken(&self) -> bool;
    fn close(&mut self);
}

/// Why a bulk load failed.
#[derive(Debug)]
pub(crate) enum BulkError {
    /// The load, or the connection.
    Load(Error),
    /// A row the client could not send; the rows before it were loaded.
    Row(Error),
}

impl SinkConn for wire::Conn {
    fn exec(&mut self, ctx: &Ctx, sql: &str, args: &[Param]) -> Result<u64, Error> {
        wire::Conn::exec(self, ctx, sql, args)
    }

    fn query_all(
        &mut self,
        ctx: &Ctx,
        sql: &str,
        args: &[Param],
    ) -> Result<(Vec<Column>, Vec<Vec<Value>>), Error> {
        wire::Conn::query_all(self, ctx, sql, args)
    }

    fn begin(&mut self, ctx: &Ctx) -> Result<(), Error> {
        wire::Conn::begin(self, ctx, "")
    }

    fn commit(&mut self, ctx: &Ctx) -> Result<(), Error> {
        wire::Conn::commit(self, ctx)
    }

    fn rollback(&mut self, ctx: &Ctx) -> Result<(), Error> {
        wire::Conn::rollback(self, ctx)
    }

    fn bulk(
        &mut self,
        ctx: &Ctx,
        table: &str,
        columns: &[&str],
        rows: &mut dyn Iterator<Item = Vec<Value>>,
    ) -> Result<u64, BulkError> {
        let opts = BulkOptions {
            tab_lock: true,
            ..BulkOptions::default()
        };
        let mut b = self
            .begin_bulk(ctx, table, columns, &opts)
            .map_err(BulkError::Load)?;
        for r in rows {
            match b.write_row(&r) {
                Ok(()) => {}
                // The row is left out and the load goes on: it ends with the rows before it.
                Err(e @ Error::Refused(_)) => {
                    b.close().map_err(BulkError::Load)?;
                    return Err(BulkError::Row(e));
                }
                Err(e) => return Err(BulkError::Load(e)),
            }
        }
        b.close().map_err(BulkError::Load)
    }

    fn broken(&self) -> bool {
        self.err().is_some()
    }

    fn close(&mut self) {
        wire::Conn::close(self);
    }
}

/// Makes a connection, logged in.
pub(crate) type Dial = Arc<dyn Fn(&Ctx) -> Result<Box<dyn SinkConn>, Error> + Send + Sync>;

/// A part of the `table` template: text, or the record's namespace.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Namespace,
}

/// What every writer shares: the params as the sink writes by them.
struct Shared {
    dial: Dial,
    table: Vec<Part>,
    merge: bool,
    identity_insert: bool,
    batch: bool,
    stop: bool,
    bulk_rows: usize,
    /// `checkpoint_table`, quoted, with `checkpoint: sink`.
    ck_table: Option<String>,
}

/// The sink `mssql`.
pub struct MssqlSink {
    s: Shared,
    /// The writers not writing, each with its connection and the transaction it holds open; a
    /// write takes one, or makes one, and gives it back. A pipeline's one writer thread keeps
    /// one, its transaction open across batches.
    idle: Mutex<Vec<Writer>>,
    /// The pipeline and lineage each commit writes the checkpoint of, in `checkpoint_table`,
    /// once [`read_checkpoint`](MssqlSink::read_checkpoint) has set them.
    ck: Mutex<Option<Ck>>,
}

impl fmt::Debug for MssqlSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MssqlSink")
            .field("table", &self.s.table)
            .field("merge", &self.s.merge)
            .field("batch", &self.s.batch)
            .field("bulk_rows", &self.s.bulk_rows)
            .field("ck_table", &self.s.ck_table)
            .finish_non_exhaustive()
    }
}

impl MssqlSink {
    /// The sink its params `p` set, dialling on the registry's engine; nothing is sent until the
    /// first write or [`test`](MssqlSink::test).
    ///
    /// # Errors
    ///
    /// The connection params refused (the password's environment variable, the CA file), a
    /// `table` with a brace other than `{namespace}`'s, a `checkpoint_table` that is not a
    /// table's name.
    pub fn new(registry: &Registry, p: &Conf) -> Result<MssqlSink, String> {
        // Made once and kept: an engine of the sink's own lives as long as it.
        let net = crate::conn::net(registry)?;
        let cfg = crate::conn::wire_config(&p.conn, &net)?;
        let dial: Dial = Arc::new(move |ctx: &Ctx| {
            wire::Conn::dial(&net, &cfg, ctx).map(|c| Box::new(c) as Box<dyn SinkConn>)
        });
        MssqlSink::with_dial(p, dial)
    }

    /// The sink of `p`, its connections made by `dial`.
    pub(crate) fn with_dial(p: &Conf, dial: Dial) -> Result<MssqlSink, String> {
        let tmpl = p.table().replace("{$namespace}", "{namespace}");
        if tmpl.replace("{namespace}", "").contains(['{', '}']) {
            return Err(format!(
                "table: {:?} has a brace other than {{namespace}}'s (or {{$namespace}}'s)",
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
        let ck_table = if p.checkpoint_in_sink() {
            Some(quote_table(p.checkpoint_table()).map_err(|e| format!("checkpoint_table: {e}"))?)
        } else {
            None
        };
        Ok(MssqlSink {
            s: Shared {
                dial,
                table,
                merge: p.merge(),
                identity_insert: p.identity_insert,
                batch: p.batch_transactions(),
                stop: p.ddl_stops(),
                bulk_rows: p.bulk_rows(),
                ck_table,
            },
            idle: Mutex::new(Vec::new()),
            ck: Mutex::new(None),
        })
    }

    /// The connection test: connects and logs in on a connection of its own, runs `SELECT 1`,
    /// and closes it.
    ///
    /// # Errors
    ///
    /// Why the server cannot be reached, or refuses the login or the query.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c = (self.s.dial)(ctx).map_err(|e| e.to_string())?;
        let r = c.exec(ctx, "SELECT 1", &[]);
        c.close();
        r.map(|_| ()).map_err(|e| e.to_string())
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
        let rows = w
            .read_checkpoint(ctx, ck, pipeline)
            .map_err(|e| e.to_string())?;
        *lock(&self.ck) = Some(Ck {
            table: ck.clone(),
            pipeline: pipeline.to_owned(),
            lineage: lineage.to_owned(),
        });
        lock(&self.idle).push(w);
        let Some([lin, pos, ..]) = rows.first().map(Vec::as_slice) else {
            return Ok(None);
        };
        Ok(Some((text(pos), text(lin))))
    }

    #[cfg(test)]
    pub(crate) fn writers(&self) -> MutexGuard<'_, Vec<Writer>> {
        lock(&self.idle)
    }
}

/// A value read back as text.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) | Value::Decimal(s) => s.clone(),
        Value::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        Value::Int(n) => n.to_string(),
        _ => String::new(),
    }
}

impl Sink for MssqlSink {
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
        MssqlSink::keeps_checkpoint(self)
    }

    fn read_checkpoint(
        &self,
        ctx: &Ctx,
        pipeline: &str,
        lineage: &str,
    ) -> Result<Option<(String, String)>, String> {
        MssqlSink::read_checkpoint(self, ctx, pipeline, lineage)
    }
}

/// A table's name quoted, its parts split at dots, at most three (`db.schema.table`).
pub(crate) fn quote_table(name: &str) -> Result<String, String> {
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() > 3 {
        return Err(format!("{name:?} has more than three parts"));
    }
    if parts.iter().any(|p| p.is_empty()) {
        return Err(format!("{name:?} has an empty part"));
    }
    Ok(parts
        .iter()
        .map(|p| quote_name(p))
        .collect::<Vec<_>>()
        .join("."))
}

/// A statement's part: a row upserted or a key deleted.
#[derive(Debug)]
pub(crate) struct Row {
    /// The record's index in its batch.
    rec: usize,
    table: String,
    del: bool,
    /// The row's columns, or the key's, and their values; `keys` are the key's columns of an
    /// upsert.
    cols: Vec<String>,
    keys: Vec<String>,
    vals: Vec<Param>,
    /// The key's values, to tell two rows of one key apart.
    key: Vec<u8>,
    /// The row may be bulk loaded: an insert without a source transaction.
    bulk: bool,
}

impl Row {
    fn same(&self, o: &Row) -> bool {
        self.table == o.table
            && self.del == o.del
            && self.bulk == o.bulk
            && self.cols == o.cols
            && self.keys == o.keys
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
    /// The position of the last record written that ends a source transaction, which the commit
    /// writes as the checkpoint.
    pos: Option<String>,
}

/// Why writing failed.
#[derive(Debug)]
enum Fault {
    /// The server's, or the connection's.
    Wire(Error),
    /// A bulk load's row the client could not send.
    Row(Error),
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
            Fault::Wire(e) | Fault::Row(e) => e.fmt(f),
            Fault::Bad { err, .. } => f.write_str(err),
        }
    }
}

/// Whether writing the statement again cannot cure `e`: a value the column refuses, a
/// constraint, a table or column missing, a statement refused, a value the client does not
/// send. A deadlock, a lock or snapshot conflict, a timeout and a connection's errors pass.
pub(crate) fn permanent(e: &Error) -> bool {
    match e {
        Error::Server { error, login, .. } => !login && PERMANENT.contains(&error.number),
        Error::Refused(_) => true,
        _ => false,
    }
}

fn permanent_fault(f: &Fault) -> bool {
    match f {
        Fault::Wire(e) => permanent(e),
        Fault::Row(_) | Fault::Bad { .. } => true,
    }
}

/// A writer: its connection, the tables' column types read on it, and the transaction it holds.
#[derive(Default)]
pub(crate) struct Writer {
    conn: Option<Box<dyn SinkConn>>,
    /// The tables' columns' types, by quoted table and lowercased column, which a NULL
    /// parameter is sent as: the server converts no NULL of nvarchar (a parameter's type
    /// without a value) to varbinary.
    types: HashMap<String, HashMap<String, String>>,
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

impl Writer {
    /// The rows the acknowledged transaction holds.
    #[cfg(test)]
    pub(crate) fn acked_rows(&self) -> usize {
        self.acked_rows.len()
    }

    fn conn(&mut self) -> Result<&mut Box<dyn SinkConn>, Error> {
        self.conn.as_mut().ok_or(Error::Closed)
    }

    /// Closes the connection, which rolls back a transaction left open.
    fn close(&mut self) {
        if let Some(mut c) = self.conn.take() {
            c.close();
        }
    }

    fn read_checkpoint(
        &mut self,
        ctx: &Ctx,
        ck: &str,
        pipeline: &str,
    ) -> Result<Vec<Vec<Value>>, Error> {
        let c = self.conn()?;
        c.exec(
            ctx,
            &format!(
                "IF OBJECT_ID(@p1, N'U') IS NULL CREATE TABLE {ck} ([pipeline] nvarchar(191) NOT NULL PRIMARY KEY, \
                 [lineage] nvarchar(64) NOT NULL, [position] nvarchar(max) NOT NULL, [updated] datetime2(6) NOT NULL)"
            ),
            &[Param::value(Value::String(ck.to_owned()))],
        )?;
        let (_, rows) = c.query_all(
            ctx,
            &format!("SELECT [lineage], [position] FROM {ck} WHERE [pipeline] = @p1"),
            &[Param::value(Value::String(pipeline.to_owned()))],
        )?;
        Ok(rows)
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
        let last_end = items.iter().rposition(|it| it.ends);
        let mut g: Vec<Arc<Row>> = Vec::new();
        let mut keys: HashSet<Vec<u8>> = HashSet::new();
        let start = self.tx.pos.clone();
        let mut run = Run {
            s,
            ck,
            ctx,
            items: &items,
            start,
        };
        for (i, it) in items.iter().enumerate() {
            if let Some(err) = &it.err {
                if let Err(f) = self.flush_run(&mut run, &mut g, &mut keys) {
                    return Err(self.fail(&mut run, f));
                }
                return Err(self.refuse_at(&mut run, i, err.clone()));
            }
            if !s.batch && self.tx.open && it.unit != self.tx.unit {
                if let Err(f) = self.flush_run(&mut run, &mut g, &mut keys) {
                    return Err(self.fail(&mut run, f));
                }
                if let Err(e) = self.commit(ck, ctx) {
                    return Err(self.fail(&mut run, e.into()));
                }
            }
            for o in &it.rows {
                if !self.tx.open {
                    if let Err(e) = self.conn().and_then(|c| c.begin(ctx)) {
                        return Err(self.fail(&mut run, e.into()));
                    }
                    self.tx.open = true;
                    self.tx.unit.clone_from(&it.unit);
                }
                // A run writes a row once: a key again starts the next.
                if g.first()
                    .is_some_and(|f| !f.same(o) || keys.contains(&o.key))
                {
                    if let Err(f) = self.flush_run(&mut run, &mut g, &mut keys) {
                        return Err(self.fail(&mut run, f));
                    }
                }
                keys.insert(o.key.clone());
                g.push(Arc::clone(o));
            }
            if it.pos.is_some() {
                self.tx.pos.clone_from(&it.pos);
            }
            if !self.tx.open {
                continue;
            }
            if it.ends && (s.batch && Some(i) == last_end || !s.batch && !it.unit.is_empty()) {
                if let Err(f) = self.flush_run(&mut run, &mut g, &mut keys) {
                    return Err(self.fail(&mut run, f));
                }
                if let Err(e) = self.commit(ck, ctx) {
                    return Err(self.fail(&mut run, e.into()));
                }
            }
        }
        if let Err(f) = self.flush_run(&mut run, &mut g, &mut keys) {
            return Err(self.fail(&mut run, f));
        }
        if self.tx.open && !s.batch && items.last().is_some_and(|it| it.unit.is_empty()) {
            // Records without a source transaction, a run of them at the batch's end.
            if let Err(e) = self.commit(ck, ctx) {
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

    fn flush_run(
        &mut self,
        run: &mut Run<'_>,
        g: &mut Vec<Arc<Row>>,
        keys: &mut HashSet<Vec<u8>>,
    ) -> Result<(), Fault> {
        let r = self.flush(run.s, run.ctx, g);
        g.clear();
        keys.clear();
        r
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
        self.refuse(run.ck, run.ctx, i, err)
    }

    /// Commits what is written before record `i`, which the server refuses for good, and
    /// returns the error that says so: the records before it acknowledged, even a part of a
    /// source transaction, which `on_error: stop` writes again from the checkpoint.
    fn refuse(&mut self, ck: Option<&Ck>, ctx: &Ctx, i: usize, err: String) -> WriteError {
        if self.tx.open {
            if let Err(e) = self.commit(ck, ctx) {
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

    /// Makes the connection when there is none or it broke, and writes again what the
    /// transaction the last write left open held.
    fn connect(&mut self, s: &Shared, ctx: &Ctx) -> Result<(), Fault> {
        if self.conn.as_ref().is_some_and(|c| !c.broken()) {
            return Ok(());
        }
        self.close();
        let mut c = (s.dial)(ctx)?;
        // An error rolls the whole transaction back, never part of it; what the server leaves
        // of it after one is asked (XACT_STATE).
        if let Err(e) = c.exec(ctx, "SET XACT_ABORT ON", &[]) {
            c.close();
            return Err(e.into());
        }
        self.conn = Some(c);
        self.types.clear();
        self.tx = self.acked.clone();
        self.tx.open = false;
        self.tx_rows.clear();
        if !self.acked.open {
            return Ok(());
        }
        let rows = self.acked_rows.clone();
        if let Err(e) = self.reopen(s, ctx, &rows) {
            self.reset();
            return Err(e);
        }
        Ok(())
    }

    /// Begins a transaction and writes `rows` in it again.
    fn reopen(&mut self, s: &Shared, ctx: &Ctx, rows: &[Arc<Row>]) -> Result<(), Fault> {
        self.conn()?.begin(ctx)?;
        self.tx.open = true;
        let mut rest = rows;
        while let Some(first) = rest.first() {
            let mut seen = HashSet::from([first.key.as_slice()]);
            let n = rest
                .iter()
                .skip(1)
                .take_while(|o| first.same(o) && seen.insert(o.key.as_slice()))
                .count()
                .saturating_add(1);
            let (run, after) = rest.split_at(n.min(rest.len()));
            self.exec(s, ctx, run)?;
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

    fn commit(&mut self, ck: Option<&Ck>, ctx: &Ctx) -> Result<(), Error> {
        let pos = self.tx.pos.clone();
        let c = self.conn()?;
        if let (Some(ck), Some(pos)) = (ck, pos) {
            let table = &ck.table;
            c.exec(
                ctx,
                &format!(
                    "MERGE INTO {table} WITH (HOLDLOCK) AS [t] USING (VALUES (@p1, @p2, @p3, @p4)) AS [s] ([pipeline], [lineage], [position], [updated]) \
                     ON [t].[pipeline] = [s].[pipeline] WHEN MATCHED THEN UPDATE SET [t].[lineage] = [s].[lineage], [t].[position] = [s].[position], [t].[updated] = [s].[updated] \
                     WHEN NOT MATCHED THEN INSERT ([pipeline], [lineage], [position], [updated]) VALUES ([s].[pipeline], [s].[lineage], [s].[position], [s].[updated]);"
                ),
                &[
                    Param::value(Value::String(ck.pipeline.clone())),
                    Param::value(Value::String(ck.lineage.clone())),
                    Param::value(Value::String(pos)),
                    Param {
                        value: Value::DateTime(Time::now()),
                        ty: "datetime2(6)".to_owned(),
                        ..Param::default()
                    },
                ],
            )?;
        }
        c.commit(ctx)?;
        self.tx = TxState::default();
        self.tx_rows.clear();
        Ok(())
    }

    /// Makes the transaction whole again after a statement failed in it: when the server rolled
    /// it back, or doomed it (`XACT_ABORT`), it is begun again and its rows written again.
    fn recover(&mut self, s: &Shared, ctx: &Ctx) -> Result<(), Fault> {
        let c = self.conn()?;
        let (_, rows) = c.query_all(ctx, "SELECT XACT_STATE()", &[])?;
        if let [r] = rows.as_slice() {
            if let [Value::Int(1)] = r.as_slice() {
                return Ok(());
            }
        }
        c.rollback(ctx)?;
        let rows = self.tx_rows.clone();
        self.reopen(s, ctx, &rows)
    }

    /// Writes `g`, rows of one table and columns, each once; on an error the server gives for
    /// good, it writes them one at a time to find the record at fault.
    fn flush(&mut self, s: &Shared, ctx: &Ctx, g: &[Arc<Row>]) -> Result<(), Fault> {
        let Some(first) = g.first() else {
            return Ok(());
        };
        let err = match self.exec(s, ctx, g) {
            Ok(()) => {
                self.tx_rows.extend(g.iter().map(Arc::clone));
                return Ok(());
            }
            Err(e) if !permanent_fault(&e) => return Err(e),
            Err(e) => e,
        };
        self.recover(s, ctx)?;
        // A column's type read earlier may have changed since (an ALTER while connected),
        // which a NULL sent as the old one is refused for: the types are read again and the
        // rows written again, one at a time.
        let stale = self.types.remove(&first.table).is_some();
        if g.len() > 1 || stale {
            for o in g {
                if let Err(e) = self.exec(s, ctx, std::slice::from_ref(o)) {
                    if !permanent_fault(&e) {
                        return Err(e);
                    }
                    self.recover(s, ctx)?;
                    return Err(Fault::Bad {
                        rec: o.rec,
                        err: e.to_string(),
                    });
                }
                self.tx_rows.push(Arc::clone(o));
            }
            return Ok(());
        }
        Err(Fault::Bad {
            rec: first.rec,
            err: err.to_string(),
        })
    }

    /// Runs `rows` of one table and columns, each row once: upserts as MERGEs (or UPDATEs and
    /// INSERTs) of up to [`MAX_ROWS`] rows, a long run of inserts through a bulk load, deletes
    /// as DELETEs.
    fn exec(&mut self, s: &Shared, ctx: &Ctx, rows: &[Arc<Row>]) -> Result<(), Fault> {
        let Some(o) = rows.first() else {
            return Ok(());
        };
        if o.bulk && rows.len() >= s.bulk_rows {
            return self.bulk(s, ctx, rows);
        }
        let per = MAX_PARAMS
            .checked_div(o.cols.len())
            .unwrap_or(MAX_ROWS)
            .clamp(1, MAX_ROWS);
        for chunk in rows.chunks(per) {
            let mut args = Vec::with_capacity(chunk.len().saturating_mul(o.cols.len()));
            for p in chunk {
                for (v, col) in p.vals.iter().zip(&o.cols) {
                    if v.value == Value::Null && v.ty.is_empty() {
                        let ty = self.type_of(ctx, &o.table, col)?;
                        args.push(Param {
                            ty,
                            ..Param::default()
                        });
                    } else {
                        args.push(v.clone());
                    }
                }
            }
            let mut sql = if o.del {
                delete_sql(&o.table, &o.cols, chunk.len())
            } else if s.merge {
                merge_sql(
                    &o.table,
                    &o.cols,
                    &o.keys,
                    &values_of(o.cols.len(), chunk.len()),
                )
            } else {
                update_insert_sql(&o.table, &o.cols, &o.keys, chunk.len())
            };
            if s.identity_insert && !o.del {
                sql = identity(&o.table, &sql);
            }
            self.conn()?.exec(ctx, &sql, &args)?;
        }
        Ok(())
    }

    /// The type of `table`'s column `col`, read once a connection.
    pub(crate) fn type_of(&mut self, ctx: &Ctx, table: &str, col: &str) -> Result<String, Error> {
        if !self.types.contains_key(table) {
            let (cs, _) =
                self.conn()?
                    .query_all(ctx, &format!("SELECT TOP 0 * FROM {table}"), &[])?;
            let cols = cs
                .iter()
                .map(|c| (c.name.to_lowercase(), sendable(&c.type_name())))
                .collect();
            self.types.insert(table.to_owned(), cols);
        }
        Ok(self
            .types
            .get(table)
            .and_then(|t| t.get(&col.to_lowercase()))
            .cloned()
            // A column the table lacks: the statement fails saying so.
            .unwrap_or_else(|| "nvarchar(1)".to_owned()))
    }

    /// Bulk loads `rows` into the session's temporary table, of the table's columns (an
    /// `IDENTITY` column there a plain one), and merges it into the table.
    fn bulk(&mut self, s: &Shared, ctx: &Ctx, rows: &[Arc<Row>]) -> Result<(), Fault> {
        let Some(o) = rows.first() else {
            return Ok(());
        };
        let list = quote_all(&o.cols).join(", ");
        let c = self.conn()?;
        c.exec(
            ctx,
            &format!(
                "IF OBJECT_ID(N'tempdb..{STAGE_TABLE}') IS NOT NULL DROP TABLE {STAGE_TABLE}; \
                 SELECT TOP 0 {list} INTO {STAGE_TABLE} FROM {t} UNION ALL SELECT TOP 0 {list} FROM {t}",
                t = o.table
            ),
            &[],
        )?;
        let cols: Vec<&str> = o.cols.iter().map(String::as_str).collect();
        let mut it = rows
            .iter()
            .map(|p| p.vals.iter().map(|v| v.value.clone()).collect::<Vec<_>>());
        match c.bulk(ctx, STAGE_TABLE, &cols, &mut it) {
            Ok(_) => {}
            Err(BulkError::Load(e)) => return Err(Fault::Wire(e)),
            Err(BulkError::Row(e)) => return Err(Fault::Row(e)),
        }
        let mut sql = if s.merge {
            merge_sql(&o.table, &o.cols, &o.keys, STAGE_TABLE)
        } else {
            update_insert_stage_sql(&o.table, &o.cols, &o.keys)
        };
        if s.identity_insert {
            sql = identity(&o.table, &sql);
        }
        c.exec(ctx, &format!("{sql} DROP TABLE {STAGE_TABLE};"), &[])?;
        Ok(())
    }
}

/// What one write goes through, for its errors.
struct Run<'a> {
    s: &'a Shared,
    ck: Option<&'a Ck>,
    ctx: &'a Ctx,
    items: &'a [Item],
    /// The transaction's checkpoint as the write found it.
    start: Option<String>,
}

/// Where each commit writes the checkpoint (`checkpoint: sink`).
#[derive(Debug, Clone)]
struct Ck {
    /// `checkpoint_table`, quoted.
    table: String,
    pipeline: String,
    lineage: String,
}

/// A column type as a NULL parameter is sent: those the client does not send as the types they
/// convert from.
fn sendable(ty: &str) -> String {
    match ty {
        "text" => "varchar(max)".to_owned(),
        "ntext" | "sql_variant" => "nvarchar(max)".to_owned(),
        "image" => "varbinary(max)".to_owned(),
        "timestamp" => "binary(8)".to_owned(),
        t => t.to_owned(),
    }
}

/// `sql` with `IDENTITY_INSERT` on around it.
fn identity(table: &str, sql: &str) -> String {
    format!("SET IDENTITY_INSERT {table} ON; {sql} SET IDENTITY_INSERT {table} OFF;")
}

impl Shared {
    fn table_of(&self, r: &Record) -> Result<String, String> {
        let mut b = String::new();
        for p in &self.table {
            match p {
                Part::Text(t) => b.push_str(t),
                Part::Namespace => b.push_str(&r.namespace),
            }
        }
        quote_table(&b)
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
                if self.stop {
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
                    return Err(format!(
                        "a DDL of {}, which ddl stop does not go past: {what}",
                        r.namespace
                    ));
                }
                // Reported, not applied: acknowledged.
                return Ok(());
            }
            Some(Op::Insert | Op::Update | Op::Message | Op::Delete) => {}
            None => return Err("a record without an operation".to_owned()),
        }
        let table = self
            .table_of(r)
            .map_err(|e| format!("the record's table: {e}"))?;
        let key = match &r.key {
            RValue::Map(f) if !f.is_empty() => f,
            k => {
                return Err(format!(
                    "the key is a {}, not a map of columns to write by",
                    k.kind()
                ));
            }
        };
        if r.op == Some(Op::Delete) {
            let o = key_row(i, &table, key).map_err(|e| format!("a delete: {e}"))?;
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
        let mut up = Row {
            rec: i,
            table: table.clone(),
            del: false,
            cols: Vec::with_capacity(fields.len()),
            keys: Vec::with_capacity(key.len()),
            vals: Vec::with_capacity(fields.len()),
            key: Vec::new(),
            bulk: r.op == Some(Op::Insert) && r.tx.id.is_empty(),
        };
        for f in fields {
            let v = arg(&f.value).map_err(|e| format!("column {}: {e}", f.name))?;
            up.cols.push(f.name.clone());
            up.vals.push(v);
        }
        for f in key {
            let v = r
                .after
                .get(&f.name)
                .ok_or_else(|| format!("the row has no key column {}", f.name))?;
            if v.is_null() {
                return Err(format!("the key's {} is null", f.name));
            }
            up.keys.push(f.name.clone());
            up.key.extend_from_slice(&text_of(v));
            up.key.push(0);
        }
        // An update that changed the key deletes the row of the key it had.
        if r.op == Some(Op::Update) {
            if let RValue::Map(_) = &r.before {
                let mut old = Vec::with_capacity(key.len());
                let mut changed = false;
                for f in key {
                    let Some(v) = r.before.get(&f.name) else {
                        old.clear();
                        break;
                    };
                    old.push(akit_sync::Field::new(f.name.clone(), v.clone()));
                    changed = changed || r.after.get(&f.name) != Some(v);
                }
                if changed && !old.is_empty() {
                    let o = key_row(i, &table, &old)
                        .map_err(|e| format!("an update's key as it was: {e}"))?;
                    out.push(Arc::new(o));
                }
            }
        }
        out.push(Arc::new(up));
        Ok(())
    }
}

/// The delete of `key`'s row.
fn key_row(i: usize, table: &str, key: &[akit_sync::Field]) -> Result<Row, String> {
    let mut o = Row {
        rec: i,
        table: table.to_owned(),
        del: true,
        cols: Vec::with_capacity(key.len()),
        keys: Vec::new(),
        vals: Vec::with_capacity(key.len()),
        key: Vec::new(),
        bulk: false,
    };
    for f in key {
        if f.value.is_null() {
            return Err(format!("the key's {} is null", f.name));
        }
        let v = arg(&f.value).map_err(|e| format!("the key's {}: {e}", f.name))?;
        o.cols.push(f.name.clone());
        o.vals.push(v);
        o.key.extend_from_slice(&text_of(&f.value));
        o.key.push(0);
    }
    Ok(o)
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y.saturating_sub(1) } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    // Months from March, days of the year from March 1st, days of the era: small numbers.
    let mp = i64::from(if m > 2 {
        m.saturating_sub(3)
    } else {
        m.saturating_add(9)
    });
    let doy = mp
        .saturating_mul(153)
        .saturating_add(2)
        .div_euclid(5)
        .saturating_add(i64::from(d))
        .saturating_sub(1);
    let doe = yoe
        .saturating_mul(365)
        .saturating_add(yoe.div_euclid(4))
        .saturating_sub(yoe.div_euclid(100))
        .saturating_add(doy);
    era.saturating_mul(146_097)
        .saturating_add(doe)
        .saturating_sub(719_468)
}

/// `v` as the client's parameter: a uint past bigint's as a decimal, a time as its instant in
/// UTC (which a datetime2 column takes as its wall clock), a date as `date`, JSON, arrays and
/// maps as their JSON text. NULL is typed when the statement is made, as its column.
pub(crate) fn arg(v: &RValue) -> Result<Param, String> {
    let value = match v {
        RValue::Null => Value::Null,
        RValue::Bool(b) => Value::Bool(*b),
        RValue::Int(n) => Value::Int(*n),
        RValue::Uint(u) => match i64::try_from(*u) {
            Ok(n) => Value::Int(n),
            Err(_) => Value::Decimal(u.to_string()),
        },
        RValue::Float(f) => {
            if !f.is_finite() {
                return Err(format!("{f} has no column type to go in"));
            }
            Value::F64(*f)
        }
        RValue::Decimal(s) => Value::Decimal(s.clone()),
        RValue::String(s) => Value::String(s.clone()),
        RValue::Bytes(b) => Value::Bytes(b.clone()),
        RValue::Time(t) => Value::DateTime(Time::utc(t.secs, t.nanos)),
        RValue::Date(d) => {
            let days = days_from_civil(d.year, d.month, d.day);
            return Ok(Param {
                value: Value::DateTime(Time::utc(days.saturating_mul(86_400), 0)),
                ty: "date".to_owned(),
                ..Param::default()
            });
        }
        RValue::Json(_) | RValue::Array(_) | RValue::Map(_) => {
            let mut s = String::new();
            append_plain(&mut s, v)?;
            Value::String(s)
        }
    };
    Ok(Param::value(value))
}

fn quote_all(names: &[String]) -> Vec<String> {
    names.iter().map(|n| quote_name(n)).collect()
}

/// A table value constructor of `n` rows of `cols` parameters.
pub(crate) fn values_of(cols: usize, n: usize) -> String {
    let mut b = String::from("(VALUES ");
    let mut p: usize = 1;
    for r in 0..n {
        if r > 0 {
            b.push_str(", ");
        }
        b.push('(');
        for c in 0..cols {
            if c > 0 {
                b.push_str(", ");
            }
            b.push_str("@p");
            b.push_str(&p.to_string());
            p = p.saturating_add(1);
        }
        b.push(')');
    }
    b.push(')');
    b
}

/// The join of the target `[t]` and the source `[s]` on `keys`.
fn on(keys: &[String]) -> String {
    keys.iter()
        .map(|k| {
            let q = quote_name(k);
            format!("[t].{q} = [s].{q}")
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// Merges `source`, a table value constructor or a table, of `cols` into `table` by `keys`.
pub(crate) fn merge_sql(table: &str, cols: &[String], keys: &[String], source: &str) -> String {
    let q = quote_all(cols);
    let mut b = format!("MERGE INTO {table} WITH (HOLDLOCK) AS [t] USING {source} AS [s]");
    if source.starts_with("(VALUES") {
        // A table value constructor's columns are named; a table's are its own.
        b.push_str(&format!(" ({})", q.join(", ")));
    }
    b.push_str(" ON ");
    b.push_str(&on(keys));
    let set: Vec<String> = cols
        .iter()
        .zip(&q)
        .filter(|(c, _)| !keys.contains(c))
        .map(|(_, q)| format!("[t].{q} = [s].{q}"))
        .collect();
    if !set.is_empty() {
        b.push_str(" WHEN MATCHED THEN UPDATE SET ");
        b.push_str(&set.join(", "));
    }
    let src: Vec<String> = q.iter().map(|c| format!("[s].{c}")).collect();
    b.push_str(&format!(
        " WHEN NOT MATCHED THEN INSERT ({}) VALUES ({});",
        q.join(", "),
        src.join(", ")
    ));
    b
}

/// Writes `n` rows of `cols`, each an UPDATE by `keys` and, when it found no row, an INSERT.
pub(crate) fn update_insert_sql(table: &str, cols: &[String], keys: &[String], n: usize) -> String {
    let q = quote_all(cols);
    let mut b = String::new();
    let mut p: usize = 1;
    for _ in 0..n {
        let mut set = Vec::new();
        let mut wh = Vec::new();
        let mut params = Vec::with_capacity(cols.len());
        for (c, qc) in cols.iter().zip(&q) {
            let param = format!("@p{p}");
            p = p.saturating_add(1);
            if keys.contains(c) {
                wh.push(format!("{qc} = {param}"));
            } else {
                set.push(format!("{qc} = {param}"));
            }
            params.push(param);
        }
        let ins = format!(
            "INSERT INTO {table} ({}) VALUES ({});",
            q.join(", "),
            params.join(", ")
        );
        let wh = wh.join(" AND ");
        if set.is_empty() {
            b.push_str(&format!(
                "IF NOT EXISTS (SELECT 1 FROM {table} WHERE {wh}) {ins} "
            ));
        } else {
            b.push_str(&format!(
                "UPDATE {table} SET {} WHERE {wh}; IF @@ROWCOUNT = 0 {ins} ",
                set.join(", ")
            ));
        }
    }
    b.trim_end().to_owned()
}

/// Writes the staged rows into `table`: an UPDATE of the rows there, then an INSERT of the
/// others.
pub(crate) fn update_insert_stage_sql(table: &str, cols: &[String], keys: &[String]) -> String {
    let q = quote_all(cols);
    let set: Vec<String> = cols
        .iter()
        .zip(&q)
        .filter(|(c, _)| !keys.contains(c))
        .map(|(_, q)| format!("{q} = [s].{q}"))
        .collect();
    let src: Vec<String> = q.iter().map(|c| format!("[s].{c}")).collect();
    let on = on(keys);
    let mut b = String::new();
    if !set.is_empty() {
        b.push_str(&format!(
            "UPDATE [t] SET {} FROM {table} AS [t] JOIN {STAGE_TABLE} AS [s] ON {on}; ",
            set.join(", ")
        ));
    }
    b.push_str(&format!(
        "INSERT INTO {table} ({}) SELECT {} FROM {STAGE_TABLE} AS [s] WHERE NOT EXISTS (SELECT 1 FROM {table} AS [t] WHERE {on});",
        q.join(", "),
        src.join(", ")
    ));
    b
}

/// Deletes `n` keys of `cols`.
pub(crate) fn delete_sql(table: &str, cols: &[String], n: usize) -> String {
    let q = quote_all(cols);
    let mut b = format!("DELETE FROM {table} WHERE ");
    let mut p: usize = 1;
    for r in 0..n {
        if r > 0 {
            b.push_str(" OR ");
        }
        b.push('(');
        for (i, c) in q.iter().enumerate() {
            if i > 0 {
                b.push_str(" AND ");
            }
            b.push_str(&format!("{c} = @p{p}"));
            p = p.saturating_add(1);
        }
        b.push(')');
    }
    b
}
