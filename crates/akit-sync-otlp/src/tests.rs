//! fit's `sync/otlp` tests (`sink_test.go`), ported: the sink against a stand-in OTLP/HTTP
//! receiver on a port of 127.0.0.1 ([`stand`]) that decodes both encodings, gzipped or not; a
//! pipeline through the registry; and fit's interop tests against the OpenTelemetry Collector,
//! ignored unless `AKIT_SYNC_OTLP_URL` names one ([`interop`]).
//!
//! Every wait has a deadline: the client's `timeout`, the stand-in's idle limit; none waits
//! after a time to see what happened.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::type_complexity,
    clippy::cast_possible_truncation
)]

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use akio_deflate::Format;
use akit_config::sync::{OtlpLogsSink as Params, SinkModule};
use akit_sync::{
    Ctx, Date, Field, Op, Options, Record, Registry, Sink as _, Time, Value, parse_plain,
    run_pipeline, text_of,
};
use akit_sync_loki::pb;

use super::{OtlpLogsSink, VERSION, partial_success};
use stand::{Reply, Stand, closed_url};

mod interop;
pub(crate) mod stand;

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "OTLP_TOKEN" => Some("t0k".into()),
        other => std::env::var(other).ok(),
    }
}

pub(crate) fn conf(params: &str) -> Result<Params, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "otlp_logs", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::OtlpLogs(c) => Ok((**c).clone()),
        other => panic!("{other:?}"),
    }
}

/// Loads a sink of `params`, its backoff shortened (fit's tests set fibrest's to 1-2ms).
pub(crate) fn load(params: &str) -> Result<OtlpLogsSink, String> {
    let c = conf(params)?;
    Ok(OtlpLogsSink::with_env(&c, &Registry::standard(), &env)?.with_backoff(ms(1), ms(2)))
}

/// The modules of the tests' pipelines: the sink `otlp_logs`, its backoff shortened.
fn registry() -> Registry {
    Registry::standard().sink_of("otlp_logs", |s, reg| match s {
        SinkModule::OtlpLogs(c) => Ok(Arc::new(
            OtlpLogsSink::with_env(c, reg, &env)?.with_backoff(ms(1), ms(2)),
        ) as Arc<dyn akit_sync::Sink>),
        other => Err(format!("{:?}", other.name())),
    })
}

/// A log record a stand-in receiver took, as text the tests compare (fit's `exported`).
#[derive(Debug, Clone, Default)]
pub(crate) struct Exported {
    pub(crate) resource: String,
    pub(crate) time: i64,
    pub(crate) sev_num: i64,
    pub(crate) sev_text: String,
    pub(crate) body: String,
    pub(crate) attrs: String,
    pub(crate) trace: String,
    pub(crate) span: String,
    pub(crate) observed: bool,
}

#[derive(Default)]
struct RecvState {
    recs: Vec<Exported>,
    reqs: usize,
    headers: Vec<(String, String)>,
    reject: Option<Box<dyn Fn(&[Exported]) -> u16 + Send>>,
    answer: Option<(String, Vec<u8>)>,
}

/// An OTLP/HTTP logs receiver that decodes what it is sent (fit's `fakeReceiver`).
struct FakeReceiver {
    stand: Stand,
    st: Arc<Mutex<RecvState>>,
}

impl FakeReceiver {
    fn new() -> FakeReceiver {
        let st = Arc::new(Mutex::new(RecvState::default()));
        let s = Arc::clone(&st);
        let stand = Stand::new(Arc::new(move |_, r| {
            if !r.target.ends_with("/v1/logs") {
                return Reply::status(404, "");
            }
            let body = if r.header("Content-Encoding") == "gzip" {
                match akio_deflate::decompress(Format::Gzip, &r.body, 64 << 20) {
                    Ok(b) => b,
                    Err(_) => return Reply::status(400, "not gzip"),
                }
            } else {
                r.body.clone()
            };
            let recs = if r.header("Content-Type") == "application/json" {
                decode_json(&body)
            } else {
                decode_proto(&body)
            };
            let recs = match recs {
                Ok(x) => x,
                Err(e) => return Reply::status(500, &e),
            };
            let mut g = lock(&s);
            g.reqs += 1;
            g.headers.clone_from(&r.headers);
            if let Some(f) = &g.reject {
                let st = f(&recs);
                if st != 0 {
                    return Reply::status(st, "refused");
                }
            }
            g.recs.extend(recs);
            match &g.answer {
                Some((t, b)) => {
                    Reply::Answer(200, vec![("Content-Type".into(), t.clone())], b.clone())
                }
                None => Reply::status(200, ""),
            }
        }));
        FakeReceiver { stand, st }
    }

    fn got(&self) -> Vec<Exported> {
        lock(&self.st).recs.clone()
    }

    fn header(&self, name: &str) -> String {
        lock(&self.st)
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map_or(String::new(), |(_, v)| v.clone())
    }

    fn sink(&self, extra: &str) -> OtlpLogsSink {
        load(&format!(r#"{{"urls": [{:?}]{extra}}}"#, self.stand.url())).unwrap()
    }

    fn reject(&self, f: impl Fn(&[Exported]) -> u16 + Send + 'static) {
        lock(&self.st).reject = Some(Box::new(f));
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// An `AnyValue`'s bytes as text: s:..., b:..., i:..., d:..., a[...], m{k=v,...}, x:hex.
fn any_text(b: &[u8]) -> String {
    let fs = pb::fields(b).unwrap_or_default();
    let Some(f) = fs.first() else {
        return "null".into();
    };
    match f.num {
        1 => format!("s:{}", String::from_utf8_lossy(f.bytes)),
        2 => format!("b:{}", f.value != 0),
        3 => format!("i:{}", i64::from_ne_bytes(f.value.to_ne_bytes())),
        4 => format!(
            "d:{}",
            String::from_utf8_lossy(&text_of(&Value::Float(f64::from_bits(f.value))))
        ),
        5 => {
            let parts: Vec<String> = pb::fields(f.bytes)
                .unwrap_or_default()
                .iter()
                .map(|v| any_text(v.bytes))
                .collect();
            format!("a[{}]", parts.join(","))
        }
        6 => format!("m{{{}}}", kv_text(f.bytes, 1)),
        7 => format!("x:{}", hex(f.bytes)),
        _ => "?".into(),
    }
}

/// The `KeyValue`s of field `num` of `b` as k=v, in order.
fn kv_text(b: &[u8], num: u64) -> String {
    let mut parts = Vec::new();
    for f in pb::fields(b).unwrap_or_default() {
        if f.num != num {
            continue;
        }
        let (mut k, mut v) = (String::new(), String::new());
        for x in pb::fields(f.bytes).unwrap_or_default() {
            if x.num == 1 {
                k = String::from_utf8_lossy(x.bytes).into_owned();
            } else {
                v = any_text(x.bytes);
            }
        }
        parts.push(format!("{k}={v}"));
    }
    parts.join(",")
}

fn decode_proto(b: &[u8]) -> Result<Vec<Exported>, String> {
    let mut out = Vec::new();
    for rl in pb::fields(b).ok_or("malformed")? {
        let mut resource = String::new();
        for p in pb::fields(rl.bytes).ok_or("malformed resource logs")? {
            match p.num {
                1 => resource = kv_text(p.bytes, 1),
                2 => {
                    for x in pb::fields(p.bytes).ok_or("malformed scope logs")? {
                        if x.num != 2 {
                            continue;
                        }
                        let mut e = Exported {
                            resource: resource.clone(),
                            ..Exported::default()
                        };
                        for y in pb::fields(x.bytes).ok_or("malformed record")? {
                            match y.num {
                                1 => e.time = i64::from_ne_bytes(y.value.to_ne_bytes()),
                                2 => e.sev_num = i64::from_ne_bytes(y.value.to_ne_bytes()),
                                3 => e.sev_text = String::from_utf8_lossy(y.bytes).into_owned(),
                                5 => e.body = any_text(y.bytes),
                                9 => e.trace = hex(y.bytes),
                                10 => e.span = hex(y.bytes),
                                11 => e.observed = y.value > 0,
                                _ => {}
                            }
                        }
                        e.attrs = kv_text(x.bytes, 6);
                        out.push(e);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

/// A JSON `AnyValue` as text, as [`any_text`] writes a protobuf one.
fn json_any_text(v: &Value) -> String {
    let t = |x: &Value| String::from_utf8_lossy(&text_of(x)).into_owned();
    if let Some(s) = v.get("stringValue") {
        format!("s:{}", t(s))
    } else if let Some(b) = v.get("boolValue") {
        format!("b:{}", t(b))
    } else if let Some(i) = v.get("intValue") {
        format!("i:{}", t(i))
    } else if let Some(d) = v.get("doubleValue") {
        format!("d:{}", t(d))
    } else if let Some(x) = v.get("bytesValue") {
        format!("x:{}", t(x))
    } else if let Some(a) = v.get("arrayValue") {
        let parts: Vec<String> = a
            .get("values")
            .map(Value::elems)
            .unwrap_or_default()
            .iter()
            .map(json_any_text)
            .collect();
        format!("a[{}]", parts.join(","))
    } else if let Some(m) = v.get("kvlistValue") {
        format!(
            "m{{{}}}",
            json_kvs(m.get("values").map(Value::elems).unwrap_or_default())
        )
    } else {
        "null".into()
    }
}

fn json_kvs(kvs: &[Value]) -> String {
    kvs.iter()
        .map(|kv| {
            format!(
                "{}={}",
                kv.get("key").map_or("", Value::text),
                kv.get("value").map_or("null".into(), json_any_text)
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn decode_json(b: &[u8]) -> Result<Vec<Exported>, String> {
    let v = parse_plain(std::str::from_utf8(b).map_err(|e| e.to_string())?)?;
    let mut out = Vec::new();
    for rl in v.get("resourceLogs").map(Value::elems).unwrap_or_default() {
        let resource = json_kvs(
            rl.get("resource")
                .and_then(|r| r.get("attributes"))
                .map(Value::elems)
                .unwrap_or_default(),
        );
        for sl in rl.get("scopeLogs").map(Value::elems).unwrap_or_default() {
            for r in sl.get("logRecords").map(Value::elems).unwrap_or_default() {
                let s = |k: &str| r.get(k).map_or(String::new(), |x| x.text().to_owned());
                out.push(Exported {
                    resource: resource.clone(),
                    time: s("timeUnixNano").parse().unwrap_or(0),
                    sev_num: r.get("severityNumber").map_or(0, Value::as_int),
                    sev_text: s("severityText"),
                    body: r.get("body").map_or("null".into(), json_any_text),
                    attrs: json_kvs(r.get("attributes").map(Value::elems).unwrap_or_default()),
                    trace: s("traceId"),
                    span: s("spanId"),
                    observed: !s("observedTimeUnixNano").is_empty(),
                });
            }
        }
    }
    Ok(out)
}

fn log_rec(n: i64, level: &str) -> Arc<Record> {
    Arc::new(rec! {
        source: "file".into(),
        namespace: "/app.log".into(),
        op: Some(Op::Message),
        commit_time: Some(Time::utc(1_700_000_000 + n, 0)),
        position: Some(format!(r#"{{"n":{n}}}"#)),
        after: Value::map(vec![
            Field::new("line", Value::String(format!("line {n}"))),
            Field::new("level", Value::String(level.into())),
            Field::new("host", Value::String(format!("h{}", n % 2))),
        ]),
    })
}

/// fit's TestExportEncodings: both encodings, gzipped and not, under two resources.
#[test]
fn export_encodings() {
    for enc in ["protobuf", "json"] {
        for comp in ["gzip", "none"] {
            let f = FakeReceiver::new();
            let s = f.sink(&format!(
                r#", "encoding": "{enc}", "compression": "{comp}", "service_name": "shop", "resource": {{"host.name": "{{host}}", "empty": "{{nothing}}"}}, "severity_field": "level""#
            ));
            let batch = [log_rec(1, "INFO"), log_rec(2, "Warning"), log_rec(3, "odd")];
            s.write(&Ctx::new(), &batch).unwrap();
            let got = f.got();
            assert_eq!(got.len(), 3, "{got:?}");
            let mut lines: Vec<String> = got
                .iter()
                .map(|e| {
                    assert!(e.observed, "no observed time: {e:?}");
                    format!(
                        "{}|{}|{}|{}|{}|{}",
                        e.resource,
                        e.time - 1_700_000_000_000_000_000,
                        e.sev_num,
                        e.sev_text,
                        e.body,
                        e.attrs
                    )
                })
                .collect();
            lines.sort();
            let r = |h: &str| {
                format!("service.name=s:shop,service.version=s:{VERSION},host.name=s:{h}")
            };
            let want = [
                format!(
                    "{}|2000000000|13|Warning|s:line 2|akit.namespace=s:/app.log,akit.op=s:message",
                    r("h0")
                ),
                format!(
                    "{}|1000000000|9|INFO|s:line 1|akit.namespace=s:/app.log,akit.op=s:message",
                    r("h1")
                ),
                format!(
                    "{}|3000000000|0|odd|s:line 3|akit.namespace=s:/app.log,akit.op=s:message",
                    r("h1")
                ),
            ];
            assert_eq!(lines, want, "{enc} {comp}");
            assert_eq!(f.header("Content-Encoding") == "gzip", comp == "gzip");
            s.test(&Ctx::new()).unwrap();
            assert_eq!(lock(&f.st).reqs, 2);
        }
    }
}

/// fit's TestBodyRow: rows as typed maps, with trace and span IDs, the time from a field,
/// severities as numbers.
#[test]
fn body_row() {
    for enc in ["protobuf", "json"] {
        let f = FakeReceiver::new();
        let s = f.sink(&format!(
            r#", "encoding": "{enc}", "body": "row", "timestamp_field": "at", "severity_field": "sev", "trace_id_field": "trace", "span_id_field": "span", "attributes": {{"k": "{{$key}}"}}"#
        ));
        let row = Value::map(vec![
            Field::new("at", Value::Int(1_700_000_000_000)),
            Field::new("sev", Value::Int(17)),
            Field::new(
                "trace",
                Value::String("0102030405060708090a0b0c0d0e0f10".into()),
            ),
            Field::new("span", Value::String("0102030405060708".into())),
            Field::new("s", Value::String(String::new())),
            Field::new("b", Value::Bool(false)),
            Field::new("u", Value::Uint(u64::MAX)),
            Field::new("u2", Value::Uint(5)),
            Field::new("f", Value::Float(0.0)),
            Field::new("x", Value::Bytes(vec![1, 2])),
            Field::new("d", Value::Decimal("1.50".into())),
            Field::new(
                "a",
                Value::Array(vec![Value::Int(-1), Value::Null, Value::Bool(true)]),
            ),
            Field::new("m", Value::map(vec![Field::new("in", Value::Float(2.5))])),
            Field::new("dt", Value::Date(Date::new(2026, 11, 30))),
        ]);
        let r = Arc::new(rec! {
            namespace: "t".into(),
            op: Some(Op::Insert),
            key: Value::Int(9),
            after: row,
        });
        s.write(&Ctx::new(), &[r]).unwrap();
        let got = f.got();
        assert_eq!(got.len(), 1, "{got:?}");
        let e = &got[0];
        let x = if enc == "json" { "x:AQI=" } else { "x:0102" };
        let want = format!(
            "m{{at=i:1700000000000,sev=i:17,trace=s:0102030405060708090a0b0c0d0e0f10,span=s:0102030405060708,s=s:,b=b:false,u=s:18446744073709551615,u2=i:5,f=d:0,x={x},d=s:1.50,a=a[i:-1,null,b:true],m=m{{in=d:2.5}},dt=s:2026-11-30}}"
        );
        assert_eq!(e.body, want, "{enc}");
        assert_eq!(e.time, 1_700_000_000_000_000_000);
        assert_eq!((e.sev_num, e.sev_text.as_str()), (17, ""));
        assert_eq!(e.attrs, "k=s:9");
        assert_eq!(e.trace, "0102030405060708090a0b0c0d0e0f10");
        assert_eq!(e.span, "0102030405060708");
    }
}

/// fit's TestSplitRefused: the record the receiver refuses is found, the records before it
/// exported; partial successes are warnings.
#[test]
fn split_refused() {
    let f = FakeReceiver::new();
    f.reject(|rs| {
        if rs.iter().any(|r| r.body == "s:line 6") {
            400
        } else {
            0
        }
    });
    let warned = Arc::new(Mutex::new(Vec::<String>::new()));
    let w = Arc::clone(&warned);
    let s = f
        .sink(r#", "max_request_bytes": 400, "codec": {"module": "line"}"#)
        .with_warn(Arc::new(move |m: &str| lock(&w).push(m.to_owned())));
    let batch: Vec<Arc<Record>> = (1..=10).map(|i| log_rec(i, "info")).collect();
    let e = s.write(&Ctx::new(), &batch).unwrap_err();
    assert_eq!(e.index, Some(5), "{e:?}");
    assert!(e.permanent);
    assert_eq!(f.got().len(), 5);
    // The bad record first; a request refused only whole.
    lock(&f.st).recs.clear();
    let e = s.write(&Ctx::new(), &batch[5..7]).unwrap_err();
    assert_eq!(e.index, Some(0));
    assert!(f.got().is_empty());
    f.reject(|rs| if rs.len() > 2 { 413 } else { 0 });
    s.write(&Ctx::new(), &batch[..4]).unwrap();
    assert_eq!(f.got().len(), 4);
    f.reject(|_| 401);
    let e = s.write(&Ctx::new(), &batch[..1]).unwrap_err();
    assert!(!e.permanent && e.error.contains("401"), "{e:?}");
    lock(&f.st).reject = None;

    let mut ps = Vec::new();
    pb::message(&mut ps, 1, |b| {
        pb::int(b, 1, 2);
        pb::string(b, 2, b"too old");
    });
    lock(&f.st).answer = Some(("application/x-protobuf".into(), ps));
    s.write(&Ctx::new(), &batch[..3]).unwrap();
    {
        let w = lock(&warned);
        assert_eq!(w.len(), 1);
        assert!(
            w[0].contains("rejected 2 of 3 log records: too old"),
            "{w:?}"
        );
    }
    lock(&f.st).answer = Some((
        "application/json".into(),
        br#"{"partialSuccess":{"rejectedLogRecords":"1","errorMessage":"bad"}}"#.to_vec(),
    ));
    s.write(&Ctx::new(), &batch[..3]).unwrap();
    {
        let w = lock(&warned);
        assert_eq!(w.len(), 2);
        assert!(w[1].contains("rejected 1 of 3"), "{w:?}");
    }
    let mut other = Vec::new();
    pb::string(&mut other, 2, b"other");
    for (t, b) in [
        ("application/json", b"{".to_vec()),
        ("application/x-protobuf", vec![0x80]),
        ("application/x-protobuf", vec![0x0a, 1, 0x80]),
        ("application/x-protobuf", other),
    ] {
        assert_eq!(partial_success(t, &b).0, 0, "{t} {b:?}");
    }
    assert_eq!(
        partial_success("application/x-protobuf", &[]),
        (0, String::new())
    );
    assert_eq!(
        partial_success(
            "application/json",
            br#"{"partialSuccess":{"rejectedLogRecords":3}}"#
        )
        .0,
        3
    );
}

/// fit's TestRecordErrors: IDs that are not hex of their length, a line the codec cannot make,
/// a row's NaN (JSON only), a record past the request's bound.
#[test]
fn record_errors() {
    let f = FakeReceiver::new();
    let s = f.sink(r#", "trace_id_field": "trace", "span_id_field": "span""#);
    let bad = Arc::new(rec! {
        op: Some(Op::Insert),
        after: Value::map(vec![Field::new("trace", Value::String("zz".into()))]),
    });
    let e = s.write(&Ctx::new(), &[bad]).unwrap_err();
    assert!(e.error.contains("32 hex digits") && e.permanent, "{e:?}");
    let bad = Arc::new(rec! {
        op: Some(Op::Insert),
        after: Value::map(vec![Field::new("span", Value::String("01".into()))]),
    });
    let e = s.write(&Ctx::new(), &[bad]).unwrap_err();
    assert!(e.error.contains("16 hex digits"), "{e:?}");
    let nan = Value::map(vec![Field::new("f", Value::Float(f64::NAN))]);
    let sj = f.sink(r#", "codec": {"module": "json"}"#);
    let e = sj
        .write(
            &Ctx::new(),
            &[Arc::new(rec! { op: Some(Op::Insert), after: nan })],
        )
        .unwrap_err();
    assert!(e.permanent, "{e:?}");
    for enc in ["json", "protobuf"] {
        let sr = f.sink(&format!(r#", "body": "row", "encoding": "{enc}""#));
        let deep = Value::map(vec![Field::new(
            "a",
            Value::Array(vec![Value::map(vec![Field::new(
                "f",
                Value::Float(f64::NAN),
            )])]),
        )]);
        let res = sr.write(
            &Ctx::new(),
            &[Arc::new(rec! { op: Some(Op::Insert), after: deep })],
        );
        if enc == "json" {
            assert!(res.unwrap_err().permanent);
        } else {
            res.unwrap();
        }
    }
    let small = f.sink(r#", "max_request_bytes": 10"#);
    let e = small.write(&Ctx::new(), &[log_rec(1, "x")]).unwrap_err();
    assert!(e.error.contains("max_request_bytes"), "{e:?}");
    // A record before a bad one is exported.
    let e = s
        .write(
            &Ctx::new(),
            &[
                log_rec(1, "x"),
                Arc::new(rec! {
                    after: Value::map(vec![Field::new("trace", Value::String("zz".into()))]),
                }),
            ],
        )
        .unwrap_err();
    assert_eq!(e.index, Some(1));
    let down = load(&format!(r#"{{"urls": [{:?}]}}"#, closed_url())).unwrap();
    assert!(down.test(&Ctx::new()).is_err());
}

/// fit's TestPathsAndHeaders: a URL ending in /v1/logs is used as it is, and a headers file's
/// headers are sent, beside a bearer token.
#[test]
fn paths_and_headers() {
    let f = FakeReceiver::new();
    let dir = std::env::temp_dir().join(format!("akit-otlp-headers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hf = dir.join("headers");
    std::fs::write(&hf, "# a key\nX-Api-Key: k1\n").unwrap();
    let s = load(&format!(
        r#"{{"urls": ["{}/v1/logs/"], "headers_file": {hf:?}, "bearer_token_env": "OTLP_TOKEN"}}"#,
        f.stand.url()
    ))
    .unwrap();
    s.write(&Ctx::new(), &[log_rec(1, "x")]).unwrap();
    assert_eq!(f.header("X-Api-Key"), "k1");
    assert_eq!(f.header("Authorization"), "Bearer t0k");
    assert_eq!(f.got().len(), 1);
    assert_eq!(f.stand.requests()[0].target, "/v1/logs");
    assert_eq!(f.stand.requests()[0].method, "POST");
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's TestProvisionErrors, the part the sink checks when it loads: the headers file, the
/// codec.
#[test]
fn load_errors() {
    let dir = std::env::temp_dir().join(format!("akit-otlp-load-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bad = dir.join("bad");
    std::fs::write(&bad, "no colon\n").unwrap();
    let own = dir.join("own");
    std::fs::write(&own, "Authorization: x\n").unwrap();
    for (p, want) in [
        (
            format!(r#"{{"urls": ["http://x"], "headers_file": {bad:?}}}"#),
            "not a header field",
        ),
        (
            format!(r#"{{"urls": ["http://x"], "headers_file": {own:?}}}"#),
            "the connector's to set",
        ),
        (
            format!(
                r#"{{"urls": ["http://x"], "headers_file": {:?}}}"#,
                dir.join("none")
            ),
            "No such file",
        ),
        (
            r#"{"urls": ["http://x"], "codec": {"module": "nothing"}}"#.into(),
            "nothing",
        ),
    ] {
        let e = load(&p).unwrap_err();
        assert!(e.contains(want), "{p}: {e}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pipeline through the registry: the generate source's records exported to the stand-in,
/// a request refused with 503 once sent again by the connection, the run finished.
#[test]
fn pipeline() {
    let f = FakeReceiver::new();
    let fails = Arc::new(Mutex::new(1));
    let n = Arc::clone(&fails);
    f.reject(move |_| {
        let mut g = lock(&n);
        if *g > 0 {
            *g -= 1;
            503
        } else {
            0
        }
    });
    let dir = std::env::temp_dir().join(format!("akit-sync-otlp-{}", std::process::id()));
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"retry": {{"max_attempts": 10, "backoff": "1ms", "max_backoff": "1ms"}},
		"source": {{"module": "generate", "params": {{"records": 25}}}},
		"sinks": [{{"name": "o", "sink": {{"module": "otlp_logs", "params": {{"urls": [{:?}], "service_name": "gen"}}}},
			"batch": {{"max_records": 7, "max_wait": "1h"}}}}]}}]}}}}"#,
        dir.join("state"),
        f.stand.url()
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let opts = Options {
        registry: registry(),
        ..Options::default()
    };
    let st = run_pipeline(c.sync.as_ref().unwrap(), "p", opts, &Ctx::new()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(st.state, "finished", "{st:?}");
    let got = f.got();
    assert_eq!(got.len(), 25);
    assert!(
        got.iter()
            .all(|e| e.resource.starts_with("service.name=s:gen,"))
    );
    assert!(
        got[0]
            .attrs
            .contains("akit.namespace=s:generate.records,akit.op=s:"),
        "{:?}",
        got[0]
    );
}

/// An export waiting for the receiver gives up once the pipeline stops.
#[test]
fn stops_with_the_pipeline() {
    let hang = Stand::new(Arc::new(|_, _| Reply::Hang));
    let s = load(&format!(
        r#"{{"urls": [{:?}], "timeout": "60s"}}"#,
        hang.url()
    ))
    .unwrap();
    let ctx = Ctx::new();
    let c = ctx.clone();
    let t = std::thread::spawn(move || s.write(&c, &[log_rec(1, "x")]));
    let until = std::time::Instant::now() + Duration::from_secs(60);
    while hang.requests().is_empty() {
        assert!(std::time::Instant::now() < until, "no request");
        std::thread::yield_now();
    }
    ctx.cancel();
    let e = t.join().unwrap().unwrap_err();
    assert!(e.error.contains("stopping"), "{e:?}");
    hang.release();
}
