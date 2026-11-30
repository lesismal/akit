//! The source `elasticsearch` (fit's `syncelastic.Source`, its I169): the documents of an index
//! pattern, a snapshot through a point in time and `search_after`, then polling by a cursor
//! field; in a job without a cursor, the snapshot split into slices of the `_id`, each read
//! through a scroll of its own.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use akio_http::Method;
use akit_config::sync::{ElasticsearchSource as Conf, EsSnapshot, MAX_ES_SLICES};
use akit_config::value::Value as Json;
use akit_sync::json::append_string;
use akit_sync::{
    Chunk, Chunker, Ctx, Field, Kind, Op, Record, Registry, Run, Source, Stopped, Time, Value,
};

use crate::conn::{Conn, ConnParams, Fail, Info, Response, clip};

/// The most `_id`s at one cursor value a position keeps; past them, the rest of that value is
/// read through a point in time at once (fit's `maxEqualIDs`).
pub const MAX_EQUAL_IDS: usize = 1000;

/// How long closing a point in time or a scroll may take, even once the run has ended.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);

/// The first wait before asking a busy cluster (429) again, doubling to [`BACKOFF_MOST`] (the
/// sink's).
const BACKOFF_FIRST: Duration = Duration::from_millis(200);
/// The longest wait before asking again.
const BACKOFF_MOST: Duration = Duration::from_secs(30);

/// A search of a point in time or a scroll the cluster no longer has (fit's `errPITGone`).
pub const PIT_GONE: &str = "the point in time or scroll is gone: it outlived keep_alive between two searches, or the cluster restarted";

/// The source's error for a document a search answered without its sort values.
const NO_SORT: &str = "elasticsearch: a search answered a document without its sort values";

/// The cursor's types the source takes (fit's `cursorTypes`).
const CURSOR_TYPES: &[&str] = &[
    "date",
    "date_nanos",
    "long",
    "integer",
    "short",
    "byte",
    "double",
    "float",
    "half_float",
    "scaled_float",
    "unsigned_long",
    "keyword",
];

/// The source `elasticsearch`.
pub struct ElasticsearchSource {
    conn: Conn,
    index: String,
    /// `index`, escaped for a URL's path.
    index_path: String,
    cursor: String,
    snapshot: EsSnapshot,
    deleted_field: String,
    poll_interval: Duration,
    delay: Duration,
    page_size: i64,
    max_page_bytes: usize,
    keep_alive: Duration,
    chunk_documents: u64,
    /// The size the next searches ask for, halved and doubled by their answers' bytes.
    size: AtomicI64,
    /// The cursor's type from the mapping; empty while no index maps it.
    ctype: Mutex<String>,
    pub(crate) max_equal_ids: usize,
    pub(crate) backoff: (Duration, Duration),
}

impl std::fmt::Debug for ElasticsearchSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ElasticsearchSource")
            .field("conn", &self.conn)
            .field("index", &self.index)
            .field("cursor", &self.cursor)
            .finish_non_exhaustive()
    }
}

/// The source's checkpoint (fit's `position`), written as fit's: `done` says the snapshot of a
/// source without a cursor is read; otherwise `cursor` is the cursor's last value read, as the
/// cluster sorts it (none: from its lowest), `ids` the documents read at it, and `past` says
/// every document at it is read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Position {
    pub(crate) done: bool,
    /// The value's compact JSON.
    pub(crate) cursor: Option<String>,
    pub(crate) ids: Vec<String>,
    pub(crate) past: bool,
}

impl Position {
    /// The position as Go's `json.Marshal` writes fit's struct: its fields in order, those empty
    /// left out.
    pub(crate) fn marshal(&self) -> String {
        let mut b = String::from("{");
        let sep = |b: &mut String| {
            if b.len() > 1 {
                b.push(',');
            }
        };
        if self.done {
            sep(&mut b);
            b.push_str(r#""done":true"#);
        }
        if let Some(c) = &self.cursor {
            sep(&mut b);
            b.push_str(r#""cursor":"#);
            b.push_str(c);
        }
        if !self.ids.is_empty() {
            sep(&mut b);
            b.push_str(r#""ids":"#);
            strings(&mut b, &self.ids);
        }
        if self.past {
            sep(&mut b);
            b.push_str(r#""past":true"#);
        }
        b.push('}');
        b
    }

    /// Reads a position, as Go's `json.Unmarshal` reads fit's: names in any case, other members
    /// ignored, null for none.
    pub(crate) fn parse(s: &str) -> Result<Position, String> {
        let v = akit_config::value::parse(s).map_err(|e| e.to_string())?;
        let Json::Object(ms) = v else {
            return Err("not a JSON object".into());
        };
        let mut p = Position::default();
        for (k, v) in &ms {
            let k = k.to_ascii_lowercase();
            match (k.as_str(), v) {
                (_, Json::Null) => {}
                ("done", Json::Bool(b)) => p.done = *b,
                ("past", Json::Bool(b)) => p.past = *b,
                ("cursor", v) => p.cursor = Some(raw(v)),
                ("ids", Json::Array(a)) => {
                    for id in a {
                        match id {
                            Json::String(s) => p.ids.push(s.clone()),
                            other => return Err(format!("ids: {} is not a string", raw(other))),
                        }
                    }
                }
                ("done" | "past" | "ids", other) => {
                    return Err(format!("{k}: {} is not of its type", raw(other)));
                }
                _ => {}
            }
        }
        Ok(p)
    }
}

/// A document a search returns.
#[derive(Debug, Default)]
pub(crate) struct Hit {
    index: String,
    id: String,
    version: i64,
    source: Option<Json>,
    /// Its sort values, each as compact JSON.
    sort: Vec<String>,
}

/// A search's answer.
#[derive(Debug, Default)]
struct SearchResult {
    pit_id: String,
    scroll_id: String,
    hits: Vec<Hit>,
    /// How many documents the search asked for.
    size: i64,
}

/// Appends `s` as a JSON string, as Go's `json.Marshal` writes it.
fn q(b: &mut String, s: &str) {
    append_string(b, s);
}

/// `s` as a JSON string.
fn quoted(s: &str) -> String {
    let mut b = String::new();
    q(&mut b, s);
    b
}

/// Appends `ss` as a JSON array of strings.
fn strings(b: &mut String, ss: &[String]) {
    b.push('[');
    for (i, s) in ss.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        q(b, s);
    }
    b.push(']');
}

/// `v` as compact JSON, as Go's `json.Marshal` writes a raw message: numbers as written,
/// strings escaped as Go escapes them.
pub(crate) fn raw(v: &Json) -> String {
    let mut b = String::new();
    write_raw(&mut b, v);
    b
}

fn write_raw(b: &mut String, v: &Json) {
    match v {
        Json::Null => b.push_str("null"),
        Json::Bool(t) => b.push_str(if *t { "true" } else { "false" }),
        Json::Number(n) => b.push_str(n),
        Json::String(s) => q(b, s),
        Json::Array(a) => {
            b.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                write_raw(b, x);
            }
            b.push(']');
        }
        Json::Object(ms) => {
            b.push('{');
            for (i, (k, x)) in ms.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                q(b, k);
                b.push(':');
                write_raw(b, x);
            }
            b.push('}');
        }
    }
}

/// A document's `_source` as the `json` codec reads it (fit's `fitsync.ParsePlain`): a number
/// without a fraction an int, a uint past int64, otherwise a float, or a decimal past a float.
pub(crate) fn plain(v: &Json) -> Value {
    match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => akit_sync::parse_plain(n).unwrap_or_else(|_| Value::Decimal(n.clone())),
        Json::String(s) => Value::String(s.clone()),
        Json::Array(a) => Value::Array(a.iter().map(plain).collect()),
        Json::Object(ms) => Value::Map(
            ms.iter()
                .map(|(k, x)| Field::new(k.clone(), plain(x)))
                .collect(),
        ),
    }
}

/// `s` escaped for a URL's path, as one segment or several joined by commas: the characters a
/// path may hold as they are, every other byte as `%XX`.
fn path_escape(s: &str) -> String {
    let mut b = String::with_capacity(s.len());
    for c in s.bytes() {
        if c.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&c) {
            b.push(char::from(c));
        } else {
            let _ = write!(b, "%{c:02X}");
        }
    }
    b
}

fn text(v: Option<&Json>) -> String {
    match v {
        Some(Json::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn int(v: Option<&Json>) -> i64 {
    match v {
        Some(Json::Number(n)) => n.parse().unwrap_or(0),
        _ => 0,
    }
}

/// Reads a search's answer.
fn parse_search(body: &[u8], size: i64) -> Result<(SearchResult, bool, i64, String), String> {
    let s = std::str::from_utf8(body).map_err(|e| e.to_string())?;
    let v = akit_config::value::parse(s).map_err(|e| e.to_string())?;
    if !matches!(v, Json::Object(_)) {
        return Err(format!("not a JSON object: {}", clip(body)));
    }
    let mut res = SearchResult {
        pit_id: text(v.get("pit_id")),
        scroll_id: text(v.get("_scroll_id")),
        size,
        ..SearchResult::default()
    };
    let timed_out = matches!(v.get("timed_out"), Some(Json::Bool(true)));
    let shards = v.get("_shards");
    let failed = int(shards.and_then(|s| s.get("failed")));
    let failures = match shards.and_then(|s| s.get("failures")) {
        Some(Json::Array(a)) => a.iter().map(raw).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    };
    if let Some(Json::Array(hits)) = v.get("hits").and_then(|h| h.get("hits")) {
        for h in hits {
            let sort = match h.get("sort") {
                Some(Json::Array(a)) => a.iter().map(raw).collect(),
                _ => Vec::new(),
            };
            res.hits.push(Hit {
                index: text(h.get("_index")),
                id: text(h.get("_id")),
                version: int(h.get("_version")),
                source: h.get("_source").cloned(),
                sort,
            });
        }
    }
    Ok((res, timed_out, failed, failures))
}

/// Refuses a cluster without points in time and `_shard_doc` (fit's `pitSupported`):
/// Elasticsearch before 7.12, OpenSearch before 2.4.
pub(crate) fn pit_supported(info: &Info) -> Result<(), String> {
    let mut parts = info.version.split('.');
    let mut num = || -> u64 {
        parts
            .next()
            .map(|p| {
                let digits: String = p.chars().take_while(char::is_ascii_digit).collect();
                digits.parse().unwrap_or(0)
            })
            .unwrap_or(0)
    };
    let (major, minor) = (num(), num());
    let want = if info.open_search() { (2, 4) } else { (7, 12) };
    if (major, minor) < want {
        return Err(format!(
            "elasticsearch: {} {} has no point in time to read a snapshot through: {}.{} or later is needed",
            info.distribution, info.version, want.0, want.1
        ));
    }
    Ok(())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stopped<E>(_: E) -> String {
    Stopped.to_string()
}

impl ElasticsearchSource {
    /// The source of `c`: its secrets read from the environment and its TLS files read now, as
    /// the pipeline loads; its client on the registry's engine, or on one of its own made at
    /// the first request when the registry has none.
    ///
    /// # Errors
    ///
    /// A secret's variable unset, a TLS file that does not read.
    pub fn new(c: &Conf, reg: &Registry) -> Result<ElasticsearchSource, String> {
        ElasticsearchSource::with_env(c, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](ElasticsearchSource::new), the secrets read by `env` (the tests').
    pub(crate) fn with_env(
        c: &Conf,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<ElasticsearchSource, String> {
        let conn = Conn::with_env(&ConnParams::of_source(c), reg.engine_ref(), env)?;
        let page_size = i64::try_from(c.page_size()).unwrap_or(i64::MAX);
        Ok(ElasticsearchSource {
            conn,
            index: c.index.clone(),
            index_path: path_escape(&c.index),
            cursor: c.cursor.clone(),
            snapshot: c.snapshot,
            deleted_field: c.deleted_field.clone(),
            poll_interval: c.poll_interval(),
            delay: c.delay(),
            page_size,
            max_page_bytes: usize::try_from(c.max_page_bytes()).unwrap_or(usize::MAX),
            keep_alive: c.keep_alive(),
            chunk_documents: c.chunk_documents(),
            size: AtomicI64::new(page_size),
            ctype: Mutex::new(String::new()),
            max_equal_ids: MAX_EQUAL_IDS,
            backoff: (BACKOFF_FIRST, BACKOFF_MOST),
        })
    }

    /// The connection, which the tests share.
    #[must_use]
    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    /// The cursor's type, as the mapping said it; empty while no index maps it.
    #[must_use]
    pub fn cursor_type(&self) -> String {
        lock(&self.ctype).clone()
    }

    pub(crate) fn set_cursor_type(&self, t: &str) {
        t.clone_into(&mut lock(&self.ctype));
    }

    /// The size the next searches ask for.
    pub(crate) fn page(&self) -> i64 {
        self.size.load(Ordering::Relaxed)
    }

    /// Asks the cluster's root endpoint, then counts the index's documents, which needs the
    /// right to read them; an index or pattern that matches none passes, as the source reads it
    /// as empty (fit's `Test`, for the connection tests to come, fit's I188b).
    ///
    /// # Errors
    ///
    /// The cluster does not answer, refuses the credentials, or refuses the count.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        self.conn.test(ctx)?;
        self.count(ctx).map(|_| ())
    }

    fn keep(&self) -> String {
        format!("{}ms", self.keep_alive.as_millis())
    }

    /// The wait before round's next try.
    fn backoff(&self, round: usize) -> Duration {
        let (first, most) = self.backoff;
        let shift = u32::try_from(round.min(20)).unwrap_or(20);
        first
            .checked_mul(1u32.checked_shl(shift).unwrap_or(u32::MAX))
            .unwrap_or(most)
            .min(most)
    }

    /// Sends a request, waiting out the cluster's 429s for as long as they last, as the sink
    /// does.
    fn call(
        &self,
        ctx: &Ctx,
        method: Method,
        path: &str,
        query: &str,
        body: &[u8],
    ) -> Result<Response, Fail> {
        let ct = if body.is_empty() {
            ""
        } else {
            "application/json"
        };
        let mut round = 0usize;
        loop {
            let resp = self
                .conn
                .request(ctx, None, method.clone(), path, query, body, ct)?;
            if resp.status != 429 {
                return Ok(resp);
            }
            if !ctx.sleep(self.backoff(round)) {
                return Err(Fail {
                    msg: Stopped.to_string(),
                    too_large: false,
                });
            }
            round = round.saturating_add(1);
        }
    }

    /// Runs a search, asking for fewer documents while answers run past `max_page_bytes`, and
    /// more again once they are well under it (fit's `search`). `adapt` says the body asks for
    /// the shared page size, which `body` is given; a search of a fixed size does not adapt. A
    /// scroll's next page has the size of its first: an answer past the client's bound fails
    /// it, and halves the size of the searches after.
    fn search(
        &self,
        ctx: &Ctx,
        path: &str,
        query: &str,
        adapt: bool,
        body: &dyn Fn(i64) -> String,
    ) -> Result<SearchResult, String> {
        let mut size = if adapt { self.page() } else { 0 };
        loop {
            let b = body(size);
            let resp = match self.call(ctx, Method::Post, path, query, b.as_bytes()) {
                Ok(r) => r,
                Err(f) if f.too_large => {
                    if !adapt {
                        let half = (self.page() / 2).max(1);
                        self.size.store(half, Ordering::Relaxed);
                    } else if size > 1 {
                        size /= 2;
                        self.size.store(size, Ordering::Relaxed);
                        continue;
                    }
                    return Err(f.msg);
                }
                Err(f) => return Err(f.msg),
            };
            if resp.status == 404
                && String::from_utf8_lossy(&resp.body).contains("search_context_missing_exception")
            {
                return Err(format!("elasticsearch: {PIT_GONE}"));
            }
            if resp.status != 200 {
                return Err(format!(
                    "elasticsearch: a search of {} answered {}: {}",
                    self.index,
                    resp.status,
                    clip(&resp.body)
                ));
            }
            if adapt {
                let limit = self.max_page_bytes;
                let n = resp.body.len();
                if n > limit && size > 1 {
                    self.size.store(size / 2, Ordering::Relaxed);
                } else if n < limit / 4 && size < self.page_size {
                    self.size.store(
                        size.saturating_mul(2).min(self.page_size),
                        Ordering::Relaxed,
                    );
                }
            }
            let (res, timed_out, failed, failures) = parse_search(&resp.body, size)
                .map_err(|e| format!("elasticsearch: a search's answer: {e}"))?;
            if timed_out || failed > 0 {
                // A page missing a shard's documents would leave a gap.
                return Err(format!(
                    "elasticsearch: a search of {} failed on {failed} shards (timed out: {timed_out}): {}",
                    self.index,
                    clip(failures.as_bytes())
                ));
            }
            return Ok(res);
        }
    }

    /// A document's record.
    pub(crate) fn record(&self, h: &Hit, op: Op) -> Record {
        let doc = match &h.source {
            Some(v) => plain(v),
            None => Value::Map(Vec::new()),
        };
        let mut r = Record::default();
        r.source = "elasticsearch".into();
        r.namespace.clone_from(&h.index);
        r.op = Some(op);
        r.key = Value::Map(vec![Field::new("_id", Value::String(h.id.clone()))]);
        r.after = doc;
        if op != Op::Insert && h.version == 1 {
            r.op = Some(Op::Insert);
        }
        if !self.deleted_field.is_empty() {
            let gone = r
                .after
                .get(&self.deleted_field)
                .is_some_and(|v| !v.is_null() && !(v.kind() == Kind::Bool && !v.as_bool()));
            if gone {
                r.op = Some(Op::Delete);
                r.before = std::mem::take(&mut r.after);
            }
        }
        if op != Op::Insert {
            if let Some(v) = h.sort.first() {
                r.commit_time = self.cursor_time(v);
            }
        }
        r
    }

    /// A date cursor's value as a time; none for other cursors.
    pub(crate) fn cursor_time(&self, v: &str) -> Option<Time> {
        let n: i64 = v.parse().ok()?;
        match lock(&self.ctype).as_str() {
            "date" => {
                let nanos = u32::try_from(n.rem_euclid(1000).saturating_mul(1_000_000)).ok()?;
                Some(Time::utc(n.div_euclid(1000), nanos))
            }
            "date_nanos" => {
                let nanos = u32::try_from(n.rem_euclid(1_000_000_000)).ok()?;
                Some(Time::utc(n.div_euclid(1_000_000_000), nanos))
            }
            _ => None,
        }
    }

    /// Learns the cursor's type from the indices' mappings: one type across them, or none while
    /// no index maps it.
    fn detect(&self, ctx: &Ctx) -> Result<(), String> {
        let path = format!(
            "/{}/_mapping/field/{}",
            self.index_path,
            path_escape(&self.cursor)
        );
        let resp = self
            .call(ctx, Method::Get, &path, "", &[])
            .map_err(|f| f.msg)?;
        if resp.status == 404 {
            return Ok(());
        }
        if resp.status != 200 {
            return Err(format!(
                "elasticsearch: the cursor's mapping: {} {}",
                resp.status,
                clip(&resp.body)
            ));
        }
        let m = std::str::from_utf8(&resp.body)
            .map_err(|e| e.to_string())
            .and_then(|s| akit_config::value::parse(s).map_err(|e| e.to_string()))
            .map_err(|e| format!("elasticsearch: the cursor's mapping: invalid JSON: {e}"))?;
        let mut t = String::new();
        if let Json::Object(indices) = &m {
            for (index, im) in indices {
                let Some(Json::Object(fields)) = im.get("mappings") else {
                    continue;
                };
                for (_, f) in fields {
                    let Some(Json::Object(leaves)) = f.get("mapping") else {
                        continue;
                    };
                    for (_, leaf) in leaves {
                        let lt = text(leaf.get("type"));
                        if !CURSOR_TYPES.contains(&lt.as_str()) {
                            return Err(format!(
                                "elasticsearch: the cursor {} is a {lt} in {index}: a date, date_nanos, a number or keyword is needed",
                                self.cursor
                            ));
                        }
                        if !t.is_empty() && t != lt {
                            return Err(format!(
                                "elasticsearch: the cursor {} is a {t} in one index and a {lt} in {index}",
                                self.cursor
                            ));
                        }
                        t = lt;
                    }
                }
            }
        } else {
            return Err(format!(
                "elasticsearch: the cursor's mapping: invalid: not an object: {}",
                clip(&resp.body)
            ));
        }
        self.set_cursor_type(&t);
        Ok(())
    }

    fn dated(&self) -> bool {
        matches!(lock(&self.ctype).as_str(), "date" | "date_nanos")
    }

    /// The cursor's sort clause.
    pub(crate) fn sort_by(&self, order: &str) -> String {
        let t = lock(&self.ctype).clone();
        let t = if t.is_empty() { "long".to_owned() } else { t };
        let mut b = String::from("[{");
        q(&mut b, &self.cursor);
        let _ = write!(
            b,
            r#":{{"order":{},"unmapped_type":{}}}}}]"#,
            quoted(order),
            quoted(&t)
        );
        b
    }

    /// A range of the cursor's value `v`, with `v` as each of `ops`' bound (sorted, as Go's map
    /// is written): dates as epoch milliseconds, date_nanos with their fraction.
    pub(crate) fn bound(&self, v: Option<&str>, ops: &[&str]) -> String {
        let v = v.unwrap_or("null");
        let ctype = lock(&self.ctype).clone();
        let dated = matches!(ctype.as_str(), "date" | "date_nanos");
        let mut val = v.to_owned();
        if ctype == "date_nanos" {
            if let Ok(n) = v.parse::<i64>() {
                // date_nanos start at 1970.
                val = quoted(&format!("{}.{:06}", n / 1_000_000, n % 1_000_000));
            }
        }
        let mut b = String::from(r#"{"range":{"#);
        q(&mut b, &self.cursor);
        b.push_str(":{");
        let mut first = true;
        if dated {
            b.push_str(r#""format":"epoch_millis""#);
            first = false;
        }
        let mut ops = ops.to_vec();
        ops.sort_unstable();
        ops.dedup();
        for op in ops {
            if !first {
                b.push(',');
            }
            first = false;
            q(&mut b, op);
            b.push(':');
            b.push_str(&val);
        }
        b.push_str("}}}");
        b
    }

    /// The clauses every cursor search has: the field there, and, for a date, not later than
    /// `delay` before the cluster's now, in whole seconds rounded up.
    pub(crate) fn filters(&self) -> Vec<String> {
        let mut f = vec![format!(
            r#"{{"exists":{{"field":{}}}}}"#,
            quoted(&self.cursor)
        )];
        if self.dated() && !self.delay.is_zero() {
            let secs = self.delay.as_nanos().div_ceil(1_000_000_000);
            let mut b = String::from(r#"{"range":{"#);
            q(&mut b, &self.cursor);
            let _ = write!(b, r#":{{"lte":"now-{secs}s"}}}}}}"#);
            f.push(b);
        }
        f
    }

    /// The cursor's highest value, `None` when no document has it.
    fn highest(&self, ctx: &Ctx) -> Result<Option<String>, String> {
        let body = format!(
            r#"{{"_source":false,"query":{{"bool":{{"filter":[{}]}}}},"size":1,"sort":{},"track_total_hits":false}}"#,
            self.filters().join(","),
            self.sort_by("desc")
        );
        let path = format!("/{}/_search", self.index_path);
        let res = self.search(ctx, &path, "", false, &|_| body.clone())?;
        Ok(res.hits.first().and_then(|h| h.sort.first().cloned()))
    }

    /// Reads a page of documents past `pos`, and moves `pos` past them. It reports whether it
    /// read everything there was.
    fn poll(
        &self,
        ctx: &Ctx,
        pos: &mut Position,
        emit: &mut dyn FnMut(Record) -> Result<(), String>,
    ) -> Result<bool, String> {
        if lock(&self.ctype).is_empty() {
            self.detect(ctx)?;
        }
        if !pos.past && pos.ids.len() >= self.max_equal_ids {
            self.drain(ctx, pos, emit)?;
            return Ok(false);
        }
        let mut filter = self.filters();
        if pos.cursor.is_some() {
            let op = if pos.past { "gt" } else { "gte" };
            filter.push(self.bound(pos.cursor.as_deref(), &[op]));
        }
        let mut bq = format!(r#"{{"filter":[{}]"#, filter.join(","));
        if !pos.ids.is_empty() && !pos.past {
            bq.push_str(r#","must_not":[{"ids":{"values":"#);
            strings(&mut bq, &pos.ids);
            bq.push_str("}}]");
        }
        bq.push('}');
        let sort = self.sort_by("asc");
        let path = format!("/{}/_search", self.index_path);
        let res = self.search(ctx, &path, "", true, &|size| {
            format!(
                r#"{{"query":{{"bool":{bq}}},"size":{size},"sort":{sort},"track_total_hits":false,"version":true}}"#
            )
        })?;
        let mut recs = Vec::new();
        let mut full = false;
        for h in &res.hits {
            let Some(v) = h.sort.first() else {
                return Err(NO_SORT.into());
            };
            if !pos.past && pos.cursor.as_deref() == Some(v.as_str()) {
                if pos.ids.len() >= self.max_equal_ids {
                    full = true;
                    break;
                }
                pos.ids.push(h.id.clone());
            } else {
                pos.cursor = Some(v.clone());
                pos.ids = vec![h.id.clone()];
                pos.past = false;
            }
            recs.push(self.record(h, Op::Update));
        }
        if let Some(last) = recs.last_mut() {
            last.position = Some(pos.marshal());
        }
        for r in recs {
            emit(r)?;
        }
        let n = i64::try_from(res.hits.len()).unwrap_or(i64::MAX);
        Ok(!full && n < res.size)
    }

    /// Reads every document at the cursor's value `pos` holds that `pos` has not, through a
    /// point in time, since more share it than a position keeps.
    fn drain(
        &self,
        ctx: &Ctx,
        pos: &mut Position,
        emit: &mut dyn FnMut(Record) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut query = format!(
            r#"{{"bool":{{"filter":[{}],"must_not":[{{"ids":{{"values":"#,
            self.bound(pos.cursor.as_deref(), &["gte", "lte"])
        );
        strings(&mut query, &pos.ids);
        query.push_str("}}]}}");
        let at = pos.cursor.as_deref().and_then(|c| self.cursor_time(c));
        let mut held: Option<Record> = None;
        self.scan(ctx, Some(&query), &mut |h| {
            let mut r = self.record(h, Op::Update);
            r.commit_time = at;
            if let Some(prev) = held.replace(r) {
                emit(prev)?;
            }
            Ok(())
        })?;
        pos.ids.clear();
        pos.past = true;
        if let Some(mut r) = held {
            r.position = Some(pos.marshal());
            emit(r)?;
        }
        Ok(())
    }

    /// How many documents the indices hold; 0 when none matches.
    fn count(&self, ctx: &Ctx) -> Result<i64, String> {
        let path = format!("/{}/_count", self.index_path);
        let resp = self
            .call(ctx, Method::Get, &path, "", &[])
            .map_err(|f| f.msg)?;
        if resp.status == 404 {
            return Ok(0);
        }
        let n = if resp.status == 200 {
            std::str::from_utf8(&resp.body)
                .ok()
                .and_then(|s| akit_config::value::parse(s).ok())
                .and_then(|v| match v.get("count") {
                    Some(Json::Number(n)) => n.parse::<i64>().ok(),
                    None => Some(0),
                    _ => None,
                })
        } else {
            None
        };
        n.ok_or_else(|| {
            format!(
                "elasticsearch: counting {}: {} {}",
                self.index,
                resp.status,
                clip(&resp.body)
            )
        })
    }

    /// Reads the documents `query` matches (all when `None`) through a point in time, in pages,
    /// handing each to `each` in order; the point in time is closed at the end.
    fn scan(
        &self,
        ctx: &Ctx,
        query: Option<&str>,
        each: &mut dyn FnMut(&Hit) -> Result<(), String>,
    ) -> Result<(), String> {
        let info = self.conn.info(ctx)?;
        pit_supported(&info)?;
        let keep = self.keep();
        let Some(mut id) = self.open_pit(ctx, &info, &keep)? else {
            return Ok(());
        };
        let tie = if info.open_search() {
            "_id"
        } else {
            "_shard_doc"
        };
        let res = (|| {
            let mut after: Option<String> = None;
            loop {
                let pit = format!(r#"{{"id":{},"keep_alive":{}}}"#, quoted(&id), quoted(&keep));
                let res = self.search(ctx, "/_search", "", true, &|size| {
                    let mut b = format!(r#"{{"pit":{pit}"#);
                    if let Some(qy) = query {
                        let _ = write!(b, r#","query":{qy}"#);
                    }
                    if let Some(a) = &after {
                        let _ = write!(b, r#","search_after":{a}"#);
                    }
                    let _ = write!(
                        b,
                        r#","size":{size},"sort":[{{"{tie}":"asc"}}],"track_total_hits":false,"version":true}}"#
                    );
                    b
                })?;
                if !res.pit_id.is_empty() {
                    id.clone_from(&res.pit_id);
                }
                for h in &res.hits {
                    each(h)?;
                }
                let Some(last) = res.hits.last() else {
                    return Ok(());
                };
                if last.sort.is_empty() {
                    return Err(NO_SORT.to_owned());
                }
                after = Some(format!("[{}]", last.sort.join(",")));
            }
        })();
        self.close_pit(&info, &id);
        res
    }

    /// Opens a point in time of the indices; `None` when they hold nothing to open one of.
    fn open_pit(&self, ctx: &Ctx, info: &Info, keep: &str) -> Result<Option<String>, String> {
        let path = if info.open_search() {
            format!("/{}/_search/point_in_time", self.index_path)
        } else {
            format!("/{}/_pit", self.index_path)
        };
        let resp = self.conn.send(
            ctx,
            Method::Post,
            &path,
            &format!("keep_alive={keep}"),
            &[],
            "",
        )?;
        if resp.status == 200 {
            let id = std::str::from_utf8(&resp.body)
                .ok()
                .and_then(|s| akit_config::value::parse(s).ok())
                .map(|v| format!("{}{}", text(v.get("id")), text(v.get("pit_id"))))
                .unwrap_or_default();
            if !id.is_empty() {
                return Ok(Some(id));
            }
        }
        // OpenSearch refuses a point in time of a pattern matching no index.
        if matches!(self.count(ctx), Ok(0)) {
            return Ok(None);
        }
        Err(format!(
            "elasticsearch: opening a point in time of {}: {} {}",
            self.index,
            resp.status,
            clip(&resp.body)
        ))
    }

    /// Closes a point in time, even once the run has ended, within [`CLOSE_TIMEOUT`]; one left
    /// open by a failure lapses after `keep_alive`.
    fn close_pit(&self, info: &Info, id: &str) {
        let (path, body) = if info.open_search() {
            (
                "/_search/point_in_time",
                format!(r#"{{"pit_id":[{}]}}"#, quoted(id)),
            )
        } else {
            ("/_pit", format!(r#"{{"id":{}}}"#, quoted(id)))
        };
        let _ = self.conn.request(
            &Ctx::new(),
            Some(CLOSE_TIMEOUT),
            Method::Delete,
            path,
            "",
            body.as_bytes(),
            "application/json",
        );
    }

    /// Clears a scroll, even once the run has ended, within [`CLOSE_TIMEOUT`].
    fn clear_scroll(&self, id: &str) {
        if id.is_empty() {
            return;
        }
        let body = format!(r#"{{"scroll_id":[{}]}}"#, quoted(id));
        let _ = self.conn.request(
            &Ctx::new(),
            Some(CLOSE_TIMEOUT),
            Method::Delete,
            "/_search/scroll",
            "",
            body.as_bytes(),
            "application/json",
        );
    }

    /// Reads the snapshot, then polls by the cursor, from `from`.
    fn read(
        &self,
        ctx: &Ctx,
        from: Option<&str>,
        once: bool,
        emit: &mut dyn FnMut(Record) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut pos = match from {
            Some(f) => {
                let p = Position::parse(f)
                    .map_err(|e| format!("elasticsearch: the checkpoint {f}: {e}"))?;
                if p.done {
                    return Ok(());
                }
                Some(p)
            }
            None => None,
        };
        if !self.cursor.is_empty() {
            self.detect(ctx)?;
        }
        let mut pos = match pos.take() {
            Some(p) => p,
            None => {
                let mut start = Position {
                    done: self.cursor.is_empty(),
                    ..Position::default()
                };
                if !self.cursor.is_empty() && self.snapshot != EsSnapshot::Cursor {
                    // The cursor's highest value before the snapshot starts: what changes
                    // during it, polling reads again.
                    start.cursor = self.highest(ctx)?;
                }
                if self.snapshot == EsSnapshot::Pit {
                    let mut held: Option<Record> = None;
                    self.scan(ctx, None, &mut |h| {
                        let r = self.record(h, Op::Insert);
                        if let Some(prev) = held.replace(r) {
                            emit(prev)?;
                        }
                        Ok(())
                    })?;
                    if let Some(mut r) = held {
                        r.position = Some(start.marshal());
                        emit(r)?;
                    }
                    if self.cursor.is_empty() {
                        return Ok(());
                    }
                }
                start
            }
        };
        loop {
            if !self.poll(ctx, &mut pos, emit)? {
                continue;
            }
            if once {
                return Ok(());
            }
            if !ctx.sleep(self.poll_interval) {
                return Err(Stopped.to_string());
            }
        }
    }
}

impl Source for ElasticsearchSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        self.read(ctx, run.from.as_deref(), run.once, &mut |r| {
            run.emit(r).map_err(stopped)
        })
    }

    fn chunker(&self) -> Option<&dyn Chunker> {
        Some(self)
    }
}

impl Chunker for ElasticsearchSource {
    /// Splits a job's snapshot into slices of the `_id`, by the count of documents; none with a
    /// cursor, whose job reads as a stream does, so that the next job reads only what is new.
    fn chunks(&self, ctx: &Ctx) -> Result<Vec<Chunk>, String> {
        if !self.cursor.is_empty() {
            return Ok(Vec::new());
        }
        let n = u64::try_from(self.count(ctx)?).unwrap_or(0);
        let per = self.chunk_documents.max(1);
        let k = n.div_ceil(per).clamp(1, MAX_ES_SLICES);
        let mut plan = Vec::new();
        for i in 0..k {
            let (base, rest) = (n.checked_div(k).unwrap_or(0), n.checked_rem(k).unwrap_or(0));
            let rows = base.saturating_add(u64::from(i < rest));
            plan.push(Chunk {
                namespace: self.index.clone(),
                lo: Some(format!(r#"{{"slice":{i},"of":{k}}}"#)),
                hi: None,
                rows: i64::try_from(rows).unwrap_or(i64::MAX),
            });
        }
        Ok(plan)
    }

    /// Reads a slice through a scroll of its own: Elasticsearch refuses to slice a point in time
    /// by the `_id`, and slices it otherwise by ranges of Lucene's document numbers, which
    /// another point in time does not share, while a scroll's slices by the `_id`'s hash hold the
    /// same documents whenever the job reads them. A chunk interrupted is read again from its
    /// start: `from` is not used.
    fn read_chunk(
        &self,
        ctx: &Ctx,
        chunk: &Chunk,
        _from: Option<&str>,
        emit: &mut dyn FnMut(Record) -> Result<(), Stopped>,
    ) -> Result<(), String> {
        let lo = chunk.lo.as_deref().unwrap_or("null");
        let not = || format!("elasticsearch: the chunk {lo} is not a slice");
        let v = akit_config::value::parse(lo).map_err(|_| not())?;
        let Json::Object(ms) = &v else {
            return Err(not());
        };
        let (mut slice, mut of) = (0i64, 0i64);
        for (k, x) in ms {
            let n = match x {
                Json::Number(n) => n.parse::<i64>().map_err(|_| not())?,
                Json::Null => continue,
                _ => return Err(not()),
            };
            match k.to_ascii_lowercase().as_str() {
                "slice" => slice = n,
                "of" => of = n,
                _ => {}
            }
        }
        if of < 1 || slice < 0 || slice >= of {
            return Err(not());
        }
        let keep = self.keep();
        let path = format!("/{}/_search", self.index_path);
        let first = self.search(ctx, &path, &format!("scroll={keep}"), true, &|size| {
            let sl = if of > 1 {
                format!(r#","slice":{{"field":"_id","id":{slice},"max":{of}}}"#)
            } else {
                String::new()
            };
            format!(r#"{{"size":{size}{sl},"sort":["_doc"],"version":true}}"#)
        });
        let mut id = String::new();
        let res = (|| {
            let mut res = first?;
            loop {
                if !res.scroll_id.is_empty() {
                    id.clone_from(&res.scroll_id);
                }
                for h in &res.hits {
                    emit(self.record(h, Op::Insert)).map_err(stopped)?;
                }
                if res.hits.is_empty() || id.is_empty() {
                    return Ok(());
                }
                let body = format!(
                    r#"{{"scroll":{},"scroll_id":{}}}"#,
                    quoted(&keep),
                    quoted(&id)
                );
                res = self.search(ctx, "/_search/scroll", "", false, &|_| body.clone())?;
            }
        })();
        self.clear_scroll(&id);
        res
    }
}
