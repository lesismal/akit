//! The snapshot (fit's `sync/mssql/snapshot.go`): the tables read by key, a batch at a time,
//! each batch in a transaction of snapshot isolation where the database allows it (read committed
//! otherwise, never `NOLOCK`), handed over at the position read before the tables were found; and
//! a job's chunks, ranges of each table's key (I207; fit's mysql `Chunks`, as fit's mssql has none).

use akit_sync::{Chunk, Chunker, Ctx, Field, MAX_CHUNKS, Op, Record, Stopped, Value};

use crate::source::{
    Db, LogLevel, MssqlSource, Position, Reader, SnapPos, Table, later, str_param,
};
use crate::values::{param_of, quote_name, row};
use crate::wire::{self, Column, Param};

/// A record of the source, of table `ns`.
pub(crate) fn record(ns: String, op: Op) -> Record {
    let mut r = Record::default();
    "mssql".clone_into(&mut r.source);
    r.namespace = ns;
    r.op = Some(op);
    r
}

/// The key of a table's row: a map of its key's columns, null without a key or when a column is
/// missing.
pub(crate) fn key_of(t: &Table, fields: &[Field]) -> Value {
    if t.key.is_empty() {
        return Value::Null;
    }
    let mut key = Vec::with_capacity(t.key.len());
    for k in &t.key {
        match fields.iter().find(|f| &f.name == k) {
            Some(f) => key.push(f.clone()),
            None => return Value::Null,
        }
    }
    Value::Map(key)
}

/// `cols` quoted, each with `prefix`.
pub(crate) fn list(prefix: &str, cols: &[String]) -> String {
    cols.iter()
        .map(|c| format!("{prefix}{}", quote_name(c)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `cols` quoted, each with `prefix`, those in `casts` selected as `CAST(col AS nvarchar(n))`
/// under their own names: varchar, char and text of a code page the client does not decode, which
/// the server converts to UTF-16 (fit's I215 decision 5).
pub(crate) fn select_list(
    prefix: &str,
    cols: &[String],
    casts: &std::collections::BTreeMap<String, String>,
) -> String {
    cols.iter()
        .map(|c| {
            let q = format!("{prefix}{}", quote_name(c));
            match casts.get(c) {
                Some(n) if !n.is_empty() => {
                    format!("CAST({q} AS nvarchar({n})) AS {}", quote_name(c))
                }
                _ => q,
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The condition that a row's key, of columns `cols` each with `prefix`, compares to `key` by
/// `op` in the key's order (`>`, `>=` or `<`), and its parameters, named `@{name}1` and on.
fn compare(
    prefix: &str,
    cols: &[String],
    key: &Value,
    op: &str,
    name: &str,
) -> Result<(String, Vec<Param>), String> {
    let mut ors = Vec::with_capacity(cols.len());
    let mut args = Vec::with_capacity(cols.len());
    let last = cols.len().saturating_sub(1);
    for i in 0..cols.len() {
        let mut ands = Vec::new();
        for (j, col) in cols.iter().enumerate().take(i.saturating_add(1)) {
            let Some(v) = key.get(col) else {
                return Err(format!(
                    "mssql: the key {} has no {col}",
                    key.to_json().unwrap_or_default()
                ));
            };
            let pname = format!("@{name}{}", j.saturating_add(1));
            let o = if j == i { op } else { "=" };
            ands.push(format!("{prefix}{} {o} {pname}", quote_name(col)));
            if i == last {
                let mut p = param_of(v);
                p.name = pname;
                args.push(p);
            }
        }
        ors.push(format!("({})", ands.join(" AND ")));
    }
    Ok((format!("({})", ors.join(" OR ")), args))
}

/// The condition that a row's key, of columns `cols` each with `prefix`, comes after `key`, and
/// its parameters, named `@k1` and on.
pub(crate) fn after(
    prefix: &str,
    cols: &[String],
    key: &Value,
) -> Result<(String, Vec<Param>), String> {
    compare(prefix, cols, key, ">", "k")
}

/// Runs `f` in a transaction of snapshot isolation when `iso`, or as it is otherwise.
pub(crate) fn in_snapshot(
    c: &mut dyn Db,
    ctx: &Ctx,
    iso: bool,
    f: &mut dyn FnMut(&mut dyn Db) -> Result<(), String>,
) -> Result<(), String> {
    if !iso {
        return f(c);
    }
    c.begin(ctx, "SNAPSHOT")?;
    if let Err(e) = f(c) {
        c.rollback(ctx);
        return Err(e);
    }
    c.commit(ctx)
}

/// The bounds of a read of a table's rows by key.
#[derive(Debug, Default)]
pub(crate) struct Range {
    /// After this key.
    pub(crate) after: Option<Value>,
    /// From this key, included.
    pub(crate) lo: Option<Value>,
    /// Before this key.
    pub(crate) hi: Option<Value>,
}

/// Reads a table's rows within `r`, in key order, `n` at a time, each batch in a transaction of
/// snapshot isolation when `iso`, handing each on as an insert. A table without a key is read in
/// one query.
pub(crate) fn read_table(
    c: &mut dyn Db,
    ctx: &Ctx,
    iso: bool,
    n: usize,
    t: &Table,
    mut r: Range,
    each: &mut dyn FnMut(Record) -> Result<(), String>,
) -> Result<(), String> {
    let ns = t.ns();
    loop {
        // The table is t, so that the key's order is its columns', not the casts' of the
        // select list.
        let sel = select_list("t.", &t.cols, &t.casts);
        let mut q = format!("SELECT {sel} FROM {} AS t", t.from());
        let mut args = Vec::new();
        if !t.key.is_empty() {
            q = format!("SELECT TOP ({n}) {sel} FROM {} AS t", t.from());
            let mut conds = Vec::new();
            for (key, op, name) in [(&r.after, ">", "k"), (&r.lo, ">=", "l"), (&r.hi, "<", "h")] {
                if let Some(k) = key {
                    let (cond, a) = compare("t.", &t.key, k, op, name)?;
                    conds.push(cond);
                    args.extend(a);
                }
            }
            if !conds.is_empty() {
                q.push_str(" WHERE ");
                q.push_str(&conds.join(" AND "));
            }
            q.push_str(" ORDER BY ");
            q.push_str(&list("t.", &t.key));
        }
        let mut got = 0usize;
        let mut last = Value::Null;
        in_snapshot(c, ctx, iso, &mut |c: &mut dyn Db| {
            c.each(
                ctx,
                &q,
                &args,
                &mut |cols: &[Column], vals: Vec<wire::Value>| {
                    let fields = row(cols, vals);
                    let mut rec = record(ns.clone(), Op::Insert);
                    rec.key = key_of(t, &fields);
                    rec.after = Value::Map(fields);
                    got = got.saturating_add(1);
                    last.clone_from(&rec.key);
                    each(rec)
                },
            )
        })?;
        if t.key.is_empty() || got < n {
            return Ok(());
        }
        r.after = Some(last);
    }
}

impl Reader<'_, '_> {
    /// Reads the tables, from where `at` says (the table being read and its last key), in name
    /// order, handing each row on as an insert; each record's position is `start` with the
    /// snapshot's progress, and the last record's `start` alone, so that a restart after it reads
    /// the changes. With `at.added` it reads only the tables new since `start.since`, and the
    /// position it returns has the youngest of them as its `since`.
    pub(crate) fn snapshot(
        &mut self,
        ctx: &Ctx,
        mut start: Position,
        at: Option<SnapPos>,
    ) -> Result<Position, String> {
        let added = at.as_ref().is_some_and(|a| a.added);
        let tables: Vec<usize> = if added {
            self.new_tables(start.since)
        } else {
            (0..self.tables.len()).collect()
        };
        if added {
            for &i in &tables {
                let c = self.tables.get(i).and_then(Table::created);
                if later(c, start.since) {
                    start.since = c;
                }
            }
        }
        if at.is_none() {
            self.s.logf(
                LogLevel::Info,
                &format!(
                    "sync mssql: a snapshot of {} tables, the changes to start at {}",
                    tables.len(),
                    start.marshal()
                ),
            );
        }
        let (iso, n) = (self.srv.snapshot_iso, self.s.batch_size());
        let mut held: Option<Record> = None;
        let run = self.run;
        for i in tables {
            let Some(t) = self.tables.get(i) else {
                continue;
            };
            let ns = t.ns();
            let mut from = None;
            if let Some(a) = &at {
                if ns < a.table {
                    continue;
                }
                if ns == a.table {
                    if let Some(k) = &a.key {
                        from = Some(
                            Value::from_json(k)
                                .map_err(|e| format!("mssql: the checkpoint's key {k}: {e}"))?,
                        );
                    }
                }
            }
            let range = Range {
                after: from,
                ..Range::default()
            };
            read_table(self.c.as_mut(), ctx, iso, n, t, range, &mut |mut rec| {
                let mut p = start.clone();
                p.snapshot = Some(SnapPos {
                    table: ns.clone(),
                    key: if rec.key.is_null() {
                        None
                    } else {
                        rec.key.to_json().ok()
                    },
                    added,
                });
                rec.position = Some(p.marshal());
                if let Some(h) = held.take() {
                    run.emit(h).map_err(|e| e.to_string())?;
                }
                held = Some(rec);
                Ok(())
            })?;
        }
        if let Some(mut h) = held {
            h.position = Some(start.marshal());
            run.emit(h).map_err(|e| e.to_string())?;
        }
        Ok(start)
    }

    /// The tables whose capture instances are all younger than `since`.
    pub(crate) fn new_tables(&self, since: Option<akit_sync::Time>) -> Vec<usize> {
        self.tables
            .iter()
            .enumerate()
            .filter(|(_, t)| since.is_some() && later(t.created(), since))
            .map(|(i, _)| i)
            .collect()
    }
}

/// A chunk's position: the table and the last key read in it.
fn chunk_position(ns: &str, key: &Value) -> String {
    SnapPos {
        table: ns.to_owned(),
        key: if key.is_null() {
            None
        } else {
            key.to_json().ok()
        },
        added: false,
    }
    .marshal_alone()
}

impl SnapPos {
    /// The snapshot position alone, as a chunk's.
    fn marshal_alone(&self) -> String {
        let p = Position {
            snapshot: Some(self.clone()),
            ..Position::default()
        }
        .marshal();
        // {"snapshot":{...}}: the inner object.
        p.strip_prefix("{\"snapshot\":")
            .and_then(|s| s.strip_suffix('}'))
            .unwrap_or("{}")
            .to_owned()
    }
}

fn bound(b: Option<&String>) -> Result<Option<Value>, String> {
    b.map(|s| Value::from_json(s).map_err(|e| format!("mssql: the chunk's bound {s}: {e}")))
        .transpose()
}

impl Chunker for MssqlSource {
    /// Splits a job's snapshot into ranges of each table's key, [`CHUNK_ROWS`](crate::source::CHUNK_ROWS)
    /// rows each, bounded by the keys found every so many rows in key order; a table without a
    /// key is one chunk. None with `snapshot` `never`, whose job reads the changes to their end.
    fn chunks(&self, ctx: &Ctx) -> Result<Vec<Chunk>, String> {
        if self.p.snapshot() == "never" {
            return Ok(Vec::new());
        }
        let per = self.chunk_rows.max(1);
        let mut c = (self.dial)(ctx)?;
        let (_, tables) = self.discover(ctx, c.as_mut())?;
        if tables.len() > MAX_CHUNKS {
            return Err(format!(
                "mssql: {} tables, past the {MAX_CHUNKS} chunks a job may have",
                tables.len()
            ));
        }
        let mut plan: Vec<Chunk> = Vec::new();
        for (i, t) in tables.iter().enumerate() {
            let ns = t.ns();
            let (_, est) = c.query_all(
                ctx,
                "SELECT SUM(p.rows) FROM sys.partitions p WHERE p.object_id = OBJECT_ID(@p1) AND p.index_id IN (0, 1)",
                &[str_param(&t.from())],
            )?;
            let rows = match est.first().and_then(|r| r.first()) {
                Some(wire::Value::Int(n)) => *n,
                Some(wire::Value::Decimal(d)) => d.parse().unwrap_or(0),
                _ => 0,
            };
            if t.key.is_empty() {
                plan.push(Chunk {
                    namespace: ns,
                    lo: None,
                    hi: None,
                    rows,
                });
                continue;
            }
            let left = tables.len().saturating_sub(i).saturating_sub(1);
            let room = MAX_CHUNKS.saturating_sub(plan.len()).saturating_sub(left);
            let mut bounds: Vec<String> = Vec::new();
            let mut lo: Option<Value> = None;
            while bounds.len().saturating_add(1) < room {
                let mut q = format!(
                    "SELECT {} FROM {} AS t",
                    select_list("t.", &t.key, &t.casts),
                    t.from()
                );
                let mut args = Vec::new();
                if let Some(l) = &lo {
                    let (cond, a) = compare("t.", &t.key, l, ">=", "l")?;
                    q.push_str(" WHERE ");
                    q.push_str(&cond);
                    args = a;
                }
                q.push_str(&format!(
                    " ORDER BY {} OFFSET {per} ROWS FETCH NEXT 1 ROWS ONLY",
                    list("t.", &t.key)
                ));
                let (cols, found) = c
                    .query_all(ctx, &q, &args)
                    .map_err(|e| format!("mssql: splitting {ns}: {e}"))?;
                let Some(first) = found.into_iter().next() else {
                    break;
                };
                // The first key of the next chunk, which ends this one.
                let key = Value::Map(row(&cols, first));
                bounds.push(key.to_json()?);
                lo = Some(key);
            }
            let nb = i64::try_from(bounds.len()).unwrap_or(i64::MAX);
            for j in 0..=bounds.len() {
                plan.push(Chunk {
                    namespace: ns.clone(),
                    lo: j.checked_sub(1).and_then(|k| bounds.get(k)).cloned(),
                    hi: bounds.get(j).cloned(),
                    rows: if j < bounds.len() {
                        per
                    } else {
                        rows.saturating_sub(nb.saturating_mul(per)).max(0)
                    },
                });
            }
        }
        Ok(plan)
    }

    /// Reads a chunk of a table, its keys from `lo` to before `hi`, after `from`'s key when
    /// `from` is set.
    fn read_chunk(
        &self,
        ctx: &Ctx,
        chunk: &Chunk,
        from: Option<&str>,
        emit: &mut dyn FnMut(Record) -> Result<(), Stopped>,
    ) -> Result<(), String> {
        let lo = bound(chunk.lo.as_ref())?;
        let hi = bound(chunk.hi.as_ref())?;
        let after = match from {
            Some(f) => {
                let p = Position::parse(&format!("{{\"snapshot\":{f}}}"))
                    .map_err(|e| format!("mssql: the chunk's position {f}: {e}"))?;
                match p.snapshot.and_then(|s| s.key) {
                    Some(k) => Some(
                        Value::from_json(&k)
                            .map_err(|e| format!("mssql: the chunk's position {f}: {e}"))?,
                    ),
                    None => None,
                }
            }
            None => None,
        };
        let mut c = (self.dial)(ctx)?;
        let (srv, tables) = self.discover(ctx, c.as_mut())?;
        let Some(t) = tables.iter().find(|t| t.ns() == chunk.namespace) else {
            return Err(format!(
                "mssql: the chunk's table {} is not read any more",
                chunk.namespace
            ));
        };
        let ns = t.ns();
        let r = Range { after, lo, hi };
        read_table(
            c.as_mut(),
            ctx,
            srv.snapshot_iso,
            self.batch_size(),
            t,
            r,
            &mut |mut rec| {
                rec.position = Some(chunk_position(&ns, &rec.key));
                emit(rec).map_err(|e| e.to_string())
            },
        )
    }
}
