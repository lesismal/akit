//! The sink `postgres` (I187, fit's I180: `sync/postgres/sink`): records written to PostgreSQL 13
//! and later.
//!
//! Inserts, updates and messages are upserts by the record's key, `INSERT ... ON CONFLICT (key)
//! DO UPDATE SET` every other column of the row (`DO NOTHING` for a row of the key alone);
//! deletes are `DELETE ... WHERE key IN (...)`. Each run of a batch's records for one table, one
//! operation and one set of columns is one multi-row statement, of at most `max_statement_rows`
//! rows and 65,535 parameters, each key once in it (an upsert's last row). A run of
//! `copy_min_rows` upserts or more (`copy: auto`; `always`, `never`) is copied (`COPY FROM
//! STDIN`) into a temporary table dropped at the commit and merged from it with one `INSERT ...
//! SELECT ... ON CONFLICT`. Parameters go as text, typed by the server from the columns
//! ([`param`](crate::sink_values::param) has the mapping).
//!
//! Each batch is one transaction (`transactions: batch`), or each source transaction one
//! (`source`): the records of one still open at a batch's end are held, acknowledged and not
//! written, and written with its last record. A record the server refuses for good (SQLSTATE
//! classes 22 and 23) is found by writing the records one at a time after savepoints; those
//! before it are committed (with `source`, those before its source transaction, the rest of
//! which is not written) and it fails for good. Any other error rolls the batch back, to be
//! written again. DDL records are acknowledged and not applied. Writing the same records again
//! leaves the same rows. With `checkpoint: sink`, each commit also writes the position of its
//! last record that ends a source transaction in `checkpoint_table`.
//!
//! A write runs on the pipeline's writer thread, on a connection of a small pool (one a writer:
//! a job's writers write at once, [`Sink::parallel_writes`]), never an akio I/O thread; each
//! wait for the server is bounded by `timeout`, and a batch's statements stop being sent once
//! `timeout` has passed since the write began.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use akit_config::sync::PostgresSink as Conf;
use akit_sync::{Ctx, Op, Record, Registry, Sink, Time, Value, WriteError};

use crate::sink_values::{ident, param, quote_table};
use crate::wire::{Config, Conn, Error, append_copy_row, quote_literal};

/// The module's name.
pub(crate) const NAME: &str = "postgres";

/// The most parameters of a statement.
pub const MAX_PARAMS: usize = 65_535;

/// The most idle connections the pool keeps; one past it is closed.
const MAX_IDLE: usize = 64;

/// The savepoint the record at fault is looked for after.
const SAVEPOINT: &str = "akit_sync";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Makes a connection, authenticated, whose waits end once the `Ctx` is done.
pub(crate) type Dial = Arc<dyn Fn(&Ctx) -> Result<Conn, Error> + Send + Sync>;

/// A part of the `table` template: text, or the record's namespace.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Namespace,
}

/// The sink `postgres`.
pub struct PgSink {
    dial: Dial,
    table: Vec<Part>,
    key_columns: Vec<String>,
    /// Each source transaction is one of the server's (`transactions: source`).
    source: bool,
    conf: Conf,
    timeout: Duration,
    /// `checkpoint_table`, quoted, with `checkpoint: sink`.
    ck_table: Option<String>,
    /// The idle connections, each with the `Ctx` it was made with.
    idle: Mutex<Pool>,
    /// With `transactions: source`, what a write holds across batches; held through the write,
    /// which so runs one at a time.
    held: Mutex<Held>,
    /// The pipeline and the lineage each commit writes the checkpoint of, once
    /// [`read_checkpoint`](PgSink::read_checkpoint) has set them.
    ck: Mutex<Option<Ck>>,
    /// Names the temporary tables COPY goes through.
    copies: AtomicU64,
}

impl fmt::Debug for PgSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PgSink")
            .field("table", &self.table)
            .field("key_columns", &self.key_columns)
            .field("source", &self.source)
            .field("ck_table", &self.ck_table)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Pool {
    conns: Vec<(Conn, Ctx)>,
    closed: bool,
}

/// What `transactions: source` holds across writes.
#[derive(Debug, Default)]
pub(crate) struct Held {
    /// The built records of a source transaction whose last record has not come yet,
    /// acknowledged and not written.
    pub(crate) items: Vec<Item>,
    /// A source transaction the server refused, whose records are acknowledged without being
    /// written until its last.
    pub(crate) drop: String,
}

/// Where each commit writes the checkpoint (`checkpoint: sink`).
#[derive(Debug, Clone)]
struct Ck {
    table: String,
    pipeline: String,
    lineage: String,
}

/// A record as the sink writes it.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    rec: Arc<Record>,
    /// The table's quoted name.
    table: String,
    del: bool,
    /// An upsert's columns, quoted, and their values; the key's columns, quoted, and its values,
    /// which are a delete's parameters.
    pub(crate) cols: Vec<String>,
    keys: Vec<String>,
    pub(crate) vals: Vec<Value>,
    kvals: Vec<Value>,
    /// What a statement's records share: the table, the operation and the columns.
    sig: String,
    /// The key's values, by which a statement holds a key once.
    id: String,
    /// Not written: a DDL.
    skip: bool,
    /// Of a source transaction the server refused.
    dropped: bool,
    err: Option<String>,
}

impl Item {
    fn new(rec: Arc<Record>) -> Item {
        Item {
            rec,
            table: String::new(),
            del: false,
            cols: Vec::new(),
            keys: Vec::new(),
            vals: Vec::new(),
            kvals: Vec::new(),
            sig: String::new(),
            id: String::new(),
            skip: false,
            dropped: false,
            err: None,
        }
    }

    /// Written by a statement.
    fn written(&self) -> bool {
        !self.skip && !self.dropped
    }
}

/// Whether a source transaction ends at `it`.
fn boundary(it: &Item) -> bool {
    it.dropped || it.rec.tx.id.is_empty() || it.rec.tx.last
}

/// Where the source transaction of `list[i]` starts in `list`.
fn tx_start(list: &[Item], mut i: usize) -> usize {
    let Some(id) = list.get(i).map(|it| it.rec.tx.id.clone()) else {
        return i;
    };
    if id.is_empty() {
        return i;
    }
    while let (Some(cur), Some(prev)) = (list.get(i), i.checked_sub(1).and_then(|p| list.get(p))) {
        if cur.rec.tx.first || prev.rec.tx.id != id {
            break;
        }
        i = i.saturating_sub(1);
    }
    i
}

/// Whether trying again cannot cure `e`, the server's refusal of the data: a data exception
/// (SQLSTATE class 22: a value the column's type cannot read, out of range, too long) or an
/// integrity constraint's violation (class 23: not null, foreign key, unique, check). Every
/// other error, a table or column missing among them, is tried again (fit's `Permanent`).
#[must_use]
pub fn permanent(e: &Error) -> bool {
    e.server()
        .is_some_and(|s| s.code.starts_with("22") || s.code.starts_with("23"))
}

/// Whether `e` is an upsert's refusal to change a row twice (SQLSTATE 21000), as two keys the
/// sink tells apart and the server does not (`1.0` and `1.00`) make: written one at a time, they
/// do not.
fn twice(e: &Error) -> bool {
    e.server().is_some_and(|s| s.code == "21000")
}

/// A write's connection, and when its statements must have been sent.
pub(crate) struct W<'a> {
    c: &'a mut Conn,
    deadline: Instant,
}

impl W<'_> {
    fn exec(&mut self, sql: &str, args: &[Value]) -> Result<String, Error> {
        if Instant::now() > self.deadline {
            return Err(Error::Other(
                "the batch's write took longer than timeout".into(),
            ));
        }
        self.c.exec(sql, args)
    }

    /// Rolls back what is open, when the connection can; one that cannot is closed by the pool.
    fn rollback(&mut self) {
        if self.c.err().is_none() {
            let _ = self.c.exec("ROLLBACK", &[]);
        }
    }
}

/// How a commit failed: the record the server refuses for good, when it is that.
type Fail = (Option<usize>, Error);

impl PgSink {
    /// The sink its params `c` set, dialling on the registry's engine (one of its own when it
    /// has none). The password's variable and the TLS files are read now; nothing is sent until
    /// the first write or [`test`](PgSink::test).
    ///
    /// # Errors
    ///
    /// The password's variable not set, a TLS file that cannot be read, a `checkpoint_table` that
    /// is not a table's name.
    pub fn new(c: &Conf, reg: &Registry) -> Result<PgSink, String> {
        let cfg = Config {
            connect_timeout: c.timeout(),
            timeout: c.timeout(),
            ..crate::conn::wire_config(&c.conn)?
        };
        let net_of = crate::conn::net_of(reg);
        let dial: Dial = Arc::new(move |ctx: &Ctx| {
            let net = net_of().map_err(Error::Other)?;
            Conn::connect(&net, ctx, cfg.clone())
        });
        PgSink::with_dial(c, dial)
    }

    /// The sink of `c`, its connections made by `dial`.
    ///
    /// # Errors
    ///
    /// As [`new`](PgSink::new).
    pub(crate) fn with_dial(c: &Conf, dial: Dial) -> Result<PgSink, String> {
        let tmpl = c.table().replace("{$namespace}", "{namespace}");
        if tmpl.replace("{namespace}", "").contains(['{', '}']) {
            return Err(format!(
                "table: {:?} has a brace other than {{namespace}}'s (or {{$namespace}}'s)",
                c.table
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
        let ck_table = if c.checkpoint_in_sink() {
            Some(quote_table(c.checkpoint_table()).map_err(|e| format!("checkpoint_table: {e}"))?)
        } else {
            None
        };
        Ok(PgSink {
            dial,
            table,
            key_columns: c.key_columns.clone(),
            source: c.source_transactions(),
            conf: c.clone(),
            timeout: c.timeout(),
            ck_table,
            idle: Mutex::new(Pool::default()),
            held: Mutex::new(Held::default()),
            ck: Mutex::new(None),
            copies: AtomicU64::new(0),
        })
    }

    /// A connection of the pool made with `ctx`, or a new one.
    pub(crate) fn get(&self, ctx: &Ctx) -> Result<Conn, Error> {
        loop {
            let Some((mut c, cctx)) = lock(&self.idle).conns.pop() else {
                break;
            };
            // A connection's waits end with the context it was made with: one of an earlier
            // run is closed.
            if cctx.same(ctx) && c.err().is_none() {
                return Ok(c);
            }
            c.close();
        }
        (self.dial)(ctx)
    }

    /// Gives `c` back to the pool: one that broke, is left in a transaction, or is one too many,
    /// is closed.
    pub(crate) fn put(&self, mut c: Conn, ctx: &Ctx) {
        if c.err().is_some() || c.tx_status() != b'I' {
            c.close();
            return;
        }
        let mut p = lock(&self.idle);
        if p.closed || p.conns.len() >= MAX_IDLE {
            drop(p);
            c.close();
            return;
        }
        p.conns.push((c, ctx.clone()));
    }

    /// Closes the idle connections; those in use are closed when they come back.
    pub fn close(&self) {
        let conns = {
            let mut p = lock(&self.idle);
            p.closed = true;
            std::mem::take(&mut p.conns)
        };
        for (mut c, _) in conns {
            c.close();
        }
    }

    /// The connection test (fit's `Test`): connects, authenticates and runs `SELECT 1`.
    ///
    /// # Errors
    ///
    /// Why the server cannot be reached, or refuses the login or the query.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c = self.get(ctx).map_err(|e| e.to_string())?;
        let r = c.simple_query("SELECT 1");
        self.put(c, ctx);
        r.map(|_| ()).map_err(|e| e.to_string())
    }

    /// Whether `checkpoint` is `sink`: the checkpoint kept in `checkpoint_table` too, written in
    /// the transaction of the records it covers.
    #[must_use]
    pub fn keeps_checkpoint(&self) -> bool {
        self.ck_table.is_some()
    }

    /// With `checkpoint: sink`, makes `checkpoint_table` when missing and reads `pipeline`'s row:
    /// its position and the lineage it was written with, `None` when there is none (or the
    /// checkpoint is not kept here). From then on each commit writes the position of its last
    /// record that ends a source transaction there, with `lineage`, in the same transaction
    /// (fit's `ReadCheckpoint`). A source transaction held from an earlier run is dropped: the
    /// run starts before it.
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
        let Some(table) = &self.ck_table else {
            return Ok(None);
        };
        let mut held = lock(&self.held);
        *held = Held::default();
        let mut c = self.get(ctx).map_err(|e| e.to_string())?;
        let r = read_ck(&mut c, table, pipeline);
        self.put(c, ctx);
        let rows = r.map_err(|e| e.to_string())?;
        *lock(&self.ck) = Some(Ck {
            table: table.clone(),
            pipeline: pipeline.to_owned(),
            lineage: lineage.to_owned(),
        });
        drop(held);
        let Some([Some(lin), Some(pos), ..]) = rows.first().map(Vec::as_slice) else {
            return Ok(None);
        };
        Ok(Some((
            String::from_utf8_lossy(pos).into_owned(),
            String::from_utf8_lossy(lin).into_owned(),
        )))
    }

    /// The table `r` goes to, unquoted.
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

    /// `r`'s item.
    pub(crate) fn build(&self, r: &Arc<Record>) -> Item {
        let mut it = Item::new(Arc::clone(r));
        if let Err(e) = self.fill(&mut it) {
            it.err = Some(e);
        }
        it
    }

    fn fill(&self, it: &mut Item) -> Result<(), String> {
        let r = Arc::clone(&it.rec);
        match r.op {
            Some(Op::Ddl) => {
                it.skip = true;
                return Ok(());
            }
            Some(Op::Insert | Op::Update | Op::Message) => {}
            Some(Op::Delete) => it.del = true,
            None => return Err("a record without an operation".into()),
        }
        let name = self.table_of(&r);
        if name.is_empty() || name.starts_with('.') || name.ends_with('.') {
            return Err(format!("the record's table {name:?} is not a table's name"));
        }
        it.table = quote_table(&name).map_err(|e| format!("the record's table: {e}"))?;
        let row = if it.del || r.after.is_null() {
            &r.before
        } else {
            &r.after
        };
        let fields = match row {
            Value::Map(f) => f.as_slice(),
            _ if it.del => &[],
            other => {
                return Err(format!(
                    "a {}'s row is a {}, not a map of columns",
                    r.op.map_or("", Op::name),
                    other.kind()
                ));
            }
        };
        self.key(it, &r, row)?;
        let mut id = String::new();
        for v in &it.kvals {
            id.push_str(&format!("{v:?}"));
            id.push('\0');
        }
        it.id = id;
        if it.del {
            it.sig = format!("{}\0D\0{}", it.table, it.keys.join(","));
            return Ok(());
        }
        for f in fields {
            let p = param(&f.value).map_err(|e| format!("column {}: {e}", f.name))?;
            let q = ident(&f.name).map_err(|e| format!("column {}: {e}", f.name))?;
            if it.cols.contains(&q) {
                return Err(format!("the row has the column {} twice", f.name));
            }
            it.cols.push(q);
            it.vals.push(p);
        }
        for (k, v) in it.keys.iter().zip(&it.kvals) {
            if !it.cols.contains(k) {
                it.cols.push(k.clone());
                it.vals.push(v.clone());
            }
        }
        it.sig = format!(
            "{}\0U\0{}\0{}",
            it.table,
            it.keys.join(","),
            it.cols.join(",")
        );
        Ok(())
    }

    /// Sets `it`'s key columns and values: `key_columns`' from the record's key or from `row`,
    /// or the key's fields.
    fn key(&self, it: &mut Item, r: &Record, row: &Value) -> Result<(), String> {
        let mut add = |name: &str, v: &Value| -> Result<(), String> {
            let p = param(v).map_err(|e| format!("key column {name}: {e}"))?;
            it.keys
                .push(ident(name).map_err(|e| format!("key column {name}: {e}"))?);
            it.kvals.push(p);
            Ok(())
        };
        if self.key_columns.is_empty() {
            return match &r.key {
                Value::Map(f) if !f.is_empty() => {
                    for f in f {
                        add(&f.name, &f.value)?;
                    }
                    Ok(())
                }
                k => Err(format!(
                    "the record's key is a {}, not a map of columns: set key_columns",
                    k.kind()
                )),
            };
        }
        let scalar =
            self.key_columns.len() == 1 && !matches!(r.key, Value::Map(_)) && !r.key.is_null();
        for name in &self.key_columns {
            let v = r
                .key
                .get(name)
                .or(if scalar { Some(&r.key) } else { None })
                .or_else(|| row.get(name))
                .ok_or_else(|| {
                    format!("the record has no key column {name}, in its key or its row")
                })?;
            add(name, v)?;
        }
        Ok(())
    }

    /// Writes the batch on `w`, as `transactions` says.
    fn write_on(
        &self,
        w: &mut W<'_>,
        held: Option<&mut Held>,
        batch: &[Arc<Record>],
    ) -> Result<(), WriteError> {
        let items: Vec<Item> = batch.iter().map(|r| self.build(r)).collect();
        let ck = lock(&self.ck).clone();
        if let Some(h) = held {
            return self.write_source(w, ck.as_ref(), h, items);
        }
        let end = items
            .iter()
            .position(|it| it.err.is_some())
            .unwrap_or(items.len());
        if let Err((bad, e)) =
            self.commit(w, ck.as_ref(), items.get(..end).unwrap_or_default(), false)
        {
            return Err(match bad {
                Some(i) => WriteError::at(i, e.to_string()).permanent(),
                None => WriteError::whole(e.to_string()),
            });
        }
        if let Some(it) = items.get(end) {
            return Err(WriteError::at(end, it.err.clone().unwrap_or_default()).permanent());
        }
        Ok(())
    }

    /// Writes `items` with `transactions: source`: each source transaction whole in one of the
    /// server's, those ending in the batch committed and the one still open held for the next.
    fn write_source(
        &self,
        w: &mut W<'_>,
        ck: Option<&Ck>,
        held: &mut Held,
        mut items: Vec<Item>,
    ) -> Result<(), WriteError> {
        let old = std::mem::take(&mut held.items);
        let mut drop_tx = held.drop.clone();
        // The held transaction's last record is not coming when the batch begins with another,
        // or with its own first again: the pipeline went back to its checkpoint, or on_error
        // took it.
        let discard = match (items.first(), old.first()) {
            (Some(it), Some(h)) => {
                let r = &it.rec;
                r.tx.first || r.tx.id.is_empty() || r.tx.id != h.rec.tx.id
            }
            _ => false,
        };
        if !items.is_empty() {
            for it in &mut items {
                let r = &it.rec;
                if drop_tx.is_empty() || r.tx.id != drop_tx || r.tx.first {
                    drop_tx.clear();
                    break;
                }
                it.dropped = true;
                if r.tx.last {
                    drop_tx.clear();
                    break;
                }
            }
        }
        let (mut list, old) = if discard {
            (Vec::new(), Some(old))
        } else {
            (old, None)
        };
        let nh = list.len();
        list.extend(items);
        let end = list
            .iter()
            .enumerate()
            .skip(nh)
            .find(|(_, it)| it.err.is_some() && !it.dropped)
            .map_or(list.len(), |(i, _)| i);
        let mut cut = if end < list.len() {
            tx_start(&list, end)
        } else {
            end
        };
        // After the last record that ends a transaction.
        while cut > 0 && !list.get(cut.saturating_sub(1)).is_some_and(boundary) {
            cut = cut.saturating_sub(1);
        }
        match self.commit(w, ck, list.get(..cut).unwrap_or_default(), true) {
            Err((None, e)) => {
                // Nothing written: what was held stays held.
                held.items = match old {
                    Some(o) => o,
                    None => {
                        list.truncate(nh);
                        list
                    }
                };
                return Err(WriteError::whole(e.to_string()));
            }
            Err((Some(bad), e)) => {
                *held = Held::default();
                let idx = bad.saturating_sub(nh);
                return Err(refuse(held, &list, nh, idx, e.to_string()));
            }
            Ok(()) => {}
        }
        if let Some(it) = list.get(end) {
            *held = Held::default();
            let err = it.err.clone().unwrap_or_default();
            return Err(refuse(held, &list, nh, end.saturating_sub(nh), err));
        }
        held.items = list.split_off(cut.min(list.len()));
        held.drop = drop_tx;
        Ok(())
    }

    /// Writes `items` in one transaction. When the server refuses a record for good, it finds
    /// which, writing them one at a time, and commits those before it (with `whole`, those
    /// before its source transaction), failing with its index; any other error writes nothing.
    fn commit(
        &self,
        w: &mut W<'_>,
        ck: Option<&Ck>,
        items: &[Item],
        whole: bool,
    ) -> Result<(), Fail> {
        if !items.iter().any(Item::written) {
            return Ok(());
        }
        w.exec("BEGIN", &[]).map_err(|e| (None, e))?;
        if let Err(e) = self.run(w, items) {
            w.rollback();
            if !permanent(&e) && !twice(&e) {
                return Err((None, e));
            }
            return self.one_by_one(w, ck, items, whole);
        }
        if let Err(e) = keep(w, ck, items) {
            w.rollback();
            return Err((None, e));
        }
        w.exec("COMMIT", &[]).map(|_| ()).map_err(|e| (None, e))
    }

    /// Writes `items` one at a time in a transaction, each after a savepoint (with `whole`, each
    /// source transaction), to find the one the server refuses for good; what was written before
    /// its savepoint is committed.
    fn one_by_one(
        &self,
        w: &mut W<'_>,
        ck: Option<&Ck>,
        items: &[Item],
        whole: bool,
    ) -> Result<(), Fail> {
        w.exec("BEGIN", &[]).map_err(|e| (None, e))?;
        let mut saved = 0;
        for (i, it) in items.iter().enumerate() {
            let tx = &it.rec.tx;
            let starts = !whole
                || i == 0
                || tx.id.is_empty()
                || tx.first
                || i.checked_sub(1)
                    .and_then(|p| items.get(p))
                    .is_none_or(|p| p.rec.tx.id != tx.id);
            if starts {
                if let Err(e) = w.exec(&format!("SAVEPOINT {SAVEPOINT}"), &[]) {
                    w.rollback();
                    return Err((None, e));
                }
                saved = i;
            }
            let Err(err) = self.run(w, std::slice::from_ref(it)) else {
                continue;
            };
            if !permanent(&err) {
                w.rollback();
                return Err((None, err));
            }
            if let Err(e) = w.exec(&format!("ROLLBACK TO SAVEPOINT {SAVEPOINT}"), &[]) {
                w.rollback();
                return Err((None, e));
            }
            if let Err(e) = keep(w, ck, items.get(..saved).unwrap_or_default()) {
                w.rollback();
                return Err((None, e));
            }
            w.exec("COMMIT", &[]).map_err(|e| (None, e))?;
            return Err((Some(i), err));
        }
        // Together they failed, one at a time they did not: written.
        if let Err(e) = keep(w, ck, items) {
            w.rollback();
            return Err((None, e));
        }
        w.exec("COMMIT", &[]).map(|_| ()).map_err(|e| (None, e))
    }

    /// Writes `items` in order: each run of records with the same table, operation and columns
    /// one statement, of at most `max_statement_rows` rows, holding each key once (an upsert's
    /// last row, as the key would end).
    fn run(&self, w: &mut W<'_>, items: &[Item]) -> Result<(), Error> {
        let mut i = 0;
        while let Some(first) = items.get(i) {
            if !first.written() {
                i = i.saturating_add(1);
                continue;
            }
            let per_row = if first.del {
                first.keys.len()
            } else {
                first.cols.len()
            };
            let limit = self
                .conf
                .max_statement_rows()
                .min(MAX_PARAMS.checked_div(per_row).unwrap_or(MAX_PARAMS))
                .max(1);
            let mut group: Vec<&Item> = Vec::new();
            let mut at: HashMap<&str, usize> = HashMap::new();
            let mut j = i;
            while let Some(it) = items.get(j) {
                if group.len() >= limit {
                    break;
                }
                if !it.written() {
                    j = j.saturating_add(1);
                    continue;
                }
                if it.sig != first.sig {
                    break;
                }
                j = j.saturating_add(1);
                if let Some(&k) = at.get(it.id.as_str()) {
                    if !it.del {
                        if let Some(g) = group.get_mut(k) {
                            *g = it;
                        }
                    }
                    continue;
                }
                at.insert(&it.id, group.len());
                group.push(it);
            }
            if !first.del && self.conf.copies(group.len()) {
                self.copy_in(w, &group)?;
            } else {
                statement(w, &group)?;
            }
            i = j;
        }
        Ok(())
    }

    /// Writes `group`, upserts, through COPY: into a temporary table of the columns, dropped at
    /// the transaction's end, and from it into the table with `INSERT ... SELECT ... ON
    /// CONFLICT`.
    pub(crate) fn copy_in(&self, w: &mut W<'_>, group: &[&Item]) -> Result<(), Error> {
        let Some(first) = group.first() else {
            return Ok(());
        };
        let n = self
            .copies
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1);
        let tmp = crate::wire::quote_identifier(&format!("akit_sync_copy_{n}"));
        let cols = first.cols.join(",");
        w.exec(
            &format!(
                "CREATE TEMPORARY TABLE {tmp} ON COMMIT DROP AS SELECT {cols} FROM {} WITH NO DATA",
                first.table
            ),
            &[],
        )?;
        if Instant::now() > w.deadline {
            return Err(Error::Other(
                "the batch's write took longer than timeout".into(),
            ));
        }
        let mut cp = w.c.copy_in(&format!("COPY {tmp} ({cols}) FROM STDIN"))?;
        let mut row = Vec::new();
        for it in group {
            row.clear();
            let r = append_copy_row(&mut row, &it.vals).and_then(|()| cp.write(&row).map(|_| ()));
            if let Err(e) = r {
                let _ = cp.abort(&e.to_string());
                return Err(e);
            }
        }
        cp.close()?;
        drop(cp);
        w.exec(
            &format!(
                "INSERT INTO {} ({cols}) SELECT {cols} FROM {tmp}{}",
                first.table,
                on_conflict(first)
            ),
            &[],
        )
        .map(|_| ())
    }
}

/// Refuses `list[nh + idx]` for good, for `err`: its source transaction is not written, and its
/// records after it are dropped.
fn refuse(held: &mut Held, list: &[Item], nh: usize, idx: usize, mut err: String) -> WriteError {
    if let Some(it) = list.get(nh.saturating_add(idx)) {
        let tx = &it.rec.tx;
        if !tx.id.is_empty() {
            err = format!("{err}; the source transaction {} is not written", tx.id);
            if !tx.last {
                held.drop.clone_from(&tx.id);
            }
        }
    }
    WriteError::at(idx, err).permanent()
}

/// Writes, in the transaction open, the position of the last of `items` that ends a source
/// transaction as the pipeline's checkpoint.
fn keep(w: &mut W<'_>, ck: Option<&Ck>, items: &[Item]) -> Result<(), Error> {
    let Some(ck) = ck else {
        return Ok(());
    };
    let Some(pos) = items
        .iter()
        .rev()
        .filter(|it| boundary(it))
        .find_map(|it| it.rec.position.clone())
    else {
        return Ok(());
    };
    w.exec(
        &format!(
            r#"INSERT INTO {} ("pipeline","lineage","position","updated") VALUES ($1,$2,$3,$4) ON CONFLICT ("pipeline") DO UPDATE SET "lineage" = EXCLUDED."lineage", "position" = EXCLUDED."position", "updated" = EXCLUDED."updated""#,
            ck.table
        ),
        &[
            Value::String(ck.pipeline.clone()),
            Value::String(ck.lineage.clone()),
            Value::String(pos),
            Value::Time(Time::now()),
        ],
    )
    .map(|_| ())
}

/// Makes the checkpoint's table when missing and reads `pipeline`'s row.
fn read_ck(c: &mut Conn, table: &str, pipeline: &str) -> Result<Vec<Vec<Option<Vec<u8>>>>, Error> {
    c.exec(
        &format!(
            r#"CREATE TABLE IF NOT EXISTS {table} ("pipeline" text PRIMARY KEY, "lineage" text NOT NULL, "position" text NOT NULL, "updated" timestamptz NOT NULL)"#
        ),
        &[],
    )?;
    let res = c.simple_query(&format!(
        r#"SELECT "lineage", "position" FROM {table} WHERE "pipeline" = {}"#,
        quote_literal(pipeline)
    ))?;
    Ok(res.into_iter().next().map(|r| r.rows).unwrap_or_default())
}

/// Writes `group` as one multi-row `INSERT ... ON CONFLICT`, or one `DELETE`.
fn statement(w: &mut W<'_>, group: &[&Item]) -> Result<(), Error> {
    let Some(first) = group.first() else {
        return Ok(());
    };
    let mut b = String::new();
    let mut args: Vec<Value> = Vec::new();
    // Writes `vals`' parameters, in parentheses when there are several or `paren` says.
    let mut tuple = |b: &mut String, vals: &[Value], paren: bool| {
        let paren = paren || vals.len() > 1;
        if paren {
            b.push('(');
        }
        for (k, v) in vals.iter().enumerate() {
            if k > 0 {
                b.push(',');
            }
            args.push(v.clone());
            b.push('$');
            b.push_str(&args.len().to_string());
        }
        if paren {
            b.push(')');
        }
    };
    if first.del {
        b.push_str("DELETE FROM ");
        b.push_str(&first.table);
        b.push_str(" WHERE ");
        if first.keys.len() > 1 {
            b.push('(');
            b.push_str(&first.keys.join(","));
            b.push(')');
        } else {
            b.push_str(first.keys.first().map_or("", String::as_str));
        }
        b.push_str(" IN (");
        for (k, it) in group.iter().enumerate() {
            if k > 0 {
                b.push(',');
            }
            tuple(&mut b, &it.kvals, false);
        }
        b.push(')');
    } else {
        b.push_str("INSERT INTO ");
        b.push_str(&first.table);
        b.push_str(" (");
        b.push_str(&first.cols.join(","));
        b.push_str(") VALUES ");
        for (k, it) in group.iter().enumerate() {
            if k > 0 {
                b.push(',');
            }
            tuple(&mut b, &it.vals, true);
        }
        b.push_str(&on_conflict(first));
    }
    w.exec(&b, &args).map(|_| ())
}

/// An upsert's `ON CONFLICT` clause: the columns not of the key set from the row, or nothing done
/// when every column is the key's.
fn on_conflict(it: &Item) -> String {
    let set: Vec<String> = it
        .cols
        .iter()
        .filter(|c| !it.keys.contains(c))
        .map(|c| format!("{c} = EXCLUDED.{c}"))
        .collect();
    let clause = format!(" ON CONFLICT ({}) DO ", it.keys.join(","));
    if set.is_empty() {
        format!("{clause}NOTHING")
    } else {
        format!("{clause}UPDATE SET {}", set.join(", "))
    }
}

impl Sink for PgSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut held = self.source.then(|| lock(&self.held));
        let start = Instant::now();
        let deadline = start.checked_add(self.timeout).unwrap_or(start);
        let mut c = self
            .get(ctx)
            .map_err(|e| WriteError::whole(e.to_string()))?;
        let mut w = W {
            c: &mut c,
            deadline,
        };
        let r = self.write_on(&mut w, held.as_deref_mut(), batch);
        self.put(c, ctx);
        r
    }

    /// A job's writers each write on a connection of their own; a key goes to one writer. A
    /// job's records have no transactions, so `transactions: source` holds nothing there.
    fn parallel_writes(&self) -> bool {
        true
    }

    /// `checkpoint: sink` (I198, fit's `CheckpointSink`): the pipeline starts from what
    /// `checkpoint_table` holds when every sink keeps the same position.
    fn keeps_checkpoint(&self) -> bool {
        PgSink::keeps_checkpoint(self)
    }

    fn read_checkpoint(
        &self,
        ctx: &Ctx,
        pipeline: &str,
        lineage: &str,
    ) -> Result<Option<(String, String)>, String> {
        PgSink::read_checkpoint(self, ctx, pipeline, lineage)
    }
}

impl Drop for PgSink {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
impl PgSink {
    pub(crate) fn held(&self) -> MutexGuard<'_, Held> {
        lock(&self.held)
    }

    pub(crate) fn idle(&self) -> usize {
        lock(&self.idle).conns.len()
    }

    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }

    /// A connection of the pool and the deadline of a write, for a test to call `copy_in` with.
    pub(crate) fn with_w<T>(&self, ctx: &Ctx, f: impl FnOnce(&mut W<'_>) -> T) -> T {
        let mut c = self.get(ctx).unwrap_or_else(|e| panic!("{e}"));
        let now = Instant::now();
        let deadline = now.checked_add(self.timeout).unwrap_or(now);
        let t = f(&mut W {
            c: &mut c,
            deadline,
        });
        self.put(c, ctx);
        t
    }
}

#[cfg(test)]
impl W<'_> {
    pub(crate) fn exec_test(&mut self, sql: &str) -> Result<String, Error> {
        self.exec(sql, &[])
    }
}
