//! The sink `otlp_logs` (fit's `syncotlp.Sink`): records exported as OTLP log records over
//! OTLP/HTTP, protobuf or JSON, gzipped.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use akio_crypto::base64::STANDARD;
use akio_deflate::{Format, Level};
use akio_http::Method;
use akit_config::sync::{OtlpBody, OtlpEncoding, OtlpLogsSink as Params, RecordPart};
use akit_observe::logger::{self, Logger};
use akit_sync::json::append_string;
use akit_sync::{Codec, Ctx, Record, Registry, Sink, Time, Value, WriteError, row_of, text_of};
use akit_sync_loki::pb;
use akit_sync_loki::rest::{Conn, Error, Request};
use akit_sync_loki::tmpl::{render, time_of};

/// The instrumentation scope the log records are exported under: fit's `fit`, akit's
/// (decision 037), as its telemetry's.
pub const SCOPE: &str = "akit";

/// akit's version, the resource's `service.version` and the scope's: `AKIT_VERSION` when the
/// build set it, the crate's version otherwise, as `akit::VERSION`.
pub const VERSION: &str = match option_env!("AKIT_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => env!("CARGO_PKG_VERSION"),
};

/// Where a warning of the sink goes: the `sync` logger's.
pub type Warn = Arc<dyn Fn(&str) + Send + Sync>;

/// The severity texts, numbered as OTLP's `SeverityNumber` numbers them (fit's `severities`).
const SEVERITIES: [(&str, i64); 15] = [
    ("trace", 1),
    ("debug", 5),
    ("info", 9),
    ("information", 9),
    ("notice", 10),
    ("warn", 13),
    ("warning", 13),
    ("error", 17),
    ("err", 17),
    ("fatal", 21),
    ("critical", 21),
    ("crit", 21),
    ("alert", 22),
    ("emergency", 23),
    ("emerg", 23),
];

/// A record as the sink exports it: its resource's key and attributes, and its `LogRecord`'s
/// bytes (protobuf, or JSON with encoding json).
#[derive(Debug, Clone, Default)]
struct LogRecord {
    resource: String,
    rattrs: Vec<(String, String)>,
    data: Vec<u8>,
}

/// The sink `otlp_logs`.
pub struct OtlpLogsSink {
    conn: Conn,
    path: &'static str,
    codec: Arc<dyn Codec>,
    json: bool,
    gzip: bool,
    row: bool,
    service_name: String,
    resource: Vec<(String, Vec<RecordPart>)>,
    attrs: Vec<(String, Vec<RecordPart>)>,
    timestamp_field: String,
    severity_field: String,
    trace_id_field: String,
    span_id_field: String,
    max_request: usize,
    warn: Warn,
}

impl fmt::Debug for OtlpLogsSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OtlpLogsSink")
            .field("conn", &self.conn)
            .field("service_name", &self.service_name)
            .finish_non_exhaustive()
    }
}

/// Reads `headers_file`'s header fields, checked as fit's `fibrest.HeaderFields` checks them.
fn headers_file(path: &str) -> Result<Vec<(String, String)>, String> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    let data = std::fs::read_to_string(path).map_err(|e| format!("headers_file: {path}: {e}"))?;
    let h = akit_config::parse_headers(&data).map_err(|line| {
        format!("headers_file: {path}: line {line}: not a header field: \"Name: value\"")
    })?;
    let mut errs = Vec::new();
    for (k, v) in &h {
        if k.contains([' ', '\t', '\r', '\n', ':']) || v.contains(['\r', '\n']) {
            errs.push(format!("headers_file: {k:?}: {v:?} is not a header field"));
        } else if ["Authorization", "Content-Type", "Content-Length", "Host"]
            .iter()
            .any(|r| r.eq_ignore_ascii_case(k))
        {
            errs.push(format!("headers_file: {k} is the connector's to set"));
        }
    }
    if errs.is_empty() {
        Ok(h)
    } else {
        Err(errs.join("; "))
    }
}

/// The instant `t` in nanoseconds since the epoch, at least 0 (fit's `max(UnixNano, 0)`).
fn unix_nanos(t: Time) -> u64 {
    let n = i128::from(t.secs)
        .saturating_mul(1_000_000_000)
        .saturating_add(i128::from(t.nanos));
    u64::try_from(n.clamp(0, i128::from(i64::MAX))).unwrap_or(0)
}

/// Decodes `s` as exactly `n` bytes of hex.
fn hex_id(s: &str, n: usize) -> Option<Vec<u8>> {
    if s.len() != n.saturating_mul(2) {
        return None;
    }
    let digit = |c: u8| {
        char::from(c)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    s.as_bytes()
        .chunks(2)
        .map(|p| match p {
            [a, b] => Some(digit(*a)? << 4 | digit(*b)?),
            _ => None,
        })
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl OtlpLogsSink {
    /// Reads the secrets, `headers_file` and the TLS files (on the thread that loads the
    /// pipeline) and loads the codec; nothing is sent until the first write.
    ///
    /// # Errors
    ///
    /// A variable unset or empty, a file that does not read or holds what it should not, a
    /// codec that does not load: each named by its field.
    pub fn new(p: &Params, reg: &Registry) -> Result<OtlpLogsSink, String> {
        OtlpLogsSink::with_env(p, reg, &|name| std::env::var(name).ok())
    }

    /// [`new`](OtlpLogsSink::new), the secrets read by `env`: the tests'.
    ///
    /// # Errors
    ///
    /// As [`new`](OtlpLogsSink::new)'s.
    #[doc(hidden)]
    pub fn with_env(
        p: &Params,
        reg: &Registry,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<OtlpLogsSink, String> {
        let mut errs = Vec::new();
        let headers = headers_file(&p.headers_file).unwrap_or_else(|e| {
            errs.push(e);
            Vec::new()
        });
        let conn = Conn::with_env(&p.conn, headers, reg.engine_ref(), env)
            .map_err(|e| errs.push(e))
            .ok();
        let codec = reg
            .codec_of(p.codec.as_ref())
            .map_err(|e| errs.push(format!("codec: {e}")))
            .ok();
        let (Some(conn), Some(codec), true) = (conn, codec, errs.is_empty()) else {
            return Err(errs.join("; "));
        };
        let warn: Warn = Arc::new(|msg: &str| {
            logger::log(Logger::Sync, logger::Level::Warn, format_args!("{msg}"));
        });
        Ok(OtlpLogsSink {
            conn,
            path: p.path(),
            codec,
            json: p.encoding == OtlpEncoding::Json,
            gzip: p.gzip,
            row: p.body == OtlpBody::Row,
            service_name: p.service_name().to_owned(),
            resource: p.resource.clone(),
            attrs: p.attributes(),
            timestamp_field: p.timestamp_field.clone(),
            severity_field: p.severity_field.clone(),
            trace_id_field: p.trace_id_field.clone(),
            span_id_field: p.span_id_field.clone(),
            max_request: usize::try_from(p.max_request_bytes()).unwrap_or(usize::MAX),
            warn,
        })
    }

    /// The sink with the backoff between tries shortened: the tests'.
    #[doc(hidden)]
    #[must_use]
    pub fn with_backoff(mut self, first: std::time::Duration, most: std::time::Duration) -> Self {
        self.conn = self.conn.with_backoff(first, most);
        self
    }

    /// The sink with its warnings sent to `w`: the tests'.
    #[doc(hidden)]
    #[must_use]
    pub fn with_warn(mut self, w: Warn) -> Self {
        self.warn = w;
        self
    }

    /// The ID in `field` of `row`, `n` bytes as hex; `None` when the row has none.
    fn id(row: &Value, field: &str, n: usize) -> Result<Option<Vec<u8>>, String> {
        if field.is_empty() {
            return Ok(None);
        }
        let Some(v) = row
            .get(field)
            .filter(|v| !v.is_null() && !v.text().is_empty())
        else {
            return Ok(None);
        };
        hex_id(v.text(), n).map(Some).ok_or_else(|| {
            format!(
                "{field} is {:?}, not {} hex digits",
                v.text(),
                n.saturating_mul(2)
            )
        })
    }

    /// Makes `r`'s log record.
    fn build(&self, r: &Arc<Record>, now: u64) -> Result<LogRecord, String> {
        let mut lr = LogRecord::default();
        let row = row_of(r);
        for (name, t) in &self.resource {
            let v = render(t, r);
            if !v.is_empty() {
                lr.resource.push_str(name);
                lr.resource.push('\0');
                lr.resource.push_str(&v);
                lr.resource.push('\0');
                lr.rattrs.push((name.clone(), v));
            }
        }
        let mut ts = None;
        if !self.timestamp_field.is_empty() {
            ts = row.get(&self.timestamp_field).and_then(time_of);
        }
        let ts = ts.or(r.commit_time);
        let (mut sev_num, mut sev_text) = (0i64, String::new());
        if !self.severity_field.is_empty() {
            match row.get(&self.severity_field) {
                None | Some(Value::Null) => {}
                Some(v @ (Value::Int(_) | Value::Uint(_))) => {
                    let n = match v {
                        Value::Int(i) => *i,
                        Value::Uint(u) => i64::try_from(*u).unwrap_or(i64::MAX),
                        _ => 0,
                    };
                    if (1..=24).contains(&n) {
                        sev_num = n;
                    }
                }
                Some(v) => {
                    sev_text = String::from_utf8_lossy(&text_of(v)).into_owned();
                    let k = sev_text.trim().to_lowercase();
                    sev_num = SEVERITIES
                        .iter()
                        .find(|(t, _)| *t == k)
                        .map_or(0, |(_, n)| *n);
                }
            }
        }
        let trace = Self::id(row, &self.trace_id_field, 16)?;
        let span = Self::id(row, &self.span_id_field, 8)?;
        let line;
        let body = if self.row {
            row
        } else {
            let mut b = Vec::new();
            self.codec
                .encode(&mut b, std::slice::from_ref(r))
                .map_err(|e| format!("encoding the record: {e}"))?;
            if b.last() == Some(&b'\n') {
                b.pop();
            }
            line = Value::String(String::from_utf8_lossy(&b).into_owned());
            &line
        };
        let mut attrs = Vec::new();
        for (name, t) in &self.attrs {
            let v = render(t, r);
            if !v.is_empty() {
                attrs.push((name.as_str(), v));
            }
        }
        let rec = Rec {
            ts,
            sev_num,
            sev_text: &sev_text,
            body,
            attrs: &attrs,
            trace: trace.as_deref(),
            span: span.as_deref(),
            observed: now,
        };
        lr.data = if self.json {
            json_record(&rec)?.into_bytes()
        } else {
            proto_record(&rec)
        };
        if lr.data.len() > self.max_request {
            return Err(format!(
                "the log record is {} bytes, more than max_request_bytes",
                lr.data.len()
            ));
        }
        Ok(lr)
    }

    /// Exports a run; one the receiver refuses (400, 413) is split in two, each half exported,
    /// until the one record it refuses is found. It returns the index, in the run, of the record
    /// that failed, those before it exported, and whether the failure is permanent.
    fn export_run(&self, ctx: &Ctx, recs: &[LogRecord]) -> Result<(), (usize, Error, bool)> {
        let Err(err) = self.export(ctx, recs) else {
            return Ok(());
        };
        if !err.is_status(&[400, 413]) {
            return Err((0, err, false));
        }
        if recs.len() <= 1 {
            return Err((0, err, true));
        }
        let h = recs.len() / 2;
        let (a, b) = recs.split_at(h);
        self.export_run(ctx, a)?;
        self.export_run(ctx, b)
            .map_err(|(bad, e, p)| (h.saturating_add(bad), e, p))
    }

    /// Sends one request of `recs`.
    fn export(&self, ctx: &Ctx, recs: &[LogRecord]) -> Result<(), Error> {
        let groups = group(recs);
        let (ctype, mut body) = if self.json {
            ("application/json", self.json_request(&groups).into_bytes())
        } else {
            ("application/x-protobuf", self.proto_request(&groups))
        };
        let mut headers = vec![("Content-Type".to_owned(), ctype.to_owned())];
        if self.gzip {
            body = akio_deflate::compress(Format::Gzip, Level::FASTEST, &body);
            headers.push(("Content-Encoding".into(), "gzip".into()));
        }
        let r = Request {
            method: Method::Post,
            path: self.path.into(),
            headers,
            body,
        };
        let resp = self.conn.send_retry(ctx, &r, 0).map_err(Error::Failed)?;
        if !(200..300).contains(&resp.status) {
            return Err(Error::Status {
                what: "the export",
                status: resp.status,
                body: resp.body,
            });
        }
        let (n, msg) = partial_success(&resp.content_type, &resp.body);
        if n > 0 {
            (self.warn)(&format!(
                "sync otlp_logs: the receiver rejected {n} of {} log records: {msg}",
                recs.len()
            ));
        }
        Ok(())
    }

    /// Exports an empty request, which a receiver answers without storing anything (fit's
    /// `Test`): it is there, speaks OTLP/HTTP and takes the credentials.
    ///
    /// # Errors
    ///
    /// What the receiver answered, or why it did not.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        self.export(ctx, &[]).map_err(|e| e.to_string())
    }

    /// The resource's attributes: `service.name`, `service.version`, then the group's.
    fn resource_attrs<'a>(&'a self, g: &'a [&LogRecord]) -> Vec<(&'a str, &'a str)> {
        let mut out = vec![
            ("service.name", self.service_name.as_str()),
            ("service.version", VERSION),
        ];
        if let Some(first) = g.first() {
            out.extend(first.rattrs.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        }
        out
    }

    /// An `ExportLogsServiceRequest` of the groups (OTLP's: resource_logs 1; ResourceLogs'
    /// resource 1 and scope_logs 2; Resource's attributes 1; ScopeLogs' scope 1 and log_records
    /// 2; InstrumentationScope's name 1 and version 2).
    fn proto_request(&self, groups: &[Vec<&LogRecord>]) -> Vec<u8> {
        let mut b = Vec::new();
        for g in groups {
            pb::message(&mut b, 1, |b| {
                pb::message(b, 1, |b| {
                    for (k, v) in self.resource_attrs(g) {
                        proto_kv(b, 1, k, v);
                    }
                });
                pb::message(b, 2, |b| {
                    pb::message(b, 1, |b| {
                        pb::string(b, 1, SCOPE.as_bytes());
                        pb::string(b, 2, VERSION.as_bytes());
                    });
                    for r in g {
                        pb::bytes(b, 2, &r.data);
                    }
                });
            });
        }
        b
    }

    /// The JSON of the groups, as OTLP/HTTP's JSON encoding has it: field names in
    /// lowerCamelCase, 64-bit integers as strings, IDs in hex.
    fn json_request(&self, groups: &[Vec<&LogRecord>]) -> String {
        let mut b = String::from(r#"{"resourceLogs":["#);
        for (i, g) in groups.iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            b.push_str(r#"{"resource":{"attributes":["#);
            for (n, (k, v)) in self.resource_attrs(g).into_iter().enumerate() {
                if n > 0 {
                    b.push(',');
                }
                json_kv(&mut b, k, v);
            }
            b.push_str(r#"]},"scopeLogs":[{"scope":{"name":"#);
            append_string(&mut b, SCOPE);
            b.push_str(r#","version":"#);
            append_string(&mut b, VERSION);
            b.push_str(r#"},"logRecords":["#);
            for (n, r) in g.iter().enumerate() {
                if n > 0 {
                    b.push(',');
                }
                b.push_str(&String::from_utf8_lossy(&r.data));
            }
            b.push_str("]}]}");
        }
        b.push_str("]}");
        b
    }
}

/// `recs` by resource, the resources in the order they first come, each one's records in order.
fn group(recs: &[LogRecord]) -> Vec<Vec<&LogRecord>> {
    let mut out: Vec<Vec<&LogRecord>> = Vec::new();
    let mut at: HashMap<&str, usize> = HashMap::new();
    for r in recs {
        let k = *at.entry(r.resource.as_str()).or_insert_with(|| {
            out.push(Vec::new());
            out.len().saturating_sub(1)
        });
        if let Some(g) = out.get_mut(k) {
            g.push(r);
        }
    }
    out
}

/// What a log record holds.
struct Rec<'a> {
    ts: Option<Time>,
    sev_num: i64,
    sev_text: &'a str,
    body: &'a Value,
    attrs: &'a [(&'a str, String)],
    trace: Option<&'a [u8]>,
    span: Option<&'a [u8]>,
    observed: u64,
}

/// A `LogRecord` (time_unix_nano 1 (fixed64), severity_number 2, severity_text 3, body 5,
/// attributes 6, trace_id 9, span_id 10, observed_time_unix_nano 11 (fixed64)).
fn proto_record(r: &Rec<'_>) -> Vec<u8> {
    let mut b = Vec::new();
    if let Some(t) = r.ts {
        pb::fixed64(&mut b, 1, unix_nanos(t));
    }
    pb::int(&mut b, 2, r.sev_num);
    pb::string(&mut b, 3, r.sev_text.as_bytes());
    pb::message(&mut b, 5, |b| proto_any(b, r.body));
    for (k, v) in r.attrs {
        proto_kv(&mut b, 6, k, v);
    }
    if let Some(t) = r.trace {
        pb::bytes(&mut b, 9, t);
    }
    if let Some(s) = r.span {
        pb::bytes(&mut b, 10, s);
    }
    pb::fixed64(&mut b, 11, r.observed);
    b
}

/// A `KeyValue` of a string (key 1, value 2).
fn proto_kv(b: &mut Vec<u8>, field: u32, key: &str, v: &str) {
    pb::message(b, field, |b| {
        pb::string(b, 1, key.as_bytes());
        pb::message(b, 2, |b| pb::bytes(b, 1, v.as_bytes()));
    });
}

/// `v` as an `AnyValue`'s member (string 1, bool 2, int 3, double 4, array 5, kvlist 6, bytes
/// 7; `ArrayValue`'s and `KeyValueList`'s values 1).
fn proto_any(b: &mut Vec<u8>, v: &Value) {
    match v {
        Value::Null => {}
        Value::String(s) => pb::bytes(b, 1, s.as_bytes()),
        Value::Bool(x) => {
            pb::tag(b, 2, pb::VARINT);
            b.push(u8::from(*x));
        }
        Value::Int(i) => {
            pb::tag(b, 3, pb::VARINT);
            pb::varint(b, u64::from_ne_bytes(i.to_ne_bytes()));
        }
        Value::Uint(u) if i64::try_from(*u).is_ok() => {
            pb::tag(b, 3, pb::VARINT);
            pb::varint(b, *u);
        }
        Value::Float(f) => {
            // A double member, 0 included.
            pb::tag(b, 4, pb::FIXED64);
            b.extend_from_slice(&f.to_bits().to_le_bytes());
        }
        Value::Bytes(x) => pb::bytes(b, 7, x),
        Value::Array(elems) => pb::message(b, 5, |b| {
            for e in elems {
                pb::message(b, 1, |b| proto_any(b, e));
            }
        }),
        Value::Map(fields) => pb::message(b, 6, |b| {
            for f in fields {
                pb::message(b, 1, |b| {
                    pb::string(b, 1, f.name.as_bytes());
                    pb::message(b, 2, |b| proto_any(b, &f.value));
                });
            }
        }),
        // A uint past int64, decimals, times, dates and JSON as text.
        _ => pb::bytes(b, 1, &text_of(v)),
    }
}

/// A `LogRecord` in OTLP's JSON.
fn json_record(r: &Rec<'_>) -> Result<String, String> {
    let mut b = String::from(r#"{"observedTimeUnixNano":""#);
    b.push_str(&r.observed.to_string());
    b.push('"');
    if let Some(t) = r.ts {
        b.push_str(r#","timeUnixNano":""#);
        b.push_str(&unix_nanos(t).to_string());
        b.push('"');
    }
    if r.sev_num != 0 {
        b.push_str(r#","severityNumber":"#);
        b.push_str(&r.sev_num.to_string());
    }
    if !r.sev_text.is_empty() {
        b.push_str(r#","severityText":"#);
        append_string(&mut b, r.sev_text);
    }
    b.push_str(r#","body":"#);
    json_any(&mut b, r.body)?;
    b.push_str(r#","attributes":["#);
    for (i, (k, v)) in r.attrs.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        json_kv(&mut b, k, v);
    }
    b.push(']');
    if let Some(t) = r.trace {
        b.push_str(r#","traceId":""#);
        b.push_str(&hex(t));
        b.push('"');
    }
    if let Some(s) = r.span {
        b.push_str(r#","spanId":""#);
        b.push_str(&hex(s));
        b.push('"');
    }
    b.push('}');
    Ok(b)
}

/// A `KeyValue` of a string in JSON.
fn json_kv(b: &mut String, key: &str, v: &str) {
    b.push_str(r#"{"key":"#);
    append_string(b, key);
    b.push_str(r#","value":{"stringValue":"#);
    append_string(b, v);
    b.push_str("}}");
}

/// `v` as an `AnyValue` in JSON.
fn json_any(b: &mut String, v: &Value) -> Result<(), String> {
    match v {
        Value::Null => {
            b.push_str("{}");
            return Ok(());
        }
        Value::String(s) => {
            b.push_str(r#"{"stringValue":"#);
            append_string(b, s);
        }
        Value::Bool(x) => {
            b.push_str(r#"{"boolValue":"#);
            b.push_str(if *x { "true" } else { "false" });
        }
        Value::Int(i) => {
            b.push_str(r#"{"intValue":""#);
            b.push_str(&i.to_string());
            b.push('"');
        }
        Value::Uint(u) => {
            b.push_str(if i64::try_from(*u).is_ok() {
                r#"{"intValue":""#
            } else {
                r#"{"stringValue":""#
            });
            b.push_str(&u.to_string());
            b.push('"');
        }
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(format!(
                    "{} is not a JSON number",
                    String::from_utf8_lossy(&text_of(v))
                ));
            }
            b.push_str(r#"{"doubleValue":"#);
            b.push_str(&String::from_utf8_lossy(&text_of(v)));
        }
        Value::Bytes(x) => {
            // Base64, as OTLP's JSON has bytes.
            let mut e = String::new();
            STANDARD.encode_to(x, &mut e);
            b.push_str(r#"{"bytesValue":"#);
            append_string(b, &e);
        }
        Value::Array(elems) => {
            b.push_str(r#"{"arrayValue":{"values":["#);
            for (i, e) in elems.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                json_any(b, e)?;
            }
            b.push_str("]}");
        }
        Value::Map(fields) => {
            b.push_str(r#"{"kvlistValue":{"values":["#);
            for (i, f) in fields.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                b.push_str(r#"{"key":"#);
                append_string(b, &f.name);
                b.push_str(r#","value":"#);
                json_any(b, &f.value)?;
                b.push('}');
            }
            b.push_str("]}");
        }
        _ => {
            b.push_str(r#"{"stringValue":"#);
            append_string(b, &String::from_utf8_lossy(&text_of(v)));
        }
    }
    b.push('}');
    Ok(())
}

/// The partial success of an `ExportLogsServiceResponse`: the log records rejected and why
/// (fit's `partialSuccess`); 0 when the answer has none or does not read.
#[must_use]
pub fn partial_success(content_type: &str, body: &[u8]) -> (i64, String) {
    if body.is_empty() {
        return (0, String::new());
    }
    if content_type.starts_with("application/json") {
        let Some(v) = std::str::from_utf8(body)
            .ok()
            .and_then(|s| akit_sync::parse_plain(s).ok())
        else {
            return (0, String::new());
        };
        let Some(ps) = v.get("partialSuccess") else {
            return (0, String::new());
        };
        let n = match ps.get("rejectedLogRecords") {
            Some(Value::Int(n)) => *n,
            Some(Value::Uint(n)) => i64::try_from(*n).unwrap_or(i64::MAX),
            Some(Value::String(s) | Value::Decimal(s)) => s.parse().unwrap_or(0),
            _ => 0,
        };
        let msg = ps
            .get("errorMessage")
            .map_or(String::new(), |m| m.text().to_owned());
        return (n, msg);
    }
    let Some(top) = pb::fields(body) else {
        return (0, String::new());
    };
    let (mut n, mut msg) = (0i64, String::new());
    for f in top {
        if f.num != 1 || f.wire != pb::BYTES {
            continue;
        }
        let Some(inner) = pb::fields(f.bytes) else {
            return (0, String::new());
        };
        for g in inner {
            if g.num == 1 && g.wire == pb::VARINT {
                n = i64::from_ne_bytes(g.value.to_ne_bytes());
            } else if g.num == 2 && g.wire == pb::BYTES {
                msg = String::from_utf8_lossy(g.bytes).into_owned();
            }
        }
    }
    (n, msg)
}

impl Sink for OtlpLogsSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Exports the batch in order, a request of up to `max_request_bytes` at a time. It returns
    /// once every record is exported, or at the first one that is not, those before it exported.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut recs: Vec<LogRecord> = Vec::with_capacity(batch.len());
        let mut bad = None;
        for (i, r) in batch.iter().enumerate() {
            match self.build(r, unix_nanos(Time::now())) {
                Ok(lr) => recs.push(lr),
                Err(e) => {
                    bad = Some(WriteError::at(i, e).permanent());
                    break;
                }
            }
        }
        let mut i = 0;
        while i < recs.len() {
            let (mut j, mut size) = (i, 0usize);
            while let Some(r) = recs.get(j) {
                if j > i && size.saturating_add(r.data.len()) > self.max_request {
                    break;
                }
                size = size.saturating_add(r.data.len());
                j = j.saturating_add(1);
            }
            let run = recs.get(i..j).unwrap_or_default();
            if let Err((at, e, permanent)) = self.export_run(ctx, run) {
                let w = WriteError::at(i.saturating_add(at), e.to_string());
                return Err(if permanent { w.permanent() } else { w });
            }
            i = j;
        }
        bad.map_or(Ok(()), Err)
    }
}
