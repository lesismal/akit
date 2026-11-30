//! fit's `sync/influxdb` tests (`sink_test.go`) and its client's (`sync/internal/fibrest`'s
//! `fibrest_test.go`), ported: the sink against a stand-in InfluxDB on a port of 127.0.0.1
//! ([`stand`]), which gunzips what it is sent and keeps the lines; the client's tries, waits and
//! errors; the line protocol's values, flavors, precisions and times. fit's interop tests
//! (`test/sync/tsdb_test.go`) are in [`interop`], `#[ignore]`d.
//!
//! Every wait has a deadline, a guard against a hang, not a measure of speed: a test waits for
//! the stand-in's requests on a condition, never after a time.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use akio_http::Method;
use akit_config::sync::{InfluxSink as SinkConf, SinkModule, TsdbPrecision};
use akit_sync::{
    Ctx, Date, Field, Op, Options, Record, Registry, Sink as _, Stopped, Time, Value, WriteError,
    run_pipeline,
};

use crate::InfluxSink;
use crate::point::{Flavor, Mapping, Point, Tag, append_line, stamp, time_of, unix_nanos};
use crate::rest::{
    self, Conn, Failed, Request, backoff, clip, encode_query, path_escape, transient, write_finding,
};
use stand::{Reply, Stand, closed_url};

mod interop;
pub(crate) mod stand;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "INFLUX_TOKEN" => Some("tok".into()),
        "INFLUX_PW" => Some("pw".into()),
        "INFLUX_BROKEN" => Some("a\nb".into()),
        "INFLUX_NONE" => None,
        other => std::env::var(other).ok(),
    }
}

/// The waits between tries the tests' sinks take (fit's tests set 1ms and 2ms).
const SHORT: (Duration, Duration) = (Duration::from_millis(1), Duration::from_millis(2));

pub(crate) fn sink_conf(params: &str) -> Result<SinkConf, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "influxdb", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::Influxdb(c) => Ok((**c).clone()),
        other => panic!("{other:?}"),
    }
}

/// The sink of `params` (fit's `load`), or the config's or the load's error.
fn load(params: &str) -> Result<InfluxSink, String> {
    InfluxSink::with_env(&sink_conf(params)?, &Registry::standard(), &env)
        .map(|s| s.with_backoff(SHORT.0, SHORT.1))
}

fn must_load(params: &str) -> InfluxSink {
    load(params).unwrap_or_else(|e| panic!("{params}: {e}"))
}

/// fit's `fake`: an InfluxDB keeping the lines written, refusing those holding `refuse`.
#[derive(Default)]
struct FakeState {
    lines: Vec<String>,
    status: u16,
    refuse: String,
    refusal: u16,
    buckets: String,
}

struct Fake {
    stand: Stand,
    st: Arc<Mutex<FakeState>>,
}

impl Fake {
    fn new() -> Fake {
        let st = Arc::new(Mutex::new(FakeState {
            refusal: 400,
            buckets: r#"{"buckets": [{"name": "b"}]}"#.into(),
            ..FakeState::default()
        }));
        let s2 = Arc::clone(&st);
        let stand = Stand::new(Arc::new(move |_, req| {
            let mut f = lock(&s2);
            if f.status != 0 {
                return Reply::Answer(f.status, String::new());
            }
            let path = req.target.split('?').next().unwrap_or_default();
            match path {
                "/api/v2/buckets" => return Reply::Answer(200, f.buckets.clone()),
                "/api/v3/configure/database" | "/query" => {
                    return Reply::Answer(200, "[]".into());
                }
                _ => {}
            }
            let body = if req.header("Content-Encoding") == "gzip" {
                match akio_deflate::decompress(akio_deflate::Format::Gzip, &req.body, 64 << 20) {
                    Ok(b) => b,
                    Err(e) => return Reply::Answer(400, e.to_string()),
                }
            } else {
                req.body.clone()
            };
            let text = String::from_utf8(body).unwrap();
            let lines: Vec<String> = text
                .strip_suffix('\n')
                .unwrap_or(&text)
                .split('\n')
                .map(str::to_owned)
                .collect();
            if !f.refuse.is_empty() && lines.iter().any(|l| l.contains(&f.refuse)) {
                return Reply::Answer(f.refusal, r#"{"code": "invalid"}"#.into());
            }
            f.lines.extend(lines);
            Reply::Answer(204, String::new())
        }));
        Fake { stand, st }
    }

    fn url(&self) -> String {
        self.stand.url()
    }

    fn written(&self) -> Vec<String> {
        lock(&self.st).lines.clone()
    }

    fn set(&self, f: impl FnOnce(&mut FakeState)) {
        f(&mut lock(&self.st));
    }
}

fn fld(name: &str, v: Value) -> Field {
    Field::new(name, v)
}

/// A record of `op` whose row is `after`.
fn record(op: Option<Op>, after: Value) -> Record {
    let mut r = Record::default();
    r.op = op;
    r.after = after;
    r
}

/// fit's `rec`: a record of namespace `db.m` committed at 1700000000s and 5ns.
fn rec(op: Op, fields: Vec<Field>) -> Arc<Record> {
    let mut r = Record::default();
    "db.m".clone_into(&mut r.namespace);
    r.op = Some(op);
    r.commit_time = Some(Time::utc(1_700_000_000, 5));
    if op == Op::Delete {
        r.before = Value::Map(fields);
    } else {
        r.after = Value::Map(fields);
    }
    Arc::new(r)
}

fn query_of(target: &str) -> Vec<(String, String)> {
    target
        .split_once('?')
        .map(|(_, q)| q)
        .unwrap_or_default()
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

fn param(target: &str, k: &str) -> String {
    query_of(target)
        .into_iter()
        .find(|(n, _)| n == k)
        .map(|(_, v)| v)
        .unwrap_or_default()
}

/// Writes points to `/api/v2/write`, gzipped, with the token, and leaves deletes and DDL out
/// (fit's `TestWriteV2`).
#[test]
fn write_v2() {
    let f = Fake::new();
    let s = must_load(&format!(
        r#"{{"url": "{}", "org": "o", "bucket": "b", "token_env": "INFLUX_TOKEN", "tags": ["host"], "precision": "ms"}}"#,
        f.url()
    ));
    let ddl = Arc::new(record(Some(Op::Ddl), Value::Null));
    let batch = vec![
        rec(
            Op::Insert,
            vec![
                fld("host", Value::String("a b".into())),
                fld("v", Value::Int(1)),
                fld("u", Value::Uint(2)),
                fld("f", Value::Float(1.5)),
                fld("ok", Value::Bool(true)),
                fld("s", Value::String(r#"q"\"#.into())),
                fld("d", Value::Decimal("2.50".into())),
                fld("n", Value::Null),
                fld("b", Value::Bytes(vec![1])),
                fld("j", Value::Json(r#"{"a":1}"#.into())),
            ],
        ),
        rec(
            Op::Delete,
            vec![
                fld("host", Value::String("a".into())),
                fld("v", Value::Int(1)),
            ],
        ),
        ddl,
        rec(Op::Update, vec![fld("v", Value::Int(3))]),
    ];
    s.write(&Ctx::new(), &batch).unwrap();
    let want = vec![
        r#"db.m,host=a\ b v=1i,u=2u,f=1.5,ok=true,s="q\"\\",d=2.5,b="AQ==",j="{\"a\":1}" 1700000000000"#
            .to_owned(),
        "db.m v=3i 1700000000000".to_owned(),
    ];
    assert_eq!(f.written(), want);
    let r = &f.stand.requests()[0];
    assert_eq!(r.target.split('?').next(), Some("/api/v2/write"));
    assert_eq!(
        r.target.split_once('?').unwrap().1,
        "bucket=b&org=o&precision=ms"
    );
    assert_eq!(r.header("Authorization"), "Token tok");
    assert_eq!(r.header("Content-Encoding"), "gzip");
    assert_eq!(r.header("Content-Type"), "text/plain; charset=utf-8");
    s.test(&Ctx::new()).unwrap();
    let t = f.stand.requests().last().unwrap().target.clone();
    assert_eq!(t, "/api/v2/buckets?name=b&org=o");
    f.set(|f| f.buckets = r#"{"buckets": []}"#.into());
    let err = s.test(&Ctx::new()).unwrap_err();
    assert!(err.contains("bucket b"), "{err}");
    f.set(|f| f.status = 401);
    assert!(s.test(&Ctx::new()).is_err());
    let err = s.write(&Ctx::new(), &batch).unwrap_err();
    assert!(!err.permanent, "{err}");
}

/// Writes to `/api/v3/write_lp` and `/write`, as their params say (fit's `TestWriteV3AndV1`).
#[test]
fn write_v3_and_v1() {
    let f = Fake::new();
    let v3 = must_load(&format!(
        r#"{{"url": "{}", "api": "v3", "database": "db", "token_env": "INFLUX_TOKEN", "precision": "us", "gzip": false}}"#,
        f.url()
    ));
    let v1 = must_load(&format!(
        r#"{{"url": "{}", "api": "v1", "database": "db", "retention_policy": "rp", "username": "u", "password_env": "INFLUX_PW", "precision": "s"}}"#,
        f.url()
    ));
    let big = rec(Op::Insert, vec![fld("u", Value::Uint(5))]);
    v3.write(&Ctx::new(), std::slice::from_ref(&big)).unwrap();
    v1.write(&Ctx::new(), std::slice::from_ref(&big)).unwrap();
    let got = f.written();
    assert_eq!(got[0], "db.m u=5u 1700000000000000");
    assert_eq!(got[1], "db.m u=5i 1700000000");
    let reqs = f.stand.requests();
    let (r3, r1) = (&reqs[0], &reqs[1]);
    assert!(r3.target.starts_with("/api/v3/write_lp?"));
    assert_eq!(param(&r3.target, "db"), "db");
    assert_eq!(param(&r3.target, "precision"), "microsecond");
    assert_eq!(param(&r3.target, "accept_partial"), "false");
    assert_eq!(r3.header("Authorization"), "Bearer tok");
    assert_eq!(r3.header("Content-Encoding"), "");
    assert!(r1.target.starts_with("/write?"));
    assert_eq!(param(&r1.target, "rp"), "rp");
    assert_eq!(param(&r1.target, "precision"), "s");
    // u:pw in base64.
    assert_eq!(r1.header("Authorization"), "Basic dTpwdw==");
    let err = v1
        .write(
            &Ctx::new(),
            &[rec(Op::Insert, vec![fld("u", Value::Uint(u64::MAX))])],
        )
        .unwrap_err();
    assert!(err.permanent, "{err}");
    v3.test(&Ctx::new()).unwrap();
    v1.test(&Ctx::new()).unwrap();
    let last = f.stand.requests().last().unwrap().target.clone();
    assert_eq!(last, "/query?q=SHOW+DATABASES");
    let (dead, _) = closed_url();
    let dead = must_load(&format!(
        r#"{{"url": "{dead}", "api": "v3", "database": "db", "timeout": "1s"}}"#
    ));
    assert!(dead.test(&Ctx::new()).is_err());
}

/// Finds the point the server refuses, writes those before it, and splits a batch past
/// `max_request_bytes` (fit's `TestRefused`).
#[test]
fn refused() {
    for st in [400u16, 422, 413] {
        let f = Fake::new();
        f.set(|f| {
            f.refuse = "v=4i".into();
            f.refusal = st;
        });
        let s = must_load(&format!(
            r#"{{"url": "{}", "bucket": "b", "max_request_bytes": 40}}"#,
            f.url()
        ));
        let batch: Vec<_> = (0..8)
            .map(|i| rec(Op::Insert, vec![fld("v", Value::Int(i))]))
            .collect();
        let err = s.write(&Ctx::new(), &batch).unwrap_err();
        assert_eq!((err.index, err.permanent), (Some(4), true), "{st}: {err}");
        let got = f.written();
        assert!(got.len() >= 4, "{st}: {got:?}");
        assert_eq!(got.last().unwrap(), "db.m v=3i 1700000000000000005");
    }
    let f = Fake::new();
    let s = must_load(&format!(
        r#"{{"url": "{}", "bucket": "b", "max_request_bytes": 10}}"#,
        f.url()
    ));
    let err = s
        .write(
            &Ctx::new(),
            &[rec(Op::Insert, vec![fld("v", Value::Int(1))])],
        )
        .unwrap_err();
    assert_eq!(err.index, Some(0));
    assert!(err.error.contains("max_request_bytes"), "{err}");
}

/// Fails, for good, the records that cannot be points, those before them written (fit's
/// `TestBadRecords`).
#[test]
fn bad_records() {
    let f = Fake::new();
    let s = must_load(&format!(
        r#"{{"url": "{}", "bucket": "b", "deletes": "fail", "time_field": "at", "measurement": "{{kind}}"}}"#,
        f.url()
    ));
    let k = |v: &str| fld("kind", Value::String(v.into()));
    let good = rec(
        Op::Insert,
        vec![k("k"), fld("at", Value::Int(10)), fld("v", Value::Int(1))],
    );
    let no_op = Arc::new(Record::default());
    let not_map = Arc::new(record(Some(Op::Insert), Value::Int(1)));
    for bad in [
        rec(Op::Delete, vec![k("k")]),
        no_op,
        rec(
            Op::Insert,
            vec![fld("at", Value::Int(10)), fld("v", Value::Int(1))],
        ),
        rec(
            Op::Insert,
            vec![k(""), fld("at", Value::Int(10)), fld("v", Value::Int(1))],
        ),
        rec(Op::Insert, vec![k("k"), fld("v", Value::Int(1))]),
        rec(
            Op::Insert,
            vec![
                k("k"),
                fld("at", Value::Bool(true)),
                fld("v", Value::Int(1)),
            ],
        ),
        rec(
            Op::Insert,
            vec![k("k\n"), fld("at", Value::Int(1)), fld("v", Value::Int(1))],
        ),
        rec(
            Op::Insert,
            vec![
                k("k"),
                fld("at", Value::Int(1)),
                fld("v", Value::Float(f64::INFINITY)),
            ],
        ),
        not_map,
    ] {
        let n = f.written().len();
        let err = s
            .write(&Ctx::new(), &[Arc::clone(&good), Arc::clone(&bad)])
            .unwrap_err();
        assert_eq!(
            (err.index, err.permanent),
            (Some(1), true),
            "{bad:?}: {err}"
        );
        let got = f.written();
        assert_eq!(got.len(), n + 1, "{got:?}");
        assert_eq!(got[n], r#"k kind="k",v=1i 10"#);
    }
}

/// The params the sink refuses, by the config's checks or when it loads (fit's
/// `TestProvisionErrors`).
#[test]
fn provision_errors() {
    for (params, want) in [
        (r#"{"url": "http://x"}"#, "bucket"),
        (
            r#"{"url": "http://x", "bucket": "b", "database": "d"}"#,
            "database",
        ),
        (r#"{"url": "http://x", "api": "v3"}"#, "database"),
        (
            r#"{"url": "http://x", "api": "v3", "database": "d", "org": "o"}"#,
            "org",
        ),
        (r#"{"url": "http://x", "api": "v1"}"#, "database"),
        (
            r#"{"url": "http://x", "api": "v1", "database": "d", "bucket": "b"}"#,
            "org",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "token_env": "INFLUX_TOKEN", "username": "u"}"#,
            "token_env",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "token_env": "INFLUX_NONE"}"#,
            "token_env",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "token_env": "INFLUX_BROKEN"}"#,
            "line break",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "token_env": "1BAD"}"#,
            "token_env",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "username": "u", "password_env": "INFLUX_TOKEN"}"#,
            "username",
        ),
        (
            r#"{"url": "http://x", "api": "v1", "database": "d", "username": "u", "password_env": "INFLUX_NONE"}"#,
            "password_env",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "username": "u"}"#,
            "username",
        ),
        (
            r#"{"url": "http://x", "api": "v1", "database": "d", "username": "a:b", "password_env": "INFLUX_TOKEN"}"#,
            "username",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "tags": ["a", "a"]}"#,
            "tags",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "tags": [""]}"#,
            "tags",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "fields": [""]}"#,
            "fields",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "fields": ["t"], "time_field": "t"}"#,
            "fields",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "tags": ["a"], "fields": ["a"]}"#,
            "fields",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "measurement": "{"}"#,
            "measurement",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "measurement": "{$op}"}"#,
            "measurement",
        ),
        (r#"{"url": "ftp://x", "bucket": "b"}"#, "url"),
        (r#"{"url": "http://x?a=b", "bucket": "b"}"#, "url"),
        (
            r#"{"url": "http://x", "bucket": "b", "precision": "m"}"#,
            "precision",
        ),
        (r#"{"url": "http://x", "bucket": "b", "api": "v4"}"#, "api"),
        (
            r#"{"url": "http://x", "bucket": "b", "deletes": "drop"}"#,
            "deletes",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "cert_file": "/x"}"#,
            "cert_file",
        ),
        (
            r#"{"url": "http://x", "bucket": "b", "ca_file": "/nonexistent/ca.pem"}"#,
            "ca_file",
        ),
        (r#"{"url": "http://x", "bucket": "b", "other": 1}"#, "other"),
        (r#"{"bucket": "b"}"#, "url"),
    ] {
        match load(params) {
            Ok(_) => panic!("{params}: loaded"),
            Err(e) => assert!(e.contains(want), "{params}: {e}"),
        }
    }
    let s = must_load(r#"{"url": "http://x/", "bucket": "b"}"#);
    assert!(s.parallel_writes());
}

/// The line protocol's values, flavors, precisions and times (fit's `TestPoints`).
#[test]
fn points() {
    let fields = [
        fld("a b", Value::Int(-1)),
        fld("u", Value::Uint(1)),
        fld("f", Value::Float(2.0)),
        fld("d", Value::Decimal("1.5".into())),
    ];
    let p = Point {
        measurement: b"m,x".to_vec(),
        tags: vec![Tag {
            key: "t=1".into(),
            value: b"v 1".to_vec(),
        }],
        fields: fields.iter().collect(),
        time: Time::utc(1, 2),
    };
    for (fl, want) in [
        (
            Flavor::Influx,
            r"m\,x,t\=1=v\ 1 a\ b=-1i,u=1u,f=2,d=1.5 1000000002",
        ),
        (
            Flavor::Influx1,
            r"m\,x,t\=1=v\ 1 a\ b=-1i,u=1i,f=2,d=1.5 1000000002",
        ),
        (
            Flavor::Tdengine,
            r"m\,x,t\=1=v\ 1 a\ b=-1i64,u=1u64,f=2f64,d=1.5f64 1000000002",
        ),
    ] {
        let mut b = Vec::new();
        append_line(&mut b, &p, TsdbPrecision::Nanoseconds, fl).unwrap();
        assert_eq!(String::from_utf8(b).unwrap(), format!("{want}\n"), "{fl:?}");
    }
    let at = Time::utc(1, 2_003_004);
    for (prec, want) in [
        (TsdbPrecision::Nanoseconds, 1_002_003_004),
        (TsdbPrecision::Microseconds, 1_002_003),
        (TsdbPrecision::Milliseconds, 1002),
        (TsdbPrecision::Seconds, 1),
    ] {
        assert_eq!(stamp(&at, prec), want, "{prec:?}");
    }
    let bad_fields = [
        vec![fld("", Value::Int(1))],
        vec![fld("d", Value::Decimal("x".into()))],
        vec![fld("f", Value::Float(f64::NAN))],
        vec![fld("a", Value::Array(vec![Value::Float(f64::NAN)]))],
        vec![fld("d", Value::Decimal("1e400".into()))],
    ];
    let mut bad: Vec<Point<'_>> = vec![
        Point {
            measurement: Vec::new(),
            tags: Vec::new(),
            fields: Vec::new(),
            time: at,
        },
        Point {
            measurement: b"m".to_vec(),
            tags: vec![Tag {
                key: "t".into(),
                value: br"x\".to_vec(),
            }],
            fields: Vec::new(),
            time: at,
        },
    ];
    for f in &bad_fields {
        bad.push(Point {
            measurement: b"m".to_vec(),
            tags: Vec::new(),
            fields: f.iter().collect(),
            time: at,
        });
    }
    for p in &bad {
        let mut b = Vec::new();
        assert!(
            append_line(&mut b, p, TsdbPrecision::Nanoseconds, Flavor::Influx).is_err(),
            "{p:?}"
        );
    }
    // Go's zero time, in seconds; an array as plain JSON, bytes in base64.
    let f2 = [
        fld("a", Value::Array(vec![Value::Int(1)])),
        fld("b", Value::Bytes(b"\xff".to_vec())),
    ];
    let p = Point {
        measurement: b"m".to_vec(),
        tags: Vec::new(),
        fields: f2.iter().collect(),
        time: Time::utc(-62_135_596_800, 0),
    };
    let mut b = Vec::new();
    append_line(&mut b, &p, TsdbPrecision::Seconds, Flavor::Influx).unwrap();
    assert_eq!(
        String::from_utf8(b).unwrap(),
        "m a=\"[1]\",b=\"/w==\" -62135596800\n"
    );
    for (v, want) in [
        (Value::Time(at), at),
        (Value::Uint(5), Time::utc(0, 5)),
        (
            Value::String("2026-01-02T03:04:05Z".into()),
            Time::utc(1_767_323_045, 0),
        ),
        (
            Value::Date(Date::new(2026, 1, 2)),
            Time::utc(1_767_312_000, 0),
        ),
        (Value::Int(-5), Time::utc(-1, 999_999_995)),
    ] {
        assert_eq!(time_of(&v).unwrap(), want, "{v:?}");
    }
    assert!(time_of(&Value::Uint(u64::MAX)).is_err());
    assert!(time_of(&Value::Bool(true)).is_err());
    assert_eq!(unix_nanos(1_000_000_007), Time::utc(1, 7));
    let m = Mapping::new("", &["b".into(), "a".into()], &[], "").unwrap();
    assert_eq!(m.tag_names(), ["a", "b"]);
    // The fields named, those present; the time it is written without a commit time.
    let m = Mapping::new("x", &[], &["a".into(), "b".into()], "").unwrap();
    let r = record(
        Some(Op::Insert),
        Value::Map(vec![fld("a", Value::Int(1)), fld("c", Value::Int(2))]),
    );
    let pt = m.point(&r, at).unwrap();
    assert_eq!((pt.fields.len(), pt.time), (1, at));
    // A json value is written as its text.
    let fj = [fld("j", Value::Json("1".into()))];
    let p = Point {
        measurement: b"m".to_vec(),
        tags: Vec::new(),
        fields: fj.iter().collect(),
        time: Time::utc(0, 0),
    };
    let mut b = Vec::new();
    append_line(&mut b, &p, TsdbPrecision::Seconds, Flavor::Influx).unwrap();
    assert_eq!(b, b"m j=\"1\" 0\n");
}

/// A row of a time alone is no point (fit's `TestNoField`).
#[test]
fn no_field() {
    let m = Mapping::new("m", &[], &[], "at").unwrap();
    let r = rec(
        Op::Insert,
        vec![fld("at", Value::Int(1)), fld("n", Value::Null)],
    );
    let err = m.point(&r, Time::now()).unwrap_err();
    assert!(err.contains("no field"), "{err}");
}

/// A pipeline writes the generate source's records through the registry's sink.
#[test]
fn pipeline() {
    let f = Fake::new();
    let src = format!(
        r#"{{"sync": {{"state_dir": "{}", "pipelines": [{{"name": "p", "mode": "once",
        "source": {{"module": "generate", "params": {{"records": 25}}}},
        "sinks": [{{"name": "i", "sink": {{"module": "influxdb", "params": {{"url": "{}", "bucket": "b", "tags": ["name"]}}}},
            "batch": {{"max_records": 10}}}}]}}]}}}}"#,
        std::env::temp_dir()
            .join(format!("akit-influx-{}", std::process::id()))
            .display(),
        f.url()
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let opts = Options {
        registry: crate::register(Registry::standard()),
        ..Options::default()
    };
    let st = run_pipeline(c.sync.as_ref().unwrap(), "p", opts, &Ctx::new()).unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    // Every seventh of generate's records is a delete, left out.
    let got = f.written();
    assert_eq!(got.len(), 22, "{got:?}");
    assert!(
        got[0].starts_with("generate.records,name=record-0 id=0i,"),
        "{}",
        got[0]
    );
    let _ = std::fs::remove_dir_all(
        std::env::temp_dir().join(format!("akit-influx-{}", std::process::id())),
    );
}

// ---- The client (fit's `fibrest_test.go`).

fn conn(url: &str, headers: &[(&str, &str)]) -> Conn {
    Conn::new(
        &rest::Params {
            url: url.into(),
            timeout: Duration::from_secs(10),
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            ..rest::Params::default()
        },
        None,
    )
    .unwrap()
    .with_backoff(Duration::from_millis(1), Duration::from_millis(5))
}

/// Sends a request with the connection's and the request's headers to the base URL's path,
/// and reads the answer (fit's `TestDo`).
#[test]
fn rest_send() {
    let st = Stand::new(Arc::new(|_, _| {
        Reply::With(201, vec![("X-A".into(), "1".into())], "ok".into())
    }));
    let c = conn(
        &format!("{}/base/", st.url()),
        &[("Authorization", "Token x")],
    );
    let r = Request::new(Method::Post, "/p")
        .query("a=b")
        .header("X-B", "2")
        .body(b"hello".to_vec());
    let resp = c.send(&Ctx::new(), &r).unwrap();
    assert_eq!((resp.status, resp.body.as_slice()), (201, &b"ok"[..]));
    let got = &st.requests()[0];
    assert_eq!(got.target, "/base/p?a=b");
    assert_eq!(got.header("Authorization"), "Token x");
    assert_eq!(got.header("X-B"), "2");
    assert_eq!(got.body, b"hello");
    c.send(&Ctx::new(), &Request::new(Method::Get, "/p"))
        .unwrap();
    assert_eq!(st.requests()[1].body, b"");
    assert_eq!(resp.error("x"), "x answered 201: ok");
}

/// A connection refused, a context ended (fit's `TestDoErrors`).
#[test]
fn rest_errors() {
    let (dead, addr) = closed_url();
    let c = conn(&dead, &[]);
    let err = c
        .send(&Ctx::new(), &Request::new(Method::Get, ""))
        .unwrap_err();
    assert!(err.contains(&addr), "{err}");
    assert!(
        c.send_retry(&Ctx::new(), &Request::new(Method::Get, ""), 2, &|_| true)
            .is_err()
    );
    let ctx = Ctx::new();
    ctx.cancel();
    let err = c.send(&ctx, &Request::new(Method::Get, "")).unwrap_err();
    assert_eq!(err, Stopped.to_string());
    // A request waiting for its answer, given up when the context ends.
    let st = Stand::new(Arc::new(|_, _| Reply::Hang));
    let c = conn(&st.url(), &[]);
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    let h = std::thread::spawn(move || c.send(&c2, &Request::new(Method::Get, "")));
    assert!(st.wait_requests(1));
    ctx.cancel();
    assert_eq!(h.join().unwrap().unwrap_err(), Stopped.to_string());
}

/// Tries again on 429 and 5xx, with `Retry-After`, up to its attempts, and as the predicate
/// says (fit's `TestDoRetry`).
#[test]
fn rest_retry() {
    let statuses = Arc::new(Mutex::new(vec![429u16, 503, 200]));
    let s2 = Arc::clone(&statuses);
    let st = Stand::new(Arc::new(move |n, _| {
        let s = lock(&s2);
        let code = s[(n - 1).min(s.len() - 1)];
        if code == 429 {
            Reply::With(
                code,
                vec![("Retry-After".into(), "0".into())],
                String::new(),
            )
        } else {
            Reply::Answer(code, String::new())
        }
    }));
    let c = conn(&st.url(), &[]);
    let get = Request::new(Method::Get, "");
    let resp = c
        .send_retry(&Ctx::new(), &get, 0, &|r| transient(r.status))
        .unwrap();
    assert_eq!((resp.status, st.requests().len()), (200, 3));
    let st2 = Stand::new(Arc::new(|_, _| Reply::Answer(500, String::new())));
    let c500 = conn(&st2.url(), &[]);
    let resp = c500
        .send_retry(&Ctx::new(), &get, 2, &|r| transient(r.status))
        .unwrap();
    assert_eq!((resp.status, st2.requests().len()), (500, 2));
    let resp = c500.send_retry(&Ctx::new(), &get, 4, &|_| false).unwrap();
    assert_eq!((resp.status, st2.requests().len()), (500, 3));
    let st3 = Stand::new(Arc::new(|n, _| {
        Reply::Answer(if n == 1 { 400 } else { 200 }, String::new())
    }));
    let c400 = conn(&st3.url(), &[]);
    let resp = c400
        .send_retry(&Ctx::new(), &get, 4, &|r| r.status == 400)
        .unwrap();
    assert_eq!((resp.status, st3.requests().len()), (200, 2));
    // A cancel while waiting between tries.
    let slow =
        conn(&st2.url(), &[]).with_backoff(Duration::from_secs(3600), Duration::from_secs(3600));
    let ctx = Ctx::new();
    let (c2, n) = (ctx.clone(), st2.requests().len());
    let h = std::thread::spawn(move || {
        slow.send_retry(&c2, &Request::new(Method::Get, ""), 5, &|r| {
            transient(r.status)
        })
    });
    assert!(st2.wait_requests(n + 1));
    ctx.cancel();
    assert_eq!(h.join().unwrap().unwrap_err(), Stopped.to_string());
}

/// fit's `TestHelpers` and `TestSecret`, and Go's escapes.
#[test]
fn rest_helpers() {
    for (st, want) in [
        (200, false),
        (400, false),
        (408, true),
        (429, true),
        (500, true),
        (503, true),
    ] {
        assert_eq!(transient(st), want, "{st}");
    }
    let (a, b) = (Duration::from_millis(200), Duration::from_secs(30));
    assert_eq!(backoff(a, b, 0), a);
    assert_eq!(backoff(a, b, 1), Duration::from_millis(400));
    assert_eq!(backoff(a, b, 100), b);
    assert_eq!(clip(&[b'x'; 400]).len(), 303);
    assert_eq!(clip(b"short"), "short");
    assert_eq!(
        encode_query(&[("q", "SHOW DATABASES"), ("db", "a&b/c~")]),
        "db=a%26b%2Fc~&q=SHOW+DATABASES"
    );
    assert_eq!(path_escape("a b/c;d:e@f$"), "a%20b%2Fc%3Bd:e@f$");
    assert_eq!(rest::secret("f", "INFLUX_TOKEN", &env).unwrap(), "tok");
    assert!(
        rest::secret("f", "INFLUX_NONE", &env)
            .unwrap_err()
            .contains("not set")
    );
    assert!(
        rest::secret("f", "INFLUX_BROKEN", &env)
            .unwrap_err()
            .contains("line break")
    );
}

/// Writes the records whole, then alone to find the one refused (fit's `TestWriteFinding`).
#[test]
fn rest_write_finding() {
    let mut never = |_: usize, _: usize| -> Result<(), Failed> { panic!("called") };
    write_finding(0, &mut never).unwrap();
    let refuse = Mutex::new(Vec::<usize>::new());
    let calls = Mutex::new(Vec::new());
    let mut write = |lo: usize, hi: usize| {
        lock(&calls).push((lo, hi));
        if (lo..hi).any(|i| lock(&refuse).contains(&i)) {
            return Err(Failed::refused("refused"));
        }
        Ok(())
    };
    write_finding(5, &mut write).unwrap();
    assert_eq!(lock(&calls).len(), 1);
    lock(&refuse).push(3);
    lock(&calls).clear();
    let err = write_finding(5, &mut write).unwrap_err();
    assert_eq!((err.index, err.permanent), (Some(3), true));
    assert_eq!(lock(&calls).len(), 5);
    let err = write_finding(1, &mut |_, _| Err(Failed::refused("r"))).unwrap_err();
    assert_eq!((err.index, err.permanent), (Some(0), true));
    // Refused together, taken alone.
    let mut n = 0;
    write_finding(3, &mut |lo, hi| {
        n += 1;
        if hi - lo > 1 {
            Err(Failed::refused("too much"))
        } else {
            Ok(())
        }
    })
    .unwrap();
    assert_eq!(n, 4);
    // Another error alone: the pipeline's to retry, at its record.
    let err = write_finding(3, &mut |lo, hi| {
        if hi - lo > 1 {
            Err(Failed::refused("too much"))
        } else if lo == 2 {
            Err(Failed::other("down"))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert_eq!((err.index, err.permanent), (Some(2), false));
    let err = write_finding(3, &mut |_, _| Err(Failed::other("down"))).unwrap_err();
    assert_eq!(err, WriteError::whole("down"));
}
