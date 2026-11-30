//! The source `clickhouse` (fit's `syncclickhouse.Source`): a table's or a query's rows read by
//! keyset, `(cursor, key) > (last)`, in pages, then polled by the cursor; in a job, chunks of
//! the key.

use std::fmt::Write as _;

use akit_config::sync::{ChSnapshot, ClickHouseSource as Conf};
use akit_config::value::Value as Json;
use akit_sync::json::append_string;
use akit_sync::{
    Chunk, Chunker, Ctx, Field, MAX_CHUNKS, Op, Record, Registry, Run, Source, Stopped, Value,
};

use crate::conn::{Conn, Query, clip, quote_ident, quote_name};
use crate::values::{READ_SETTINGS, escape_param, to_value, unwrap};

/// The aliases of the order's columns as `toString` writes them, `__akit_0` and on, and of the
/// inner query, `__akit`.
const ALIAS: &str = "__akit";

/// A column's value as the position keeps it: its type and its text as `toString` writes it,
/// which a query parameter of the type reads back (fit's `bound`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bound {
    /// The column's type, without `Nullable` and `LowCardinality`.
    pub t: String,
    /// Its value's text.
    pub v: String,
}

/// Appends `bs` as Go's `json.Marshal` writes fit's `[]bound`: `[{"t":...,"v":...},...]`.
fn append_bounds(b: &mut String, bs: &[Bound]) {
    b.push('[');
    for (i, x) in bs.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        b.push_str("{\"t\":");
        append_string(b, &x.t);
        b.push_str(",\"v\":");
        append_string(b, &x.v);
        b.push('}');
    }
    b.push(']');
}

/// The position of the last row read: `{"after":[...]}`, byte for byte fit's.
#[must_use]
pub fn position_of(at: &[Bound]) -> String {
    let mut b = String::from("{\"after\":");
    append_bounds(&mut b, at);
    b.push('}');
    b
}

/// The member `key` of an object, its name in any case, as Go's `encoding/json` matches a
/// struct's field (the last one given wins).
fn member<'a>(v: &'a Json, key: &str) -> Option<&'a Json> {
    match v {
        Json::Object(ms) => ms
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v),
        _ => None,
    }
}

/// Reads `[{"t":...,"v":...},...]` as Go's `json.Unmarshal` reads fit's `[]bound`: null as
/// none, other members ignored, a missing one empty.
fn bounds_of(v: &Json) -> Result<Vec<Bound>, String> {
    match v {
        Json::Null => Ok(Vec::new()),
        Json::Array(xs) => xs
            .iter()
            .map(|x| {
                if !matches!(x, Json::Object(_) | Json::Null) {
                    return Err("a bound is not an object".to_owned());
                }
                let s = |k: &str| match member(x, k) {
                    None | Some(Json::Null) => Ok(String::new()),
                    Some(Json::String(s)) => Ok(s.clone()),
                    Some(_) => Err(format!("a bound's {k} is not a string")),
                };
                Ok(Bound {
                    t: s("t")?,
                    v: s("v")?,
                })
            })
            .collect(),
        _ => Err("the bounds are not an array".into()),
    }
}

fn parse_json(s: &str) -> Result<Json, String> {
    akit_config::value::parse(s).map_err(|e| e.to_string())
}

/// Reads a position (fit's `parsePosition`): at most `most` bounds.
pub(crate) fn parse_position(p: &str, most: usize) -> Result<Vec<Bound>, String> {
    let bad = |e: &str| format!("clickhouse: the position {p}: {e}");
    let v = parse_json(p).map_err(|e| bad(&e))?;
    if !matches!(v, Json::Object(_) | Json::Null) {
        return Err(bad("not an object"));
    }
    let after = member(&v, "after").map_or(Ok(Vec::new()), bounds_of);
    let after = after.map_err(|e| bad(&e))?;
    if after.len() > most {
        return Err(format!(
            "clickhouse: the position {p} has {} values, more than the {most} columns the rows are ordered by: the cursor or the key changed",
            after.len()
        ));
    }
    Ok(after)
}

/// A row read: its columns, and the bounds of the columns it is ordered by.
#[derive(Debug)]
pub(crate) struct Row {
    pub(crate) fields: Vec<Field>,
    pub(crate) at: Vec<Bound>,
}

/// The array of a JSON line.
fn array_of(line: &str) -> Option<Vec<Json>> {
    match parse_json(line).ok()? {
        Json::Array(a) => Some(a),
        _ => None,
    }
}

fn strings_of(line: &str) -> Option<Vec<String>> {
    array_of(line)?
        .into_iter()
        .map(|v| match v {
            Json::String(s) => Some(s),
            _ => None,
        })
        .collect()
}

/// Reads `JSONCompactEachRowWithNamesAndTypes`, the last `cols.len()` columns the order's
/// `toString` (fit's `parseRows`).
pub(crate) fn parse_rows(body: &[u8], cols: &[String]) -> Result<Vec<Row>, String> {
    let text = std::str::from_utf8(body)
        .map_err(|e| format!("the answer is not UTF-8: {e}: {}", clip(body)))?;
    let mut lines = text.trim_end_matches('\n').split('\n');
    let (Some(l0), Some(l1)) = (lines.next(), lines.next()) else {
        return Err(format!("the answer has no names and types: {}", clip(body)));
    };
    let (names, types) = match (strings_of(l0), strings_of(l1)) {
        (Some(n), Some(t)) if n.len() == t.len() && n.len() >= cols.len() => (n, t),
        _ => {
            return Err(format!("the answer's names and types: {}", clip(body)));
        }
    };
    let n = names.len().saturating_sub(cols.len());
    let own = names.get(..n).unwrap_or_default();
    let mut col_type = Vec::with_capacity(cols.len());
    for c in cols {
        let Some(k) = own.iter().position(|x| x == c) else {
            return Err(format!("the rows have no column {c}"));
        };
        col_type.push(unwrap(types.get(k).map_or("", String::as_str)).to_owned());
    }
    let mut out = Vec::new();
    for line in lines {
        let vals = match array_of(line) {
            Some(v) if v.len() == names.len() => v,
            _ => return Err(format!("a row: {}", clip(line.as_bytes()))),
        };
        let mut fields = Vec::with_capacity(n);
        for ((name, t), raw) in names.iter().zip(&types).zip(&vals).take(n) {
            let v = to_value(t, raw).map_err(|e| format!("column {name}: {e}"))?;
            fields.push(Field::new(name.clone(), v));
        }
        let mut at = Vec::with_capacity(cols.len());
        for ((c, t), raw) in cols
            .iter()
            .zip(&col_type)
            .zip(vals.get(n..).unwrap_or_default())
        {
            let Json::String(text) = raw else {
                return Err(format!(
                    "column {c} is null, or not text, in a row: it cannot order rows"
                ));
            };
            at.push(Bound {
                t: t.clone(),
                v: text.clone(),
            });
        }
        out.push(Row { fields, at });
    }
    Ok(out)
}

/// `cols`, quoted, as a tuple, or the one column.
fn tuple(cols: &[String]) -> String {
    let q: Vec<String> = cols.iter().map(|c| quote_ident(c)).collect();
    if let [one] = q.as_slice() {
        return one.clone();
    }
    format!("({})", q.join(", "))
}

/// Adds to `wh` `cols`' tuple compared by `op` with the bounds, as query parameters named from
/// `prefix`: a prefix of `cols` when there are fewer bounds (fit's `compare`).
fn compare(
    wh: &mut Vec<String>,
    q: &mut Query,
    cols: &[String],
    op: &str,
    bs: &[Bound],
    prefix: &str,
) -> Result<(), String> {
    if bs.is_empty() {
        return Ok(());
    }
    let Some(cs) = cols.get(..bs.len()) else {
        return Err(format!(
            "{} bounds for the {} columns the rows are ordered by",
            bs.len(),
            cols.len()
        ));
    };
    let mut ps = Vec::with_capacity(bs.len());
    for (i, b) in bs.iter().enumerate() {
        let name = format!("{prefix}{i}");
        ps.push(format!("{{{name}:{}}}", b.t));
        q.insert(format!("param_{name}"), escape_param(&b.v));
    }
    let p = if let [one] = ps.as_slice() {
        one.clone()
    } else {
        format!("({})", ps.join(", "))
    };
    wh.push(format!("{} {op} {p}", tuple(cs)));
    Ok(())
}

fn quote_all(cols: &[String]) -> String {
    cols.iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The source `clickhouse`.
pub struct ClickHouseSource {
    conn: Conn,
    settings: Query,
    inner: String,
    key: Vec<String>,
    cursor: String,
    /// The columns the rows are ordered by: the cursor, if any, and the key.
    order: Vec<String>,
    deleted_column: String,
    namespace: String,
    snapshot: ChSnapshot,
    page_rows: usize,
    poll_interval: std::time::Duration,
    chunk_rows: u64,
}

impl std::fmt::Debug for ClickHouseSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClickHouseSource")
            .field("conn", &self.conn)
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl ClickHouseSource {
    /// The source of `c`: its password read from the environment and its TLS files read now,
    /// as the pipeline loads; its client on the registry's engine, or on one of its own made at
    /// the first request when the registry has none.
    ///
    /// # Errors
    ///
    /// The password's variable unset, a TLS file that does not read.
    pub fn new(c: &Conf, reg: &Registry) -> Result<ClickHouseSource, String> {
        ClickHouseSource::with_env(c, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](ClickHouseSource::new), the password read by `env` (the tests').
    pub(crate) fn with_env(
        c: &Conf,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<ClickHouseSource, String> {
        let conn = Conn::with_env(&c.conn, reg.engine_ref(), env)?;
        let inner = if c.table.is_empty() {
            c.query.trim().trim_end_matches(';').to_owned()
        } else {
            format!("SELECT * FROM {}", quote_name(&c.table))
        };
        let mut order = Vec::new();
        if !c.cursor.is_empty() {
            order.push(c.cursor.clone());
        }
        order.extend(c.key.iter().cloned());
        Ok(ClickHouseSource {
            conn,
            settings: c.conn.settings.clone(),
            inner,
            key: c.key.clone(),
            cursor: c.cursor.clone(),
            order,
            deleted_column: c.deleted_column.clone(),
            namespace: c.namespace().to_owned(),
            snapshot: c.snapshot,
            page_rows: c.page_rows(),
            poll_interval: c.poll_interval(),
            chunk_rows: c.chunk_rows,
        })
    }

    /// The connection, which the tests share.
    #[must_use]
    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    /// Runs `SELECT 1`, then the table or query with `LIMIT 0`, which reads no rows but needs
    /// it to be there and the right to select from it (fit's `Source.Test`).
    ///
    /// # Errors
    ///
    /// The server does not answer, or refuses either.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        self.conn.test(ctx)?;
        self.conn
            .send(
                ctx,
                &self.query(&format!("SELECT * FROM ({}) LIMIT 0", self.inner)),
                &[],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn query(&self, sql: &str) -> Query {
        let mut q = self.settings.clone();
        for (k, v) in READ_SETTINGS {
            q.insert(k.into(), v.into());
        }
        q.insert("query".into(), sql.into());
        q
    }

    /// Reads up to `limit` rows ordered by `cols`, after the bounds `after`, from `lo` on and
    /// before `hi` (fit's `page`).
    fn page(
        &self,
        ctx: &Ctx,
        cols: &[String],
        after: &[Bound],
        lo: &[Bound],
        hi: &[Bound],
        limit: usize,
    ) -> Result<Vec<Row>, String> {
        let mut sql = String::from("SELECT *");
        for (i, c) in cols.iter().enumerate() {
            let _ = write!(sql, ", toString({}) AS `{ALIAS}_{i}`", quote_ident(c));
        }
        let _ = write!(sql, " FROM ({}) AS `{ALIAS}`", self.inner);
        let mut q = self.query("");
        let mut wh = Vec::new();
        compare(&mut wh, &mut q, cols, ">", after, "a")?;
        compare(&mut wh, &mut q, cols, ">=", lo, "l")?;
        compare(&mut wh, &mut q, cols, "<", hi, "h")?;
        if !wh.is_empty() {
            let _ = write!(sql, " WHERE {}", wh.join(" AND "));
        }
        let _ = write!(
            sql,
            " ORDER BY {} LIMIT {limit} FORMAT JSONCompactEachRowWithNamesAndTypes",
            quote_all(cols)
        );
        q.insert("query".into(), sql);
        let body = self.conn.send(ctx, &q, &[]).map_err(|e| e.to_string())?;
        parse_rows(&body, cols)
    }

    /// A row's record, with its position (fit's `record`).
    fn record(&self, row: Row) -> Record {
        let m = Value::Map(row.fields);
        let key = self
            .key
            .iter()
            .map(|k| Field::new(k.clone(), m.get(k).cloned().unwrap_or_default()))
            .collect();
        let mut rec = Record::default();
        rec.source = crate::NAME.into();
        rec.namespace.clone_from(&self.namespace);
        rec.op = Some(Op::Insert);
        rec.key = Value::Map(key);
        rec.position = Some(position_of(&row.at));
        if !self.cursor.is_empty() {
            if let Some(Value::Time(t)) = m.get(&self.cursor) {
                rec.commit_time = Some(*t);
            }
        }
        if !self.deleted_column.is_empty() && m.get(&self.deleted_column).is_some_and(truthy) {
            rec.op = Some(Op::Delete);
            rec.before = m;
        } else {
            rec.after = m;
        }
        rec
    }

    /// The bound past the greatest cursor value there is, or none when there are no rows
    /// (fit's `greatestCursor`).
    fn greatest_cursor(&self, ctx: &Ctx) -> Result<Vec<Bound>, String> {
        let c = quote_ident(&self.cursor);
        let bad = |e: &str| format!("clickhouse: the cursor's greatest value: {e}");
        let body = self
            .conn
            .send(
                ctx,
                &self.query(&format!(
                    "SELECT count(), toString(max({c})), toTypeName(max({c})) FROM ({}) FORMAT JSONCompactEachRow",
                    self.inner
                )),
                &[],
            )
            .map_err(|e| bad(&e.to_string()))?;
        let text = String::from_utf8_lossy(&body);
        let out = match array_of(text.trim()) {
            Some(a) if a.len() == 3 => a,
            _ => return Err(bad(&clip(&body))),
        };
        let (n, v, t) = match (out.first(), out.get(1), out.get(2)) {
            (Some(Json::Number(n)), Some(Json::String(v)), Some(Json::String(t))) => {
                (n.parse::<i64>().map_err(|e| bad(&e.to_string()))?, v, t)
            }
            _ => return Err(bad(&clip(&body))),
        };
        if n == 0 {
            return Ok(Vec::new());
        }
        Ok(vec![Bound {
            t: unwrap(t).to_owned(),
            v: v.clone(),
        }])
    }

    /// The key of the row `chunk_rows` rows past `lo`'s, or none (fit's `skip`).
    fn skip(&self, ctx: &Ctx, lo: &[Bound]) -> Result<Option<Vec<Bound>>, String> {
        let bad = |e: &str| format!("clickhouse: planning the chunks: {e}");
        let mut sql = String::from("SELECT ");
        for (i, k) in self.key.iter().enumerate() {
            if i > 0 {
                sql.push_str(", ");
            }
            let k = quote_ident(k);
            let _ = write!(sql, "toString({k}), toTypeName({k})");
        }
        let _ = write!(sql, " FROM ({}) AS `{ALIAS}`", self.inner);
        let mut q = self.query("");
        let mut wh = Vec::new();
        compare(&mut wh, &mut q, &self.key, ">=", lo, "l").map_err(|e| bad(&e))?;
        if !wh.is_empty() {
            let _ = write!(sql, " WHERE {}", wh.join(" AND "));
        }
        let _ = write!(
            sql,
            " ORDER BY {} LIMIT 1 OFFSET {} FORMAT JSONCompactEachRow",
            quote_all(&self.key),
            self.chunk_rows
        );
        q.insert("query".into(), sql);
        let body = self
            .conn
            .send(ctx, &q, &[])
            .map_err(|e| bad(&e.to_string()))?;
        let text = String::from_utf8_lossy(&body);
        if text.trim().is_empty() {
            return Ok(None);
        }
        let out = match strings_of(text.trim()) {
            Some(o) if o.len() == self.key.len().saturating_mul(2) => o,
            _ => return Err(bad(&clip(&body))),
        };
        Ok(Some(
            out.chunks(2)
                .map(|p| Bound {
                    t: unwrap(p.get(1).map_or("", String::as_str)).to_owned(),
                    v: p.first().cloned().unwrap_or_default(),
                })
                .collect(),
        ))
    }
}

/// Whether a deleted column's value makes the row a delete: true, or a number not 0.
pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Uint(u) => *u != 0,
        _ => false,
    }
}

/// A read's error: [`Stopped`]'s once `ctx` is done, so that a pipeline stopping is not
/// reported as a failure; `clickhouse: ` and the error otherwise.
fn failed(ctx: &Ctx, e: &str) -> String {
    if ctx.is_done() {
        Stopped.to_string()
    } else {
        format!("clickhouse: {e}")
    }
}

fn chunk_bounds(s: Option<&str>) -> Result<Vec<Bound>, String> {
    match s {
        None | Some("") => Ok(Vec::new()),
        Some(s) => bounds_of(&parse_json(s)?),
    }
}

impl Source for ClickHouseSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Reads the rows past the checkpoint's, in pages, and with a cursor polls for more until
    /// `ctx` is done; without one, or in a job, it ends at the last row (fit's `Source.Run`).
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut after = match &run.from {
            Some(p) => parse_position(p, self.order.len())?,
            None if self.snapshot == ChSnapshot::Never => self.greatest_cursor(ctx)?,
            None => Vec::new(),
        };
        let limit = self.page_rows;
        loop {
            let rows = self
                .page(ctx, &self.order, &after, &[], &[], limit)
                .map_err(|e| failed(ctx, &e))?;
            let full = rows.len() == limit;
            for row in rows {
                let at = row.at.clone();
                run.emit(self.record(row)).map_err(|e| e.to_string())?;
                after = at;
            }
            if full {
                continue;
            }
            if run.once || self.cursor.is_empty() {
                return Ok(());
            }
            if !ctx.sleep(self.poll_interval) {
                return Err(Stopped.to_string());
            }
        }
    }

    fn chunker(&self) -> Option<&dyn Chunker> {
        Some(self)
    }
}

impl Chunker for ClickHouseSource {
    /// Plans `chunk_rows`' chunks of the key, none without it (fit's `Chunks`): each chunk's
    /// `lo` is the key of its first row, found by skipping `chunk_rows` rows from the one
    /// before's, a query each.
    fn chunks(&self, ctx: &Ctx) -> Result<Vec<Chunk>, String> {
        if self.chunk_rows == 0 {
            return Ok(Vec::new());
        }
        let bad = |e: &str| format!("clickhouse: counting the rows: {e}");
        let body = self
            .conn
            .send(
                ctx,
                &self.query(&format!(
                    "SELECT count() FROM ({}) FORMAT JSONCompactEachRow",
                    self.inner
                )),
                &[],
            )
            .map_err(|e| bad(&e.to_string()))?;
        let text = String::from_utf8_lossy(&body);
        let total: u64 = match array_of(text.trim()).as_deref() {
            Some([Json::Number(n)]) => n.parse().unwrap_or(0),
            _ => return Err(bad(&clip(&body))),
        };
        if total == 0 {
            return Ok(Vec::new());
        }
        let max = u64::try_from(MAX_CHUNKS).unwrap_or(u64::MAX);
        if total.div_ceil(self.chunk_rows) > max {
            return Err(format!(
                "clickhouse: {total} rows in chunks of {} are more than {MAX_CHUNKS} chunks",
                self.chunk_rows
            ));
        }
        let mut plan = Vec::new();
        let mut lo: Vec<Bound> = Vec::new();
        let mut left = total;
        loop {
            let next = self.skip(ctx, &lo)?;
            let rows = left.min(self.chunk_rows);
            let json = |bs: &[Bound]| {
                let mut b = String::new();
                append_bounds(&mut b, bs);
                b
            };
            plan.push(Chunk {
                namespace: self.namespace.clone(),
                lo: (!lo.is_empty()).then(|| json(&lo)),
                hi: next.as_deref().map(json),
                rows: i64::try_from(rows).unwrap_or(i64::MAX),
            });
            left = left.saturating_sub(rows);
            let Some(next) = next else {
                return Ok(plan);
            };
            if plan.len() >= MAX_CHUNKS {
                return Err(format!(
                    "clickhouse: more than {MAX_CHUNKS} chunks: the table grows as it is planned"
                ));
            }
            lo = next;
        }
    }

    /// Reads `chunk`'s rows by the key, from its `lo`, or after `from`'s, to before its `hi`
    /// (fit's `ReadChunk`).
    fn read_chunk(
        &self,
        ctx: &Ctx,
        chunk: &Chunk,
        from: Option<&str>,
        emit: &mut dyn FnMut(Record) -> Result<(), Stopped>,
    ) -> Result<(), String> {
        let bounds = chunk_bounds(chunk.lo.as_deref())
            .and_then(|lo| chunk_bounds(chunk.hi.as_deref()).map(|hi| (lo, hi)));
        let (lo, hi) = bounds.map_err(|e| {
            format!(
                "clickhouse: the chunk {}-{}: {e}",
                chunk.lo.as_deref().unwrap_or_default(),
                chunk.hi.as_deref().unwrap_or_default()
            )
        })?;
        let mut after = match from {
            Some(p) => parse_position(p, self.key.len())?,
            None => Vec::new(),
        };
        let limit = self.page_rows;
        loop {
            let rows = self
                .page(ctx, &self.key, &after, &lo, &hi, limit)
                .map_err(|e| failed(ctx, &e))?;
            let full = rows.len() == limit;
            for row in rows {
                let at = row.at.clone();
                emit(self.record(row)).map_err(|e| e.to_string())?;
                after = at;
            }
            if !full {
                return Ok(());
            }
        }
    }
}
