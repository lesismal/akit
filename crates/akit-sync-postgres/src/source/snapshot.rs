//! The snapshot (I186, fit's I179 and its `sync/postgres/source_snapshot.go`): the tables read
//! whole, in chunks by key, each chunk in a `REPEATABLE READ` transaction that takes an exported
//! snapshot with `SET TRANSACTION SNAPSHOT`, `snapshot_parallel` at once, each reader a thread
//! and a connection of its own; the stream then starts at the point the snapshot was exported at,
//! so that what the snapshot has and what the stream brings meet exactly. A job reads the same
//! chunks through [`Chunker`], each in a transaction of its own.
//!
//! The snapshot is the slot's, exported when the run makes the slot (its connection idle while
//! the tables are read), or a temporary slot's, made on a replication connection of its own
//! beside a slot that exists. Its progress is in the position, byte for byte fit's:
//! `{"lsn": <the stream's start>, "snapshot": {"id", "tables": [{"name", "chunks"}], "done":
//! "0-41,43", "at": [{"chunk", "key"}]}}`, on each chunk's last record and on one in every 100,
//! the snapshot's very last record carrying `{"lsn"}` alone. A run that fails keeps a temporary
//! slot's connection, and so its snapshot, for five minutes, for the next run to resume in; a
//! snapshot gone (the connection closed, or the server's 22023) reads the tables not finished
//! again from a new one, and says so.
//!
//! Nothing here runs on an akio I/O thread: the run's thread plans, the readers are threads of
//! the run's own, their connections blocking ones over akit-sync-net.

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use akit_config::sync::split_table;
use akit_config::value::{Value as J, parse};
use akit_observe::logger::{Level, Logger};
use akit_sync::json::append_string;
use akit_sync::{Chunk, Chunker, Ctx, Field, MAX_CHUNKS, Op, Record, Run, Stopped, Value};

use super::values::decode_text;
use super::{PgSource, ReplConn, Setup, SqlConn, SqlDialer, lock, query, text};
use crate::wire::{
    Field as Column, Lsn, QueryResult, Slot, SlotOptions, Snapshot, quote_identifier, quote_literal,
};

/// How long the exporter of a snapshot a run failed in is kept for the next run (fit's
/// `holdFor`).
pub(crate) const HOLD_FOR: Duration = Duration::from_secs(300);
/// About how much one `FETCH` brings, below the connection's bound of 64 MiB on a query's rows.
const FETCH_BYTES: u128 = 16 << 20;
/// How often a record of a chunk carries the snapshot's position, besides each chunk's last.
const POSITION_EVERY: usize = 100;
/// An exported snapshot no longer there: its connection has ended (fit's `errSnapshotGone`).
pub(crate) const GONE: &str =
    "postgres: the exported snapshot is gone with the connection that exported it";

/// A published table's column list and row filter (PostgreSQL 15 and later).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PubTable {
    pub(crate) cols: Vec<String>,
    pub(crate) filter: String,
}

impl PubTable {
    /// Of a row of `pg_publication_tables`: `schemaname, tablename, attnames, rowfilter`.
    pub(crate) fn of(r: &[Option<Vec<u8>>]) -> PubTable {
        let mut p = PubTable::default();
        if let Some(Some(b)) = r.get(2) {
            if let Value::Array(a) = decode_text(1003, &String::from_utf8_lossy(b)) {
                for v in a {
                    if let Value::String(s) = v {
                        p.cols.push(s);
                    }
                }
            }
        }
        p.filter = text(r, 3);
        p
    }
}

/// A table as the snapshot reads it (fit's `tableInfo`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TableInfo {
    pub(crate) ns: String,
    schema: String,
    name: String,
    /// The columns read, in the table's order, as pgoutput sends them: generated ones left out,
    /// a publication's column list keeping its own.
    pub(crate) cols: Vec<String>,
    /// The record's key columns, as the stream keys the table's changes: the primary key, or
    /// the replica identity's.
    pub(crate) key: Vec<usize>,
    /// The columns the table is read in the order of and split by: a unique key without nulls;
    /// none reads it whole, in one chunk.
    pub(crate) order: Vec<usize>,
    /// The publication's row filter (15+).
    pub(crate) filter: String,
}

/// The tables a snapshot or a job reads, by name.
pub(crate) type Tables = BTreeMap<String, Arc<TableInfo>>;

/// A key of a table's order, its columns as text.
pub(crate) type Key = Vec<String>;

/// A key as JSON, an array of strings (Go's `json.Marshal` of a `[]string`).
pub(crate) fn key_json(k: &[String]) -> String {
    let mut b = String::from("[");
    for (i, s) in k.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        append_string(&mut b, s);
    }
    b.push(']');
    b
}

/// `v` as compact JSON.
fn compact(v: &J, b: &mut String) {
    match v {
        J::Null => b.push_str("null"),
        J::Bool(t) => b.push_str(if *t { "true" } else { "false" }),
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
        J::Object(m) => {
            b.push('{');
            for (i, (k, e)) in m.iter().enumerate() {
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

/// A key of `ns` of a JSON value: an array of strings.
fn key_of(v: &J, ns: &str) -> Result<Key, String> {
    let bad = || {
        let mut s = String::new();
        compact(v, &mut s);
        format!("postgres: {s} is not a key of {ns}")
    };
    let J::Array(a) = v else {
        return Err(bad());
    };
    a.iter()
        .map(|e| match e {
            J::String(s) => Ok(s.clone()),
            _ => Err(bad()),
        })
        .collect()
}

/// A key of `ns` of its JSON text.
fn parse_key(s: &str, ns: &str) -> Result<Key, String> {
    let v = parse(s).map_err(|_| format!("postgres: {s} is not a key of {ns}"))?;
    key_of(&v, ns)
}

impl TableInfo {
    /// A table's, from the catalog: its replica identity (`d`, `n`, `f` or `i`), primary key,
    /// replica identity index and columns, and the publication's column list and row filter.
    pub(crate) fn new(
        ns: &str,
        ident: &str,
        pk: &[String],
        ri: &[String],
        cols: &[String],
        publ: Option<&PubTable>,
    ) -> TableInfo {
        let (schema, name) = split_table(ns);
        let mut t = TableInfo {
            ns: ns.to_owned(),
            schema: schema.to_owned(),
            name: name.to_owned(),
            filter: publ.map(|p| p.filter.clone()).unwrap_or_default(),
            ..TableInfo::default()
        };
        for c in cols {
            if publ.is_none_or(|p| p.cols.is_empty() || p.cols.contains(c)) {
                t.cols.push(c.clone());
            }
        }
        let index = |names: &[String]| -> Vec<usize> {
            let mut out = Vec::with_capacity(names.len());
            for n in names {
                match t.cols.iter().position(|c| c == n) {
                    Some(i) => out.push(i),
                    None => return Vec::new(),
                }
            }
            out
        };
        // As the stream's relation: the identity index's columns, in the table's order, with
        // USING INDEX; the primary key otherwise; every column with FULL and no primary key.
        if ident == "i" && !ri.is_empty() {
            t.order = index(ri);
            t.key = t.order.clone();
            t.key.sort_unstable();
        } else if !pk.is_empty() {
            t.key = index(pk);
            t.order = t.key.clone();
        } else if ident == "f" {
            t.key = (0..t.cols.len()).collect();
        }
        t
    }

    fn from(&self) -> String {
        format!(
            "{}.{}",
            quote_identifier(&self.schema),
            quote_identifier(&self.name)
        )
    }

    fn columns(&self, idx: &[usize]) -> String {
        idx.iter()
            .map(|&c| quote_identifier(self.cols.get(c).map_or("", String::as_str)))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn order_cols(&self) -> String {
        self.columns(&self.order)
    }

    /// The table's row filter and the bounds of the order's key: `lo` and `after` lower
    /// bounds, included and not, `hi` an upper one, not included.
    pub(crate) fn where_(
        &self,
        lo: Option<&[String]>,
        hi: Option<&[String]>,
        after: Option<&[String]>,
    ) -> Result<String, String> {
        let mut conds = Vec::new();
        if !self.filter.is_empty() {
            conds.push(format!("({})", self.filter));
        }
        for (v, op) in [(lo, ">="), (hi, "<"), (after, ">")] {
            let Some(v) = v else { continue };
            if v.len() != self.order.len() {
                return Err(format!(
                    "postgres: {} is not a key of {}",
                    key_json(v),
                    self.ns
                ));
            }
            // Literals of no type take the columns' types; the comparison of rows is the
            // order's.
            let lits: Vec<String> = v.iter().map(|s| quote_literal(s)).collect();
            conds.push(format!(
                "({}) {op} ({})",
                self.order_cols(),
                lits.join(", ")
            ));
        }
        if conds.is_empty() {
            return Ok(String::new());
        }
        Ok(format!(" WHERE {}", conds.join(" AND ")))
    }

    /// A row's record, and the order's key of it.
    pub(crate) fn record(
        &self,
        fields: &[Column],
        row: &[Option<Vec<u8>>],
    ) -> (Record, Option<Key>) {
        let vals: Vec<Value> = row
            .iter()
            .enumerate()
            .map(|(i, v)| match v {
                None => Value::Null,
                Some(b) => decode_text(
                    fields.get(i).map_or(0, |f| f.type_oid),
                    &String::from_utf8_lossy(b),
                ),
            })
            .collect();
        let name = |i: usize| self.cols.get(i).cloned().unwrap_or_default();
        let mut rec = Record::default();
        "postgres".clone_into(&mut rec.source);
        rec.namespace.clone_from(&self.ns);
        rec.op = Some(Op::Insert);
        if !self.key.is_empty() {
            rec.key = Value::Map(
                self.key
                    .iter()
                    .map(|&c| Field::new(name(c), vals.get(c).cloned().unwrap_or_default()))
                    .collect(),
            );
        }
        rec.after = Value::Map(
            vals.into_iter()
                .enumerate()
                .map(|(i, v)| Field::new(name(i), v))
                .collect(),
        );
        let key = (!self.order.is_empty()).then(|| {
            self.order
                .iter()
                .map(|&c| {
                    row.get(c)
                        .and_then(Option::as_deref)
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .unwrap_or_default()
                })
                .collect()
        });
        (rec, key)
    }
}

/// A chunk of a table as planned: its bounds and the rows reckoned.
type Planned = (Option<Key>, Option<Key>, i64);

/// Reads a chunk of `t`, from `lo` to before `hi`, after `after` when set, in a `REPEATABLE
/// READ` transaction, in the exported snapshot `snap` when set; each record goes to `each` with
/// its order's key (fit's `readChunk`).
fn read_chunk(
    c: &mut dyn SqlConn,
    snap: Option<&str>,
    t: &TableInfo,
    lo: Option<&[String]>,
    hi: Option<&[String]>,
    after: Option<&[String]>,
    each: &mut dyn FnMut(Record, Option<Key>) -> Result<(), String>,
) -> Result<(), String> {
    // A table without an order is read whole, again.
    let after = if t.order.is_empty() { None } else { after };
    let wh = t.where_(lo, hi, after)?;
    let order = if t.order.is_empty() {
        String::new()
    } else {
        format!(" ORDER BY {}", t.order_cols())
    };
    c.simple_query("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .map_err(|e| e.to_string())?;
    if let Some(s) = snap {
        if let Err(e) = c.simple_query(&format!("SET TRANSACTION SNAPSHOT {}", quote_literal(s))) {
            if e.server().is_some_and(|x| x.code == "22023") {
                return Err(format!("{GONE}: {e}"));
            }
            return Err(e.to_string());
        }
    }
    let all: Vec<usize> = (0..t.cols.len()).collect();
    c.simple_query(&format!(
        "DECLARE akit_snapshot NO SCROLL CURSOR FOR SELECT {} FROM {}{wh}{order}",
        t.columns(&all),
        t.from()
    ))
    .map_err(|e| format!("postgres: reading {}: {e}", t.ns))?;
    let mut n: u128 = 100;
    loop {
        let res = c
            .simple_query(&format!("FETCH {n} FROM akit_snapshot"))
            .map_err(|e| format!("postgres: reading {}: {e}", t.ns))?;
        let Some(QueryResult { fields, rows, .. }) = res.into_iter().next() else {
            break;
        };
        if rows.is_empty() {
            break;
        }
        let count = rows.len();
        let mut size: u128 = 0;
        for row in rows {
            if row.len() != t.cols.len() || fields.len() != t.cols.len() {
                return Err(format!(
                    "postgres: reading {}: a row of {} columns for {}",
                    t.ns,
                    row.len().min(fields.len()),
                    t.cols.len()
                ));
            }
            for v in &row {
                let l = v.as_ref().map_or(0, Vec::len);
                size = size
                    .saturating_add(u128::try_from(l).unwrap_or(u128::MAX))
                    .saturating_add(4);
            }
            let (rec, key) = t.record(&fields, &row);
            each(rec, key)?;
        }
        // As many rows as fit in FETCH_BYTES at the size of these, 1 to 1000.
        let count = u128::try_from(count).unwrap_or(1);
        n = FETCH_BYTES
            .saturating_mul(count)
            .checked_div(size)
            .unwrap_or(1000)
            .clamp(1, 1000);
    }
    c.simple_query("COMMIT").map_err(|e| e.to_string())?;
    Ok(())
}

/// A chunk of the snapshot's plan.
#[derive(Debug, Clone)]
pub(crate) struct SnapChunk {
    pub(crate) t: Arc<TableInfo>,
    pub(crate) lo: Option<Key>,
    pub(crate) hi: Option<Key>,
}

/// A snapshot exported at a point of the WAL (fit's `exporter`): the run's own connection
/// having made the slot (no connection here), or a connection of its own holding a temporary
/// slot, which goes with it.
pub(crate) struct Exporter {
    pub(crate) id: String,
    pub(crate) lsn: Lsn,
    conn: Option<Box<dyn ReplConn>>,
    /// The connection's context, ended with the exporter.
    ctx: Option<Ctx>,
    /// The snapshot's plan, kept with a held exporter.
    pub(crate) plan: Vec<SnapChunk>,
}

impl std::fmt::Debug for Exporter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Exporter")
            .field("id", &self.id)
            .field("lsn", &self.lsn)
            .field("conn", &self.conn.is_some())
            .finish_non_exhaustive()
    }
}

impl Exporter {
    /// The snapshot the run's slot exported as it was made.
    fn of_slot(s: &Slot) -> Exporter {
        Exporter {
            id: s.snapshot_name.clone(),
            lsn: s.consistent_point,
            conn: None,
            ctx: None,
            plan: Vec::new(),
        }
    }

    /// An exporter holding `conn`, for the tests.
    #[cfg(test)]
    pub(crate) fn with_conn(id: &str, conn: Box<dyn ReplConn>) -> Exporter {
        Exporter {
            id: id.to_owned(),
            lsn: Lsn(0),
            conn: Some(conn),
            ctx: None,
            plan: Vec::new(),
        }
    }
}

impl Drop for Exporter {
    fn drop(&mut self) {
        drop(self.conn.take());
        if let Some(c) = &self.ctx {
            c.cancel();
        }
    }
}

/// The exporter a failed run left, for the next (fit's `held`), and its generation: each hold
/// and each take moves it on, so that a hold's timer drops only its own.
#[derive(Debug, Default)]
pub(crate) struct Held {
    pub(crate) m: Mutex<(Option<Exporter>, u64)>,
    cv: Condvar,
}

impl Held {
    /// Drops the exporter of generation `generation` once `d` has passed, unless it was taken
    /// or replaced before.
    fn expire(&self, generation: u64, d: Duration) {
        let until = Instant::now().checked_add(d);
        let mut g = lock(&self.m);
        loop {
            if g.1 != generation {
                return;
            }
            let left = until.map_or(d, |u| u.saturating_duration_since(Instant::now()));
            if left.is_zero() {
                let e = g.0.take();
                g.1 = g.1.wrapping_add(1);
                drop(g);
                drop(e);
                return;
            }
            g = self
                .cv
                .wait_timeout(g, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// A table of the snapshot's progress: its name and its chunks' count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SnapTable {
    pub(crate) name: String,
    pub(crate) chunks: i64,
}

/// A snapshot's progress in the position (fit's `snapshotState`): the exported snapshot, the
/// tables in the order read with their chunks' counts, the chunks done, and where those under
/// way are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SnapshotState {
    pub(crate) id: String,
    pub(crate) tables: Vec<SnapTable>,
    pub(crate) done: String,
    pub(crate) at: Vec<(i64, Key)>,
}

/// A number of a position's, as Go reads one into an `int`.
fn int_of(v: &J, what: &str) -> Result<i64, String> {
    match v {
        J::Number(n) => n
            .parse::<i64>()
            .map_err(|_| format!("the snapshot's {what} {n} is not an integer")),
        J::Null => Ok(0),
        _ => Err(format!("the snapshot's {what} is not a number")),
    }
}

/// The members of an object, `None` for null.
fn members(v: J, what: &str) -> Result<Option<Vec<(String, J)>>, String> {
    match v {
        J::Object(m) => Ok(Some(m)),
        J::Null => Ok(None),
        _ => Err(format!("the snapshot's {what} is not an object")),
    }
}

/// The items of an array, none for null.
fn items(v: J, what: &str) -> Result<Vec<J>, String> {
    match v {
        J::Array(a) => Ok(a),
        J::Null => Ok(Vec::new()),
        _ => Err(format!("the snapshot's {what} is not an array")),
    }
}

impl SnapshotState {
    /// Of the position's `snapshot`: `None` for null. Members' names are matched without case,
    /// as Go's `json.Unmarshal` matches them.
    pub(crate) fn of(v: J) -> Result<Option<SnapshotState>, String> {
        let Some(m) = members(v, "progress")? else {
            return Ok(None);
        };
        let mut st = SnapshotState::default();
        for (k, v) in m {
            if k.eq_ignore_ascii_case("id") {
                match v {
                    J::String(s) => st.id = s,
                    J::Null => {}
                    _ => return Err("the snapshot's id is not a string".into()),
                }
            } else if k.eq_ignore_ascii_case("done") {
                match v {
                    J::String(s) => st.done = s,
                    J::Null => {}
                    _ => return Err("the snapshot's chunks done are not a string".into()),
                }
            } else if k.eq_ignore_ascii_case("tables") {
                for t in items(v, "tables")? {
                    let mut tb = SnapTable::default();
                    for (k, v) in members(t, "table")?.unwrap_or_default() {
                        if k.eq_ignore_ascii_case("name") {
                            if let J::String(s) = v {
                                tb.name = s;
                            }
                        } else if k.eq_ignore_ascii_case("chunks") {
                            tb.chunks = int_of(&v, "chunks")?;
                        }
                    }
                    st.tables.push(tb);
                }
            } else if k.eq_ignore_ascii_case("at") {
                for a in items(v, "chunks under way")? {
                    let (mut chunk, mut key) = (0, Vec::new());
                    for (k, v) in members(a, "chunk under way")?.unwrap_or_default() {
                        if k.eq_ignore_ascii_case("chunk") {
                            chunk = int_of(&v, "chunk")?;
                        } else if k.eq_ignore_ascii_case("key") {
                            key = key_of(&v, "the snapshot's chunk")?;
                        }
                    }
                    st.at.push((chunk, key));
                }
            }
        }
        Ok(Some(st))
    }

    /// Appends it as fit's `json.Marshal` writes it.
    fn write(&self, b: &mut String) {
        b.push_str("{\"id\":");
        append_string(b, &self.id);
        b.push_str(",\"tables\":");
        if self.tables.is_empty() {
            b.push_str("null");
        } else {
            b.push('[');
            for (i, t) in self.tables.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                b.push_str("{\"name\":");
                append_string(b, &t.name);
                b.push_str(&format!(",\"chunks\":{}}}", t.chunks));
            }
            b.push(']');
        }
        if !self.done.is_empty() {
            b.push_str(",\"done\":");
            append_string(b, &self.done);
        }
        if !self.at.is_empty() {
            b.push_str(",\"at\":[");
            for (i, (c, k)) in self.at.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                b.push_str(&format!("{{\"chunk\":{c},\"key\":{}}}", key_json(k)));
            }
            b.push(']');
        }
        b.push('}');
    }

    /// The tables not every chunk of which is done (fit's `unfinished`).
    pub(crate) fn unfinished(&self) -> Result<Vec<String>, String> {
        let n = self.tables.iter().fold(0usize, |n, t| {
            n.saturating_add(usize::try_from(t.chunks.max(0)).unwrap_or(usize::MAX))
        });
        let done = ranges(&self.done, n)?;
        let mut out = Vec::new();
        let mut i = 0usize;
        for t in &self.tables {
            let c = usize::try_from(t.chunks.max(0)).unwrap_or(usize::MAX);
            let end = i.saturating_add(c);
            if c == 0 || !covered(&done, i, end) {
                out.push(t.name.clone());
            }
            i = end;
        }
        Ok(out)
    }
}

/// The position: `{"lsn"}`, with the snapshot's progress when it has one.
pub(crate) fn position(lsn: Lsn, st: Option<&SnapshotState>) -> String {
    let mut b = String::from("{\"lsn\":");
    append_string(&mut b, &lsn.to_string());
    if let Some(st) = st {
        b.push_str(",\"snapshot\":");
        st.write(&mut b);
    }
    b.push('}');
    b
}

/// Writes the indexes set, as `0-41,43` (fit's `formatRanges`).
pub(crate) fn format_ranges(set: &[bool]) -> String {
    let mut b = String::new();
    let mut i = 0;
    while i < set.len() {
        if !set.get(i).copied().unwrap_or(false) {
            i = i.saturating_add(1);
            continue;
        }
        let mut j = i;
        while set.get(j.saturating_add(1)).copied().unwrap_or(false) {
            j = j.saturating_add(1);
        }
        if !b.is_empty() {
            b.push(',');
        }
        b.push_str(&i.to_string());
        if j > i {
            b.push('-');
            b.push_str(&j.to_string());
        }
        i = j.saturating_add(1);
    }
    b
}

/// The ranges of [`format_ranges`]'s, of `n` indexes, each `(lo, hi)` included.
fn ranges(s: &str, n: usize) -> Result<Vec<(usize, usize)>, String> {
    let mut out = Vec::new();
    if s.is_empty() {
        return Ok(out);
    }
    let bad = || format!("postgres: the snapshot's chunks done {s:?}");
    for part in s.split(',') {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a, Some(b)),
            None => (part, None),
        };
        let lo: usize = a.parse().map_err(|_| bad())?;
        let hi: usize = match b {
            Some(b) => b.parse().map_err(|_| bad())?,
            None => lo,
        };
        if hi < lo || hi >= n {
            return Err(bad());
        }
        out.push((lo, hi));
    }
    Ok(out)
}

/// Reads [`format_ranges`]'s, of `n` indexes (fit's `parseRanges`).
pub(crate) fn parse_ranges(s: &str, n: usize) -> Result<Vec<bool>, String> {
    let mut set = vec![false; n];
    for (lo, hi) in ranges(s, n)? {
        for v in set.iter_mut().take(hi.saturating_add(1)).skip(lo) {
            *v = true;
        }
    }
    Ok(set)
}

/// Whether `ranges` cover every index from `lo` to before `hi`.
fn covered(ranges: &[(usize, usize)], lo: usize, hi: usize) -> bool {
    let mut sorted = ranges.to_vec();
    sorted.sort_unstable();
    let mut next = lo;
    for (a, b) in sorted {
        if next >= hi {
            break;
        }
        if a > next {
            return false;
        }
        next = next.max(b.saturating_add(1));
    }
    next >= hi
}

impl PgSource {
    /// Keeps `e` for the next run, for `hold_for` at most (fit's `hold`).
    pub(crate) fn hold(&self, e: Exporter) {
        let generation = {
            let mut g = lock(&self.held.m);
            let old = g.0.replace(e);
            g.1 = g.1.wrapping_add(1);
            let generation = g.1;
            drop(g);
            drop(old);
            generation
        };
        self.held.cv.notify_all();
        let (held, d) = (Arc::clone(&self.held), self.hold_for);
        // Without a timer's thread, it is kept until the next run or the source's end.
        let _ = std::thread::Builder::new()
            .name("akit-sync-pgsnap-hold".into())
            .spawn(move || held.expire(generation, d));
    }

    /// The exporter held, no longer held.
    pub(crate) fn take_held(&self) -> Option<Exporter> {
        let e = {
            let mut g = lock(&self.held.m);
            g.1 = g.1.wrapping_add(1);
            g.0.take()
        };
        self.held.cv.notify_all();
        e
    }

    /// Closes an exporter held (fit's `dropHeld` and `Cleanup`).
    pub(crate) fn drop_held(&self) {
        drop(self.take_held());
    }

    /// Takes a new snapshot: a temporary slot, made on a replication connection of its own,
    /// exports it at its consistent point; the slot goes with the connection. The connection
    /// outlives the run that made it when the run fails, so it has a context of its own, ended
    /// with the run's only while the slot is made.
    fn export(&self, run_ctx: &Ctx) -> Result<Exporter, String> {
        let ectx = Ctx::new();
        let hook = {
            let e = ectx.clone();
            run_ctx.on_cancel(move || e.cancel())
        };
        let res = (|| {
            let mut c = (self.dial)(&ectx)?;
            let mut b = [0u8; 6];
            akio_crypto::rand::fill_random(&mut b)
                .map_err(|e| format!("postgres: a temporary slot's name: {e}"))?;
            let name: String = b.iter().map(|x| format!("{x:02x}")).collect();
            let o = SlotOptions {
                temporary: true,
                plugin: "pgoutput".into(),
                snapshot: Snapshot::Export,
            };
            let slot = c
                .create_replication_slot(&format!("akit_snapshot_{name}"), &o)
                .map_err(|e| format!("postgres: a temporary slot for the snapshot: {e}"))?;
            Ok(Exporter {
                id: slot.snapshot_name,
                lsn: slot.consistent_point,
                conn: Some(c),
                ctx: Some(ectx.clone()),
                plan: Vec::new(),
            })
        })();
        if let Some(k) = hook {
            run_ctx.forget(k);
        }
        if res.is_err() {
            ectx.cancel();
        }
        res
    }

    /// Splits a table into chunks of `chunk_rows` rows by its order's key, at most `room` of
    /// them: the bounds are the keys of every `chunk_rows`-th row, found in one pass over the
    /// key's index (fit's `planTable`).
    fn plan_table(
        &self,
        c: &mut dyn SqlConn,
        t: &TableInfo,
        room: usize,
    ) -> Result<Vec<Planned>, String> {
        let wh = t.where_(None, None, None)?;
        let rows = query(c, &format!("SELECT count(*) FROM {}{wh}", t.from()))
            .map_err(|e| format!("postgres: counting {}: {e}", t.ns))?;
        let n: i64 = match rows.first() {
            Some(r) if rows.len() == 1 && r.len() == 1 => text(r, 0).parse().unwrap_or(0),
            _ => 0,
        };
        let room = i64::try_from(room.max(1)).unwrap_or(i64::MAX);
        let per = self
            .chunk_rows
            .max(
                n.saturating_add(room.saturating_sub(1))
                    .checked_div(room)
                    .unwrap_or(n),
            )
            .max(1);
        if t.order.is_empty() || n <= per {
            return Ok(vec![(None, None, n)]);
        }
        let cols = t.order_cols();
        let rows = query(
            c,
            &format!(
                "SELECT {cols} FROM (SELECT {cols}, row_number() OVER (ORDER BY {cols}) AS akit_rn FROM {}{wh}) akit_s WHERE akit_rn % {per} = 1 AND akit_rn > 1 ORDER BY {cols}",
                t.from()
            ),
        )
        .map_err(|e| format!("postgres: splitting {}: {e}", t.ns))?;
        let mut plan: Vec<Planned> = Vec::with_capacity(rows.len().saturating_add(1));
        let mut lo: Option<Key> = None;
        for r in &rows {
            let hi: Key = (0..r.len()).map(|i| text(r, i)).collect();
            plan.push((lo.replace(hi.clone()), Some(hi), per));
        }
        let made = i64::try_from(plan.len()).unwrap_or(i64::MAX);
        let rest = n.saturating_sub(per.saturating_mul(made)).max(0);
        plan.push((lo, None, rest));
        Ok(plan)
    }

    /// Plans the tables' chunks in the exported snapshot `snap` (fit's `planSnapshot`).
    fn plan_snapshot(
        &self,
        run_ctx: &Ctx,
        snap: &str,
        tables: &[Arc<TableInfo>],
    ) -> Result<Vec<SnapChunk>, String> {
        let mut c = (self.dial_sql)(run_ctx)?;
        c.simple_query(&format!(
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; SET TRANSACTION SNAPSHOT {}",
            quote_literal(snap)
        ))
        .map_err(|e| e.to_string())?;
        let mut plan = Vec::new();
        for t in tables {
            for (lo, hi, _) in self.plan_table(c.as_mut(), t, MAX_CHUNKS)? {
                plan.push(SnapChunk {
                    t: Arc::clone(t),
                    lo,
                    hi,
                });
            }
        }
        c.simple_query("COMMIT").map_err(|e| e.to_string())?;
        Ok(plan)
    }

    /// Reads the tables before the stream, and returns where the stream starts, and whether
    /// the snapshot saved its start (fit's `snapshot`). A new snapshot is the slot's just made,
    /// or a temporary slot's: the stream starts at its point, exactly after it. A snapshot
    /// under way resumes in its exported snapshot when this source still holds it (the run
    /// before failed); otherwise the tables it had not finished are read again from a new one,
    /// and the stream starts at the first one's point, replaying over them the changes between
    /// the two.
    pub(super) fn snapshot(
        &self,
        run_ctx: &Ctx,
        run: &Run<'_>,
        st: &Setup,
        mut from: Lsn,
        prev: Option<SnapshotState>,
    ) -> Result<(Lsn, bool), String> {
        let held = self.take_held();
        let (mut exp, plan, done, at) = match (&prev, held) {
            (Some(p), Some(mut h)) if h.id == p.id => {
                let plan = std::mem::take(&mut h.plan);
                let done = parse_ranges(&p.done, plan.len())?;
                let at: BTreeMap<usize, Key> =
                    p.at.iter()
                        .filter_map(|(c, k)| {
                            usize::try_from(*c)
                                .ok()
                                .filter(|c| *c < plan.len())
                                .map(|c| (c, k.clone()))
                        })
                        .collect();
                (h, plan, done, at)
            }
            (_, held) => {
                drop(held);
                let mut tables: Vec<String> = st.tables.keys().cloned().collect();
                if let Some(p) = &prev {
                    tables = p
                        .unfinished()?
                        .into_iter()
                        .filter(|t| st.tables.contains_key(t))
                        .collect();
                    if !tables.is_empty() {
                        akit_observe::logger::log(
                            Logger::Sync,
                            Level::Warn,
                            format_args!(
                                "sync postgres: the snapshot {} is gone with the run that exported it: {} read again from a new snapshot, and the changes since {from} replayed over them, which sinks writing by key converge on",
                                p.id,
                                tables.join(", ")
                            ),
                        );
                    }
                }
                if tables.is_empty() {
                    if prev.is_none() {
                        if let Some(s) = &st.slot {
                            from = s.consistent_point;
                        }
                    }
                    return Ok((from, false));
                }
                let exp = match &st.slot {
                    Some(s) if prev.is_none() && !s.snapshot_name.is_empty() => {
                        Exporter::of_slot(s)
                    }
                    _ => self.export(run_ctx)?,
                };
                if prev.is_none() {
                    from = exp.lsn;
                }
                let infos: Vec<Arc<TableInfo>> = tables
                    .iter()
                    .filter_map(|t| st.tables.get(t).cloned())
                    .collect();
                let plan = self.plan_snapshot(run_ctx, &exp.id, &infos)?;
                let done = vec![false; plan.len()];
                (exp, plan, done, BTreeMap::new())
            }
        };
        let res = {
            let sr = SnapRun::new(&plan, from, &exp.id, run, done, at);
            // A new snapshot's start, none of it read, is the pipeline's checkpoint before its
            // first record: a run killed before the next reads the tables again from another
            // snapshot and streams from this one's point, replaying the changes between the two
            // over it, rather than from the other's, which would lose them.
            run.save_start(&sr.position_now())?;
            let sctx = run_ctx.child();
            let res = sr.run(&sctx, &self.dial_sql, self.parallel);
            sctx.cancel();
            res
        };
        match res {
            Ok(()) => Ok((from, true)),
            Err(e) if exp.conn.is_some() && !e.starts_with(GONE) => {
                exp.plan = plan;
                self.hold(exp);
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    /// The tables a job reads, kept for its chunks; `again` reads them anew.
    fn job_tables(&self, c: &mut dyn SqlConn, again: bool) -> Result<Arc<Tables>, String> {
        if !again {
            if let Some(t) = lock(&self.job_tables).clone() {
                return Ok(t);
            }
        }
        let st = self.publication(c, false, true)?;
        let t = Arc::new(st.tables);
        *lock(&self.job_tables) = Some(Arc::clone(&t));
        Ok(t)
    }

    /// Forgets the tables a job read, for the tests.
    #[cfg(test)]
    pub(crate) fn forget_job_tables(&self) {
        *lock(&self.job_tables) = None;
    }
}

/// How far a snapshot's reading has come.
#[derive(Debug)]
struct Progress {
    done: Vec<bool>,
    at: BTreeMap<usize, Key>,
    next: usize,
    since: usize,
}

/// Reads a snapshot's chunks, several at once, each record handed on once the next of its
/// chunk is read, so that a chunk's last carries a position saying the chunk is done, and the
/// snapshot's very last one the stream's start alone (fit's `snapRun`).
struct SnapRun<'a, 'r> {
    plan: &'a [SnapChunk],
    lsn: Lsn,
    id: &'a str,
    tables: Vec<SnapTable>,
    run: &'a Run<'r>,
    p: Mutex<Progress>,
}

impl<'a, 'r> SnapRun<'a, 'r> {
    fn new(
        plan: &'a [SnapChunk],
        lsn: Lsn,
        id: &'a str,
        run: &'a Run<'r>,
        done: Vec<bool>,
        at: BTreeMap<usize, Key>,
    ) -> SnapRun<'a, 'r> {
        let mut tables: Vec<SnapTable> = Vec::new();
        let mut last: Option<&Arc<TableInfo>> = None;
        for c in plan {
            if last.is_none_or(|l| !Arc::ptr_eq(l, &c.t)) {
                tables.push(SnapTable {
                    name: c.t.ns.clone(),
                    chunks: 0,
                });
            }
            if let Some(t) = tables.last_mut() {
                t.chunks = t.chunks.saturating_add(1);
            }
            last = Some(&c.t);
        }
        SnapRun {
            plan,
            lsn,
            id,
            tables,
            run,
            p: Mutex::new(Progress {
                done,
                at,
                next: 0,
                since: 0,
            }),
        }
    }

    /// Reads the chunks not done, `parallel` at once, each reader a thread with a connection of
    /// its own; the first error ends the others' (through `ctx`) and is returned.
    fn run(&self, ctx: &Ctx, dial: &SqlDialer, parallel: usize) -> Result<(), String> {
        let first: Mutex<Option<String>> = Mutex::new(None);
        let fail = |e: String| {
            lock(&first).get_or_insert(e);
            ctx.cancel();
        };
        std::thread::scope(|sc| {
            for n in 0..parallel.min(self.plan.len()).max(1) {
                let fail = &fail;
                let h = std::thread::Builder::new()
                    .name(format!("akit-sync-pgsnap-{n}"))
                    .spawn_scoped(sc, move || {
                        if let Err(e) = self.reader(ctx, dial) {
                            fail(e);
                        }
                    });
                if let Err(e) = h {
                    fail(format!("postgres: starting a snapshot reader: {e}"));
                    break;
                }
            }
        });
        match lock(&first).take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// One reader: chunk after chunk, on a connection made for the first.
    fn reader(&self, ctx: &Ctx, dial: &SqlDialer) -> Result<(), String> {
        let mut c: Option<Box<dyn SqlConn>> = None;
        while let Some((i, after)) = self.take(ctx) {
            let conn = match &mut c {
                Some(c) => c,
                None => c.insert(dial(ctx)?),
            };
            self.read(conn.as_mut(), i, after)?;
        }
        Ok(())
    }

    /// The next chunk not done, and where to resume it.
    fn take(&self, ctx: &Ctx) -> Option<(usize, Option<Key>)> {
        if ctx.is_done() {
            return None;
        }
        let mut p = lock(&self.p);
        while p.next < self.plan.len() && p.done.get(p.next).copied().unwrap_or(true) {
            p.next = p.next.saturating_add(1);
        }
        if p.next >= self.plan.len() {
            return None;
        }
        let i = p.next;
        p.next = p.next.saturating_add(1);
        Some((i, p.at.get(&i).cloned()))
    }

    fn read(&self, c: &mut dyn SqlConn, i: usize, after: Option<Key>) -> Result<(), String> {
        let Some(ch) = self.plan.get(i) else {
            return Ok(());
        };
        let mut held: Option<(Record, Option<Key>)> = None;
        read_chunk(
            c,
            Some(self.id),
            &ch.t,
            ch.lo.as_deref(),
            ch.hi.as_deref(),
            after.as_deref(),
            &mut |rec, key| {
                if let Some((r, k)) = held.replace((rec, key)) {
                    self.pass(i, Some(r), k, false)?;
                }
                Ok(())
            },
        )?;
        self.pass(i, held.map(|h| h.0), None, true)
    }

    /// Emits `rec`, of chunk `i`, its last when `last` (none when the chunk had none), with the
    /// position when it is due. Emitting under the lock keeps the positions in the order of
    /// the records.
    fn pass(
        &self,
        i: usize,
        rec: Option<Record>,
        key: Option<Key>,
        last: bool,
    ) -> Result<(), String> {
        let mut p = lock(&self.p);
        if last {
            if let Some(d) = p.done.get_mut(i) {
                *d = true;
            }
            p.at.remove(&i);
        } else if let Some(k) = key {
            p.at.insert(i, k);
        }
        let Some(mut rec) = rec else {
            return Ok(());
        };
        p.since = p.since.saturating_add(1);
        if last || p.since >= POSITION_EVERY {
            rec.position = Some(self.position(&p));
            p.since = 0;
        }
        self.run.emit(rec).map_err(|e: Stopped| e.to_string())
    }

    fn position_now(&self) -> String {
        self.position(&lock(&self.p))
    }

    /// The snapshot's position as of `p`; the stream's start alone once every chunk is done.
    fn position(&self, p: &Progress) -> String {
        if !p.done.contains(&false) {
            return position(self.lsn, None);
        }
        let st = SnapshotState {
            id: self.id.to_owned(),
            tables: self.tables.clone(),
            done: format_ranges(&p.done),
            at: p
                .at
                .iter()
                .map(|(i, k)| (i64::try_from(*i).unwrap_or(i64::MAX), k.clone()))
                .collect(),
        };
        position(self.lsn, Some(&st))
    }
}

/// A job's chunk's position (fit's `chunkPosition`): `{"key": [...]}`, the order's key of its
/// last record.
fn chunk_position(k: &[String]) -> String {
    format!("{{\"key\":{}}}", key_json(k))
}

impl Chunker for PgSource {
    /// Plans a job's snapshot: the publication's tables (or `tables`, with no publication),
    /// each split into chunks of `chunk_rows` rows by its key. None with `snapshot` `never`,
    /// whose job reads the changes up to the server's end.
    fn chunks(&self, ctx: &Ctx) -> Result<Vec<Chunk>, String> {
        if self.snapshot_never {
            return Ok(Vec::new());
        }
        let mut c = (self.dial_sql)(ctx)?;
        let tables = self.job_tables(c.as_mut(), true)?;
        let mut plan: Vec<Chunk> = Vec::new();
        let n = tables.len();
        for (i, t) in tables.values().enumerate() {
            let room = MAX_CHUNKS
                .saturating_sub(plan.len())
                .saturating_sub(n.saturating_sub(i).saturating_sub(1));
            for (lo, hi, rows) in self.plan_table(c.as_mut(), t, room)? {
                plan.push(Chunk {
                    namespace: t.ns.clone(),
                    lo: lo.as_deref().map(key_json),
                    hi: hi.as_deref().map(key_json),
                    rows,
                });
            }
        }
        Ok(plan)
    }

    /// Reads a job's chunk in a transaction of its own, after `from`'s key when `from` is set.
    fn read_chunk(
        &self,
        ctx: &Ctx,
        chunk: &Chunk,
        from: Option<&str>,
        emit: &mut dyn FnMut(Record) -> Result<(), Stopped>,
    ) -> Result<(), String> {
        let mut after: Option<J> = None;
        if let Some(f) = from {
            let bad = |e: &str| format!("postgres: the chunk's position {f}: {e}");
            match parse(f).map_err(|e| bad(&e.to_string()))? {
                J::Object(m) => {
                    for (k, v) in m {
                        if k.eq_ignore_ascii_case("key") && !matches!(v, J::Null) {
                            after = Some(v);
                        }
                    }
                }
                J::Null => {}
                _ => return Err(bad("not an object")),
            }
        }
        let mut c = (self.dial_sql)(ctx)?;
        let tables = self.job_tables(c.as_mut(), false)?;
        let Some(t) = tables.get(&chunk.namespace) else {
            return Err(format!(
                "postgres: the job's table {} is no longer to be read",
                chunk.namespace
            ));
        };
        let after = match after {
            Some(v) if !t.order.is_empty() => Some(key_of(&v, &t.ns)?),
            _ => None,
        };
        let lo = chunk
            .lo
            .as_deref()
            .map(|s| parse_key(s, &t.ns))
            .transpose()?;
        let hi = chunk
            .hi
            .as_deref()
            .map(|s| parse_key(s, &t.ns))
            .transpose()?;
        read_chunk(
            c.as_mut(),
            None,
            t,
            lo.as_deref(),
            hi.as_deref(),
            after.as_deref(),
            &mut |mut rec, key| {
                if let Some(k) = key {
                    rec.position = Some(chunk_position(&k));
                }
                emit(rec).map_err(|e| e.to_string())
            },
        )
    }
}
