//! The source `doris` (fit's `syncdoris.Source`): a table's or a query's rows read over MySQL's
//! protocol (a frontend's query port) by keyset, `(cursor, key) > (last)` spelled out, in pages;
//! then polled by the cursor.

use akit_config::sync::{DorisSnapshot, DorisSource as Conf};
use akit_config::value::Value as Json;
use akit_sync::json::append_string;
use akit_sync::{Ctx, Field, Op, Record, Registry, Run, Source, Stopped, Value};
use akit_sync_mysql::wire::{self, Column};
use akit_sync_net::{Net, TlsFiles, tls_config};

use crate::values::{Cell, check_literal, literal, quote_ident, quote_name, truthy, wire_value};

/// The inner query's alias (fit's).
const ALIAS: &str = "`__fit`";

/// What the source asks of a connection: the MySQL client's, or a test's.
pub trait QueryConn: Send {
    /// Runs a text query and returns its columns and rows, the values copied.
    ///
    /// # Errors
    ///
    /// The server's, or the connection's.
    fn query_all(&mut self, sql: &str) -> Result<(Vec<Column>, Vec<Vec<Cell>>), String>;
}

/// Dials a connection whose calls end once the `Ctx` is done.
pub type Dialer = dyn Fn(&Ctx) -> Result<Box<dyn QueryConn>, String> + Send + Sync;

/// A connection of akit-sync-mysql's client.
pub(crate) struct WireConn(pub(crate) wire::Conn);

impl QueryConn for WireConn {
    fn query_all(&mut self, sql: &str) -> Result<(Vec<Column>, Vec<Vec<Cell>>), String> {
        let mut rows = self.0.query(sql, &[]).map_err(|e| e.to_string())?;
        let cols = rows.columns().to_vec();
        let mut out = Vec::new();
        while rows.next_row().map_err(|e| e.to_string())? {
            out.push(rows.values().map(Cell::of).collect());
        }
        rows.close().map_err(|e| e.to_string())?;
        Ok((cols, out))
    }
}

impl Drop for WireConn {
    fn drop(&mut self) {
        let _ = self.0.close();
    }
}

/// The position of the last row read: `{"after":[...]}`, the literals of the columns the rows
/// are ordered by, byte for byte fit's (`position`).
#[must_use]
pub fn position_of(lits: &[String]) -> String {
    let mut b = String::from("{\"after\":");
    if lits.is_empty() {
        b.push_str("null");
    } else {
        b.push('[');
        for (i, l) in lits.iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            append_string(&mut b, l);
        }
        b.push(']');
    }
    b.push('}');
    b
}

/// The member `key` of an object, its name in any case, as Go's `encoding/json` matches a
/// struct's field (the exact name first).
fn member<'a>(v: &'a Json, key: &str) -> Option<&'a Json> {
    let Json::Object(ms) = v else { return None };
    ms.iter()
        .rev()
        .find(|(k, _)| k == key)
        .or_else(|| ms.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(key)))
        .map(|(_, v)| v)
}

/// Reads a position (fit's `parsePosition`): at most `most` literals, each one
/// [`check_literal`] takes.
///
/// # Errors
///
/// A position that is not fit's, more literals than the columns, or one that is not a literal
/// of the source's.
pub fn parse_position(p: &str, most: usize) -> Result<Vec<String>, String> {
    let bad = |e: &str| format!("doris: the position {p}: {e}");
    let v = akit_config::value::parse(p).map_err(|e| bad(&e.to_string()))?;
    if !matches!(v, Json::Object(_) | Json::Null) {
        return Err(bad("not an object"));
    }
    let lits: Vec<String> = match member(&v, "after") {
        None | Some(Json::Null) => Vec::new(),
        Some(Json::Array(xs)) => xs
            .iter()
            .map(|x| match x {
                Json::String(s) => Ok(s.clone()),
                Json::Null => Ok(String::new()),
                _ => Err(bad("a value is not a string")),
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(bad("after is not an array")),
    };
    if lits.len() > most {
        return Err(format!(
            "doris: the position {p} has {} values, more than the {most} columns the rows are ordered by: the cursor or the key changed",
            lits.len()
        ));
    }
    for l in &lits {
        if !check_literal(l) {
            return Err(format!(
                "doris: the position {p} holds {l:?}, not a literal of the source's"
            ));
        }
    }
    Ok(lits)
}

/// The condition that a row's `cols` come after the literals `lits`, a prefix of `cols` when
/// there are fewer of them: the tuple comparison spelled out, `(a > x) OR (a = x AND b > y)`, as
/// both systems take it (fit's `after`).
#[must_use]
pub fn after(cols: &[String], lits: &[String]) -> String {
    let mut or = Vec::with_capacity(lits.len());
    for (i, lit) in lits.iter().enumerate() {
        let mut and = Vec::with_capacity(i.saturating_add(1));
        for (c, l) in cols.iter().zip(lits).take(i) {
            and.push(format!("{} = {l}", quote_ident(c)));
        }
        if let Some(c) = cols.get(i) {
            and.push(format!("{} > {lit}", quote_ident(c)));
        }
        or.push(format!("({})", and.join(" AND ")));
    }
    or.join(" OR ")
}

/// The source `doris`.
pub struct DorisSource {
    dial: Box<Dialer>,
    inner: String,
    key: Vec<String>,
    cursor: String,
    /// The columns the rows are ordered by: the cursor, if any, and the key.
    order: Vec<String>,
    deleted_column: String,
    namespace: String,
    snapshot: DorisSnapshot,
    page_rows: usize,
    poll_interval: std::time::Duration,
}

impl std::fmt::Debug for DorisSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DorisSource")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

/// A read's error: [`Stopped`]'s once `ctx` is done, so that a pipeline stopping is not
/// reported as a failure; `doris: ` and the error otherwise.
fn failed(ctx: &Ctx, e: &str) -> String {
    if ctx.is_done() {
        Stopped.to_string()
    } else {
        format!("doris: {e}")
    }
}

impl DorisSource {
    /// The source of `c`: its password read from the environment and its TLS files read now,
    /// as the pipeline loads; its connections dialled by the registry's engine, or by one of
    /// its own when the registry has none.
    ///
    /// # Errors
    ///
    /// The password's variable unset, a TLS file that does not read, an engine that does not
    /// start.
    pub fn new(c: &Conf, reg: &Registry) -> Result<DorisSource, String> {
        DorisSource::with_env(c, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](DorisSource::new), the password read by `env` (the tests').
    pub(crate) fn with_env(
        c: &Conf,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<DorisSource, String> {
        let cfg = wire_config(c, env)?;
        let net = Net::of(reg)?;
        let dial: Box<Dialer> = Box::new(move |ctx: &Ctx| {
            wire::Conn::dial(&net, cfg.clone(), ctx)
                .map(|c| Box::new(WireConn(c)) as Box<dyn QueryConn>)
                .map_err(|e| e.to_string())
        });
        Ok(DorisSource::with_dialer(c, dial))
    }

    /// The source of `c`, its connections dialled by `dial` (the tests').
    #[must_use]
    pub fn with_dialer(c: &Conf, dial: Box<Dialer>) -> DorisSource {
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
        DorisSource {
            dial,
            inner,
            key: c.key.clone(),
            cursor: c.cursor.clone(),
            order,
            deleted_column: c.deleted_column.clone(),
            namespace: c.namespace().to_owned(),
            snapshot: c.snapshot,
            page_rows: c.page_rows(),
            poll_interval: c.poll_interval(),
        }
    }

    /// Connects, runs `SELECT 1`, then the table or query with `LIMIT 0`, which reads no rows
    /// but needs it to be there and the right to select from it (fit's `Source.Test`).
    ///
    /// # Errors
    ///
    /// The dial's, or either query's.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c = (self.dial)(ctx)?;
        c.query_all("SELECT 1")?;
        c.query_all(&format!(
            "SELECT * FROM ({}) AS {ALIAS} LIMIT 0",
            self.inner
        ))?;
        Ok(())
    }

    /// The query of a page of `limit` rows after the literals (fit's `pageQuery`).
    #[must_use]
    pub fn page_query(&self, lits: &[String], limit: usize) -> String {
        let mut b = format!("SELECT * FROM ({}) AS {ALIAS}", self.inner);
        if !lits.is_empty() {
            b.push_str(" WHERE ");
            b.push_str(&after(&self.order, lits));
        }
        let q: Vec<String> = self.order.iter().map(|c| quote_ident(c)).collect();
        b.push_str(&format!(" ORDER BY {} LIMIT {limit}", q.join(", ")));
        b
    }

    /// A row's record, and the literals of its order's columns (fit's `record`).
    fn record(&self, cols: &[Column], vals: &[Cell]) -> Result<(Record, Vec<String>), String> {
        let mut fields = Vec::with_capacity(vals.len());
        for (i, v) in vals.iter().enumerate() {
            let Some(col) = cols.get(i) else {
                return Err(format!(
                    "doris: a row of {} values for {} columns",
                    vals.len(),
                    cols.len()
                ));
            };
            fields.push(Field::new(col.name.clone(), wire_value(col, v)));
        }
        let m = Value::Map(fields);
        let mut lits = Vec::with_capacity(self.order.len());
        for c in &self.order {
            let Some(v) = m.get(c) else {
                return Err(format!("doris: the rows have no column {c}"));
            };
            lits.push(literal(v).map_err(|e| format!("doris: the column {c}: {e}"))?);
        }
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
        if !self.cursor.is_empty() {
            if let Some(Value::Time(t)) = m.get(&self.cursor) {
                rec.commit_time = Some(*t);
            }
        }
        rec.position = Some(position_of(&lits));
        if !self.deleted_column.is_empty() && m.get(&self.deleted_column).is_some_and(truthy) {
            rec.op = Some(Op::Delete);
            rec.before = m;
        } else {
            rec.after = m;
        }
        Ok((rec, lits))
    }

    /// The literal of the greatest cursor value there is, or none when there are no rows
    /// (fit's `greatestCursor`).
    fn greatest_cursor(&self, c: &mut dyn QueryConn) -> Result<Vec<String>, String> {
        let bad = |e: &str| format!("doris: the cursor's greatest value: {e}");
        let (cols, rows) = c
            .query_all(&format!(
                "SELECT MAX({}) FROM ({}) AS {ALIAS}",
                quote_ident(&self.cursor),
                self.inner
            ))
            .map_err(|e| bad(&e))?;
        let (Some(col), Some(cell), 1, 1) = (
            cols.first(),
            rows.first().and_then(|r| r.first()),
            rows.len(),
            cols.len(),
        ) else {
            return Err(bad(&format!("{} rows", rows.len())));
        };
        let v = wire_value(col, cell);
        if v.is_null() {
            return Ok(Vec::new());
        }
        Ok(vec![literal(&v).map_err(|e| bad(&e))?])
    }
}

/// The MySQL client's config of `c` (fit's `syncmysql.WireConfig`): the password read by `env`,
/// the TLS files read now, times in UTC.
fn wire_config(c: &Conf, env: &dyn Fn(&str) -> Option<String>) -> Result<wire::Config, String> {
    let mut errs = Vec::new();
    let mut cfg = wire::Config {
        address: c.address().to_owned(),
        user: c.username.clone(),
        database: c.database.clone(),
        server_name: c.server_name.clone(),
        timeout: c.timeout(),
        ..wire::Config::default()
    };
    if !c.password_env.is_empty() {
        match env(&c.password_env) {
            Some(v) if !v.is_empty() => cfg.password = v,
            _ => errs.push(format!(
                "password_env: the environment variable {} is not set, or empty",
                c.password_env
            )),
        }
    }
    if c.tls {
        match tls_config(&TlsFiles {
            ca_file: c.ca_file.clone(),
            cert_file: c.cert_file.clone(),
            key_file: c.key_file.clone(),
        }) {
            Ok(t) => cfg.tls = Some(t),
            Err(e) => errs.push(format!("tls: {e}")),
        }
    }
    if errs.is_empty() {
        Ok(cfg)
    } else {
        Err(errs.join("; "))
    }
}

impl Source for DorisSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Reads the rows past the checkpoint's, in pages, and with a cursor polls for more until
    /// `ctx` is done; without one, or in a job, it ends at the last row (fit's `Source.Run`).
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut lits = match &run.from {
            Some(p) => parse_position(p, self.order.len())?,
            None => Vec::new(),
        };
        let mut c = (self.dial)(ctx).map_err(|e| failed(ctx, &e))?;
        if run.from.is_none() && self.snapshot == DorisSnapshot::Never {
            lits = self.greatest_cursor(c.as_mut()).map_err(|e| {
                if ctx.is_done() {
                    Stopped.to_string()
                } else {
                    e
                }
            })?;
        }
        let limit = self.page_rows;
        loop {
            let (cols, rows) = c
                .query_all(&self.page_query(&lits, limit))
                .map_err(|e| failed(ctx, &e))?;
            let full = rows.len() == limit;
            for row in &rows {
                let (rec, at) = self.record(&cols, row)?;
                run.emit(rec).map_err(|e| e.to_string())?;
                lits = at;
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
}
