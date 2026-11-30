//! The sink `doris` (fit's `syncdoris.Sink`): each run of a batch's records for one table a
//! Stream Load of JSON or CSV rows, labelled from its records' origins or positions, so that a
//! run loaded again is refused as already loaded; deletes through the flavor's delete column; a
//! load refused for its rows split until the record it cannot take is found.

use std::fmt::Write as _;
use std::sync::Arc;

use akio_crypto::base64::STANDARD_NO_PAD;
use akio_crypto::hash::Sha256;
use akio_http::Method;
use akit_config::sync::{ChTablePart, DorisDeletes, DorisFlavor, DorisFormat, DorisSink as Conf};
use akit_config::value::Value as Json;
use akit_observe::Zone;
use akit_sync::{Ctx, Field, Kind, Op, Record, Registry, Sink, Value, WriteError};

use crate::conn::{ATTEMPTS, Conn, MAX_REDIRECTS, Request, Response, clip};
use crate::values::{append_csv, append_json, quote_ident};

/// Doris's delete column.
pub const DORIS_DELETE_SIGN: &str = "__DORIS_DELETE_SIGN__";
/// StarRocks's delete column.
pub const STARROCKS_OP: &str = "__op";

/// The sink `doris`.
pub struct DorisSink {
    conn: Conn,
    table: Vec<ChTablePart>,
    database: String,
    flavor: DorisFlavor,
    format: DorisFormat,
    deletes: DorisDeletes,
    partial: bool,
    label_prefix: String,
    zone: Zone,
    sign: &'static str,
    max_request: usize,
}

impl std::fmt::Debug for DorisSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DorisSink")
            .field("conn", &self.conn)
            .finish_non_exhaustive()
    }
}

/// A record as the sink writes it.
#[derive(Debug, Default)]
struct Item {
    db: String,
    table: String,
    fields: Vec<Field>,
    deleted: bool,
    size: usize,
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

    fn skipped() -> Item {
        Item {
            skip: true,
            ..Item::default()
        }
    }
}

/// Stream Load's answer (fit's `LoadResult`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadResult {
    /// `Label`.
    pub label: String,
    /// `Status`: `Success`, `Publish Timeout`, `Label Already Exists`, `Fail`.
    pub status: String,
    /// `ExistingJobStatus`, of a label already used.
    pub existing_job_status: String,
    /// `Message`.
    pub message: String,
    /// `msg`, a frontend's error.
    pub msg: String,
    /// `NumberTotalRows`.
    pub total_rows: i64,
    /// `NumberLoadedRows`.
    pub loaded_rows: i64,
    /// `NumberFilteredRows`.
    pub filtered_rows: i64,
    /// `ErrorURL`: where the rows' errors are.
    pub error_url: String,
}

/// The member `key` of an object as Go's `encoding/json` matches a struct's field: the exact
/// name first, else in any case.
fn member<'a>(v: &'a Json, key: &str) -> Option<&'a Json> {
    let Json::Object(ms) = v else { return None };
    ms.iter()
        .rev()
        .find(|(k, _)| k == key)
        .or_else(|| ms.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(key)))
        .map(|(_, v)| v)
}

impl LoadResult {
    /// Reads Stream Load's answer; `None` when it is not a JSON object.
    #[must_use]
    pub fn parse(body: &[u8]) -> Option<LoadResult> {
        let text = std::str::from_utf8(body).ok()?;
        let v = akit_config::value::parse(text).ok()?;
        if !matches!(v, Json::Object(_)) {
            return None;
        }
        let s = |k: &str| match member(&v, k) {
            Some(Json::String(s)) => s.clone(),
            _ => String::new(),
        };
        let n = |k: &str| match member(&v, k) {
            Some(Json::Number(n)) => n.parse::<i64>().unwrap_or(0),
            _ => 0,
        };
        Some(LoadResult {
            label: s("Label"),
            status: s("Status"),
            existing_job_status: s("ExistingJobStatus"),
            message: s("Message"),
            msg: s("msg"),
            total_rows: n("NumberTotalRows"),
            loaded_rows: n("NumberLoadedRows"),
            filtered_rows: n("NumberFilteredRows"),
            error_url: s("ErrorURL"),
        })
    }
}

/// Why a load failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// Stream Load answered it failed (fit's `LoadError`).
    Load {
        /// The load's label.
        label: String,
        /// The answer.
        result: Box<LoadResult>,
        /// A load of the label is under way: sent again later, it is refused as already
        /// loaded once that one finishes.
        running: bool,
    },
    /// Rows that cannot be written (a float that is NaN), which fail for good.
    Rows(String),
    /// Anything else: no answer, an answer other than 200, an answer that is not Stream
    /// Load's.
    Other(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Rows(e) | LoadError::Other(e) => f.write_str(e),
            LoadError::Load {
                label,
                result,
                running: true,
            } => write!(
                f,
                "the load {label} is still running ({}): it is asked again",
                result.existing_job_status
            ),
            LoadError::Load { label, result, .. } => {
                let msg = if result.message.is_empty() {
                    &result.msg
                } else {
                    &result.message
                };
                write!(
                    f,
                    "the load {label} failed: {}: {}",
                    result.status,
                    clip(msg.as_bytes())
                )?;
                if result.filtered_rows > 0 {
                    write!(
                        f,
                        " ({} of {} rows filtered)",
                        result.filtered_rows, result.total_rows
                    )?;
                }
                if !result.error_url.is_empty() {
                    write!(f, "; the rows' errors are at {}", result.error_url)?;
                }
                Ok(())
            }
        }
    }
}

impl LoadError {
    /// Whether the load failed for the rows it was sent, as a value a column cannot take, which
    /// sending them again cannot cure (fit's `LoadError.DataError`).
    #[must_use]
    pub fn data_error(&self) -> bool {
        let LoadError::Load {
            result,
            running: false,
            ..
        } = self
        else {
            return false;
        };
        let m = format!("{} {}", result.message, result.msg).to_lowercase();
        result.filtered_rows > 0
            || m.contains("too many filtered rows")
            || m.contains("data_quality")
            || m.contains("data quality")
            || (m.contains("parse") && m.contains("json"))
    }
}

/// `s` escaped as a URL's path segment (Go's `url.PathEscape`).
#[must_use]
pub fn path_escape(s: &str) -> String {
    let mut b = String::with_capacity(s.len());
    for c in s.bytes() {
        match c {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'$'
            | b'&'
            | b'+'
            | b':'
            | b'='
            | b'@' => b.push(char::from(c)),
            _ => {
                let _ = write!(b, "%{c:02X}");
            }
        }
    }
    b
}

/// The label of a load of `recs` into `db.table` (fit's `Label`): `prefix`, `_` and 40 hex
/// digits of a SHA-256 of the database, the table, the first and the last record's origins (or
/// positions), the count and the lineage of the pipeline's checkpoint ([`Record::lineage`]),
/// so that the same records loaded again, after a crash or a retry, have the same label and the
/// server refuses them as already loaded, while those a new job from the source's start reads
/// again are loaded again; byte for byte fit's. A checkpoint saved before lineages has none, and
/// its labels stay as they were. A record without an origin or a position is placed by the
/// nearest one with a position. None when no record has either.
#[must_use]
pub fn label(prefix: &str, db: &str, table: &str, recs: &[Arc<Record>]) -> Option<String> {
    let last = recs.len().checked_sub(1)?;
    let first = anchor(recs, 0)?;
    let last = anchor(recs, last)?;
    let mut input = String::new();
    let _ = write!(input, "{db}\0{table}\0{first}\0{last}\0{}", recs.len());
    if let Some(l) = recs.first().and_then(|r| r.lineage()) {
        let _ = write!(input, "\0{l}");
    }
    let sum = Sha256::digest(input.as_bytes());
    let mut out = format!("{prefix}_");
    for byte in sum.iter().take(20) {
        let _ = write!(out, "{byte:02x}");
    }
    Some(out)
}

fn position(r: &Record) -> Option<&str> {
    r.position.as_deref().filter(|p| !p.is_empty())
}

/// What places `recs[i]` in its label (fit's `anchor`): its origin, which a Kafka or Pulsar
/// source keeps across a restart while its position does not; or the nearest position before
/// it (`+n`), or after it (`-n`).
fn anchor(recs: &[Arc<Record>], i: usize) -> Option<String> {
    let mut o = Vec::new();
    if let Some(r) = recs.get(i) {
        r.append_origin(&mut o);
    }
    if !o.is_empty() {
        return Some(format!("o{}", STANDARD_NO_PAD.encode(&o)));
    }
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

impl DorisSink {
    /// The sink of `c`: its password read from the environment, its TLS files and its time
    /// zone read now, as the pipeline loads; its client on the registry's engine, or on one of
    /// its own made at the first write when the registry has none.
    ///
    /// # Errors
    ///
    /// The password's variable unset, a TLS file that does not read, a `time_zone` that names
    /// no zone.
    pub fn new(c: &Conf, reg: &Registry) -> Result<DorisSink, String> {
        DorisSink::with_env(c, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](DorisSink::new), the password read by `env` (the tests').
    pub(crate) fn with_env(
        c: &Conf,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<DorisSink, String> {
        let conn = Conn::with_env(c, reg.engine_ref(), env);
        let zone = if c.time_zone.is_empty() {
            Ok(Zone::utc())
        } else {
            Zone::load(&c.time_zone).map_err(|e| format!("time_zone: {e}"))
        };
        let (conn, zone) = match (conn, zone) {
            (Ok(c), Ok(z)) => (c, z),
            (Err(a), Err(b)) => return Err(format!("{a}; {b}")),
            (Err(e), _) | (_, Err(e)) => return Err(e),
        };
        let table = if c.table.is_empty() {
            vec![ChTablePart::Namespace]
        } else {
            c.table.clone()
        };
        Ok(DorisSink {
            conn,
            table,
            database: c.database.clone(),
            flavor: c.flavor,
            format: c.format,
            deletes: c.deletes,
            partial: c.partial_columns,
            label_prefix: c.label_prefix().to_owned(),
            zone,
            sign: match c.flavor {
                DorisFlavor::Doris => DORIS_DELETE_SIGN,
                DorisFlavor::StarRocks => STARROCKS_OP,
            },
            max_request: c.max_request_bytes(),
        })
    }

    /// The connection, which the tests share.
    #[must_use]
    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    /// Asks a frontend's `/api/health`, which answers without credentials (fit's `Sink.Test`):
    /// the server is there and speaks HTTP; whether the user may load into the tables is not
    /// known before the first load.
    ///
    /// # Errors
    ///
    /// No answer, or an answer other than 200.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let resp = self.conn.send(
            ctx,
            &Request {
                method: Method::Get,
                path: "/api/health".into(),
                headers: Vec::new(),
                body: Vec::new(),
                redirects: 0,
            },
        )?;
        if resp.status != 200 {
            return Err(status_error("the health check", &resp));
        }
        Ok(())
    }

    /// `r`'s table, as its database and name (fit's `tableOf`).
    fn table_of(&self, r: &Record) -> Result<(String, String), String> {
        let mut name = String::new();
        for p in &self.table {
            match p {
                ChTablePart::Text(t) => name.push_str(t),
                ChTablePart::Namespace => name.push_str(&r.namespace),
            }
        }
        let (db, table) = match name.split_once('.') {
            Some((db, t)) => (db.to_owned(), t.to_owned()),
            None => (self.database.clone(), name.clone()),
        };
        if table.is_empty() || table.contains(['/', '?', '#']) {
            return Err(format!("{name:?} is no table's name"));
        }
        if db.is_empty() || db.contains(['/', '?', '#']) {
            return Err(format!(
                "the table {name:?} has no database, and the sink's database is not set"
            ));
        }
        Ok((db, table))
    }

    /// Makes `r`'s item (fit's `build`).
    fn build(&self, r: &Record) -> Item {
        let deleted = match r.op {
            Some(Op::Ddl) => return Item::skipped(),
            Some(Op::Insert | Op::Update | Op::Message) => false,
            Some(Op::Delete) => {
                if self.deletes == DorisDeletes::Ignore {
                    return Item::skipped();
                }
                true
            }
            None => return Item::refused("a record of operation none"),
        };
        let (db, table) = match self.table_of(r) {
            Ok(t) => t,
            Err(e) => return Item::refused(e),
        };
        let mut row = &r.after;
        if deleted {
            row = &r.before;
            if row.is_null() {
                row = &r.key;
            }
        }
        if row.kind() != Kind::Map {
            let op = r.op.map_or("none", Op::name);
            return Item::refused(format!(
                "a {op}'s row is a {}, not a map of columns",
                row.kind()
            ));
        }
        let mut it = Item {
            db,
            table,
            deleted,
            ..Item::default()
        };
        for f in row.fields() {
            if f.name.is_empty() || f.name.contains(['`', ',', '\r', '\n']) {
                return Item::refused(format!("the column {:?} cannot be named in a load", f.name));
            }
            if f.name == self.sign {
                continue;
            }
            it.size = it
                .size
                .saturating_add(f.name.len())
                .saturating_add(8)
                .saturating_add(akit_sync::text_of(&f.value).len());
            it.fields.push(f.clone());
        }
        if it.size > self.max_request {
            return Item::refused(format!(
                "the row is about {} bytes, more than max_request_bytes",
                it.size
            ));
        }
        it
    }

    /// The run's rows as the load sends them, and the columns it names (fit's `body`).
    fn body(&self, items: &[&Item]) -> Result<(Vec<u8>, Vec<String>), String> {
        let mut cols: Vec<String> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut deletes = false;
        for it in items {
            deletes |= it.deleted;
            for f in &it.fields {
                if seen.insert(f.name.as_str()) {
                    cols.push(f.name.clone());
                }
            }
        }
        if deletes {
            cols.push(self.sign.to_owned());
        }
        let starrocks = self.flavor == DorisFlavor::StarRocks;
        let mut b = String::new();
        match self.format {
            DorisFormat::Csv => {
                let null = if starrocks { "\\\\N" } else { "\\N" };
                for it in items {
                    for (k, c) in cols.iter().enumerate() {
                        if k > 0 {
                            b.push(',');
                        }
                        if c == self.sign {
                            b.push(sign_of(it.deleted));
                            continue;
                        }
                        let v = it
                            .fields
                            .iter()
                            .find(|f| &f.name == c)
                            .map_or(&Value::Null, |f| &f.value);
                        append_csv(&mut b, v, &self.zone, null)
                            .map_err(|e| format!("the column {c}: {e}"))?;
                    }
                    b.push('\n');
                }
            }
            DorisFormat::Json => {
                // Doris reads a row a line; StarRocks an array, its outer brackets stripped.
                if starrocks {
                    b.push('[');
                }
                for (n, it) in items.iter().enumerate() {
                    if n > 0 && starrocks {
                        b.push(',');
                    }
                    b.push('{');
                    for (k, f) in it.fields.iter().enumerate() {
                        if k > 0 {
                            b.push(',');
                        }
                        akit_sync::json::append_string(&mut b, &f.name);
                        b.push(':');
                        append_json(&mut b, &f.value, &self.zone)
                            .map_err(|e| format!("the column {}: {e}", f.name))?;
                    }
                    if deletes {
                        if !it.fields.is_empty() {
                            b.push(',');
                        }
                        akit_sync::json::append_string(&mut b, self.sign);
                        b.push(':');
                        b.push(sign_of(it.deleted));
                    }
                    b.push('}');
                    if !starrocks {
                        b.push('\n');
                    }
                }
                if starrocks {
                    b.push(']');
                }
            }
        }
        Ok((b.into_bytes(), cols))
    }

    /// Sends one Stream Load of a run (fit's `load`).
    fn load(&self, ctx: &Ctx, recs: &[Arc<Record>], items: &[&Item]) -> Result<(), LoadError> {
        let (body, cols) = self.body(items).map_err(LoadError::Rows)?;
        let Some(first) = items.first() else {
            return Ok(());
        };
        let (db, table) = (&first.db, &first.table);
        // The body waits for `100 Continue` (the connection's `EXPECT_CONTINUE_TIMEOUT`): the
        // frontend answers its redirect to the head alone, and the body goes to the backend.
        let mut h: Vec<(String, String)> = vec![("Expect".into(), "100-continue".into())];
        let label = label(&self.label_prefix, db, table, recs);
        if let Some(l) = &label {
            h.push(("label".into(), l.clone()));
        }
        let label = label.unwrap_or_default();
        let q: Vec<String> = cols.iter().map(|c| quote_ident(c)).collect();
        h.push(("columns".into(), q.join(",")));
        let starrocks = self.flavor == DorisFlavor::StarRocks;
        let mut set = |k: &str, v: &str| h.push((k.into(), v.into()));
        match self.format {
            DorisFormat::Csv => {
                set("format", "csv");
                set("column_separator", ",");
                set("enclose", "\"");
                set("escape", "\\");
                if !starrocks {
                    // Doris splits on the enclosing quotes, and keeps them unless told.
                    set("trim_double_quotes", "true");
                }
                set("Content-Type", "text/plain; charset=UTF-8");
            }
            DorisFormat::Json => {
                set("format", "json");
                set("Content-Type", "application/json");
                if starrocks {
                    set("strip_outer_array", "true");
                } else {
                    set("read_json_by_line", "true");
                }
            }
        }
        if self.partial {
            if starrocks {
                set("partial_update", "true");
            } else {
                set("partial_columns", "true");
            }
        }
        let path = format!(
            "/api/{}/{}/_stream_load",
            path_escape(db),
            path_escape(table)
        );
        let resp = self
            .conn
            .send_retry(
                ctx,
                &Request {
                    method: Method::Put,
                    path,
                    headers: h,
                    body,
                    redirects: MAX_REDIRECTS,
                },
                ATTEMPTS,
            )
            .map_err(LoadError::Other)?;
        if resp.status != 200 {
            return Err(LoadError::Other(status_error(
                &format!("the load {label}"),
                &resp,
            )));
        }
        let Some(res) = LoadResult::parse(&resp.body) else {
            return Err(LoadError::Other(format!(
                "the answer to the load {label} is not Stream Load's: {}",
                clip(&resp.body)
            )));
        };
        match res.status.to_lowercase().as_str() {
            // A publish timeout is a load committed, visible a little later.
            "success" | "publish timeout" => Ok(()),
            "label already exists" => match res.existing_job_status.to_uppercase().as_str() {
                "FINISHED" | "VISIBLE" | "COMMITTED" => Ok(()),
                _ => Err(LoadError::Load {
                    label,
                    result: Box::new(res),
                    running: true,
                }),
            },
            _ => Err(LoadError::Load {
                label,
                result: Box::new(res),
                running: false,
            }),
        }
    }

    /// Loads a run; a load refused for its data is split in two, each half loaded, until the
    /// one record it cannot take is found (fit's `loadRun`). It returns the index, in the run,
    /// of the record that failed, those before it loaded, and whether it failed for good.
    fn load_run(
        &self,
        ctx: &Ctx,
        recs: &[Arc<Record>],
        items: &[&Item],
    ) -> Result<(), (usize, String, bool)> {
        let Err(e) = self.load(ctx, recs, items) else {
            return Ok(());
        };
        if let LoadError::Rows(e) = e {
            return Err((0, e, true));
        }
        if !e.data_error() {
            return Err((0, e.to_string(), false));
        }
        if items.len() <= 1 {
            return Err((0, e.to_string(), true));
        }
        let h = items.len() / 2;
        let (ra, rb) = recs.split_at(h.min(recs.len()));
        let (ia, ib) = items.split_at(h);
        self.load_run(ctx, ra, ia)?;
        self.load_run(ctx, rb, ib)
            .map_err(|(bad, e, p)| (h.saturating_add(bad), e, p))
    }
}

fn sign_of(deleted: bool) -> char {
    if deleted { '1' } else { '0' }
}

/// An answer a request did not want (fit's `fibrest.StatusError`).
fn status_error(what: &str, resp: &Response) -> String {
    format!("{what} answered {}: {}", resp.status, clip(&resp.body))
}

impl Sink for DorisSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Loads the batch in order, each run of records for one table a load with a label from
    /// its positions (fit's `Sink.Write`). It returns `Ok` once every record is loaded, or an
    /// error at the first one that is not: those before it are loaded.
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
                if next.err.is_some() || next.skip || next.db != it.db || next.table != it.table {
                    break;
                }
                let total = size.saturating_add(next.size);
                if j > i && total > self.max_request {
                    break;
                }
                size = total;
                j = j.saturating_add(1);
            }
            let run: Vec<&Item> = items.get(i..j).unwrap_or_default().iter().collect();
            let recs = batch.get(i..j).unwrap_or_default();
            if let Err((bad, e, permanent)) = self.load_run(ctx, recs, &run) {
                let w = WriteError::at(i.saturating_add(bad), e);
                return Err(if permanent { w.permanent() } else { w });
            }
            i = j;
        }
        Ok(())
    }
}
