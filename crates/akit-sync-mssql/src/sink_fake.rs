//! A SQL Server for the sink's statements (fit's `sink_fake_test.go`): tables of rows by key,
//! which it reads the sink's MERGEs, UPDATE-then-INSERTs, DELETEs and bulk loads into, in
//! transactions it can roll back.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::panic,
    clippy::type_complexity
)]

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use akit_sync::Ctx;

use crate::sink::{BulkError, Dial, STAGE_TABLE, SinkConn};
use crate::wire::{Column, Error, Param, ServerError, Value};

/// A row: its columns' values, by quoted column.
pub(crate) type FakeRow = BTreeMap<String, Value>;
/// Rows by table (as quoted) and key.
pub(crate) type Tables = BTreeMap<String, BTreeMap<String, FakeRow>>;

/// A server error of `number`.
pub(crate) fn server(number: i32, class: u8, message: &str) -> Error {
    Error::Server {
        error: ServerError {
            number,
            class,
            message: message.to_owned(),
            ..ServerError::default()
        },
        more: Vec::new(),
        login: false,
    }
}

/// A failure of the statements holding a key, as many times as left, for good when negative.
struct Failure {
    key: String,
    err: Error,
    left: i64,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) tables: Tables,
    stage: Vec<FakeRow>,
    /// The tables at the transaction's start; `in_tx` says one is open.
    snap: Option<Tables>,
    pub(crate) in_tx: bool,
    /// An error rolls the transaction back, as `XACT_ABORT` does; otherwise the statement alone
    /// is undone.
    pub(crate) doom: bool,
    fail: Vec<Failure>,
    /// Breaks the connection when a statement holds it.
    pub(crate) broken: String,
    /// A type a NULL parameter sent as is refused for (error 257), as a column's whose type
    /// changed refuses the old type's.
    pub(crate) null_refused: String,
    pub(crate) types: HashMap<String, Vec<Column>>,
    pub(crate) log: Vec<String>,
    pub(crate) dials: usize,
    pub(crate) dial_err: Option<Error>,
    conns: Vec<Arc<AtomicBool>>,
}

#[derive(Clone, Default)]
pub(crate) struct Fake(Arc<Mutex<State>>);

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Fake {
    pub(crate) fn new() -> Fake {
        Fake::default()
    }

    pub(crate) fn st(&self) -> MutexGuard<'_, State> {
        lock(&self.0)
    }

    /// Makes statements holding `key` fail with `err`, `n` times (for good when negative).
    pub(crate) fn fail_on(&self, key: &str, err: Error, n: i64) {
        let mut st = self.st();
        st.fail.retain(|f| f.key != key);
        st.fail.push(Failure {
            key: key.to_owned(),
            err,
            left: n,
        });
    }

    /// Breaks every connection made, as a connection lost between two writes.
    pub(crate) fn break_conns(&self) {
        for c in &self.st().conns {
            c.store(true, Ordering::SeqCst);
        }
    }

    pub(crate) fn dial(&self) -> Dial {
        let f = self.clone();
        Arc::new(move |_: &Ctx| {
            let mut st = f.st();
            st.dials = st.dials.saturating_add(1);
            if let Some(e) = &st.dial_err {
                return Err(e.clone());
            }
            st.in_tx = false;
            st.snap = None;
            let broken = Arc::new(AtomicBool::new(false));
            st.conns.push(Arc::clone(&broken));
            Ok(Box::new(FakeConn {
                f: f.clone(),
                broken,
            }) as Box<dyn SinkConn>)
        })
    }

    /// `table`'s rows as `col:val,...` lines, sorted.
    pub(crate) fn rows(&self, table: &str) -> Vec<String> {
        let st = self.st();
        let mut out: Vec<String> = st
            .tables
            .get(table)
            .map(|rows| {
                rows.values()
                    .map(|r| {
                        r.iter()
                            .map(|(c, v)| format!("{c}:{}", show(v)))
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }

    /// How many statements logged start with `prefix`.
    pub(crate) fn logged(&self, prefix: &str) -> usize {
        self.st()
            .log
            .iter()
            .filter(|l| l.starts_with(prefix))
            .count()
    }
}

/// A value as the rows show it.
pub(crate) fn show(v: &Value) -> String {
    match v {
        Value::Null => "<nil>".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Uint(n) => n.to_string(),
        Value::F32(f) => f.to_string(),
        Value::F64(f) => f.to_string(),
        Value::Decimal(s) | Value::String(s) => s.clone(),
        Value::Bytes(b) => format!("{b:?}"),
        Value::DateTime(t) => format!("{}.{}", t.secs, t.nanos),
        Value::Duration(d) => d.to_string(),
        Value::Uuid(u) => u.to_string(),
    }
}

impl State {
    /// The error of a failure whose key `sql` holds.
    fn failing(&mut self, sql: &str, broken: &AtomicBool) -> Result<(), Error> {
        if !self.broken.is_empty() && sql.contains(&self.broken) {
            self.broken.clear();
            broken.store(true, Ordering::SeqCst);
            return Err(Error::Broken("the connection broke".to_owned()));
        }
        for f in &mut self.fail {
            if sql.contains(&f.key) && f.left != 0 {
                if f.left > 0 {
                    f.left = f.left.saturating_sub(1);
                }
                return Err(f.err.clone());
            }
        }
        Ok(())
    }

    /// Undoes the transaction when errors doom it.
    fn abort(&mut self) {
        if self.doom && self.in_tx {
            if let Some(s) = self.snap.take() {
                self.tables = s;
            }
            self.in_tx = false;
        }
    }

    /// Writes `row` into `table` by its key's columns.
    fn upsert(&mut self, table: &str, keys: &[String], row: FakeRow) -> Result<(), Error> {
        if row.values().any(|v| *v == Value::String("bad".to_owned())) {
            return Err(server(245, 16, "Conversion failed"));
        }
        let key = keys
            .iter()
            .map(|k| row.get(k).map(show).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("|");
        let rows = self.tables.entry(table.to_owned()).or_default();
        match rows.get_mut(&key) {
            Some(old) => old.extend(row),
            None => {
                rows.insert(key, row);
            }
        }
        Ok(())
    }

    fn exec(&mut self, sql: &str, args: &[Param]) -> Result<(), Error> {
        let unknown = || Error::Malformed(format!("fake: a statement it does not know: {sql}"));
        let mut sql = sql;
        if let Some(inner) = sql.strip_prefix("SET IDENTITY_INSERT ") {
            let start = inner.find(" ON; ").ok_or_else(unknown)?;
            let end = inner.rfind(" SET IDENTITY_INSERT ").ok_or_else(unknown)?;
            sql = inner
                .get(start.saturating_add(5)..end)
                .ok_or_else(unknown)?;
        }
        let drop_suffix = format!(" DROP TABLE {STAGE_TABLE};");
        let (sql, drop_stage) = match sql.strip_suffix(drop_suffix.as_str()) {
            Some(s) => (s, true),
            None => (sql, false),
        };
        let r = self.statement(sql, args);
        if drop_stage {
            self.stage.clear();
        }
        r
    }

    fn statement(&mut self, sql: &str, args: &[Param]) -> Result<(), Error> {
        let unknown = || Error::Malformed(format!("fake: a statement it does not know: {sql}"));
        let arg = |n: usize| args.get(n).map(|p| p.value.clone()).unwrap_or_default();
        if sql == "SET XACT_ABORT ON" || sql == "SELECT 1" || sql.starts_with("IF OBJECT_ID(@p1") {
            return Ok(());
        }
        if sql.starts_with("IF OBJECT_ID(N'tempdb") {
            self.stage.clear();
            return Ok(());
        }
        if let Some(rest) = sql.strip_prefix("MERGE INTO ") {
            let (table, rest) = rest
                .split_once(" WITH (HOLDLOCK) AS [t] USING ")
                .ok_or_else(unknown)?;
            let (source, rest) = rest.split_once(" AS [s]").ok_or_else(unknown)?;
            let (cols, rest) = match rest.strip_prefix(" (") {
                Some(r) => {
                    let (c, r) = r.split_once(") ON ").ok_or_else(unknown)?;
                    (split_cols(c), r)
                }
                None => (Vec::new(), rest.strip_prefix(" ON ").ok_or_else(unknown)?),
            };
            let on = rest.split(" WHEN").next().unwrap_or_default();
            let keys = on_keys(on.trim_end_matches(';'));
            if source == STAGE_TABLE {
                for r in self.stage.clone() {
                    self.upsert(table, &keys, r)?;
                }
                return Ok(());
            }
            if cols.is_empty() {
                return Err(unknown());
            }
            for (i, chunk) in args.chunks(cols.len()).enumerate() {
                if chunk.len() < cols.len() {
                    break;
                }
                let row = cols
                    .iter()
                    .enumerate()
                    .map(|(j, c)| (c.clone(), arg(i * cols.len() + j)))
                    .collect();
                self.upsert(table, &keys, row)?;
            }
            return Ok(());
        }
        if sql.starts_with("UPDATE [t] SET") {
            // The staged rows: the UPDATE and the INSERT after it as one.
            let (_, ins) = sql.split_once("; ").ok_or_else(unknown)?;
            return self.statement(ins, &[]);
        }
        if sql.starts_with("INSERT INTO") && sql.contains(STAGE_TABLE) {
            let rest = sql.strip_prefix("INSERT INTO ").ok_or_else(unknown)?;
            let (table, _) = rest.split_once(" (").ok_or_else(unknown)?;
            let (_, on) = rest.split_once(" AS [t] WHERE ").ok_or_else(unknown)?;
            let keys = on_keys(on.trim_end_matches(");"));
            for r in self.stage.clone() {
                self.upsert(table, &keys, r)?;
            }
            return Ok(());
        }
        if sql.starts_with("UPDATE") || sql.starts_with("IF NOT EXISTS") {
            // UPDATE-then-INSERT, a row each: the INSERT's columns and parameters, the key's
            // from the WHERE before it.
            let mut rest = sql;
            while let Some(at) = rest.find("INSERT INTO ") {
                let (head, tail) = rest.split_at(at);
                let wh = head
                    .rsplit_once("WHERE")
                    .map(|(_, w)| w)
                    .unwrap_or_default();
                let keys: Vec<String> = pairs(wh).into_iter().map(|(c, _)| c).collect();
                let tail = tail.strip_prefix("INSERT INTO ").ok_or_else(unknown)?;
                let (table, tail) = tail.split_once(" (").ok_or_else(unknown)?;
                let (list, tail) = tail.split_once(") VALUES (").ok_or_else(unknown)?;
                let (params, tail) = tail.split_once(");").ok_or_else(unknown)?;
                let mut row = FakeRow::new();
                for (c, p) in split_cols(list).into_iter().zip(params.split(", ")) {
                    let n: usize = p.trim_start_matches("@p").parse().map_err(|_| unknown())?;
                    row.insert(c, arg(n.saturating_sub(1)));
                }
                self.upsert(table, &keys, row)?;
                rest = tail;
            }
            return Ok(());
        }
        if let Some(rest) = sql.strip_prefix("DELETE FROM ") {
            let (table, rest) = rest.split_once(" WHERE (").ok_or_else(unknown)?;
            let first = rest.split(')').next().unwrap_or_default();
            let cols = pairs(first).len();
            if cols == 0 {
                return Err(unknown());
            }
            for chunk in args.chunks(cols) {
                if chunk
                    .iter()
                    .any(|p| p.value == Value::String("bad".to_owned()))
                {
                    return Err(server(245, 16, "Conversion failed"));
                }
                let k = chunk
                    .iter()
                    .map(|p| show(&p.value))
                    .collect::<Vec<_>>()
                    .join("|");
                if let Some(rows) = self.tables.get_mut(table) {
                    rows.remove(&k);
                }
            }
            return Ok(());
        }
        Err(unknown())
    }
}

/// A column list's names, `[s].` dropped.
fn split_cols(list: &str) -> Vec<String> {
    list.split(", ")
        .map(|c| c.trim().trim_start_matches("[s].").to_owned())
        .collect()
}

/// The key columns of a join, `[t].[c] = [s].[c] AND ...`.
fn on_keys(on: &str) -> Vec<String> {
    on.split(" AND ")
        .filter_map(|p| p.trim().strip_prefix("[t]."))
        .filter_map(|p| p.split_once(" = ").map(|(c, _)| c.to_owned()))
        .collect()
}

/// The `[c] = @pN` pairs of a condition.
fn pairs(s: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(at) = rest.find("] = @p") {
        let (head, tail) = rest.split_at(at);
        let col = head
            .rfind('[')
            .and_then(|i| head.get(i..))
            .unwrap_or_default();
        let digits: String = tail
            .trim_start_matches("] = @p")
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        out.push((format!("{col}]"), digits.parse().unwrap_or(0)));
        rest = tail.get(6..).unwrap_or_default();
    }
    out
}

struct FakeConn {
    f: Fake,
    broken: Arc<AtomicBool>,
}

impl FakeConn {
    fn broken_err(&self) -> Option<Error> {
        self.broken
            .load(Ordering::SeqCst)
            .then(|| Error::Broken("the connection broke".to_owned()))
    }
}

impl SinkConn for FakeConn {
    fn exec(&mut self, _: &Ctx, sql: &str, args: &[Param]) -> Result<u64, Error> {
        let mut st = self.f.st();
        st.log.push(sql.to_owned());
        if let Some(e) = self.broken_err() {
            return Err(e);
        }
        if let Err(e) = st.failing(sql, &self.broken) {
            st.abort();
            return Err(e);
        }
        let refused = st.null_refused.clone();
        if !refused.is_empty()
            && args
                .iter()
                .any(|p| p.value == Value::Null && p.ty == refused)
        {
            st.abort();
            return Err(server(
                257,
                16,
                &format!("Implicit conversion from data type {refused} is not allowed"),
            ));
        }
        let saved = st.tables.clone();
        if let Err(e) = st.exec(sql, args) {
            st.tables = saved;
            st.abort();
            return Err(e);
        }
        Ok(0)
    }

    fn query_all(
        &mut self,
        _: &Ctx,
        sql: &str,
        args: &[Param],
    ) -> Result<(Vec<Column>, Vec<Vec<Value>>), Error> {
        let mut st = self.f.st();
        st.log.push(sql.to_owned());
        if let Some(e) = self.broken_err() {
            return Err(e);
        }
        st.failing(sql, &self.broken)?;
        if sql == "SELECT XACT_STATE()" {
            let n = i64::from(st.in_tx);
            return Ok((Vec::new(), vec![vec![Value::Int(n)]]));
        }
        if let Some(t) = sql.strip_prefix("SELECT TOP 0 * FROM ") {
            return Ok((st.types.get(t).cloned().unwrap_or_default(), Vec::new()));
        }
        if let Some(rest) = sql.strip_prefix("SELECT [lineage], [position] FROM ") {
            let table = rest.split(' ').next().unwrap_or_default();
            let key = args.first().map(|p| show(&p.value)).unwrap_or_default();
            let Some(r) = st.tables.get(table).and_then(|t| t.get(&key)) else {
                return Ok((Vec::new(), Vec::new()));
            };
            let get = |c: &str| r.get(c).cloned().unwrap_or_default();
            return Ok((Vec::new(), vec![vec![get("[lineage]"), get("[position]")]]));
        }
        Err(Error::Malformed(format!(
            "fake: a query it does not know: {sql}"
        )))
    }

    fn begin(&mut self, _: &Ctx) -> Result<(), Error> {
        let mut st = self.f.st();
        st.log.push("BEGIN".to_owned());
        st.failing("BEGIN", &self.broken)?;
        st.snap = Some(st.tables.clone());
        st.in_tx = true;
        Ok(())
    }

    fn commit(&mut self, _: &Ctx) -> Result<(), Error> {
        let mut st = self.f.st();
        st.log.push("COMMIT".to_owned());
        st.failing("COMMIT", &self.broken)?;
        st.snap = None;
        st.in_tx = false;
        Ok(())
    }

    fn rollback(&mut self, _: &Ctx) -> Result<(), Error> {
        let mut st = self.f.st();
        st.log.push("ROLLBACK".to_owned());
        if st.in_tx {
            if let Some(s) = st.snap.take() {
                st.tables = s;
            }
        }
        st.snap = None;
        st.in_tx = false;
        Ok(())
    }

    fn bulk(
        &mut self,
        _: &Ctx,
        table: &str,
        columns: &[&str],
        rows: &mut dyn Iterator<Item = Vec<Value>>,
    ) -> Result<u64, BulkError> {
        let mut st = self.f.st();
        st.log.push(format!("BULK {table}"));
        st.failing("BULK", &self.broken).map_err(BulkError::Load)?;
        let cols: Vec<String> = columns
            .iter()
            .map(|c| crate::wire::bulk::quote_name(c))
            .collect();
        let mut loaded = Vec::new();
        let mut row_err = None;
        for r in rows {
            if r.iter().any(|v| *v == Value::String("toolong".to_owned())) {
                row_err = Some(Error::Refused("the column v: a string too long".to_owned()));
                break;
            }
            loaded.push(cols.iter().cloned().zip(r).collect::<FakeRow>());
        }
        if st.broken == "BULKCLOSE" {
            st.broken.clear();
            return Err(BulkError::Load(Error::Broken("the load broke".to_owned())));
        }
        let n = u64::try_from(loaded.len()).unwrap_or(u64::MAX);
        st.stage.extend(loaded);
        match row_err {
            Some(e) => Err(BulkError::Row(e)),
            None => Ok(n),
        }
    }

    fn broken(&self) -> bool {
        self.broken.load(Ordering::SeqCst)
    }

    /// Closes the connection, which rolls back its transaction.
    fn close(&mut self) {
        let mut st = self.f.st();
        if st.in_tx {
            if let Some(s) = st.snap.take() {
                st.tables = s;
            }
        }
        st.in_tx = false;
        st.snap = None;
    }
}
