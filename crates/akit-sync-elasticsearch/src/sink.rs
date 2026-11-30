//! The sink `elasticsearch` (fit's `syncelastic.Sink`): records written with the `_bulk` API.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use akio_crypto::base64::STANDARD;
use akio_http::Method;
use akit_config::sync::{ElasticsearchSink as Conf, EsAction, EsDate, EsIndexPart};
use akit_config::value::Value as Json;
use akit_observe::Zone;
use akit_sync::json::append_string;
use akit_sync::{Ctx, Kind, Op, Record, Registry, Sink, Stopped, Time, Value, WriteError};

use crate::conn::{Conn, ConnParams, clip};

/// How many times an item failing with a 5xx is sent in one write before the write fails at it
/// (fit's `DefaultItemAttempts`).
pub const ITEM_ATTEMPTS: usize = 5;

/// The longest `_id` the cluster takes (fit's `MaxIDBytes`).
pub const MAX_ID_BYTES: usize = 512;

/// The first wait before sending again, doubling to [`BACKOFF_MOST`].
const BACKOFF_FIRST: Duration = Duration::from_millis(200);
/// The longest wait before sending again.
const BACKOFF_MOST: Duration = Duration::from_secs(30);
/// How long the cluster may answer 429 before the wait is logged as a warning, and again each
/// time as long while it lasts (fit's `busyWarnEvery`): a 429 that lasts is often no load but a
/// block a person must lift, as the read-only index of the flood-stage disk watermark.
const BUSY_WARN_EVERY: Duration = Duration::from_secs(30);

/// Where the sink's warnings go: the sync logger's, or a test's.
pub(crate) type WarnFn = Arc<dyn Fn(&str) + Send + Sync>;

/// The sink `elasticsearch`.
pub struct ElasticsearchSink {
    conn: Conn,
    index: Vec<EsIndexPart>,
    zone: Zone,
    query: String,
    create: bool,
    routing: String,
    max_request: usize,
    pub(crate) backoff: (Duration, Duration),
    pub(crate) warn_every: Duration,
    pub(crate) warn: WarnFn,
}

impl std::fmt::Debug for ElasticsearchSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ElasticsearchSink")
            .field("conn", &self.conn)
            .finish_non_exhaustive()
    }
}

/// A run of 429s, warned of once it lasts.
#[derive(Default)]
struct Streak {
    since: Option<Instant>,
    warned: Option<Instant>,
}

/// A duration in whole seconds as Go's `Duration.String` writes it.
fn go_seconds(d: Duration) -> String {
    let s = d
        .as_secs()
        .saturating_add(u64::from(d.subsec_millis() >= 500));
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}h{m}m{s}s")
    } else if m > 0 {
        format!("{m}m{s}s")
    } else {
        format!("{s}s")
    }
}

impl Streak {
    /// Notes a 429 the cluster answered, `why` being its answer.
    fn busy(&mut self, sink: &ElasticsearchSink, why: &str) {
        let now = Instant::now();
        let Some(since) = self.since else {
            self.since = Some(now);
            return;
        };
        let every = sink.warn_every;
        if now.duration_since(since) >= every
            && self.warned.is_none_or(|w| now.duration_since(w) >= every)
        {
            self.warned = Some(now);
            (sink.warn)(&format!(
                "sync elasticsearch: the cluster has answered 429 for {}, and the writes wait for it: {why}",
                go_seconds(now.duration_since(since))
            ));
        }
    }
}

/// Why an item is not written.
#[derive(Debug, Clone)]
struct ItemErr {
    msg: String,
    permanent: bool,
    busy: bool,
}

impl ItemErr {
    fn permanent(msg: impl Into<String>) -> ItemErr {
        ItemErr {
            msg: msg.into(),
            permanent: true,
            busy: false,
        }
    }
}

/// A record as a `_bulk` item.
#[derive(Debug, Default)]
struct Item {
    /// Its action line and document, each ending in a newline; empty for a record not written
    /// (DDL).
    lines: Vec<u8>,
    /// The document (index, routing and `_id`), so that an item sent again takes the later
    /// items of the same document with it; empty when the cluster makes the `_id`.
    doc: String,
    delete: bool,
    /// Why the record cannot be written, or failed; `None` once written.
    err: Option<ItemErr>,
    /// The record is written.
    done: bool,
}

impl Item {
    fn refused(msg: impl Into<String>) -> Item {
        Item {
            err: Some(ItemErr::permanent(msg)),
            ..Item::default()
        }
    }
}

/// A `_bulk` item's answer.
struct ItemResult {
    status: i64,
    error: String,
}

/// `v` as an `_id`'s text (fit's `idText`): bytes in base64, arrays and maps as plain JSON,
/// anything else as its text.
pub(crate) fn id_text(v: &Value) -> String {
    match v.kind() {
        Kind::Bytes => {
            let mut s = String::new();
            STANDARD.encode_to(akit_sync::text_of(v), &mut s);
            s
        }
        Kind::Array | Kind::Map => {
            let mut s = String::new();
            match akit_sync::append_plain(&mut s, v) {
                Ok(()) => s,
                Err(_) => String::from_utf8_lossy(&akit_sync::text_of(v)).into_owned(),
            }
        }
        _ => String::from_utf8_lossy(&akit_sync::text_of(v)).into_owned(),
    }
}

/// The `_id` of a record's key (fit's `DocID`): a single value's text, or a map's values in
/// order, each with `\` and `:` escaped by a `\`, joined by `:`. Strings, decimals and JSON are
/// their text, numbers in decimal, times in RFC 3339, dates as 2006-01-02, bytes in base64,
/// arrays and maps as plain JSON. A null key has none.
#[must_use]
pub fn doc_id(key: &Value) -> Option<String> {
    match key {
        Value::Null => None,
        Value::Map(fs) => {
            if let [f] = fs.as_slice() {
                return Some(id_text(&f.value));
            }
            let mut b = String::new();
            for (i, f) in fs.iter().enumerate() {
                if i > 0 {
                    b.push(':');
                }
                let t = id_text(&f.value);
                if t.contains(['\\', ':']) {
                    b.push_str(&t.replace('\\', "\\\\").replace(':', "\\:"));
                } else {
                    b.push_str(&t);
                }
            }
            Some(b)
        }
        other => Some(id_text(other)),
    }
}

/// `t` in the zone: its civil year, month, day and hour.
fn civil(zone: &Zone, t: &Time) -> (i64, u32, u32, i64) {
    let local = t.secs.saturating_add(i64::from(zone.offset(t.secs)));
    let days = local.div_euclid(86_400);
    let hour = local.rem_euclid(86_400) / 3600;
    let (y, m, d) = akit_observe::time::civil(days);
    (y, m, d, hour)
}

impl ElasticsearchSink {
    /// The sink of `c`: its secrets read from the environment and its TLS files read now, as
    /// the pipeline loads; its client on the registry's engine, or on one of its own made at
    /// the first write when the registry has none.
    ///
    /// # Errors
    ///
    /// A secret's variable unset, a TLS file that does not read, a `time_zone` that names no
    /// zone.
    pub fn new(c: &Conf, reg: &Registry) -> Result<ElasticsearchSink, String> {
        ElasticsearchSink::with_env(c, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](ElasticsearchSink::new), the secrets read by `env` (the tests').
    pub(crate) fn with_env(
        c: &Conf,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<ElasticsearchSink, String> {
        let conn = Conn::with_env(&ConnParams::of_sink(c), reg.engine_ref(), env);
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
        let mut query = String::from(
            "filter_path=errors%2Citems.%2A.status%2Citems.%2A.error.type%2Citems.%2A.error.reason",
        );
        if !c.pipeline.is_empty() {
            query.push_str("&pipeline=");
            query_escape(&mut query, &c.pipeline);
        }
        let index = if c.index.is_empty() {
            vec![EsIndexPart::Namespace]
        } else {
            c.index.clone()
        };
        Ok(ElasticsearchSink {
            conn,
            index,
            zone,
            query,
            create: c.action == EsAction::Create,
            routing: c.routing.clone(),
            max_request: c.max_request_bytes(),
            backoff: (BACKOFF_FIRST, BACKOFF_MOST),
            warn_every: BUSY_WARN_EVERY,
            warn: Arc::new(|m| akit_observe::warn!(Sync, "{m}")),
        })
    }

    /// The connection, which the tests and the source to come share.
    #[must_use]
    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    /// The index `r` goes to.
    pub(crate) fn index_of(&self, r: &Record, now: &Time) -> String {
        let at = r.commit_time.as_ref().unwrap_or(now);
        let (y, mo, d, h) = civil(&self.zone, at);
        let mut b = String::new();
        for p in &self.index {
            match p {
                EsIndexPart::Text(t) => b.push_str(t),
                EsIndexPart::Namespace => b.push_str(&r.namespace),
                EsIndexPart::Date(ds) => {
                    for t in ds {
                        let _ = match t {
                            EsDate::Year => write!(b, "{y:04}"),
                            EsDate::Year2 => write!(b, "{:02}", y.rem_euclid(100)),
                            EsDate::Month => write!(b, "{mo:02}"),
                            EsDate::Day => write!(b, "{d:02}"),
                            EsDate::Hour => write!(b, "{h:02}"),
                            EsDate::Sep(c) => write!(b, "{}", char::from(*c)),
                        };
                    }
                }
            }
        }
        b
    }

    /// Makes `r`'s item.
    fn build(&self, r: &Record, now: &Time) -> Item {
        let op = match r.op {
            Some(Op::Ddl) => {
                return Item {
                    done: true,
                    ..Item::default()
                };
            }
            Some(op) => op,
            None => return Item::refused("a record of operation none"),
        };
        let id = doc_id(&r.key);
        if id.is_none() && matches!(op, Op::Update | Op::Delete) {
            return Item::refused(format!("a {op} has no key to make the _id of"));
        }
        if let Some(id) = &id {
            if id.len() > MAX_ID_BYTES {
                return Item::refused(format!(
                    "the _id is {} bytes, more than {MAX_ID_BYTES}",
                    id.len()
                ));
            }
        }
        let index = self.index_of(r, now);
        let row = if r.after.is_null() {
            &r.before
        } else {
            &r.after
        };
        let mut routing = String::new();
        if !self.routing.is_empty() {
            let v = row
                .get(&self.routing)
                .filter(|v| !v.is_null())
                .or_else(|| r.key.get(&self.routing).filter(|v| !v.is_null()));
            let Some(v) = v else {
                return Item::refused(format!("the record has no {} to route by", self.routing));
            };
            routing = id_text(v);
        }
        let delete = op == Op::Delete;
        let action = if delete {
            "delete"
        } else if self.create {
            "create"
        } else {
            "index"
        };
        // As Go's json.Marshal writes a map: its keys sorted.
        let mut head = String::with_capacity(64);
        head.push_str("{\"");
        head.push_str(action);
        head.push_str("\":{");
        let mut doc = String::new();
        if let Some(id) = &id {
            head.push_str("\"_id\":");
            append_string(&mut head, id);
            head.push(',');
            doc = format!("{index}\0{routing}\0{id}");
        }
        head.push_str("\"_index\":");
        append_string(&mut head, &index);
        if !routing.is_empty() {
            head.push_str(",\"routing\":");
            append_string(&mut head, &routing);
        }
        head.push_str("}}\n");
        let mut it = Item {
            doc,
            delete,
            ..Item::default()
        };
        if delete {
            it.lines = head.into_bytes();
            return it;
        }
        if row.kind() != Kind::Map {
            return Item::refused(format!(
                "a {op}'s row is a {}, not a map to make a document of",
                row.kind()
            ));
        }
        if let Err(e) = akit_sync::append_plain(&mut head, row) {
            return Item::refused(e);
        }
        head.push('\n');
        if head.len() > self.max_request {
            return Item::refused(format!(
                "the document is {} bytes, more than max_request_bytes",
                head.len()
            ));
        }
        it.lines = head.into_bytes();
        it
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

    /// Sends the pending items in `_bulk` requests of at most `max_request_bytes`, in order,
    /// marking each done or failed. It returns the items to send again (429 or 5xx) and whether
    /// any was a 429, or an error when a request failed whole, those of the bulks before it
    /// marked.
    fn send(
        &self,
        ctx: &Ctx,
        items: &mut [Item],
        pending: &[usize],
    ) -> Result<(Vec<usize>, bool), String> {
        let (mut retry, mut busy) = (Vec::new(), false);
        let mut start = 0;
        while start < pending.len() {
            let (mut end, mut size) = (start, 0usize);
            while let Some(&i) = pending.get(end) {
                let n = items.get(i).map_or(0, |it| it.lines.len());
                if end > start && size.saturating_add(n) > self.max_request {
                    break;
                }
                size = size.saturating_add(n);
                end = end.saturating_add(1);
            }
            let part = pending.get(start..end).unwrap_or_default();
            let mut body = Vec::with_capacity(size);
            for &i in part {
                if let Some(it) = items.get(i) {
                    body.extend_from_slice(&it.lines);
                }
            }
            let results = self.bulk(ctx, &body, part.len())?;
            for (&i, res) in part.iter().zip(results) {
                let Some(it) = items.get_mut(i) else { continue };
                let (st, e) = (res.status, res.error);
                if (200..300).contains(&st)
                    || (st == 404 && it.delete)
                    || (st == 409 && self.create && !it.delete)
                {
                    it.done = true;
                    it.err = None;
                } else if st == 429 {
                    it.err = Some(ItemErr {
                        msg: format!("the cluster is busy (429): {e}"),
                        permanent: false,
                        busy: true,
                    });
                    busy = true;
                    retry.push(i);
                } else if st >= 500 {
                    it.err = Some(ItemErr {
                        msg: format!("the cluster answered {st}: {e}"),
                        permanent: false,
                        busy: false,
                    });
                    retry.push(i);
                } else {
                    it.err = Some(ItemErr::permanent(format!(
                        "the cluster refused it ({st}): {e}"
                    )));
                }
            }
            start = end;
        }
        Ok((retry, busy))
    }

    /// Sends one `_bulk` request, again with a backoff for as long as the cluster answers 429,
    /// and returns its `n` items' results.
    fn bulk(&self, ctx: &Ctx, body: &[u8], n: usize) -> Result<Vec<ItemResult>, String> {
        let mut streak = Streak::default();
        let mut round = 0usize;
        loop {
            let resp = self.conn.send(
                ctx,
                Method::Post,
                "/_bulk",
                &self.query,
                body,
                "application/x-ndjson",
            )?;
            if resp.status == 429 {
                akit_observe::debug!(
                    Sync,
                    "sync elasticsearch: the cluster is busy (429), the bulk waits"
                );
                streak.busy(self, &clip(&resp.body));
                if !ctx.sleep(self.backoff(round)) {
                    return Err(Stopped.to_string());
                }
                round = round.saturating_add(1);
                continue;
            }
            if resp.status != 200 {
                let mut err = format!("_bulk answered {}: {}", resp.status, clip(&resp.body));
                if resp.status == 413 {
                    err.push_str(": lower max_request_bytes");
                }
                return Err(err);
            }
            return parse_bulk(&resp.body, n);
        }
    }
}

/// Appends `s` escaped as a URL's query value (Go's `url.QueryEscape`).
fn query_escape(b: &mut String, s: &str) {
    for c in s.bytes() {
        match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                b.push(char::from(c));
            }
            b' ' => b.push('+'),
            _ => {
                let _ = write!(b, "%{c:02X}");
            }
        }
    }
}

/// Reads a `_bulk` answer's `n` items.
fn parse_bulk(body: &[u8], n: usize) -> Result<Vec<ItemResult>, String> {
    let bad = |e: &str| format!("_bulk's answer: {e}: {}", clip(body));
    let text = std::str::from_utf8(body).map_err(|e| bad(&e.to_string()))?;
    let doc = akit_config::value::parse(text).map_err(|e| bad(&e.to_string()))?;
    let items = match doc.get("items") {
        Some(Json::Array(a)) => a.as_slice(),
        None | Some(Json::Null) => &[],
        Some(_) => return Err(bad("items is not an array")),
    };
    if items.len() != n {
        return Err(format!("_bulk answered {} items for {n}", items.len()));
    }
    let mut out = Vec::with_capacity(n);
    for item in items {
        let mut r = ItemResult {
            status: 0,
            error: String::new(),
        };
        if let Json::Object(m) = item {
            for (_, v) in m {
                if let Some(Json::Number(s)) = v.get("status") {
                    r.status = s.parse().unwrap_or(0);
                }
                if let Some(e) = v.get("error").filter(|e| !matches!(e, Json::Null)) {
                    let s = |k: &str| match e.get(k) {
                        Some(Json::String(s)) => s.clone(),
                        _ => String::new(),
                    };
                    r.error = format!("{}: {}", s("type"), s("reason"));
                }
            }
        }
        out.push(r);
    }
    Ok(out)
}

/// Whether a record refused for good comes before every item to send again: the write fails
/// there, and the runtime sends the rest again after on_error has taken it.
fn refused_first(items: &[Item], retry: &[usize]) -> bool {
    let first = retry.first().copied().unwrap_or(usize::MAX);
    items
        .iter()
        .position(|it| !it.done)
        .is_some_and(|i| i < first)
}

/// The batch's failure at its first record not written, those before it written: `err`, or
/// that record's own error when it was refused for good before.
fn fail_at(items: &[Item], pending: &[usize], err: String) -> WriteError {
    let Some(i) = items.iter().position(|it| !it.done) else {
        return WriteError::whole(err);
    };
    match items.get(i).and_then(|it| it.err.as_ref()) {
        Some(e) if !pending.contains(&i) => item_error(i, e),
        _ => WriteError::at(i, err),
    }
}

fn item_error(i: usize, e: &ItemErr) -> WriteError {
    let w = WriteError::at(i, e.msg.clone());
    if e.permanent { w.permanent() } else { w }
}

/// The items to send again, in order: those that failed and every later item of the same
/// documents among those sent, so that a document's last write is still its last.
fn with_later(items: &mut [Item], retry: &[usize], sent: &[usize]) -> Vec<usize> {
    let mut again: HashMap<&str, usize> = HashMap::new();
    let next: HashSet<usize> = retry.iter().copied().collect();
    for &i in retry {
        if let Some(d) = items
            .get(i)
            .map(|it| it.doc.as_str())
            .filter(|d| !d.is_empty())
        {
            let e = again.entry(d).or_insert(i);
            *e = (*e).min(i);
        }
    }
    let mut out = Vec::new();
    let mut later = Vec::new();
    for &i in sent {
        let Some(it) = items.get(i) else { continue };
        let first = (!it.doc.is_empty())
            .then(|| again.get(it.doc.as_str()))
            .flatten();
        if next.contains(&i) || first.is_some_and(|&j| i > j) {
            later.push(i);
            out.push(i);
        }
    }
    drop(again);
    for i in later {
        if let Some(it) = items.get_mut(i) {
            it.done = false;
        }
    }
    out
}

impl Sink for ElasticsearchSink {
    /// The connection's test (fit's `Sink.Test`, I195b): the root endpoint asked again, so that
    /// the cluster answers, the credentials are taken and it is Elasticsearch or OpenSearch.
    /// Whether it may write the indices is not known without writing.
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.conn.test(ctx).map(|()| Vec::new()))
    }

    /// Sends the batch's records in `_bulk` requests, in order (fit's `Sink.Write`). An item the
    /// cluster refuses for being busy (429) or failing (5xx) is sent again with a backoff,
    /// taking with it the later items of the same document so that they land after it: a 429
    /// for as long as it lasts, a 5xx [`ITEM_ATTEMPTS`] times. It returns `Ok` once every record
    /// is written, or an error at the first one that is not: those before it are written, and
    /// those after it that were are written again by the runtime, which sends the batch again
    /// from that record, in order, so no later write of a document is undone. A record refused
    /// for good (a mapping error, a bad index name) is a permanent error, which `on_error` takes
    /// at once.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        self.conn.info(ctx).map_err(WriteError::whole)?;
        let now = Time::now();
        let mut items: Vec<Item> = batch.iter().map(|r| self.build(r, &now)).collect();
        let mut pending: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, it)| it.err.is_none() && !it.done)
            .map(|(i, _)| i)
            .collect();
        let mut streak = Streak::default();
        let mut round = 0usize;
        while !pending.is_empty() {
            let (retry, busy) = match self.send(ctx, &mut items, &pending) {
                Ok(r) => r,
                Err(e) => return Err(fail_at(&items, &pending, e)),
            };
            if retry.is_empty()
                || (!busy && round.saturating_add(1) >= ITEM_ATTEMPTS)
                || refused_first(&items, &retry)
            {
                break;
            }
            if busy {
                if let Some(e) = retry
                    .iter()
                    .filter_map(|&i| items.get(i).and_then(|it| it.err.as_ref()))
                    .find(|e| e.busy)
                {
                    let msg = e.msg.clone();
                    streak.busy(self, &msg);
                }
            }
            if !ctx.sleep(self.backoff(round)) {
                return Err(WriteError::whole(Stopped.to_string()));
            }
            pending = with_later(&mut items, &retry, &pending);
            round = round.saturating_add(1);
        }
        for (i, it) in items.iter().enumerate() {
            if !it.done {
                return Err(match &it.err {
                    Some(e) => item_error(i, e),
                    None => WriteError::at(i, "not written"),
                });
            }
        }
        Ok(())
    }

    /// A job may write through several writers at once: a key goes to one writer, and the
    /// cluster takes bulks at once (fit's `ParallelWrites`).
    fn parallel_writes(&self) -> bool {
        true
    }
}
