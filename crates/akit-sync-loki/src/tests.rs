//! fit's `sync/loki` tests (`sink_test.go`, `push_test.go`), ported: the sink against a stand-in
//! Loki on a port of 127.0.0.1 ([`stand`]) that decodes both encodings and keeps the entries;
//! the connection's retries, its URLs in turn and its credentials; a pipeline through the
//! registry; TLS against an akio TLS server ([`tls`]); and fit's interop tests against a real
//! Loki, ignored unless `AKIT_SYNC_LOKI_URL` names one ([`interop`]).
//!
//! Every wait has a deadline: the client's `timeout`, the stand-in's idle limit, a test's own
//! condition waits; none waits after a time to see what happened.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::type_complexity,
    clippy::cast_possible_truncation
)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use akit_config::sync::{LokiSink as Params, SinkModule};
use akit_sync::{
    Ctx, Field, Op, Options, Record, Registry, Sink as _, Time, Value, WriteError, parse_plain,
    run_pipeline,
};

use super::LokiSink;
use crate::pb;
use crate::sink::{Entry, append_json, append_proto, escape, streams};
use stand::{Reply, Stand, closed_url};

pub(crate) mod stand;
mod tls;

mod interop;

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "LOKI_TOKEN" => Some("t0k".into()),
        "LOKI_PASSWORD" => Some("pw".into()),
        "LOKI_BROKEN" => Some("a\nb".into()),
        "LOKI_UNSET" => None,
        other => std::env::var(other).ok(),
    }
}

/// The modules of the tests' pipelines: the sink `loki`, its secrets read from [`env`], its
/// backoff shortened.
pub(crate) fn registry() -> Registry {
    Registry::standard().sink_of("loki", |s, reg| match s {
        SinkModule::Loki(c) => Ok(Arc::new(
            LokiSink::with_env(c, reg, &env)?.with_backoff(ms(1), ms(2)),
        ) as Arc<dyn akit_sync::Sink>),
        other => Err(format!("{:?}", other.name())),
    })
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

pub(crate) fn conf(params: &str) -> Result<Params, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "loki", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::Loki(c) => Ok((**c).clone()),
        other => panic!("{other:?}"),
    }
}

/// Loads a sink of `params`, its backoff shortened (fit's tests set fibrest's to 1-2ms).
pub(crate) fn load(params: &str) -> Result<LokiSink, String> {
    let c = conf(params)?;
    Ok(LokiSink::with_env(&c, &Registry::standard(), &env)?.with_backoff(ms(1), ms(2)))
}

/// An entry a stand-in Loki took.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pushed {
    pub(crate) tenant: String,
    pub(crate) stream: String,
    pub(crate) line: String,
    pub(crate) ts: (i64, u32),
    pub(crate) meta: BTreeMap<String, String>,
}

/// What a stand-in Loki keeps, and its refusals.
#[derive(Default)]
pub(crate) struct LokiState {
    pub(crate) entries: Vec<Pushed>,
    pub(crate) pushes: usize,
    pub(crate) types: Vec<String>,
    pub(crate) reject: Option<Box<dyn Fn(&[Pushed]) -> u16 + Send>>,
}

/// A Loki push API that decodes what it is sent, in either encoding (fit's `fakeLoki`).
pub(crate) struct FakeLoki {
    pub(crate) stand: Stand,
    pub(crate) st: Arc<Mutex<LokiState>>,
}

impl FakeLoki {
    pub(crate) fn new() -> FakeLoki {
        let st = Arc::new(Mutex::new(LokiState::default()));
        let s = Arc::clone(&st);
        let stand = Stand::new(Arc::new(move |_, r| {
            if r.header("X-Scope-OrgID") == "nobody" {
                return Reply::status(401, "");
            }
            if r.target != "/loki/api/v1/push" || r.method != "POST" {
                return Reply::status(404, "");
            }
            let tenant = r.header("X-Scope-OrgID").to_owned();
            let ct = r.header("Content-Type").to_owned();
            let es = if ct == "application/json" {
                decode_json(&r.body, &tenant)
            } else {
                decode_proto(&r.body, &tenant)
            };
            let es = match es {
                Ok(es) => es,
                Err(e) => return Reply::status(500, &e),
            };
            let mut g = lock(&s);
            g.pushes += 1;
            g.types.push(ct);
            if let Some(f) = &g.reject {
                let st = f(&es);
                if st != 0 {
                    return Reply::status(st, "refused");
                }
            }
            g.entries.extend(es);
            Reply::status(204, "")
        }));
        FakeLoki { stand, st }
    }

    pub(crate) fn got(&self) -> Vec<Pushed> {
        lock(&self.st).entries.clone()
    }

    pub(crate) fn sink(&self, extra: &str) -> LokiSink {
        load(&format!(r#"{{"urls": [{:?}]{extra}}}"#, self.stand.url())).unwrap()
    }

    pub(crate) fn reject(&self, f: impl Fn(&[Pushed]) -> u16 + Send + 'static) {
        lock(&self.st).reject = Some(Box::new(f));
    }
}

/// Decodes a snappy-compressed `PushRequest`.
pub(crate) fn decode_proto(body: &[u8], tenant: &str) -> Result<Vec<Pushed>, String> {
    let raw = akio_snappy::decompress(body, 64 << 20).map_err(|e| format!("{e:?}"))?;
    let mut out = Vec::new();
    for f in pb::fields(&raw).ok_or("malformed")? {
        let mut labels = String::new();
        for g in pb::fields(f.bytes).ok_or("malformed stream")? {
            if g.num == 1 {
                labels = String::from_utf8_lossy(g.bytes).into_owned();
                continue;
            }
            let mut e = Pushed {
                tenant: tenant.into(),
                stream: labels.clone(),
                line: String::new(),
                ts: (0, 0),
                meta: BTreeMap::new(),
            };
            for h in pb::fields(g.bytes).ok_or("malformed entry")? {
                match h.num {
                    1 => {
                        for k in pb::fields(h.bytes).ok_or("malformed time")? {
                            if k.num == 1 {
                                e.ts.0 = i64::from_ne_bytes(k.value.to_ne_bytes());
                            } else {
                                e.ts.1 = u32::try_from(k.value).unwrap();
                            }
                        }
                    }
                    2 => e.line = String::from_utf8_lossy(h.bytes).into_owned(),
                    3 => {
                        let kv = pb::fields(h.bytes).ok_or("malformed metadata")?;
                        let get = |n: u64| {
                            kv.iter().find(|x| x.num == n).map_or(String::new(), |x| {
                                String::from_utf8_lossy(x.bytes).into_owned()
                            })
                        };
                        e.meta.insert(get(1), get(2));
                    }
                    _ => {}
                }
            }
            out.push(e);
        }
    }
    Ok(out)
}

/// Decodes Loki's JSON push.
pub(crate) fn decode_json(body: &[u8], tenant: &str) -> Result<Vec<Pushed>, String> {
    let v = parse_plain(std::str::from_utf8(body).map_err(|e| e.to_string())?)?;
    let mut out = Vec::new();
    for st in v.get("streams").ok_or("no streams")?.elems() {
        let mut labels: Vec<(String, String)> = st
            .get("stream")
            .ok_or("no stream")?
            .fields()
            .iter()
            .map(|f| (f.name.clone(), f.value.text().to_owned()))
            .collect();
        labels.sort();
        let stream = format!(
            "{{{}}}",
            labels
                .iter()
                .map(|(k, v)| format!("{k}=\"{}\"", escape(v)))
                .collect::<Vec<_>>()
                .join(", ")
        );
        for val in st.get("values").ok_or("no values")?.elems() {
            let e = val.elems();
            let ns: i64 = e[0].text().parse().map_err(|_| "a time not a string")?;
            let mut meta = BTreeMap::new();
            if let Some(m) = e.get(2) {
                for f in m.fields() {
                    meta.insert(f.name.clone(), f.value.text().to_owned());
                }
            }
            out.push(Pushed {
                tenant: tenant.into(),
                stream: stream.clone(),
                line: e[1].text().to_owned(),
                ts: (
                    ns.div_euclid(1_000_000_000),
                    u32::try_from(ns.rem_euclid(1_000_000_000)).unwrap(),
                ),
                meta,
            });
        }
    }
    Ok(out)
}

/// A log line record of the file source, at second `n` when `n > 0` (fit's `line`).
pub(crate) fn line(ns: &str, n: i64, text: &str) -> Arc<Record> {
    Arc::new(rec! {
        source: "file".into(),
        namespace: ns.into(),
        op: Some(Op::Message),
        position: Some(format!(r#"{{"n":{n}}}"#)),
        after: Value::map(vec![
            Field::new("line", Value::String(text.into())),
            Field::new(
                "level",
                Value::String(["info", "warn"][usize::try_from(n % 2).unwrap()].into()),
            ),
            Field::new("user", Value::String(format!("u{n}"))),
        ]),
        commit_time: (n > 0).then(|| Time::utc(1_700_000_000 + n, 0)),
    })
}

fn is_permanent(e: &WriteError) -> bool {
    e.permanent
}

/// fit's TestPushEncodings: both encodings, labels and metadata, a tenant, each stream's lines
/// in time order; the test pushes a stream without entries in the encoding.
#[test]
fn push_encodings() {
    for enc in ["protobuf", "json"] {
        let f = FakeLoki::new();
        let s = f.sink(&format!(
            r#", "encoding": "{enc}", "tenant": "team-a", "labels": {{"job": "app", "level": "{{level}}", "empty": "{{nothing}}"}}, "structured_metadata": {{"user": "{{user}}", "none": "{{nothing}}", "lv": "{{level}}"}}"#
        ));
        let batch = [
            line("/a.log", 2, r#"first "quoted""#),
            line("/a.log", 1, "second"),
            line("/a.log", 3, "third"),
        ];
        s.write(&Ctx::new(), &batch).unwrap();
        let got = f.got();
        assert_eq!(got.len(), 3, "{got:?}");
        let want = [
            r#"{job="app", level="info"}|first "quoted"|2|u2"#,
            r#"{job="app", level="warn"}|second|1|u1"#,
            r#"{job="app", level="warn"}|third|3|u3"#,
        ];
        for (i, e) in got.iter().enumerate() {
            let s = format!(
                "{}|{}|{}|{}",
                e.stream,
                e.line,
                e.ts.0 - 1_700_000_000,
                e.meta["user"]
            );
            assert_eq!(s, want[i], "{enc} {i}");
            assert_eq!(e.tenant, "team-a");
            assert_eq!(e.meta.len(), 2, "{:?}", e.meta);
        }
        s.test(&Ctx::new()).unwrap();
        let g = lock(&f.st);
        assert_eq!((g.entries.len(), g.pushes), (3, 2));
        assert_eq!(g.types[0], g.types[1]);
        let reqs = f.stand.requests();
        assert_eq!(reqs[1].header("X-Scope-OrgID"), "team-a");
    }
}

/// fit's TestDefaultsAndTimes: lines without times, a nanosecond apart, the default labels, the
/// codec json, a timestamp field and a tenant field, one push a tenant.
#[test]
fn defaults_and_times() {
    let f = FakeLoki::new();
    let s = f.sink("");
    let before = Time::now();
    s.write(
        &Ctx::new(),
        &[line("/b.log", 0, "x"), line("/b.log", 0, "x")],
    )
    .unwrap();
    let got = f.got();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].stream, r#"{job="akit", namespace="/b.log"}"#);
    assert!(got[1].ts > got[0].ts, "{got:?}");
    assert!(got[0].ts >= (before.secs, before.nanos), "{got:?}");
    assert_eq!(got[0].line, "x");

    let f2 = FakeLoki::new();
    let s2 = f2.sink(
        r#", "codec": {"module": "json"}, "timestamp_field": "at", "tenant_field": "team", "labels": {"ns": "{$namespace}"}"#,
    );
    let r = Arc::new(rec! {
        namespace: "n".into(),
        op: Some(Op::Insert),
        commit_time: Some(Time::utc(5, 0)),
        after: Value::map(vec![
            Field::new("at", Value::Int(1_700_000_000_123)),
            Field::new("team", Value::String("b".into())),
        ]),
    });
    let r2 = Arc::new(rec! {
        namespace: "n".into(),
        op: Some(Op::Insert),
        commit_time: Some(Time::utc(6, 0)),
        after: Value::map(vec![Field::new("at", Value::String("no".into()))]),
    });
    s2.write(&Ctx::new(), &[r, r2]).unwrap();
    let got = f2.got();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].ts, (1_700_000_000, 123_000_000));
    assert_eq!(got[0].tenant, "b");
    assert_eq!(got[0].line, r#"{"at":1700000000123,"team":"b"}"#);
    assert_eq!(got[1].ts.0, 6);
    assert_eq!(got[1].tenant, "");
    assert_eq!(lock(&f2.st).pushes, 2, "one push a tenant");
}

/// fit's TestSplitRefused: the line Loki refuses is found in the batch, the lines before it
/// pushed, it failing for good, a push bounded by `max_request_bytes`.
#[test]
fn split_refused() {
    let f = FakeLoki::new();
    f.reject(|es| {
        if es.iter().any(|e| e.line == "bad") {
            400
        } else {
            0
        }
    });
    let s = f.sink(r#", "max_request_bytes": 200"#);
    let mut batch: Vec<Arc<Record>> = (1..=12)
        .map(|i| {
            line(
                "/c.log",
                i,
                &if i == 9 {
                    "bad".into()
                } else {
                    format!("ok{i}")
                },
            )
        })
        .collect();
    let e = s.write(&Ctx::new(), &batch).unwrap_err();
    assert_eq!(e.index, Some(8), "{e:?}");
    assert!(is_permanent(&e));
    assert_eq!(f.got().len(), 8);
    // Several pushes, each within the bound.
    assert!(f.stand.requests().len() > 2);
    // The bad line first: none pushed.
    lock(&f.st).entries.clear();
    let mut r0 = (*batch[0]).clone();
    r0.after = Value::map(vec![Field::new("line", Value::String("bad".into()))]);
    batch[0] = Arc::new(r0);
    let e = s.write(&Ctx::new(), &batch[..4]).unwrap_err();
    assert_eq!(e.index, Some(0));
    assert!(f.got().is_empty());
    // A push of more than 3 lines refused: the halves go.
    f.reject(|es| if es.len() > 3 { 413 } else { 0 });
    s.write(&Ctx::new(), &batch[1..5]).unwrap();
    assert_eq!(f.got().len(), 4);
    // A refusal other than for the lines is the write's error.
    f.reject(|_| 401);
    let e = s.write(&Ctx::new(), &batch[1..2]).unwrap_err();
    assert!(!is_permanent(&e) && e.error.contains("401"), "{e:?}");
    // A 5xx that lasts is the write's error, not a permanent one, after five tries.
    f.reject(|_| 503);
    let before = lock(&f.st).pushes;
    let e = s.write(&Ctx::new(), &batch[..2]).unwrap_err();
    assert_eq!(e.index, Some(0));
    assert!(!is_permanent(&e), "{e:?}");
    assert_eq!(lock(&f.st).pushes - before, 5);
    // A line larger than a request fails at once.
    let big = line("/c.log", 1, &"x".repeat(300));
    let e = s.write(&Ctx::new(), &[big]).unwrap_err();
    assert!(
        is_permanent(&e) && e.error.contains("max_request_bytes"),
        "{e:?}"
    );
}

/// fit's TestRecordErrors: a record without labels, a bad tenant, a line the codec cannot make;
/// the test refused as a tenant, and against a closed server.
#[test]
fn record_errors() {
    let f = FakeLoki::new();
    let s = f.sink(r#", "labels": {"l": "{level}"}, "tenant_field": "team""#);
    let no_label = Arc::new(rec! {
        op: Some(Op::Message),
        after: Value::map(vec![Field::new("line", Value::String("x".into()))]),
    });
    let e = s.write(&Ctx::new(), &[no_label]).unwrap_err();
    assert!(
        e.error.contains("labels are all empty") && e.permanent,
        "{e:?}"
    );
    let bad_tenant = Arc::new(rec! {
        op: Some(Op::Message),
        after: Value::map(vec![
            Field::new("level", Value::String("x".into())),
            Field::new("team", Value::String("a|b".into())),
        ]),
    });
    let e = s.write(&Ctx::new(), &[bad_tenant]).unwrap_err();
    assert!(e.error.contains("tenant"), "{e:?}");
    let sj = f.sink(r#", "codec": {"module": "json"}"#);
    let nan = Arc::new(rec! {
        op: Some(Op::Message),
        after: Value::map(vec![Field::new("f", Value::Float(f64::NAN))]),
    });
    let e = sj.write(&Ctx::new(), &[nan]).unwrap_err();
    assert!(e.permanent, "{e:?}");
    // A record before a bad one is pushed.
    let e = s
        .write(
            &Ctx::new(),
            &[
                line("/d", 1, "fine"),
                Arc::new(rec! {
                    after: Value::map(vec![]),
                }),
            ],
        )
        .unwrap_err();
    assert_eq!(e.index, Some(1));
    assert_eq!(f.got().len(), 1);
    let st = f.sink(r#", "tenant": "nobody""#);
    assert!(st.test(&Ctx::new()).unwrap_err().contains("401"));
    let down = load(&format!(r#"{{"urls": [{:?}]}}"#, closed_url())).unwrap();
    assert!(down.test(&Ctx::new()).is_err());
}

/// fit's TestProvisionErrors, the part the sink checks when it loads: the codec, the secrets
/// and the TLS files.
#[test]
fn load_errors() {
    for (p, want) in [
        (
            r#"{"urls": ["http://x"], "codec": {"module": "nothing"}}"#,
            "nothing",
        ),
        (
            r#"{"urls": ["http://x"], "bearer_token_env": "LOKI_UNSET"}"#,
            "LOKI_UNSET is not set",
        ),
        (
            r#"{"urls": ["http://x"], "username": "u", "password_env": "LOKI_BROKEN"}"#,
            "line break",
        ),
        (
            r#"{"urls": ["http://x"], "ca_file": "/nonexistent/ca.pem"}"#,
            "ca_file",
        ),
        (
            r#"{"urls": ["https://x"], "cert_file": "/nonexistent/c.pem", "key_file": "/nonexistent/k.pem"}"#,
            "cert_file",
        ),
    ] {
        let e = load(p).unwrap_err();
        assert!(e.contains(want), "{p}: {e}");
    }
}

/// The credentials, the URLs in turn and the retries (fit's fibrest's tests, as the loki sink
/// uses them): basic and bearer authentication, a 502 and a closed URL moving to the next, a
/// 429's `Retry-After` and a 5xx sent again.
#[test]
fn connection() {
    let f = FakeLoki::new();
    let s = f.sink(r#", "username": "u", "password_env": "LOKI_PASSWORD""#);
    s.write(&Ctx::new(), &[line("/a", 1, "x")]).unwrap();
    assert_eq!(
        f.stand.requests()[0].header("Authorization"),
        "Basic dTpwdw=="
    );
    let s = f.sink(r#", "bearer_token_env": "LOKI_TOKEN""#);
    s.write(&Ctx::new(), &[line("/a", 1, "x")]).unwrap();
    assert_eq!(f.stand.requests()[1].header("Authorization"), "Bearer t0k");
    let s = f.sink(r#", "username": "u""#);
    s.write(&Ctx::new(), &[line("/a", 1, "x")]).unwrap();
    assert_eq!(f.stand.requests()[2].header("Authorization"), "Basic dTo=");

    // The first URL answers 502, the second is closed: the third takes it, and is the one
    // used next.
    let bad = Stand::new(Arc::new(|_, _| Reply::status(502, "down")));
    let s = load(&format!(
        r#"{{"urls": [{:?}, {:?}, {:?}]}}"#,
        bad.url(),
        closed_url(),
        f.stand.url()
    ))
    .unwrap();
    s.write(&Ctx::new(), &[line("/a", 1, "y")]).unwrap();
    assert_eq!(bad.requests().len(), 1);
    s.write(&Ctx::new(), &[line("/a", 2, "z")]).unwrap();
    assert_eq!(bad.requests().len(), 1, "the URL that answered is kept");
    assert_eq!(f.got().len(), 5);

    // A 429 with Retry-After: 0, then a 500, then taken.
    let flaky = Stand::new(Arc::new(|n, _| match n {
        1 => Reply::Answer(
            429,
            vec![("Retry-After".into(), "0".into())],
            b"slow down".to_vec(),
        ),
        2 => Reply::status(500, "oops"),
        _ => Reply::status(204, ""),
    }));
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, flaky.url())).unwrap();
    s.write(&Ctx::new(), &[line("/a", 1, "x")]).unwrap();
    assert_eq!(flaky.requests().len(), 3);
    // Every URL failing to answer: an error the pipeline retries.
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, closed_url())).unwrap();
    let e = s.write(&Ctx::new(), &[line("/a", 1, "x")]).unwrap_err();
    assert!(!e.permanent && e.error.contains("127.0.0.1"), "{e:?}");
}

/// A push waiting for Loki gives up once the pipeline stops, between tries too.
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
    let t = std::thread::spawn(move || s.write(&c, &[line("/a", 1, "x")]));
    // The request reached the stand-in: the push waits for its answer.
    let until = std::time::Instant::now() + Duration::from_secs(60);
    while hang.requests().is_empty() {
        assert!(std::time::Instant::now() < until, "no request");
        std::thread::yield_now();
    }
    ctx.cancel();
    let e = t.join().unwrap().unwrap_err();
    assert!(e.error.contains("stopping"), "{e:?}");
    hang.release();
    // A 503 retried with a long backoff: the stop ends the wait.
    let busy = Stand::new(Arc::new(|_, _| {
        Reply::Answer(503, vec![("Retry-After".into(), "30".into())], Vec::new())
    }));
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, busy.url()))
        .unwrap()
        .with_backoff(Duration::from_secs(30), Duration::from_secs(30));
    let ctx = Ctx::new();
    let c = ctx.clone();
    let t = std::thread::spawn(move || s.write(&c, &[line("/a", 1, "x")]));
    while busy.requests().is_empty() {
        assert!(std::time::Instant::now() < until, "no request");
        std::thread::yield_now();
    }
    ctx.cancel();
    let e = t.join().unwrap().unwrap_err();
    assert!(e.error.contains("stopping"), "{e:?}");
}

/// fit's TestEscape.
#[test]
fn escapes() {
    for (i, w) in [
        ("plain", "plain"),
        (r#"a"b"#, r#"a\"b"#),
        (r"a\b", r"a\\b"),
        ("a\nb", r"a\nb"),
        ("", ""),
    ] {
        assert_eq!(escape(i), w);
    }
}

/// fit's TestStreamsKeptAcrossRecords: each record's stream is its own, the one before's reused
/// only when its values are those.
#[test]
fn streams_kept_across_records() {
    let f = FakeLoki::new();
    let s = f.sink(r#", "labels": {"job": "app", "level": "{level}", "q": "{line}"}"#);
    let batch = [
        line("/a", 2, r#"x"y"#),
        line("/a", 2, r#"x"y"#),
        line("/a", 3, r#"x"y"#),
        line("/a", 4, "z"),
        line("/a", 4, ""),
    ];
    s.write(&Ctx::new(), &batch).unwrap();
    let got: Vec<String> = f.got().into_iter().map(|e| e.stream).collect();
    assert_eq!(
        got,
        [
            r#"{job="app", level="info", q="x\"y"}"#,
            r#"{job="app", level="info", q="x\"y"}"#,
            r#"{job="app", level="warn", q="x\"y"}"#,
            r#"{job="app", level="info", q="z"}"#,
            r#"{job="app", level="info"}"#,
        ]
    );
}

fn entry(stream: &str, secs: i64, nanos: u32, line: &str, meta: &[(&str, &str)]) -> Entry {
    let pairs: Vec<(String, String)> = vec![("s".into(), stream.into())];
    Entry {
        tenant: String::new(),
        stream: format!("{{s=\"{}\"}}", escape(stream)).into(),
        pairs: pairs.into(),
        ts: Time::utc(secs, nanos),
        line: line.as_bytes().to_vec(),
        meta: meta
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        size: 0,
    }
}

/// The push's bodies, byte for byte as fit's `appendProto` and `appendJSON` write them for the
/// same entries (printed by a test added to fit's `sync/loki` through `go test -overlay`): streams in
/// the order they first come, each one's entries sorted by time, a time of 0 and a negative
/// second, an empty line, structured metadata, a label that needs escaping.
#[test]
fn bodies_as_fit() {
    let es = [
        entry("a", 1_700_000_002, 5, "two", &[("user", "u2")]),
        entry("b\"q", 1_700_000_001, 0, "", &[]),
        entry(
            "a",
            1_700_000_001,
            999_999_999,
            "one",
            &[("k", ""), ("", "v")],
        ),
        entry("b\"q", -3, 7, "neg", &[]),
        entry("a", 0, 0, "zero", &[]),
    ];
    let sts = streams(&es);
    assert_eq!(sts.len(), 2);
    assert_eq!(sts[0].idx, [4, 2, 0]);
    assert_eq!(sts[1].idx, [3, 1]);
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    assert_eq!(hex(&append_proto(&sts, &es)), FIT_PROTO);
    assert_eq!(String::from_utf8(append_json(&sts, &es)).unwrap(), FIT_JSON);
}

/// fit's `appendProto` of [`bodies_as_fit`]'s entries, in hex.
const FIT_PROTO: &str = include_str!("tests/fit_proto.hex");
/// fit's `appendJSON` of [`bodies_as_fit`]'s entries.
const FIT_JSON: &str = include_str!("tests/fit_json.txt");

/// A pipeline through the registry: the generate source's records pushed to the stand-in in
/// order, a push refused twice with 503 sent again by the connection, the run finished.
#[test]
fn pipeline() {
    let f = FakeLoki::new();
    let fails = Arc::new(Mutex::new(2));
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
    let dir = std::env::temp_dir().join(format!("akit-sync-loki-{}", std::process::id()));
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"retry": {{"max_attempts": 10, "backoff": "1ms", "max_backoff": "1ms"}},
		"source": {{"module": "generate", "params": {{"records": 30}}}},
		"sinks": [{{"name": "l", "sink": {{"module": "loki", "params": {{"urls": [{:?}], "encoding": "json",
			"labels": {{"job": "gen", "ns": "{{$namespace}}"}}, "codec": {{"module": "json"}}}}}},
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
    assert_eq!(got.len(), 30);
    assert!(
        got.iter()
            .all(|e| e.stream == r#"{job="gen", ns="generate.records"}"#),
        "{got:?}"
    );
    let ids: Vec<i64> = got
        .iter()
        .map(|e| {
            parse_plain(&e.line)
                .unwrap()
                .get("id")
                .map_or(-1, Value::as_int)
        })
        .collect();
    assert_eq!(ids, (0..30).collect::<Vec<_>>());
    assert_eq!(*lock(&fails), 0);
}
