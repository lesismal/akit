//! The sink `loki` (fit's `syncloki.Sink`): records pushed as log lines to Loki's push API, in
//! streams whose labels come from templates of the record's configured fields.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use akio_http::Method;
use akit_config::sync::{LokiEncoding, LokiSink as Params, RecordPart};
use akit_sync::{Codec, Ctx, Record, Registry, Sink, Time, WriteError, row_of, text_of};

use crate::pb;
use crate::rest::{Conn, Error, Request};
use crate::tmpl::{render, time_of};

/// The push API's path, after each URL's.
pub const PUSH_PATH: &str = "/loki/api/v1/push";

/// The labels of the stream the connection test pushes without entries: fit's `{job="fit"}`,
/// the gateway's name akit's (decision 037).
pub const TEST_STREAM: (&str, &str) = ("job", "akit");

/// The most bytes snappy compresses at once: its format cannot describe 4 GiB.
const MAX_SNAPPY: usize = (1 << 32) - 1;

/// A record as the sink pushes it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Entry {
    pub(crate) tenant: String,
    /// The labels, as Loki writes a stream's: `{a="x", b="y"}`.
    pub(crate) stream: Arc<str>,
    /// The labels' names and values, in order.
    pub(crate) pairs: Arc<[(String, String)]>,
    pub(crate) ts: Time,
    pub(crate) line: Vec<u8>,
    /// The structured metadata's names and values.
    pub(crate) meta: Vec<(String, String)>,
    pub(crate) size: usize,
}

/// A stream's entries in a push, by their index, in time order.
#[derive(Debug, Clone)]
pub(crate) struct Stream {
    pub(crate) labels: Arc<str>,
    pub(crate) pairs: Arc<[(String, String)]>,
    pub(crate) idx: Vec<usize>,
}

/// The sink `loki`.
pub struct LokiSink {
    conn: Conn,
    codec: Arc<dyn Codec>,
    tenant: String,
    tenant_field: String,
    json: bool,
    labels: Vec<(String, Vec<RecordPart>)>,
    meta: Vec<(String, Vec<RecordPart>)>,
    timestamp_field: String,
    max_request: usize,
}

impl fmt::Debug for LokiSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LokiSink")
            .field("conn", &self.conn)
            .field("tenant", &self.tenant)
            .finish_non_exhaustive()
    }
}

/// Escapes a label's value as Loki's stream selector has it.
#[must_use]
pub fn escape(s: &str) -> String {
    let mut b = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => b.push_str("\\\\"),
            '"' => b.push_str("\\\""),
            '\n' => b.push_str("\\n"),
            c => b.push(c),
        }
    }
    b
}

/// The labels `{a="x", b="y"}` of `pairs`.
fn selector(pairs: &[(String, String)]) -> String {
    let mut sb = String::from("{");
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            sb.push_str(", ");
        }
        sb.push_str(k);
        sb.push_str("=\"");
        sb.push_str(&escape(v));
        sb.push('"');
    }
    sb.push('}');
    sb
}

/// The instant `ns` nanoseconds after `t`.
fn plus_nanos(t: Time, ns: usize) -> Time {
    let ns = u64::try_from(ns).unwrap_or(u64::MAX);
    let total = u64::from(t.nanos).saturating_add(ns);
    Time::utc(
        t.secs
            .saturating_add(i64::try_from(total / 1_000_000_000).unwrap_or(i64::MAX)),
        u32::try_from(total % 1_000_000_000).unwrap_or(0),
    )
}

impl LokiSink {
    /// Reads the secrets and the TLS files (on the thread that loads the pipeline) and loads the
    /// codec; nothing is sent until the first write.
    ///
    /// # Errors
    ///
    /// A variable unset or empty, a TLS file that does not read, a codec that does not load:
    /// each named by its field.
    pub fn new(p: &Params, reg: &Registry) -> Result<LokiSink, String> {
        LokiSink::with_env(p, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](LokiSink::new), the secrets read by `env`: the tests'.
    pub(crate) fn with_env(
        p: &Params,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<LokiSink, String> {
        let conn = Conn::with_env(&p.conn, Vec::new(), reg.engine_ref(), env);
        let codec = reg
            .codec_of(p.codec.as_ref())
            .map_err(|e| format!("codec: {e}"));
        let (conn, codec) = match (conn, codec) {
            (Ok(c), Ok(k)) => (c, k),
            (a, b) => {
                let errs: Vec<String> = [a.err(), b.err()].into_iter().flatten().collect();
                return Err(errs.join("; "));
            }
        };
        Ok(LokiSink {
            conn,
            codec,
            tenant: p.tenant.clone(),
            tenant_field: p.tenant_field.clone(),
            json: p.encoding == LokiEncoding::Json,
            labels: p.labels(),
            meta: p.structured_metadata.clone(),
            timestamp_field: p.timestamp_field.clone(),
            max_request: usize::try_from(p.max_request_bytes())
                .unwrap_or(usize::MAX)
                .min(MAX_SNAPPY),
        })
    }

    /// The sink with the backoff between tries shortened: the tests'.
    #[doc(hidden)]
    #[must_use]
    pub fn with_backoff(mut self, first: std::time::Duration, most: std::time::Duration) -> Self {
        self.conn = self.conn.with_backoff(first, most);
        self
    }

    /// Makes `r`'s entry, `now` the time of a record that has none, `prev` the entry before it,
    /// whose stream it takes when its labels' values are the same.
    fn build(&self, r: &Arc<Record>, now: Time, prev: Option<&Entry>) -> Result<Entry, String> {
        let mut e = Entry {
            tenant: self.tenant.clone(),
            ..Entry::default()
        };
        let row = row_of(r);
        if !self.tenant_field.is_empty() {
            if let Some(v) = row.get(&self.tenant_field).filter(|v| !v.is_null()) {
                e.tenant = String::from_utf8_lossy(&text_of(v)).into_owned();
                if e.tenant.is_empty() || e.tenant.contains(['\r', '\n', '|']) {
                    return Err(format!("the tenant {:?} has a line break or |", e.tenant));
                }
            }
        }
        let pairs: Vec<(String, String)> = self
            .labels
            .iter()
            .filter_map(|(name, t)| {
                let v = render(t, r);
                (!v.is_empty()).then(|| (name.clone(), v))
            })
            .collect();
        if pairs.is_empty() {
            return Err("the record's labels are all empty: Loki needs one".into());
        }
        match prev {
            Some(p) if *p.pairs == *pairs => {
                e.stream = Arc::clone(&p.stream);
                e.pairs = Arc::clone(&p.pairs);
            }
            _ => {
                e.stream = selector(&pairs).into();
                e.pairs = pairs.into();
            }
        }
        for (name, t) in &self.meta {
            let v = render(t, r);
            if !v.is_empty() {
                e.meta.push((name.clone(), v));
            }
        }
        self.codec
            .encode(&mut e.line, std::slice::from_ref(r))
            .map_err(|err| format!("encoding the record: {err}"))?;
        if e.line.last() == Some(&b'\n') {
            e.line.pop();
        }
        e.ts = r.commit_time.unwrap_or_default();
        if !self.timestamp_field.is_empty() {
            if let Some(t) = row.get(&self.timestamp_field).and_then(time_of) {
                e.ts = t;
            }
        }
        if e.ts.secs == 0 && e.ts.nanos == 0 {
            e.ts = now;
        }
        e.size = e
            .line
            .len()
            .saturating_add(e.stream.len())
            .saturating_add(16);
        for (k, v) in &e.meta {
            e.size = e
                .size
                .saturating_add(k.len())
                .saturating_add(v.len())
                .saturating_add(4);
        }
        if e.size > self.max_request {
            return Err(format!(
                "the line is {} bytes, more than max_request_bytes",
                e.line.len()
            ));
        }
        Ok(e)
    }

    /// Pushes a run; one Loki refuses (400 or 413) is split in two, each half pushed, until the
    /// one entry it refuses is found. It returns the index, in the run, of the entry that
    /// failed, those before it pushed, and whether the failure is permanent.
    fn push_run(&self, ctx: &Ctx, es: &[Entry]) -> Result<(), (usize, Error, bool)> {
        let Err(err) = self.push(ctx, es) else {
            return Ok(());
        };
        if !err.is_status(&[400, 413]) {
            return Err((0, err, false));
        }
        if es.len() <= 1 {
            return Err((0, err, true));
        }
        let h = es.len() / 2;
        let (a, b) = es.split_at(h);
        self.push_run(ctx, a)?;
        self.push_run(ctx, b)
            .map_err(|(bad, e, p)| (h.saturating_add(bad), e, p))
    }

    /// Sends one request of `es`, all of one tenant.
    fn push(&self, ctx: &Ctx, es: &[Entry]) -> Result<(), Error> {
        let tenant = es.first().map_or("", |e| e.tenant.as_str());
        self.send(ctx, tenant, &streams(es), es)
    }

    /// Pushes `sts`, of `es`, as `tenant`.
    pub(crate) fn send(
        &self,
        ctx: &Ctx,
        tenant: &str,
        sts: &[Stream],
        es: &[Entry],
    ) -> Result<(), Error> {
        let mut headers = Vec::with_capacity(2);
        if !tenant.is_empty() {
            headers.push(("X-Scope-OrgID".to_owned(), tenant.to_owned()));
        }
        let body = if self.json {
            headers.push(("Content-Type".into(), "application/json".into()));
            append_json(sts, es)
        } else {
            headers.push(("Content-Type".into(), "application/x-protobuf".into()));
            let raw = append_proto(sts, es);
            if raw.len() > MAX_SNAPPY {
                return Err(Error::Failed(format!(
                    "the push is {} bytes, more than snappy takes",
                    raw.len()
                )));
            }
            akio_snappy::compress(&raw)
        };
        let r = Request {
            method: Method::Post,
            path: PUSH_PATH.into(),
            headers,
            body,
        };
        let resp = self.conn.send_retry(ctx, &r, 0).map_err(Error::Failed)?;
        if !(200..300).contains(&resp.status) {
            return Err(Error::Status {
                what: "the push",
                status: resp.status,
                body: resp.body,
            });
        }
        Ok(())
    }

    /// Pushes a stream without entries, as the tenant, with the sink's credentials (fit's
    /// `Test`): Loki (or a gateway before it) answers, takes them and the encoding, and stores
    /// nothing. Credentials that may push but not query, as a hosted Loki's write-only tokens,
    /// pass. (A push without streams is refused, 422.)
    ///
    /// # Errors
    ///
    /// What Loki answered, or why it did not.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let pairs: Arc<[(String, String)]> =
            vec![(TEST_STREAM.0.to_owned(), TEST_STREAM.1.to_owned())].into();
        let st = Stream {
            labels: selector(&pairs).into(),
            pairs,
            idx: Vec::new(),
        };
        self.send(ctx, &self.tenant, &[st], &[])
            .map_err(|e| e.to_string())
    }
}

/// Groups `es` by stream, the streams in the order they first come, each one's entries in time
/// order (those of one time as they came), as Loki takes them best.
pub(crate) fn streams(es: &[Entry]) -> Vec<Stream> {
    let mut sts: Vec<Stream> = Vec::new();
    let mut by: HashMap<Arc<str>, usize> = HashMap::new();
    let mut last: Option<usize> = None;
    for (i, e) in es.iter().enumerate() {
        let k = match last {
            Some(k) if sts.get(k).is_some_and(|s| s.labels == e.stream) => k,
            _ => {
                let k = *by.entry(Arc::clone(&e.stream)).or_insert_with(|| {
                    sts.push(Stream {
                        labels: Arc::clone(&e.stream),
                        pairs: Arc::clone(&e.pairs),
                        idx: Vec::new(),
                    });
                    sts.len().saturating_sub(1)
                });
                last = Some(k);
                k
            }
        };
        if let Some(s) = sts.get_mut(k) {
            s.idx.push(i);
        }
    }
    let key = |i: &usize| es.get(*i).map_or((0, 0), |e| (e.ts.secs, e.ts.nanos));
    for st in &mut sts {
        if !st.idx.is_sorted_by_key(key) {
            st.idx.sort_by_key(key);
        }
    }
    sts
}

/// Appends a PushRequest of the streams (logproto's: streams 1; a stream's labels 1 and entries
/// 2; an entry's timestamp 1, line 2 and structured metadata 3, each a name 1 and a value 2).
pub(crate) fn append_proto(sts: &[Stream], es: &[Entry]) -> Vec<u8> {
    let mut b = Vec::new();
    for st in sts {
        pb::message(&mut b, 1, |b| {
            pb::string(b, 1, st.labels.as_bytes());
            for e in st.idx.iter().filter_map(|i| es.get(*i)) {
                pb::message(b, 2, |b| {
                    pb::message(b, 1, |b| {
                        pb::int(b, 1, e.ts.secs);
                        pb::int(b, 2, i64::from(e.ts.nanos));
                    });
                    pb::string(b, 2, &e.line);
                    for (k, v) in &e.meta {
                        pb::message(b, 3, |b| {
                            pb::string(b, 1, k.as_bytes());
                            pb::string(b, 2, v.as_bytes());
                        });
                    }
                });
            }
        });
    }
    b
}

/// Appends `s` as a JSON string.
fn json_string(b: &mut String, s: &str) {
    akit_sync::json::append_string(b, s);
}

/// The instant `t` in nanoseconds since the epoch, as Go's `UnixNano` (within its range).
fn unix_nano(t: Time) -> i64 {
    i64::try_from(
        i128::from(t.secs)
            .saturating_mul(1_000_000_000)
            .saturating_add(i128::from(t.nanos)),
    )
    .unwrap_or(if t.secs < 0 { i64::MIN } else { i64::MAX })
}

/// The JSON push of the streams.
pub(crate) fn append_json(sts: &[Stream], es: &[Entry]) -> Vec<u8> {
    let mut b = String::from(r#"{"streams":["#);
    for (i, st) in sts.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        b.push_str(r#"{"stream":{"#);
        for (k, (name, v)) in st.pairs.iter().enumerate() {
            if k > 0 {
                b.push(',');
            }
            json_string(&mut b, name);
            b.push(':');
            json_string(&mut b, v);
        }
        b.push_str(r#"},"values":["#);
        for (n, e) in st.idx.iter().filter_map(|x| es.get(*x)).enumerate() {
            if n > 0 {
                b.push(',');
            }
            b.push_str("[\"");
            b.push_str(&unix_nano(e.ts).to_string());
            b.push_str("\",");
            json_string(&mut b, &String::from_utf8_lossy(&e.line));
            if !e.meta.is_empty() {
                b.push_str(",{");
                for (k, (name, v)) in e.meta.iter().enumerate() {
                    if k > 0 {
                        b.push(',');
                    }
                    json_string(&mut b, name);
                    b.push(':');
                    json_string(&mut b, v);
                }
                b.push('}');
            }
            b.push(']');
        }
        b.push_str("]}");
    }
    b.push_str("]}");
    b.into_bytes()
}

impl Sink for LokiSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Pushes the batch in order, a request for each run of one tenant's records up to
    /// `max_request_bytes`. It returns once every record is pushed, or at the first one that is
    /// not, those before it pushed.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let now = Time::now();
        let mut entries: Vec<Entry> = Vec::with_capacity(batch.len());
        let mut bad = None;
        for (i, r) in batch.iter().enumerate() {
            match self.build(r, plus_nanos(now, i), entries.last()) {
                Ok(e) => entries.push(e),
                Err(e) => {
                    bad = Some(WriteError::at(i, e).permanent());
                    break;
                }
            }
        }
        let mut i = 0;
        while let Some(first) = entries.get(i) {
            let mut j = i;
            let mut size = 0usize;
            while let Some(e) = entries.get(j) {
                if e.tenant != first.tenant
                    || (j > i && size.saturating_add(e.size) > self.max_request)
                {
                    break;
                }
                size = size.saturating_add(e.size);
                j = j.saturating_add(1);
            }
            let run = entries.get(i..j).unwrap_or_default();
            if let Err((at, e, permanent)) = self.push_run(ctx, run) {
                let w = WriteError::at(i.saturating_add(at), e.to_string());
                return Err(if permanent { w.permanent() } else { w });
            }
            i = j;
        }
        bad.map_or(Ok(()), Err)
    }
}
