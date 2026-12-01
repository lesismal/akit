//! CDC's changes (fit's `sync/mssql/cdc.go`): read from the change tables by LSN, a window of
//! up to `window_transactions` transactions of `cdc.lsn_time_mapping` at a time, every read
//! table's changes in it held (up to `window_rows`) and put in the server's order, each
//! transaction's records together; a window of too many rows read again half as large, a lone
//! transaction of too many read a table at a time in pages. A table's capture instances are read
//! in turn, each from its start to the next one's; DDL comes from `cdc.ddl_history`.

use std::time::{Duration, Instant};

use akit_sync::{Ctx, Field, Op, Record, Time, Tx, Value};

use crate::snapshot::{key_of, record, select_list};
use crate::source::{Instance, NEED_SNAPSHOT, Position, Reader, SnapPos, Table, later, text};
use crate::values::{Lsn, quote_name, row, unhex};
use crate::wire::{self, Column, Param};

/// The units of the source's lag: CDC's transactions in `cdc.lsn_time_mapping`, change
/// tracking's versions.
pub(crate) const LAG_TRANSACTIONS: &str = "transactions";
pub(crate) const LAG_VERSIONS: &str = "versions";

/// CDC's operations.
const CDC_DELETE: i64 = 1;
const CDC_INSERT: i64 = 2;
const CDC_UPDATE_BEFORE: i64 = 3;
const CDC_UPDATE_AFTER: i64 = 4;

/// A transaction of `lsn_time_mapping`: its commit LSN and time.
#[derive(Debug, Clone)]
struct TxAt {
    lsn: Lsn,
    at: Option<Time>,
}

/// A row of a change table, or a DDL of `ddl_history`.
#[derive(Debug, Clone, Default)]
struct Change {
    lsn: Lsn,
    seq: String,
    op: i64,
    tab: usize,
    row: Vec<Field>,
    ddl: String,
    at: Option<Time>,
}

/// The error of a window holding more changed rows than `window_rows`.
const TOO_MANY: &str = "mssql: too many rows for one window";

/// The part of a window a capture instance holds.
struct Segment<'t> {
    inst: &'t Instance,
    lo: Lsn,
    hi: Lsn,
}

impl Table {
    /// The capture instances of the table to read for the LSNs after `at` to `to`: each holds
    /// those from its start to the next one's.
    fn segments(&self, at: &Lsn, to: &Lsn) -> Vec<Segment<'_>> {
        let mut out = Vec::new();
        for (i, inst) in self.instances.iter().enumerate() {
            let mut lo = at.next();
            let mut hi = to.clone();
            if inst.start > lo {
                lo = inst.start.clone();
            }
            if let Some(nxt) = self.instances.get(i.saturating_add(1)) {
                let p = nxt.start.prev();
                if p < hi {
                    hi = p;
                }
            }
            if lo <= hi {
                out.push(Segment { inst, lo, hi });
            }
        }
        out
    }
}

/// The query of a capture instance's changes, up to `n` rows and the rest of the last one's
/// sequence number, from `@p1` to `@p2`, after the sequence number `@p3` when `seq`.
fn changes_query(inst: &Instance, n: usize, seq: bool) -> String {
    let mut q = format!(
        "SELECT TOP ({n}) WITH TIES __$start_lsn, __$seqval, __$operation, {} FROM cdc.{}(@p1, @p2, N'all update old')",
        select_list("", &inst.cols, &inst.casts),
        quote_name(&format!("fn_cdc_get_all_changes_{}", inst.name))
    );
    if seq {
        q.push_str(" WHERE __$seqval > @p3");
    }
    q.push_str(" ORDER BY __$start_lsn, __$seqval");
    q
}

/// A change table's row.
fn scan(tab: usize, cols: &[Column], mut vals: Vec<wire::Value>) -> Change {
    let rest = if vals.len() > 3 {
        vals.split_off(3)
    } else {
        Vec::new()
    };
    let mut c = Change {
        lsn: vals.first().map(Lsn::of).unwrap_or_default(),
        tab,
        row: row(cols.get(3..).unwrap_or_default(), rest),
        ..Change::default()
    };
    if let Some(v) = vals.get(1) {
        c.seq = Lsn::of(v).0;
    }
    if let Some(wire::Value::Int(op)) = vals.get(2) {
        c.op = *op;
    }
    c
}

/// A sequence value's bytes: zeros for none.
fn hex_bytes(s: &str) -> Vec<u8> {
    match unhex(s) {
        Some(b) if !b.is_empty() => b,
        _ => vec![0; 10],
    }
}

/// Hands records on a transaction at a time, holding each until the next tells whether it ends
/// its transaction.
pub(crate) struct Emitter<'a, 'r> {
    rd: &'a akit_sync::Run<'r>,
    since: Option<Time>,
    pub(crate) held: Option<Record>,
    lsn: String,
    pub(crate) n: usize,
}

impl<'a, 'r> Emitter<'a, 'r> {
    pub(crate) fn new(run: &'a akit_sync::Run<'r>, since: Option<Time>) -> Emitter<'a, 'r> {
        Emitter {
            rd: run,
            since,
            held: None,
            lsn: String::new(),
            n: 0,
        }
    }

    fn emit(&self, r: Record) -> Result<(), String> {
        self.rd.emit(r).map_err(|e| e.to_string())
    }

    /// Hands on the record held, if any, and holds `rec`, of the transaction `l`.
    pub(crate) fn push(&mut self, rec: Record, l: &str) -> Result<(), String> {
        if self.held.is_some() && self.lsn != l {
            self.flush()?;
        }
        if let Some(mut h) = self.held.take() {
            h.tx = Tx {
                id: self.lsn.clone(),
                first: self.n == 1,
                last: false,
            };
            self.emit(h)?;
        }
        self.held = Some(rec);
        l.clone_into(&mut self.lsn);
        self.n = self.n.saturating_add(1);
        Ok(())
    }

    /// Hands on the record held as its transaction's last, with the position after it.
    pub(crate) fn flush(&mut self) -> Result<(), String> {
        let Some(mut rec) = self.held.take() else {
            return Ok(());
        };
        if self.n > 1 {
            rec.tx = Tx {
                id: self.lsn.clone(),
                first: false,
                last: true,
            };
        }
        rec.position = Some(
            Position {
                lsn: Lsn(self.lsn.clone()),
                since: self.since,
                ..Position::default()
            }
            .marshal(),
        );
        self.n = 0;
        self.emit(rec)
    }
}

/// A change made a record, an update of its before and after rows when `next` is its after:
/// the bool says it took `next`.
fn change_record(t: &Table, c: Change, next: Option<&Change>) -> (Record, bool) {
    let ns = t.ns();
    match c.op {
        CDC_DELETE => {
            let mut r = record(ns, Op::Delete);
            r.key = key_of(t, &c.row);
            r.before = Value::Map(c.row);
            (r, false)
        }
        CDC_INSERT => {
            let mut r = record(ns, Op::Insert);
            r.key = key_of(t, &c.row);
            r.after = Value::Map(c.row);
            (r, false)
        }
        CDC_UPDATE_BEFORE
            if next.is_some_and(|n| {
                n.op == CDC_UPDATE_AFTER && n.lsn == c.lsn && n.seq == c.seq && n.tab == c.tab
            }) =>
        {
            let mut r = record(ns, Op::Update);
            r.before = Value::Map(c.row);
            if let Some(n) = next {
                r.key = key_of(t, &n.row);
                r.after = Value::Map(n.row.clone());
            }
            (r, true)
        }
        // A before with no after: the row as it was, kept.
        _ => {
            let mut r = record(ns, Op::Update);
            r.key = key_of(t, &c.row);
            r.after = Value::Map(c.row);
            (r, false)
        }
    }
}

impl Reader<'_, '_> {
    /// Reads the changes after `from`, a window of transactions at a time, until `ctx` ends, or,
    /// in a job, until it reaches the highest LSN there was when it started.
    pub(crate) fn follow(&mut self, ctx: &Ctx, from: Position) -> Result<(), String> {
        let (mut at, mut since) = (from.lsn, from.since);
        let end = if self.run.once {
            Some(self.max_lsn(ctx)?)
        } else {
            None
        };
        let mut known = self.captured(ctx)?;
        loop {
            self.check_kept(ctx, &at)?;
            let mut head = self.max_lsn(ctx)?;
            if let Some(e) = &end {
                if head > *e {
                    head = e.clone();
                }
            }
            let txs = self.window(ctx, &at, &head, self.s.p.window_transactions())?;
            self.lag(ctx, &at, &head, txs.len())?;
            if !txs.is_empty() {
                match self.read(ctx, &at, txs, since) {
                    Ok(l) => at = l,
                    // A capture instance dropped under the read fails its query: say so when
                    // its changes are lost.
                    Err((e, l)) => return Err(self.why_failed(ctx, e, &l)),
                }
                // A window of none of the read tables' changes moves the checkpoint all the
                // same (fit's I216 decision 12): a quiet table's checkpoint follows the log.
                self.run
                    .emit_position(|| {
                        Position {
                            lsn: at.clone(),
                            since,
                            ..Position::default()
                        }
                        .marshal()
                    })
                    .map_err(|e| e.to_string())?;
                continue;
            }
            if self.run.once {
                return Ok(());
            }
            // Caught up: tables CDC began to capture are read whole, then followed.
            let now = self.captured(ctx)?;
            if now != known {
                let (_, tables) = self.s.discover(ctx, self.c.as_mut())?;
                self.dropped(&tables, &at)?;
                self.tables = tables;
                known = now;
                self.warn_lossy();
                if !self.new_tables(since).is_empty() {
                    let p = self.snapshot(
                        ctx,
                        Position {
                            lsn: at.clone(),
                            since,
                            ..Position::default()
                        },
                        Some(SnapPos {
                            added: true,
                            ..SnapPos::default()
                        }),
                    )?;
                    since = p.since;
                    continue;
                }
            }
            self.sleep(ctx)?;
        }
    }

    /// `err`, a read's failure after `at`, or the loss of a capture instance's changes when one
    /// the source reads was dropped before its changes were read. The instances read are compared
    /// with CDC's now, not only when they changed since following began (fit's `known`): a drop
    /// between the source's discovery and its following (during a snapshot) is caught too.
    fn why_failed(&mut self, ctx: &Ctx, err: String, at: &Lsn) -> String {
        let Ok((_, tables)) = self.s.discover(ctx, self.c.as_mut()) else {
            return err;
        };
        match self.dropped(&tables, at) {
            Err(e) => e,
            Ok(()) => err,
        }
    }

    /// Fails, asking for a new snapshot, when a capture instance of a table read is no longer in
    /// `tables`, CDC's capture instances now, and the table's remaining ones start after `at`:
    /// the dropped instance held the changes from `at` to their start, unread. A table no longer
    /// captured at all is logged: the source stops reading it.
    fn dropped(&self, tables: &[Table], at: &Lsn) -> Result<(), String> {
        for t in &self.tables {
            let ns = t.ns();
            let Some(nt) = tables.iter().find(|n| n.ns() == ns) else {
                self.s.logf(
                    crate::source::LogLevel::Warn,
                    &format!(
                        "sync mssql: CDC no longer captures {ns}; its changes after {at} that were not read are not"
                    ),
                );
                continue;
            };
            let Some(mut first) = nt.instances.first().map(|i| i.start.clone()) else {
                continue;
            };
            for inst in &nt.instances {
                if inst.start < first {
                    first = inst.start.clone();
                }
            }
            if first <= at.next() {
                continue;
            }
            for inst in &t.instances {
                if !nt.instances.iter().any(|n| n.name == inst.name) && inst.start < first {
                    return Err(format!(
                        "mssql: the capture instance {} of {ns} was dropped before its changes from {} to {first} were read: {NEED_SNAPSHOT}",
                        inst.name,
                        at.next()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Reports the transactions after `at` to `head`, of which a window read `n`: `n` when the
    /// window held them all, or counted, at most once a second.
    fn lag(&mut self, ctx: &Ctx, at: &Lsn, head: &Lsn, n: usize) -> Result<(), String> {
        if n < self.s.p.window_transactions() {
            self.run
                .report_lag(i64::try_from(n).unwrap_or(i64::MAX), LAG_TRANSACTIONS);
            return Ok(());
        }
        if self
            .lag_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return Ok(());
        }
        let (_, rows) = self.c.query_all(
            ctx,
            "SELECT COUNT_BIG(*) FROM cdc.lsn_time_mapping WHERE start_lsn > @p1 AND start_lsn <= @p2",
            &[at.param(), head.param()],
        )?;
        let behind = match rows.first().and_then(|r| r.first()) {
            Some(wire::Value::Int(n)) => *n,
            _ => 0,
        };
        self.run.report_lag(behind, LAG_TRANSACTIONS);
        self.lag_at = Some(Instant::now());
        Ok(())
    }

    /// CDC's highest LSN.
    fn max_lsn(&mut self, ctx: &Ctx) -> Result<Lsn, String> {
        Ok(self.head(ctx)?.lsn)
    }

    /// The names of CDC's capture instances: when they change, a table may have been added, or
    /// an instance to a table.
    fn captured(&mut self, ctx: &Ctx) -> Result<String, String> {
        let (_, rows) = self.c.query_all(
            ctx,
            "SELECT capture_instance FROM cdc.change_tables ORDER BY capture_instance",
            &[],
        )?;
        Ok(rows
            .iter()
            .map(|r| text(r.first()))
            .collect::<Vec<_>>()
            .join(","))
    }

    /// Fails when CDC's cleanup removed changes after `at` of a table read: the lowest LSN its
    /// capture instances keep (`sys.fn_cdc_get_min_lsn`, the point cleanup reached for each) is
    /// past the transaction after `at`, and is no longer the instance's making. An instance
    /// starts at the row CDC maps for its making, its time the instance's `create_date`; only a
    /// cleanup moves its start past that, to a row of the mapping (its low water mark, which it
    /// keeps); an instance still at its making, or at a row not mapped, has lost nothing
    /// (the changes before it were never captured: a table captured after `at`, or just before
    /// a first run's head was read). fit compares `cdc.lsn_time_mapping`'s oldest transaction
    /// instead, which CDC moves on its own: its capture job replaces the rows it writes for
    /// scans that found no change, so a fresh database's position, the highest LSN when it was
    /// taken, can be older than every row left with nothing cleaned up (decision 348). An
    /// instance dropped is left to [`Reader::dropped`].
    fn check_kept(&mut self, ctx: &Ctx, at: &Lsn) -> Result<(), String> {
        if at.0 == crate::values::ZERO_LSN {
            return Ok(());
        }
        let (_, rows) = self.c.query_all(
            ctx,
            "SELECT ct.capture_instance, sys.fn_cdc_get_min_lsn(ct.capture_instance) FROM cdc.change_tables ct",
            &[],
        )?;
        let next = at.next();
        // The tables read whose instances all start past the next transaction: the oldest
        // instance's name, its start and when it was made.
        let mut past = Vec::new();
        for t in &self.tables {
            let mut kept: Option<(Lsn, &Instance)> = None;
            for inst in &t.instances {
                let Some(r) = rows.iter().find(|r| text(r.first()) == inst.name) else {
                    continue;
                };
                let start = r.get(1).map(Lsn::of).unwrap_or_default();
                if start.is_empty() || start.0 == crate::values::ZERO_LSN {
                    // Not yet set up by the capture job: nothing cleaned.
                    kept = None;
                    break;
                }
                if kept.as_ref().is_none_or(|(k, _)| start < *k) {
                    kept = Some((start, inst));
                }
            }
            if let Some((start, inst)) = kept {
                if start > next {
                    past.push((t.ns(), inst.name.clone(), start, inst.created));
                }
            }
        }
        for (ns, inst, start, created) in past {
            let (_, rows) = self.c.query_all(
                ctx,
                "SELECT tran_end_time FROM cdc.lsn_time_mapping WHERE start_lsn = @p1",
                &[start.param()],
            )?;
            let mapped = match rows.first().and_then(|r| r.first()) {
                Some(wire::Value::DateTime(t)) => Some(*t),
                _ => None,
            };
            // Still at its making, or at a row CDC no longer maps: a cleanup's low water mark
            // is a row of the mapping, kept while it is the instance's start.
            if mapped.is_none()
                || (created.is_some() && !later(mapped, created) && !later(created, mapped))
            {
                continue;
            }
            let when = |t: Option<Time>| {
                t.map_or_else(|| "unknown".to_owned(), |t| crate::source::time_text(&t))
            };
            return Err(format!(
                "mssql: CDC keeps the changes of {ns} from {start} ({inst}'s lowest LSN, mapped at {}; the instance made {}), past the position {at}: {NEED_SNAPSHOT}",
                when(mapped),
                when(created)
            ));
        }
        Ok(())
    }

    /// Up to `n` transactions after `at`, to `head` at most.
    fn window(&mut self, ctx: &Ctx, at: &Lsn, head: &Lsn, n: usize) -> Result<Vec<TxAt>, String> {
        if head <= at {
            return Ok(Vec::new());
        }
        let (_, rows) = self.c.query_all(
            ctx,
            &format!("SELECT TOP ({n}) start_lsn, tran_end_time FROM cdc.lsn_time_mapping WHERE start_lsn > @p1 AND start_lsn <= @p2 ORDER BY start_lsn"),
            &[at.param(), head.param()],
        )?;
        Ok(rows
            .iter()
            .map(|r| TxAt {
                lsn: r.first().map(Lsn::of).unwrap_or_default(),
                at: self.server_time(r.get(1)),
            })
            .collect())
    }

    /// A datetime of the server's clock as the instant it is.
    pub(crate) fn server_time(&self, v: Option<&wire::Value>) -> Option<Time> {
        match v {
            Some(wire::Value::DateTime(t)) => Some(Time {
                secs: t
                    .secs
                    .saturating_add(i64::from(t.offset))
                    .saturating_sub(self.srv.offset),
                nanos: t.nanos,
                offset: 0,
            }),
            _ => None,
        }
    }

    /// Hands on the changes of `txs`, after `at`, in order, and returns the last one's LSN: the
    /// window whole when its rows fit in `window_rows`, its first half when they do not, a lone
    /// transaction's in pages. On an error, the LSN `why_failed` takes.
    fn read(
        &mut self,
        ctx: &Ctx,
        at: &Lsn,
        mut txs: Vec<TxAt>,
        since: Option<Time>,
    ) -> Result<Lsn, (String, Lsn)> {
        let limit = self.s.p.window_rows();
        loop {
            let Some(to) = txs.last().map(|t| t.lsn.clone()) else {
                return Ok(at.clone());
            };
            let mut changes = match self.gather(ctx, at, &to, limit) {
                Ok(Some(c)) => c,
                Ok(None) => {
                    if txs.len() == 1 {
                        let lone = txs.swap_remove(0);
                        return self
                            .read_lone(ctx, &lone, since)
                            .map(|()| to.clone())
                            .map_err(|e| (e, to));
                    }
                    txs.truncate(txs.len() / 2);
                    continue;
                }
                Err(e) => return Err((e, at.clone())),
            };
            let ddls = self.ddl(ctx, at, &to).map_err(|e| (e, at.clone()))?;
            changes.extend(ddls);
            changes.sort_by(|a, b| {
                a.lsn
                    .cmp(&b.lsn)
                    .then(a.ddl.is_empty().cmp(&b.ddl.is_empty()))
                    .then_with(|| a.seq.cmp(&b.seq))
                    .then(a.op.cmp(&b.op))
            });
            let times: std::collections::HashMap<Lsn, Option<Time>> =
                txs.iter().map(|t| (t.lsn.clone(), t.at)).collect();
            let fail = |e: String| (e, at.clone());
            let mut e = Emitter::new(self.run, since);
            let mut it = changes.into_iter().peekable();
            while let Some(c) = it.next() {
                let Some(t) = self.tables.get(c.tab) else {
                    continue;
                };
                if !c.ddl.is_empty() {
                    e.flush().map_err(fail)?;
                    let mut rec = record(t.ns(), Op::Ddl);
                    rec.commit_time = c.at;
                    rec.after = Value::Map(vec![Field::new("statement", Value::String(c.ddl))]);
                    self.emit(rec).map_err(fail)?;
                    continue;
                }
                let l = c.lsn.clone();
                let (mut rec, pair) = change_record(t, c, it.peek());
                if pair {
                    it.next();
                }
                rec.commit_time = times.get(&l).copied().flatten();
                e.push(rec, &l.0).map_err(fail)?;
            }
            e.flush().map_err(fail)?;
            return Ok(to);
        }
    }

    /// Every table's changes after `at` to `to`; `None` past `limit` rows.
    fn gather(
        &mut self,
        ctx: &Ctx,
        at: &Lsn,
        to: &Lsn,
        limit: usize,
    ) -> Result<Option<Vec<Change>>, String> {
        let mut out = Vec::new();
        let mut too_many = false;
        let c = self.c.as_mut();
        for (ti, t) in self.tables.iter().enumerate() {
            for sg in t.segments(at, to) {
                let q = changes_query(sg.inst, limit.saturating_add(1), false);
                let r = c.each(
                    ctx,
                    &q,
                    &[sg.lo.param(), sg.hi.param()],
                    &mut |cols, vals| {
                        if out.len() >= limit {
                            too_many = true;
                            return Err(TOO_MANY.to_owned());
                        }
                        out.push(scan(ti, cols, vals));
                        Ok(())
                    },
                );
                if too_many {
                    return Ok(None);
                }
                r?;
            }
        }
        Ok(Some(out))
    }

    /// Hands on one transaction's changes, a table at a time, in pages of `window_rows` (an
    /// update's two rows never split), for a transaction too large to hold.
    fn read_lone(&mut self, ctx: &Ctx, tx: &TxAt, since: Option<Time>) -> Result<(), String> {
        let mut e = Emitter::new(self.run, since);
        let n = self.s.p.window_rows();
        let c = self.c.as_mut();
        for (ti, tb) in self.tables.iter().enumerate() {
            for sg in tb.segments(&tx.lsn.prev(), &tx.lsn) {
                let mut seq = String::new();
                loop {
                    let mut page = Vec::new();
                    let args = [
                        tx.lsn.param(),
                        tx.lsn.param(),
                        Param {
                            value: wire::Value::Bytes(hex_bytes(&seq)),
                            ty: "binary(10)".to_owned(),
                            ..Param::default()
                        },
                    ];
                    c.each(
                        ctx,
                        &changes_query(sg.inst, n, true),
                        &args,
                        &mut |cols, vals| {
                            page.push(scan(ti, cols, vals));
                            Ok(())
                        },
                    )?;
                    page.sort_by(|a, b| a.seq.cmp(&b.seq).then(a.op.cmp(&b.op)));
                    let full = page.len() >= n;
                    let last = page.last().map(|c| c.seq.clone()).unwrap_or_default();
                    let mut it = page.into_iter().peekable();
                    while let Some(ch) = it.next() {
                        let (mut rec, pair) = change_record(tb, ch, it.peek());
                        if pair {
                            it.next();
                        }
                        rec.commit_time = tx.at;
                        e.push(rec, &tx.lsn.0)?;
                    }
                    if !full {
                        break;
                    }
                    seq = last;
                }
            }
        }
        e.flush()
    }

    /// The DDL CDC saw on the tables after `at` to `to`.
    fn ddl(&mut self, ctx: &Ctx, at: &Lsn, to: &Lsn) -> Result<Vec<Change>, String> {
        let (_, rows) = self.c.query_all(
            ctx,
            "SELECT ddl_lsn, ddl_time, ddl_command, OBJECT_SCHEMA_NAME(source_object_id), OBJECT_NAME(source_object_id)
FROM cdc.ddl_history WHERE ddl_lsn > @p1 AND ddl_lsn <= @p2 ORDER BY ddl_lsn",
            &[at.param(), to.param()],
        )?;
        let mut out = Vec::new();
        for r in &rows {
            let ns = format!("{}.{}", text(r.get(3)), text(r.get(4)));
            if let Some(ti) = self.tables.iter().position(|t| t.ns() == ns) {
                out.push(Change {
                    lsn: r.first().map(Lsn::of).unwrap_or_default(),
                    tab: ti,
                    ddl: text(r.get(2)),
                    at: self.server_time(r.get(1)),
                    ..Change::default()
                });
            }
        }
        Ok(out)
    }
}
