//! The snapshot (I182; fit's `sync/mysql/source_snapshot.go`, its I175): the binlog's position
//! read first, then each table read in key order, a page of `batch_size` rows at a time, each page
//! in a `REPEATABLE READ` transaction of its own with a consistent snapshot, without global or
//! table locks; the stream then starts from the position read first, so that what changed while
//! the tables were read comes again and converges in idempotent sinks. The progress, the table
//! being read and its last key, is in every record's position; and a job's snapshot split into
//! ranges of each table's key ([`Chunker`]), each read on a connection of its own.
//!
//! The values of a result are typed as the binlog's decoder types the column's
//! ([`wire_value`]), so that a row read by the snapshot and by the stream is the same record.

use akit_config::value::Value as J;
use akit_sync::json::append_string;
use akit_sync::{
    Chunk, Chunker, Ctx, Date, Field, MAX_CHUNKS, Op, Record, Run, Stopped, Time, Value,
    append_plain,
};

use crate::binlog::{format_time, fraction, local_seconds};
use crate::source::{
    LogLevel, MAX_QUERY_ROWS, MysqlSource, Position, Server, SrcConn, binlog_status, check_server,
    included, stopped, str_of,
};
use crate::source_schema::{TableInfo, read_table};
use crate::wire::{
    self, BINARY_COLLATION, Column, Param, TYPE_BIT, TYPE_DATE, TYPE_DECIMAL, TYPE_GEOMETRY,
    TYPE_JSON, TYPE_NEWDECIMAL, TYPE_YEAR,
};

/// Where a snapshot is (fit's `snapPos`): the table being read, `db.table`, and the last key
/// read in it, the key's map in canonical JSON (compact).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SnapPos {
    pub(crate) table: String,
    pub(crate) key: Option<String>,
}

impl SnapPos {
    /// The snapshot's position from its JSON object's members.
    pub(crate) fn of(ms: &[(String, J)]) -> Result<SnapPos, String> {
        let mut sp = SnapPos::default();
        for (k, v) in ms {
            match (k.as_str(), v) {
                (_, J::Null) => {}
                ("table", J::String(t)) => sp.table.clone_from(t),
                ("table", _) => return Err("snapshot.table: wrong type".to_owned()),
                ("key", v) => {
                    let mut b = String::new();
                    compact(v, &mut b);
                    sp.key = Some(b);
                }
                _ => {}
            }
        }
        Ok(sp)
    }

    /// Appends its JSON, as fit's `encoding/json` writes it: `table` always, `key` when set.
    pub(crate) fn append(&self, b: &mut String) {
        b.push_str("{\"table\":");
        append_string(b, &self.table);
        if let Some(k) = &self.key {
            b.push_str(",\"key\":");
            b.push_str(k);
        }
        b.push('}');
    }
}

/// A JSON value written compactly, numbers as written.
pub(crate) fn compact(v: &J, b: &mut String) {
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

/// The start of a snapshot position's JSON for table `ns` (fit's `snapPosHead`): with `stream`,
/// a stream's position's JSON without its closing brace, then its `snapshot` member's table;
/// without, a chunk's position alone, `{"table":...`. [`snap_pos`] ends it with a record's key.
pub(crate) fn snap_head(stream: Option<&Position>, ns: &str) -> String {
    let mut b = match stream {
        Some(p) => {
            let mut b = p.marshal_open();
            if b.len() > 1 {
                b.push(',');
            }
            b.push_str("\"snapshot\":{");
            b
        }
        None => String::from("{"),
    };
    b.push_str("\"table\":");
    append_string(&mut b, ns);
    b
}

/// The position of a record of key `key` after `head` (fit's `appendSnapPos`), made by hand,
/// as every record of a snapshot carries one; `close` ends what `head` opened. A key that does
/// not encode is left out.
pub(crate) fn snap_pos(head: &str, key: &Value, close: &str) -> String {
    let mut b = String::with_capacity(head.len().saturating_add(64));
    b.push_str(head);
    let mut k = String::new();
    if key.append_json(&mut k).is_ok() {
        b.push_str(",\"key\":");
        b.push_str(&k);
    }
    b.push_str(close);
    b
}

/// A table the snapshot reads: its columns and its key's, by index.
#[derive(Debug, Clone)]
pub(crate) struct SnapTable {
    pub(crate) db: String,
    pub(crate) name: String,
    pub(crate) info: TableInfo,
    pub(crate) key: Vec<usize>,
}

/// A name quoted with backticks.
pub(crate) fn quote_ident(s: &str) -> String {
    format!("`{}`", s.replace('`', "``"))
}

fn plain(v: &Value) -> String {
    let mut b = String::new();
    let _ = append_plain(&mut b, v);
    b
}

impl SnapTable {
    pub(crate) fn ns(&self) -> String {
        format!("{}.{}", self.db, self.name)
    }

    fn col_name(&self, i: usize) -> String {
        self.info
            .cols
            .get(i)
            .map_or_else(|| format!("@{}", i.saturating_add(1)), |c| c.name.clone())
    }

    /// Columns `which`, quoted and joined.
    fn cols(&self, which: &[usize]) -> String {
        which
            .iter()
            .map(|&i| quote_ident(&self.col_name(i)))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn all(&self) -> Vec<usize> {
        (0..self.info.cols.len()).collect()
    }

    fn from(&self) -> String {
        format!("{}.{}", quote_ident(&self.db), quote_ident(&self.name))
    }

    /// `(k1, k2) op (?, ?)`, with the key's values as its arguments.
    fn compare(&self, op: &str, key: &Value) -> Result<(String, Vec<KeyArg>), String> {
        let mut args = Vec::with_capacity(self.key.len());
        for &j in &self.key {
            let name = self.col_name(j);
            let Some(v) = key.get(&name) else {
                return Err(format!(
                    "mysql: the key {} has no column {name}",
                    plain(key)
                ));
            };
            args.push(KeyArg::of(v));
        }
        let marks = vec!["?"; self.key.len()].join(", ");
        Ok((format!("({}) {op} ({marks})", self.cols(&self.key)), args))
    }

    /// A row's key, the map of its key's columns, `row` being its columns in the table's order.
    fn key_of(&self, row: &[Field]) -> Value {
        Value::Map(
            self.key
                .iter()
                .map(|&j| {
                    row.get(j)
                        .cloned()
                        .unwrap_or_else(|| Field::new(self.col_name(j), Value::Null))
                })
                .collect(),
        )
    }
}

/// A key's value as a statement's parameter (fit's `paramOf`): times as UTC text, which the
/// snapshot's session (`time_zone` `+00:00`) reads as written.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum KeyArg {
    Null,
    Int(i64),
    Uint(u64),
    Double(f64),
    Bytes(Vec<u8>),
    Text(String),
}

impl KeyArg {
    pub(crate) fn of(v: &Value) -> KeyArg {
        match v {
            Value::Null => KeyArg::Null,
            Value::Bool(b) => KeyArg::Int(i64::from(*b)),
            Value::Int(n) => KeyArg::Int(*n),
            Value::Uint(n) => KeyArg::Uint(*n),
            Value::Float(f) => KeyArg::Double(*f),
            Value::Bytes(b) => KeyArg::Bytes(b.clone()),
            Value::Time(t) => KeyArg::Text(utc_text(t)),
            Value::Date(d) => KeyArg::Text(format!("{:04}-{:02}-{:02}", d.year, d.month, d.day)),
            other => KeyArg::Text(other.text().to_owned()),
        }
    }

    pub(crate) fn param(&self) -> Param<'_> {
        match self {
            KeyArg::Null => Param::Null,
            KeyArg::Int(n) => Param::Int(*n),
            KeyArg::Uint(n) => Param::Uint(*n),
            KeyArg::Double(f) => Param::Double(*f),
            KeyArg::Bytes(b) => Param::Bytes(b),
            KeyArg::Text(s) => Param::Str(s),
        }
    }
}

/// `t` in UTC as Go's `2006-01-02 15:04:05.999999`: the fraction's trailing zeros dropped.
pub(crate) fn utc_text(t: &Time) -> String {
    let days = t.secs.div_euclid(86_400);
    let s = t.secs.rem_euclid(86_400);
    let (y, m, d) = akit_observe::time::civil(days);
    let mut b = format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    );
    let us = t.nanos / 1000;
    if us != 0 {
        let f = format!(".{us:06}");
        b.push_str(f.trim_end_matches('0'));
    }
    b
}

/// A value of a result as the binlog decodes the column's (fit's `wireValue`): integers
/// (unsigned ones `Uint`, `YEAR` an `Int`), `FLOAT` as its shortest decimal, decimals, dates,
/// `DATETIME` in UTC and `TIMESTAMP` the instant, zero dates and `TIME` as the server's text with
/// the column's digits, `BIT` a `Uint`, `JSON`, binary strings and `GEOMETRY` as bytes, the rest
/// as text (bytes when they are not UTF-8, as the binlog's).
pub(crate) fn wire_value(col: &Column, v: wire::Value<'_>) -> Value {
    let fsp = u16::from(col.decimals);
    match v {
        wire::Value::Null => Value::Null,
        wire::Value::Int(n) => Value::Int(n),
        wire::Value::Uint(n) if col.typ == TYPE_YEAR => {
            Value::Int(i64::try_from(n).unwrap_or(i64::MAX))
        }
        wire::Value::Uint(n) => Value::Uint(n),
        wire::Value::Float(f) => Value::Float(f.to_string().parse().unwrap_or(f64::from(f))),
        wire::Value::Double(f) => Value::Float(f),
        wire::Value::Time(us) => {
            let a = us.unsigned_abs();
            let secs = a / 1_000_000;
            Value::String(format_time(
                us < 0,
                secs / 3600,
                secs / 60 % 60,
                secs % 60,
                a % 1_000_000,
                fsp,
            ))
        }
        wire::Value::DateTime(d) => {
            let zero = d.year == 0 || d.month == 0 || d.day == 0;
            if col.typ == TYPE_DATE {
                if zero {
                    return Value::String(format!("{:04}-{:02}-{:02}", d.year, d.month, d.day));
                }
                return Value::Date(Date::new(
                    i64::from(d.year),
                    u32::from(d.month),
                    u32::from(d.day),
                ));
            }
            if zero {
                return Value::String(format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}{}",
                    d.year,
                    d.month,
                    d.day,
                    d.hour,
                    d.minute,
                    d.second,
                    fraction(u64::from(d.microsecond), fsp)
                ));
            }
            let us = u64::from(d.microsecond);
            let secs = local_seconds(
                u64::from(d.year),
                u64::from(d.month),
                u64::from(d.day),
                u64::from(d.hour),
                u64::from(d.minute),
                u64::from(d.second),
            )
            .saturating_add(i64::try_from(us / 1_000_000).unwrap_or(0));
            let nanos = u32::try_from((us % 1_000_000).saturating_mul(1000)).unwrap_or(0);
            Value::Time(Time::utc(secs, nanos))
        }
        wire::Value::Bytes(b) => match col.typ {
            TYPE_NEWDECIMAL | TYPE_DECIMAL => {
                Value::Decimal(String::from_utf8_lossy(b).into_owned())
            }
            TYPE_JSON => Value::Json(String::from_utf8_lossy(b).into_owned()),
            TYPE_BIT => {
                let mut u = 0u64;
                for &c in b {
                    u = u.checked_shl(8).unwrap_or(0) | u64::from(c);
                }
                Value::Uint(u)
            }
            TYPE_GEOMETRY => Value::Bytes(b.to_vec()),
            _ if col.collation == BINARY_COLLATION => Value::Bytes(b.to_vec()),
            _ => match std::str::from_utf8(b) {
                Ok(s) => Value::String(s.to_owned()),
                Err(_) => Value::Bytes(b.to_vec()),
            },
        },
    }
}

/// A snapshot's connection, closed when dropped.
pub(crate) struct SnapConn(Box<dyn SrcConn>);

impl SnapConn {
    pub(crate) fn conn(&mut self) -> &mut dyn SrcConn {
        self.0.as_mut()
    }
}

impl Drop for SnapConn {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl MysqlSource {
    /// The rows a page reads (`batch_size`).
    fn batch_size(&self) -> usize {
        self.p.batch_size().clamp(1, MAX_QUERY_ROWS)
    }

    /// Connects for a snapshot: the server checked, the session's times in UTC, its
    /// transactions `REPEATABLE READ`.
    pub(crate) fn snapshot_conn(&self, ctx: &Ctx) -> Result<(SnapConn, Server), String> {
        let mut c = SnapConn((self.dial)(ctx).map_err(|e| e.to_string())?);
        let srv = check_server(c.conn())?;
        for q in [
            "SET SESSION time_zone = '+00:00'",
            "SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ",
        ] {
            c.conn()
                .exec(q)
                .map_err(|e| format!("mysql: the snapshot's session: {e}"))?;
        }
        Ok((c, srv))
    }

    /// The tables read, sorted by `db.table`, each with its columns and key; a table without a
    /// primary key, and none named in `keys`, is refused.
    pub(crate) fn snapshot_tables(&self, c: &mut dyn SrcConn) -> Result<Vec<SnapTable>, String> {
        let rows = c
            .query_all(
                "SELECT TABLE_SCHEMA, TABLE_NAME FROM information_schema.TABLES WHERE TABLE_TYPE = 'BASE TABLE'",
                &[],
            )
            .map_err(|e| format!("mysql: listing the tables: {e}"))?;
        let mut out: Vec<SnapTable> = rows
            .iter()
            .map(|r| SnapTable {
                db: str_of(r.first().and_then(Option::as_deref)).to_owned(),
                name: str_of(r.get(1).and_then(Option::as_deref)).to_owned(),
                info: TableInfo::default(),
                key: Vec::new(),
            })
            .filter(|t| included(&self.p, &t.ns()))
            .collect();
        out.sort_by_key(SnapTable::ns);
        for t in &mut out {
            t.info = read_table(c, &t.db, &t.name)?;
            let ns = t.ns();
            if let Some(names) = self.p.keys.get(&ns) {
                for n in names {
                    let Some(i) = t.info.index(n) else {
                        return Err(format!(
                            "mysql: keys names column {n:?}, which {ns} does not have"
                        ));
                    };
                    t.key.push(i);
                }
            } else {
                t.key.clone_from(&t.info.pk);
            }
            if t.key.is_empty() {
                return Err(format!(
                    "mysql: {ns} has no primary key, by which a snapshot reads it: name its key's columns in keys, or leave it out of tables"
                ));
            }
        }
        Ok(out)
    }

    /// Reads table `t`'s rows by key, from after `after` (excluded) or from `lo` (included), to
    /// before `hi`, `None` unbounded, a page of `batch_size` rows at a time, each page in a
    /// transaction of its own with a consistent snapshot, handing each row's record to `each`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn read_range(
        &self,
        ctx: &Ctx,
        c: &mut dyn SrcConn,
        t: &SnapTable,
        mut after: Option<Value>,
        lo: Option<&Value>,
        hi: Option<&Value>,
        each: &mut dyn FnMut(Record) -> Result<(), String>,
    ) -> Result<(), String> {
        let ns = t.ns();
        let n = self.batch_size();
        let select = format!("SELECT {} FROM {}", t.cols(&t.all()), t.from());
        let order = format!(" ORDER BY {} LIMIT {n}", t.cols(&t.key));
        loop {
            if ctx.is_done() {
                return Err(stopped());
            }
            let mut conds = Vec::new();
            let mut args = Vec::new();
            let bounds = [
                (after
                    .as_ref()
                    .map_or_else(|| (">=", lo), |a| (">", Some(a)))),
                ("<", hi),
            ];
            for (op, k) in bounds {
                if let Some(k) = k {
                    let (w, a) = t.compare(op, k)?;
                    conds.push(w);
                    args.extend(a);
                }
            }
            let mut q = select.clone();
            if !conds.is_empty() {
                q.push_str(" WHERE ");
                q.push_str(&conds.join(" AND "));
            }
            q.push_str(&order);
            let params: Vec<Param<'_>> = args.iter().map(KeyArg::param).collect();
            let read = |e: wire::Error| format!("mysql: reading {ns}: {e}");
            c.exec("START TRANSACTION WITH CONSISTENT SNAPSHOT")
                .map_err(read)?;
            let rows = c.query_values(&q, &params, n).map_err(read)?;
            c.exec("COMMIT").map_err(read)?;
            let got = rows.len();
            for (i, row) in rows.into_iter().enumerate() {
                let fields: Vec<Field> = row
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| Field::new(t.col_name(i), v))
                    .collect();
                let key = t.key_of(&fields);
                if i.saturating_add(1) == got {
                    // The page's last key, which the next page reads after.
                    after = Some(key.clone());
                }
                let mut rec = Record::default();
                crate::NAME.clone_into(&mut rec.source);
                rec.namespace.clone_from(&ns);
                rec.op = Some(Op::Insert);
                rec.key = key;
                rec.after = Value::Map(fields);
                each(rec)?;
            }
            if got < n {
                return Ok(());
            }
        }
    }

    /// Reads every table read, on `c`, from where `at` says (the table being read and its last
    /// key), in order, handing each row on as an insert; each record's position is the stream's
    /// `start` with the snapshot's progress, and the last record's `start` alone, so that a
    /// restart after it reads the stream.
    pub(crate) fn snapshot(
        &self,
        ctx: &Ctx,
        run: &Run<'_>,
        c: &mut dyn SrcConn,
        start: &Position,
        at: Option<&SnapPos>,
    ) -> Result<(), String> {
        let tables = self.snapshot_tables(c)?;
        if at.is_none() {
            (self.log)(
                LogLevel::Info,
                &format!(
                    "a snapshot of {} tables, the stream to start at {}",
                    tables.len(),
                    start.marshal()
                ),
            );
        }
        let mut held: Option<Record> = None;
        for t in &tables {
            let ns = t.ns();
            let mut after = None;
            if let Some(a) = at {
                if ns < a.table {
                    continue;
                }
                if ns == a.table {
                    if let Some(k) = &a.key {
                        after = Some(
                            Value::from_json(k)
                                .map_err(|e| format!("mysql: the checkpoint's key {k}: {e}"))?,
                        );
                    }
                }
            }
            let head = snap_head(Some(start), &ns);
            self.read_range(ctx, c, t, after, None, None, &mut |mut rec| {
                rec.position = Some(snap_pos(&head, &rec.key, "}}"));
                if let Some(h) = held.take() {
                    run.emit(h).map_err(|_| stopped())?;
                }
                held = Some(rec);
                Ok(())
            })?;
        }
        if let Some(mut h) = held {
            h.position = Some(start.marshal());
            run.emit(h).map_err(|_| stopped())?;
        }
        Ok(())
    }

    /// Reads the snapshot when the checkpoint is inside one, or when `snapshot` asks for one
    /// (`initial` without a checkpoint, `always`), and returns where the stream starts: the
    /// checkpoint, or the position read before the tables. A new snapshot's start is saved
    /// first (`save_start`), its snapshot not begun, so that a run killed before its first
    /// record is acknowledged reads the snapshot again and streams from that start, rather than
    /// from a later one that would miss what changed between (an empty snapshot's case too).
    pub(crate) fn snapshot_first(
        &self,
        ctx: &Ctx,
        run: &Run<'_>,
        from: Option<Position>,
    ) -> Result<Option<Position>, String> {
        let mode = self.p.snapshot();
        let r = match from {
            Some(mut f) if f.snapshot.is_some() => {
                let at = f.snapshot.take();
                let (mut c, _) = self.snapshot_conn(ctx)?;
                self.snapshot(ctx, run, c.conn(), &f, at.as_ref())
                    .map(|()| Some(f))
            }
            f if (f.is_none() && mode != "never") || mode == "always" => {
                let (mut c, srv) = self.snapshot_conn(ctx)?;
                let start = binlog_status(c.conn(), srv)?;
                if f.is_none() {
                    let mut at = start.clone();
                    at.snapshot = Some(SnapPos::default());
                    run.save_start(&at.marshal())?;
                }
                self.snapshot(ctx, run, c.conn(), &start, None)
                    .map(|()| Some(start))
            }
            f => Ok(f),
        };
        r.map_err(|e| if ctx.is_done() { stopped() } else { e })
    }
}

/// A chunk's bound, a key in canonical JSON.
fn bound(b: Option<&String>) -> Result<Option<Value>, String> {
    b.map(|s| Value::from_json(s).map_err(|e| format!("mysql: the chunk's bound {s}: {e}")))
        .transpose()
}

impl Chunker for MysqlSource {
    /// Splits a job's snapshot into ranges of each table's key, `chunk_rows` rows each, bounded
    /// by the keys found every `chunk_rows` rows in key order (`LIMIT 1 OFFSET n`, an index scan,
    /// exact); `information_schema`'s estimate of a table's rows reckons its last chunk's. None
    /// with `snapshot` `never`, whose job reads the binlog to its end.
    fn chunks(&self, ctx: &Ctx) -> Result<Vec<Chunk>, String> {
        if self.p.snapshot() == "never" {
            return Ok(Vec::new());
        }
        let (mut c, _) = self.snapshot_conn(ctx)?;
        let c = c.conn();
        let tables = self.snapshot_tables(c)?;
        if tables.len() > MAX_CHUNKS {
            return Err(format!(
                "mysql: {} tables, past the {MAX_CHUNKS} chunks a job may have",
                tables.len()
            ));
        }
        let per = self.p.chunk_rows().max(1);
        let per_rows = i64::try_from(per).unwrap_or(i64::MAX);
        let mut plan: Vec<Chunk> = Vec::new();
        for (i, t) in tables.iter().enumerate() {
            if ctx.is_done() {
                return Err(stopped());
            }
            let ns = t.ns();
            let est = c
                .query_all(
                    "SELECT COALESCE(TABLE_ROWS, 0) FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
                    &[&t.db, &t.name],
                )
                .map_err(|e| format!("mysql: the rows of {ns}: {e}"))?;
            let rows: i64 = est
                .first()
                .and_then(|r| r.first())
                .and_then(Option::as_deref)
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let left = tables.len().saturating_sub(i).saturating_sub(1);
            let room = MAX_CHUNKS.saturating_sub(plan.len()).saturating_sub(left);
            let mut bounds: Vec<String> = Vec::new();
            let mut lo: Option<Value> = None;
            while bounds.len().saturating_add(1) < room {
                let mut q = format!("SELECT {} FROM {}", t.cols(&t.key), t.from());
                let mut args = Vec::new();
                if let Some(l) = &lo {
                    let (w, a) = t.compare(">=", l)?;
                    q.push_str(" WHERE ");
                    q.push_str(&w);
                    args = a;
                }
                q.push_str(&format!(
                    " ORDER BY {} LIMIT 1 OFFSET {per}",
                    t.cols(&t.key)
                ));
                let params: Vec<Param<'_>> = args.iter().map(KeyArg::param).collect();
                let found = c
                    .query_values(&q, &params, 1)
                    .map_err(|e| format!("mysql: splitting {ns}: {e}"))?;
                let Some(first) = found.into_iter().next() else {
                    break;
                };
                // The first key of the next chunk, which ends this one.
                let key = Value::Map(
                    first
                        .into_iter()
                        .zip(&t.key)
                        .map(|(v, &k)| Field::new(t.col_name(k), v))
                        .collect(),
                );
                bounds.push(
                    key.to_json()
                        .map_err(|e| format!("mysql: splitting {ns}: {e}"))?,
                );
                lo = Some(key);
            }
            let nb = i64::try_from(bounds.len()).unwrap_or(i64::MAX);
            for j in 0..=bounds.len() {
                plan.push(Chunk {
                    namespace: ns.clone(),
                    lo: j.checked_sub(1).and_then(|k| bounds.get(k)).cloned(),
                    hi: bounds.get(j).cloned(),
                    rows: if j < bounds.len() {
                        per_rows
                    } else {
                        rows.saturating_sub(nb.saturating_mul(per_rows)).max(0)
                    },
                });
            }
        }
        Ok(plan)
    }

    /// Reads a chunk of a table, its keys from `lo` to before `hi`, after `from`'s key when
    /// `from` is set; each record's position is `{"table", "key"}`, the chunk's own.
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
                let bad = |e: String| format!("mysql: the chunk's position {f}: {e}");
                let J::Object(ms) = akit_config::value::parse(f).map_err(|e| bad(e.to_string()))?
                else {
                    return Err(bad("not a JSON object".to_owned()));
                };
                match SnapPos::of(&ms).map_err(bad)?.key {
                    Some(k) => Some(Value::from_json(&k).map_err(bad)?),
                    None => None,
                }
            }
            None => None,
        };
        let (mut c, _) = self.snapshot_conn(ctx)?;
        let c = c.conn();
        let tables = self.snapshot_tables(c)?;
        let Some(t) = tables.iter().find(|t| t.ns() == chunk.namespace) else {
            return Err(format!(
                "mysql: the chunk's table {} is not read any more",
                chunk.namespace
            ));
        };
        let head = snap_head(None, &t.ns());
        let r = self.read_range(
            ctx,
            c,
            t,
            after,
            lo.as_ref(),
            hi.as_ref(),
            &mut |mut rec| {
                rec.position = Some(snap_pos(&head, &rec.key, "}"));
                emit(rec).map_err(|e| e.to_string())
            },
        );
        r.map_err(|e| if ctx.is_done() { stopped() } else { e })
    }
}
