//! The sink `clickhouse` (fit's `syncclickhouse.Sink`): records inserted as `JSONEachRow` rows
//! with a deduplication token, deletes as flagged rows of a `ReplacingMergeTree` or as
//! lightweight `DELETE`s.

use std::fmt::Write as _;
use std::sync::Arc;

use akio_crypto::base64::STANDARD_NO_PAD;
use akio_crypto::hash::Sha256;
use akit_config::sync::{ChDeletes, ChTablePart, ClickHouseSink as Conf};
use akit_sync::{Ctx, Field, Kind, Op, Record, Registry, Sink, Time, Value, WriteError};

use crate::conn::{Conn, Error, Query, quote_ident, quote_name, quote_string};

/// The most bytes of a lightweight `DELETE`'s text, below the server's `max_query_size` of 256
/// KiB (fit's `maxDeleteQuery`).
pub const MAX_DELETE_QUERY: usize = 128 << 10;

/// The sink `clickhouse`.
pub struct ClickHouseSink {
    conn: Conn,
    settings: Query,
    table: Vec<ChTablePart>,
    plain: bool,
    version_column: String,
    version_field: String,
    deleted_column: String,
    deletes: ChDeletes,
    max_request: usize,
}

impl std::fmt::Debug for ClickHouseSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClickHouseSink")
            .field("conn", &self.conn)
            .finish_non_exhaustive()
    }
}

/// A record as the sink writes it.
#[derive(Debug, Default)]
struct Item {
    table: String,
    /// A `JSONEachRow` line, ending in a newline; empty for a record not inserted.
    row: Vec<u8>,
    /// A lightweight `DELETE`'s condition on the key; empty for a record not deleted so.
    cond: Vec<u8>,
    skip: bool,
    /// Why the record cannot be written, for good.
    err: Option<String>,
}

impl Item {
    fn refused(msg: impl Into<String>) -> Item {
        Item {
            err: Some(msg.into()),
            ..Item::default()
        }
    }

    fn is_delete(&self) -> bool {
        !self.cond.is_empty()
    }
}

/// A time in Unix nanoseconds, 0 before 1970, saturating past 2262 (Go's `UnixNano` clamped at
/// 0).
fn unix_nanos(t: &Time) -> u64 {
    let n = i128::from(t.secs)
        .saturating_mul(1_000_000_000)
        .saturating_add(i128::from(t.nanos));
    u64::try_from(n.clamp(0, i128::from(i64::MAX))).unwrap_or(0)
}

impl ClickHouseSink {
    /// The sink of `c`: its password read from the environment and its TLS files read now, as
    /// the pipeline loads; its client on the registry's engine, or on one of its own made at the
    /// first write when the registry has none.
    ///
    /// # Errors
    ///
    /// The password's variable unset, a TLS file that does not read.
    pub fn new(c: &Conf, reg: &Registry) -> Result<ClickHouseSink, String> {
        ClickHouseSink::with_env(c, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](ClickHouseSink::new), the password read by `env` (the tests').
    pub(crate) fn with_env(
        c: &Conf,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<ClickHouseSink, String> {
        let conn = Conn::with_env(&c.conn, reg.engine_ref(), env)?;
        let table = if c.table.is_empty() {
            vec![ChTablePart::Namespace]
        } else {
            c.table.clone()
        };
        Ok(ClickHouseSink {
            conn,
            settings: c.conn.settings.clone(),
            table,
            plain: c.plain,
            version_column: c.version_column().to_owned(),
            version_field: c.version_field.clone(),
            deleted_column: c.deleted_column().to_owned(),
            deletes: c.deletes,
            max_request: c.max_request_bytes(),
        })
    }

    /// The connection, which the tests share.
    #[must_use]
    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    /// Runs `SELECT 1` with the sink's credentials and database (fit's `Sink.Test`). It writes
    /// nothing, so whether they may insert into the tables is not known before the first batch.
    ///
    /// # Errors
    ///
    /// As [`Conn::test`].
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        self.conn.test(ctx)
    }

    fn table_of(&self, r: &Record) -> String {
        let mut b = String::new();
        for p in &self.table {
            match p {
                ChTablePart::Text(t) => b.push_str(t),
                ChTablePart::Namespace => b.push_str(&r.namespace),
            }
        }
        b
    }

    /// Makes `r`'s item.
    fn build(&self, r: &Record) -> Item {
        let op = match r.op {
            Some(Op::Ddl) => {
                return Item {
                    skip: true,
                    ..Item::default()
                };
            }
            Some(op @ (Op::Insert | Op::Update | Op::Message)) => op,
            Some(Op::Delete) => match self.deletes {
                ChDeletes::Ignore => {
                    return Item {
                        skip: true,
                        ..Item::default()
                    };
                }
                ChDeletes::Delete => {
                    return match key_condition(&r.key) {
                        Ok(cond) => Item {
                            table: self.table_of(r),
                            cond,
                            ..Item::default()
                        },
                        Err(e) => Item::refused(e),
                    };
                }
                ChDeletes::Flag => Op::Delete,
            },
            None => return Item::refused("a record of operation none"),
        };
        let table = self.table_of(r);
        if table.is_empty() {
            return Item::refused("the record's table is empty");
        }
        let mut row = &r.after;
        if row.is_null() || op == Op::Delete {
            row = &r.before;
        }
        if row.is_null() && op == Op::Delete {
            row = &r.key;
        }
        if row.kind() != Kind::Map {
            let what = if op == Op::Delete {
                "row before, or key,"
            } else {
                "row"
            };
            return Item::refused(format!(
                "a {op}'s {what} is a {}, not a map of columns",
                row.kind()
            ));
        }
        let mut b = String::new();
        if self.plain {
            if let Err(e) = akit_sync::append_plain(&mut b, row) {
                return Item::refused(e);
            }
        } else {
            let version = match self.version(r, row) {
                Ok(v) => v,
                Err(e) => return Item::refused(e),
            };
            let mut fields: Vec<Field> = row
                .fields()
                .iter()
                .filter(|f| f.name != self.version_column && f.name != self.deleted_column)
                .cloned()
                .collect();
            fields.push(Field::new(
                self.version_column.clone(),
                Value::Uint(version),
            ));
            fields.push(Field::new(
                self.deleted_column.clone(),
                Value::Int(i64::from(op == Op::Delete)),
            ));
            if let Err(e) = akit_sync::append_plain(&mut b, &Value::Map(fields)) {
                return Item::refused(e);
            }
        }
        b.push('\n');
        if b.len() > self.max_request {
            return Item::refused(format!(
                "the row is {} bytes, more than max_request_bytes",
                b.len()
            ));
        }
        Item {
            table,
            row: b.into_bytes(),
            ..Item::default()
        }
    }

    /// A row's version (fit's `Sink.version`): `version_field`'s value, or the commit time in
    /// Unix nanoseconds, or 0 when the source gives none. A snapshot's rows have none: versioned
    /// 0, they never outrank a change, which the stream after the snapshot, replayed over it
    /// after a restart, then wins with; rows of one version are kept as the last written, as
    /// `ReplacingMergeTree` keeps them.
    pub(crate) fn version(&self, r: &Record, row: &Value) -> Result<u64, String> {
        if self.version_field.is_empty() {
            return Ok(r.commit_time.as_ref().map_or(0, unix_nanos));
        }
        let f = &self.version_field;
        let v = row
            .get(f)
            .filter(|v| !v.is_null())
            .or_else(|| r.key.get(f).filter(|v| !v.is_null()));
        match v {
            None => Err(format!("the record has no {f} to version it by")),
            Some(Value::Uint(u)) => Ok(*u),
            Some(Value::Int(i)) if *i >= 0 => Ok(u64::try_from(*i).unwrap_or(0)),
            Some(Value::Time(t)) => Ok(unix_nanos(t)),
            Some(Value::Date(d)) => Ok(unix_nanos(&Time::utc(
                akit_observe::time::days_from_civil(d.year, d.month, d.day).saturating_mul(86_400),
                0,
            ))),
            Some(other) => Err(format!(
                "{f} is a {}, not a uint, a non-negative int or a time to version a row by",
                other.kind()
            )),
        }
    }

    fn query(&self, sql: &str) -> Query {
        let mut q = self.settings.clone();
        if !sql.is_empty() {
            q.insert("query".into(), sql.into());
        }
        q
    }

    /// Sends one `INSERT` of `items`' rows.
    fn insert(
        &self,
        ctx: &Ctx,
        table: &str,
        recs: &[Arc<Record>],
        items: &[Item],
    ) -> Result<(), Error> {
        let mut q = self.query(&format!(
            "INSERT INTO {} FORMAT JSONEachRow",
            quote_name(table)
        ));
        q.insert("date_time_input_format".into(), "best_effort".into());
        if self.deletes == ChDeletes::Delete {
            // A DELETE written again would remove the rows inserted after it, which a
            // deduplicated insert would not bring back.
            q.insert("insert_deduplicate".into(), "0".into());
        } else if let Some(token) = dedup_token(table, recs) {
            q.insert("insert_deduplication_token".into(), token);
        }
        let mut body = Vec::with_capacity(items.iter().map(|it| it.row.len()).sum());
        for it in items {
            body.extend_from_slice(&it.row);
        }
        self.conn.send(ctx, &q, &body).map(|_| ())
    }

    /// Sends one lightweight `DELETE` of `items`' keys.
    fn delete(&self, ctx: &Ctx, table: &str, items: &[Item]) -> Result<(), Error> {
        let mut b = Vec::new();
        b.extend_from_slice(b"DELETE FROM ");
        b.extend_from_slice(quote_name(table).as_bytes());
        b.extend_from_slice(b" WHERE ");
        for (k, it) in items.iter().enumerate() {
            if k > 0 {
                b.extend_from_slice(b" OR ");
            }
            b.extend_from_slice(&it.cond);
        }
        self.conn.send(ctx, &self.query(""), &b).map(|_| ())
    }
}

/// A lightweight `DELETE`'s condition on `key` (fit's `keyCondition`): each field equal to its
/// value, joined by `AND`, a null by `IS NULL`.
pub(crate) fn key_condition(key: &Value) -> Result<Vec<u8>, String> {
    let fields = match key {
        Value::Map(fs) if !fs.is_empty() => fs,
        other => {
            return Err(format!(
                "a delete's key is a {}, not a map of columns to delete by",
                other.kind()
            ));
        }
    };
    let mut b = vec![b'('];
    for (i, f) in fields.iter().enumerate() {
        if i > 0 {
            b.extend_from_slice(b" AND ");
        }
        b.extend_from_slice(quote_ident(&f.name).as_bytes());
        if f.value.is_null() {
            b.extend_from_slice(b" IS NULL");
            continue;
        }
        b.extend_from_slice(b" = ");
        literal(&mut b, &f.value)?;
    }
    b.push(b')');
    Ok(b)
}

/// Appends `v` as a SQL literal ClickHouse compares a column with (fit's `Literal`): numbers
/// bare, strings and bytes quoted, a time by `parseDateTime64BestEffort`, a date by `toDate`,
/// other values as their plain JSON quoted.
///
/// # Errors
///
/// A float that is NaN or infinite, in it or in an array or map of it.
pub fn literal(b: &mut Vec<u8>, v: &Value) -> Result<(), String> {
    match v {
        Value::Null => b.extend_from_slice(b"NULL"),
        Value::Bool(_) | Value::Int(_) | Value::Uint(_) | Value::Decimal(_) => {
            b.extend_from_slice(&akit_sync::text_of(v));
        }
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(format!(
                    "{} is no key to delete by",
                    String::from_utf8_lossy(&akit_sync::text_of(v))
                ));
            }
            b.extend_from_slice(&akit_sync::text_of(v));
        }
        Value::String(_) | Value::Bytes(_) => quote_string(b, &akit_sync::text_of(v)),
        Value::Time(_) => {
            b.extend_from_slice(b"parseDateTime64BestEffort(");
            quote_string(b, &akit_sync::text_of(v));
            b.extend_from_slice(b", 9)");
        }
        Value::Date(_) => {
            b.extend_from_slice(b"toDate(");
            quote_string(b, &akit_sync::text_of(v));
            b.push(b')');
        }
        Value::Json(_) | Value::Array(_) | Value::Map(_) => {
            let mut s = String::new();
            akit_sync::append_plain(&mut s, v)?;
            quote_string(b, s.as_bytes());
        }
    }
    Ok(())
}

/// The `insert_deduplication_token` of an `INSERT` of `recs` into `table` (fit's `DedupToken`):
/// `fit-` and 40 hex digits of a SHA-256 of the table, the first and the last record's
/// positions and the count, so that the same records written again, after a crash or a retry,
/// make the same token and the server drops them; byte for byte fit's, so that a pipeline moved
/// between fit and akit keeps it. A record without a position is placed by the nearest one
/// before it with one (`+n`), or after it (`-n`) for those before any. None when no record has
/// a position.
#[must_use]
pub fn dedup_token(table: &str, recs: &[Arc<Record>]) -> Option<String> {
    let last = recs.len().checked_sub(1)?;
    let first = anchor(recs, 0)?;
    let last = anchor(recs, last)?;
    let mut input = String::new();
    let _ = write!(input, "{table}\0{first}\0{last}\0{}", recs.len());
    let sum = Sha256::digest(input.as_bytes());
    let mut out = String::from("fit-");
    for byte in sum.iter().take(20) {
        let _ = write!(out, "{byte:02x}");
    }
    Some(out)
}

fn position(r: &Record) -> Option<&str> {
    r.position.as_deref().filter(|p| !p.is_empty())
}

fn anchor(recs: &[Arc<Record>], i: usize) -> Option<String> {
    for k in (0..=i).rev() {
        if let Some(p) = recs.get(k).and_then(|r| position(r)) {
            return Some(format!(
                "{}+{}",
                STANDARD_NO_PAD.encode(p),
                i.saturating_sub(k)
            ));
        }
    }
    for k in i.saturating_add(1)..recs.len() {
        if let Some(p) = recs.get(k).and_then(|r| position(r)) {
            return Some(format!(
                "{}-{}",
                STANDARD_NO_PAD.encode(p),
                k.saturating_sub(i)
            ));
        }
    }
    None
}

impl Sink for ClickHouseSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Writes the batch in order (fit's `Sink.Write`): each run of records for one table an
    /// `INSERT`, with a deduplication token from its first and last positions, and each run of
    /// lightweight deletes a `DELETE`. It returns `Ok` once every record is written, or an
    /// error at the first one that is not: those before it are written. A row the server
    /// cannot parse is a permanent error at that row, the rows before it in its `INSERT`
    /// written again without it; any other failure is the run's first record's, retried by
    /// the pipeline.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let items: Vec<Item> = batch.iter().map(|r| self.build(r)).collect();
        let mut i = 0;
        while let Some(it) = items.get(i) {
            if let Some(e) = &it.err {
                return Err(WriteError::at(i, e.clone()).permanent());
            }
            if it.skip {
                i = i.saturating_add(1);
                continue;
            }
            let (mut j, mut size) = (i, 0usize);
            while let Some(next) = items.get(j) {
                if next.err.is_some()
                    || next.skip
                    || next.table != it.table
                    || next.is_delete() != it.is_delete()
                {
                    break;
                }
                let n = next
                    .row
                    .len()
                    .saturating_add(next.cond.len())
                    .saturating_add(4);
                let total = size.saturating_add(n);
                if j > i
                    && ((!it.is_delete() && total > self.max_request)
                        || (it.is_delete() && total > MAX_DELETE_QUERY))
                {
                    break;
                }
                size = total;
                j = j.saturating_add(1);
            }
            let run = items.get(i..j).unwrap_or_default();
            if it.is_delete() {
                if let Err(e) = self.delete(ctx, &it.table, run) {
                    return Err(WriteError::at(i, e.to_string()));
                }
                i = j;
                continue;
            }
            let recs = batch.get(i..j).unwrap_or_default();
            if let Err(e) = self.insert(ctx, &it.table, recs, run) {
                if let Some(se) = e.server().filter(|se| se.data_error()) {
                    let mut bad = se.row().saturating_sub(1);
                    if bad > 0 && bad < j.saturating_sub(i) {
                        // The rows before the bad one again, as an INSERT of their own.
                        let end = i.saturating_add(bad);
                        if let Err(e2) = self.insert(
                            ctx,
                            &it.table,
                            batch.get(i..end).unwrap_or_default(),
                            items.get(i..end).unwrap_or_default(),
                        ) {
                            return Err(WriteError::at(i, e2.to_string()));
                        }
                    } else {
                        bad = 0;
                    }
                    return Err(WriteError::at(i.saturating_add(bad), e.to_string()).permanent());
                }
                return Err(WriteError::at(i, e.to_string()));
            }
            i = j;
        }
        Ok(())
    }

    /// A job may write through several writers at once: a key goes to one writer, and the
    /// server takes inserts at once (fit's `ParallelWrites`).
    fn parallel_writes(&self) -> bool {
        true
    }
}
