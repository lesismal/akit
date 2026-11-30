//! Change tracking's changes (fit's `sync/mssql/ct.go`): every poll reads each table's keys
//! changed after the checkpoint's version up to the current one, by key in pages, all in one
//! transaction of snapshot isolation where the database allows it, their rows joined back; a
//! poll's records are one transaction (`ct-<version>`), a row gone a delete, updates without a
//! row before.

use akit_sync::{Ctx, Op, Record, Tx, Value};

use crate::cdc::{Emitter, LAG_VERSIONS};
use crate::snapshot::{after, in_snapshot, key_of, list, record, select_list};
use crate::source::{Db, NEED_SNAPSHOT, Position, Reader, Table, str_param};
use crate::values::{quote_name, row};
use crate::wire::{self, Param};

impl Reader<'_, '_> {
    /// Reads change tracking's changes after `from`'s version, every table's up to the current
    /// version as one transaction, until `ctx` ends, or, in a job, until it reaches the version
    /// there was when it started.
    pub(crate) fn track(&mut self, ctx: &Ctx, from: Position) -> Result<(), String> {
        for t in &self.tables {
            if t.key.is_empty() {
                return Err(format!(
                    "mssql: {} has no primary key, which change tracking needs",
                    t.ns()
                ));
            }
        }
        let mut v = from.version;
        let end = if self.run.once {
            Some(self.head(ctx)?.version)
        } else {
            None
        };
        loop {
            let p = self.head(ctx)?;
            let cur = match end {
                Some(e) => p.version.min(e),
                None => p.version,
            };
            self.run
                .report_lag(p.version.saturating_sub(v), LAG_VERSIONS);
            if cur <= v {
                if self.run.once {
                    return Ok(());
                }
                self.sleep(ctx)?;
                continue;
            }
            self.track_once(ctx, v, cur)?;
            v = cur;
        }
    }

    /// Hands on the changes after version `v` up to `cur`, in snapshot isolation where the
    /// database allows it.
    fn track_once(&mut self, ctx: &Ctx, v: i64, cur: i64) -> Result<(), String> {
        let mut e = Emitter::new(self.run, None);
        let id = format!("ct-{cur}");
        let n = self.s.batch_size();
        let tables = &self.tables;
        in_snapshot(
            self.c.as_mut(),
            ctx,
            self.srv.snapshot_iso,
            &mut |c: &mut dyn Db| {
                for t in tables {
                    let (_, rows) = c.query_all(
                        ctx,
                        "SELECT CHANGE_TRACKING_MIN_VALID_VERSION(OBJECT_ID(@p1))",
                        &[str_param(&t.from())],
                    )?;
                    let lowest = match rows.first().and_then(|r| r.first()) {
                        Some(wire::Value::Int(l)) => *l,
                        _ => 0,
                    };
                    if lowest > v {
                        return Err(format!(
                            "mssql: change tracking keeps {}'s changes from version {lowest}, past the position {v}: {NEED_SNAPSHOT}",
                            t.ns()
                        ));
                    }
                    track_table(c, ctx, n, t, v, cur, &mut |rec| e.push(rec, &id))?;
                }
                Ok(())
            },
        )?;
        let Some(mut rec) = e.held.take() else {
            // Versions of none of the read tables' changes move the checkpoint all the same
            // (fit's I216 decision 12).
            return self
                .run
                .emit_position(|| {
                    Position {
                        version: cur,
                        ..Position::default()
                    }
                    .marshal()
                })
                .map_err(|e| e.to_string());
        };
        if e.n > 1 {
            rec.tx = Tx {
                id,
                first: false,
                last: true,
            };
        }
        rec.position = Some(
            Position {
                version: cur,
                ..Position::default()
            }
            .marshal(),
        );
        self.emit(rec)
    }
}

/// Reads a table's changed keys after version `v` up to `cur`, by key `n` at a time, with their
/// rows as they are now.
fn track_table(
    c: &mut dyn Db,
    ctx: &Ctx,
    n: usize,
    t: &Table,
    v: i64,
    cur: i64,
    each: &mut dyn FnMut(Record) -> Result<(), String>,
) -> Result<(), String> {
    let join = t
        .key
        .iter()
        .map(|k| format!("t.{} = ct.{}", quote_name(k), quote_name(k)))
        .collect::<Vec<_>>()
        .join(" AND ");
    let nk = t.key.len();
    let ns = t.ns();
    let mut from: Option<Value> = None;
    loop {
        let mut q = format!(
            "SELECT TOP ({n}) ct.SYS_CHANGE_OPERATION, {}, {} FROM CHANGETABLE(CHANGES {}, @p1) AS ct LEFT JOIN {} AS t ON {join} WHERE ct.SYS_CHANGE_VERSION <= @p2",
            select_list("ct.", &t.key, &t.casts),
            select_list("t.", &t.cols, &t.casts),
            t.from(),
            t.from()
        );
        let mut args = vec![
            Param::value(wire::Value::Int(v)),
            Param::value(wire::Value::Int(cur)),
        ];
        if let Some(f) = &from {
            let (cond, a) = after("ct.", &t.key, f)?;
            q.push_str(" AND ");
            q.push_str(&cond);
            args.extend(a);
        }
        q.push_str(" ORDER BY ");
        q.push_str(&list("ct.", &t.key));
        let mut got = 0usize;
        let mut last = Value::Null;
        c.each(ctx, &q, &args, &mut |cols, mut vals| {
            got = got.saturating_add(1);
            let key_end = nk.saturating_add(1);
            let rest = if vals.len() > key_end {
                vals.split_off(key_end)
            } else {
                Vec::new()
            };
            let op = match vals.first() {
                Some(wire::Value::String(s)) => s.clone(),
                _ => String::new(),
            };
            let key_vals: Vec<wire::Value> = vals.into_iter().skip(1).collect();
            let key = key_of(t, &row(cols.get(1..key_end).unwrap_or_default(), key_vals));
            last.clone_from(&key);
            // The row is gone when its key column, read back, is NULL.
            let present = t.key.first().is_some_and(|k0| {
                t.cols
                    .iter()
                    .position(|c| c == k0)
                    .and_then(|i| rest.get(i))
                    .is_some_and(|v| *v != wire::Value::Null)
            });
            let row_cols = cols.get(key_end..).unwrap_or_default();
            let mut rec = match op.as_str() {
                "D" => record(ns.clone(), Op::Delete),
                _ if !present => record(ns.clone(), Op::Delete),
                "I" => record(ns.clone(), Op::Insert),
                _ => record(ns.clone(), Op::Update),
            };
            rec.key = key;
            if rec.op != Some(Op::Delete) {
                rec.after = Value::Map(row(row_cols, rest));
            }
            each(rec)
        })?;
        if got < n {
            return Ok(());
        }
        from = Some(last);
    }
}
