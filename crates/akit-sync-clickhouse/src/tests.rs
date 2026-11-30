//! fit's `sync/clickhouse` tests (`clickhouse_test.go`, `fake_test.go`), ported against a
//! stand-in server on a port of 127.0.0.1 ([`stand`]); the TLS options against an akio TLS
//! server ([`tls`]); fit's interop tests (`test/sync/clickhouse_test.go`), which need a real
//! server, `#[ignore]`d ([`interop`]).
//!
//! Every wait has a deadline: the stand-in's connections time out, a hanging answer is released
//! when the test ends, and a test that stops a run cancels its `Ctx` on a condition the stand-in
//! or the emit sees, never after a time.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use akit_config::sync::{ClickHouseSink as SinkConf, ClickHouseSource as SourceConf, SinkModule};
use akit_config::value::Value as Json;
use akit_sync::{
    Chunk, Ctx, Date, Field, Op, Options, Record, Registry, Run, Sink, Source as _, Stopped, Time,
    Value, WriteError, run_pipeline,
};

use super::{ClickHouseSink, ClickHouseSource, dedup_token, literal, quote_name, register};
use crate::conn::{Error, Query, ServerError, clip};
use crate::sink::key_condition;
use crate::source::{Bound, parse_rows, truthy};
use crate::values::{escape_param, to_value};
use stand::{Reply, Stand, closed_url};

mod interop;
mod stand;
mod tls;

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids, so the secrets are
/// read from this instead of the process's.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "AKIT_TEST_CH_PW" => Some("secret".into()),
        "AKIT_TEST_CH_EMPTY" => Some(String::new()),
        "AKIT_TEST_CH_NONE" => None,
        other => std::env::var(other).ok(),
    }
}

/// A directory of the test's own, removed when it is dropped.
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-ch-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    pub(crate) fn join(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A URL's query decoded as Go's `url.ParseQuery` decodes it.
pub(crate) fn decode_query(q: &str) -> BTreeMap<String, String> {
    let dec = |s: &str| {
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'+' => out.push(b' '),
                b'%' if i + 2 < b.len() => {
                    let h = std::str::from_utf8(&b[i + 1..i + 3]).unwrap();
                    out.push(u8::from_str_radix(h, 16).unwrap());
                    i += 2;
                }
                c => out.push(c),
            }
            i += 1;
        }
        String::from_utf8(out).unwrap()
    };
    q.split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (dec(k), dec(v))
        })
        .collect()
}

/// A request the stand-in ClickHouse read: its settings, its SQL (the `query` param, or the
/// body when there is none), its body and its credentials (fit's `fakeReq`).
#[derive(Debug, Clone)]
pub(crate) struct FakeReq {
    /// The method and path: always `POST /`.
    pub(crate) target: String,
    pub(crate) q: BTreeMap<String, String>,
    pub(crate) sql: String,
    pub(crate) body: String,
    pub(crate) auth: String,
}

impl FakeReq {
    fn get(&self, k: &str) -> &str {
        self.q.get(k).map_or("", String::as_str)
    }
}

type Answer =
    Arc<dyn Fn(&BTreeMap<String, String>, &str, &str) -> (u16, i64, String) + Send + Sync>;

#[derive(Default)]
struct FakeState {
    reqs: Vec<FakeReq>,
    answer: Option<Answer>,
    /// Cancels the `Ctx` once this many requests have come.
    cancel_at: Option<(usize, Ctx)>,
}

/// A ClickHouse HTTP interface whose answers a test gives (fit's `fakeCH`): `answer` is called
/// with each request's settings and SQL and its body, and returns the status, the error code
/// and the body; the requests are kept.
pub(crate) struct Fake {
    st: Arc<Mutex<FakeState>>,
    stand: Stand,
}

impl Fake {
    fn new(
        answer: Option<
            impl Fn(&BTreeMap<String, String>, &str, &str) -> (u16, i64, String) + Send + Sync + 'static,
        >,
    ) -> Fake {
        let st = Arc::new(Mutex::new(FakeState {
            answer: answer.map(|a| Arc::new(a) as Answer),
            ..FakeState::default()
        }));
        let s = Arc::clone(&st);
        let stand = Stand::new(Arc::new(move |req: &stand::Req| {
            let q = decode_query(&req.query);
            let body = String::from_utf8_lossy(&req.body).into_owned();
            let sql = q.get("query").cloned().unwrap_or_else(|| body.clone());
            let (answer, cancel) = {
                let mut g = lock(&s);
                g.reqs.push(FakeReq {
                    target: format!("{} {}", req.method, req.path),
                    q: q.clone(),
                    sql: sql.clone(),
                    body: body.clone(),
                    auth: req.header("authorization").to_owned(),
                });
                let n = g.reqs.len();
                let cancel = match &g.cancel_at {
                    Some((at, ctx)) if n >= *at => Some(ctx.clone()),
                    _ => None,
                };
                (g.answer.clone(), cancel)
            };
            if let Some(c) = cancel {
                c.cancel();
            }
            let (status, code, out) =
                answer.map_or((200, 0, String::new()), |a| a(&q, &sql, &body));
            Reply::Answer(status, code, out)
        }));
        Fake { st, stand }
    }

    fn ok() -> Fake {
        Fake::new(None::<fn(&BTreeMap<String, String>, &str, &str) -> (u16, i64, String)>)
    }

    fn answering(
        a: impl Fn(&BTreeMap<String, String>, &str, &str) -> (u16, i64, String) + Send + Sync + 'static,
    ) -> Fake {
        Fake::new(Some(a))
    }

    fn set(
        &self,
        a: impl Fn(&BTreeMap<String, String>, &str, &str) -> (u16, i64, String) + Send + Sync + 'static,
    ) {
        lock(&self.st).answer = Some(Arc::new(a));
    }

    fn clear(&self) {
        lock(&self.st).answer = None;
    }

    fn cancel_at(&self, n: usize, ctx: &Ctx) {
        lock(&self.st).cancel_at = Some((n, ctx.clone()));
    }

    fn requests(&self) -> Vec<FakeReq> {
        lock(&self.st).reqs.clone()
    }

    fn url(&self) -> String {
        self.stand.url()
    }
}

/// A config of one pipeline whose sink is `clickhouse` with `params`.
pub(crate) fn sink_conf(params: &str) -> Result<SinkConf, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "clickhouse", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::ClickHouse(c) => Ok(c.clone()),
        other => panic!("{other:?}"),
    }
}

/// A config of one pipeline whose source is `clickhouse` with `params`.
pub(crate) fn source_conf(params: &str) -> Result<SourceConf, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "clickhouse", "params": {params}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].source {
        akit_config::sync::Source::ClickHouse(c) => Ok(c.clone()),
        other => panic!("{other:?}"),
    }
}

/// The sink of `params`, or the config's or the load's error (fit's `load`).
fn load_sink(params: &str) -> Result<ClickHouseSink, String> {
    ClickHouseSink::with_env(&sink_conf(params)?, &Registry::standard(), &env)
}

fn load_source(params: &str) -> Result<ClickHouseSource, String> {
    ClickHouseSource::with_env(&source_conf(params)?, &Registry::standard(), &env)
}

/// `params` with the fake's URL added.
fn with_url(f: &Fake, params: &str) -> String {
    let p = params.trim();
    let rest = p
        .strip_prefix('{')
        .and_then(|r| r.strip_suffix('}'))
        .unwrap_or(p)
        .trim();
    if rest.is_empty() {
        format!(r#"{{"urls": [{:?}]}}"#, f.url())
    } else {
        format!(r#"{{"urls": [{:?}], {rest}}}"#, f.url())
    }
}

fn fake_sink(f: &Fake, params: &str) -> ClickHouseSink {
    load_sink(&with_url(f, params)).unwrap()
}

fn fake_source(f: &Fake, params: &str) -> ClickHouseSource {
    load_source(&with_url(f, params)).unwrap()
}

fn row_of(id: i64, v: &str) -> Value {
    Value::Map(vec![
        Field::new("id", Value::Int(id)),
        Field::new("v", Value::String(v.into())),
    ])
}

fn key_of(id: i64) -> Value {
    Value::Map(vec![Field::new("id", Value::Int(id))])
}

fn mk(ns: &str, op: Option<Op>) -> Record {
    let mut r = Record::default();
    r.namespace = ns.into();
    r.op = op;
    r
}

/// The n-th change: an op on id with value v, committed at 1,700,000,000 + n seconds, its
/// position `{"n":n}` (fit's `rec`).
fn rec(n: i64, op: Op, id: i64, v: &str) -> Record {
    let mut r = mk("db.t", Some(op));
    r.key = key_of(id);
    r.commit_time = Some(Time::utc(1_700_000_000 + n, 0));
    r.position = Some(format!(r#"{{"n":{n}}}"#));
    if op == Op::Delete {
        r.before = row_of(id, v);
    } else {
        r.after = row_of(id, v);
    }
    r
}

fn arcs(recs: Vec<Record>) -> Vec<Arc<Record>> {
    recs.into_iter().map(Arc::new).collect()
}

fn write(s: &ClickHouseSink, recs: Vec<Record>) -> Result<(), WriteError> {
    s.write(&Ctx::new(), &arcs(recs))
}

// ---- clickhouse_test.go

#[test]
fn dedup_tokens() {
    let r = |pos: &str| {
        let mut r = Record::default();
        if !pos.is_empty() {
            r.position = Some(pos.into());
        }
        Arc::new(r)
    };
    let a = vec![r(r#"{"n":1}"#), r(""), r(r#"{"n":3}"#)];
    let b = vec![r(r#"{"n":1}"#), r(""), r(r#"{"n":3}"#)];
    let t = dedup_token("t", &a);
    assert!(t.is_some());
    assert_eq!(
        t,
        dedup_token("t", &b),
        "the same records make different tokens"
    );
    assert_ne!(t, dedup_token("u", &a));
    assert_ne!(t, dedup_token("t", &a[..2]));
    assert_ne!(t, dedup_token("t", &a[1..]));
    assert_eq!(dedup_token("t", &[r(""), r("")]), None);
    assert_eq!(dedup_token("t", &[]), None);
    // fit's bytes: the SHA-256 of "t\0eyJuIjoxfQ+0\0eyJuIjozfQ+0\03", its first 20 bytes in hex,
    // as a Go program of fit's DedupToken writes it.
    let want = {
        let sum = akio_crypto::hash::Sha256::digest(b"t\0eyJuIjoxfQ+0\0eyJuIjozfQ+0\x003");
        let mut s = String::from("fit-");
        for b in &sum[..20] {
            s.push_str(&format!("{b:02x}"));
        }
        s
    };
    assert_eq!(t.as_deref(), Some(want.as_str()));
    // A record before any with a position is placed after the first one with one.
    let c = vec![r(""), r(r#"{"n":2}"#)];
    let want = {
        let sum = akio_crypto::hash::Sha256::digest(b"t\0eyJuIjoyfQ-1\0eyJuIjoyfQ+0\x002");
        let mut s = String::from("fit-");
        for b in &sum[..20] {
            s.push_str(&format!("{b:02x}"));
        }
        s
    };
    assert_eq!(dedup_token("t", &c).as_deref(), Some(want.as_str()));
}

#[test]
fn literal_and_condition() {
    let key = Value::Map(vec![
        Field::new("id", Value::Int(-3)),
        Field::new("s", Value::String(r"it's \ a".into())),
        Field::new(
            "at",
            Value::Time(Time::utc(
                akit_observe::time::days_from_civil(2026, 1, 2) * 86_400 + 3 * 3600 + 4 * 60 + 5,
                6,
            )),
        ),
        Field::new("d", Value::Date(Date::new(2026, 1, 2))),
        Field::new("n", Value::Null),
        Field::new("a`b", Value::Decimal("1.50".into())),
    ]);
    let got = String::from_utf8(key_condition(&key).unwrap()).unwrap();
    let want = "(`id` = -3 AND `s` = 'it\\'s \\\\ a' AND `at` = parseDateTime64BestEffort('2026-01-02T03:04:05.000000006Z', 9) AND `d` = toDate('2026-01-02') AND `n` IS NULL AND `a\\`b` = 1.50)";
    assert_eq!(got, want);
    assert!(
        key_condition(&Value::Int(1)).is_err(),
        "a key that is no map"
    );
    assert!(key_condition(&Value::Map(vec![])).is_err(), "an empty key");
    assert_eq!(quote_name("db.t"), "`db`.`t`");
    assert_eq!(quote_name("t"), "`t`");
}

#[test]
fn to_values() {
    let t = |y: i64, mo: u32, d: u32, h: i64, mi: i64, s: i64, n: u32| {
        Value::Time(Time::utc(
            akit_observe::time::days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s,
            n,
        ))
    };
    for (typ, raw, want) in [
        ("Int64", "-5", Value::Int(-5)),
        (
            "UInt64",
            "18446744073709551615",
            Value::Uint(18_446_744_073_709_551_615),
        ),
        ("UInt64", r#""7""#, Value::Uint(7)),
        (
            "Int128",
            "170141183460469231731687303715884105727",
            Value::Decimal("170141183460469231731687303715884105727".into()),
        ),
        ("Decimal(10, 2)", "1.5", Value::Decimal("1.5".into())),
        ("Float64", "0.25", Value::Float(0.25)),
        ("Bool", "true", Value::Bool(true)),
        (
            "Date",
            r#""2026-03-04""#,
            Value::Date(Date::new(2026, 3, 4)),
        ),
        (
            "DateTime64(3, 'UTC')",
            r#""2026-03-04T05:06:07.123Z""#,
            t(2026, 3, 4, 5, 6, 7, 123_000_000),
        ),
        ("Nullable(String)", "null", Value::Null),
        (
            "LowCardinality(Nullable(String))",
            r#""x""#,
            Value::String("x".into()),
        ),
        (
            "FixedString(3)",
            r#""a\u0000\u0000""#,
            Value::String("a".into()),
        ),
        (
            "Array(Nullable(Int32))",
            "[1,null]",
            Value::Array(vec![Value::Int(1), Value::Null]),
        ),
        (
            "Map(String, UInt8)",
            r#"{"a": 1}"#,
            Value::Json(r#"{"a":1}"#.into()),
        ),
    ] {
        let raw = akit_config::value::parse(raw).unwrap();
        let got = to_value(typ, &raw);
        assert_eq!(got.as_ref(), Ok(&want), "{typ} {raw:?}");
    }
    let raw = akit_config::value::parse(r#""x""#).unwrap();
    assert!(to_value("Int8", &raw).is_err(), "no error for a bad number");
}

#[test]
fn parses_rows() {
    let body = "[\"id\", \"v\", \"__akit_0\"]\n[\"UInt64\", \"String\", \"String\"]\n[1, \"a\", \"1\"]\n[2, \"b\", \"2\"]\n";
    let rows = parse_rows(body.as_bytes(), &["id".into()]).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].fields.len(), 2);
    assert_eq!(
        rows[1].at[0],
        Bound {
            t: "UInt64".into(),
            v: "2".into()
        }
    );
    assert!(parse_rows(body.as_bytes(), &["nope".into()]).is_err());
}

#[test]
fn escapes_params() {
    assert_eq!(escape_param("a\tb\\c\n"), r"a\tb\\c\n");
    assert_eq!(escape_param("plain"), "plain");
    assert_eq!(escape_param("\r\0"), r"\r\0");
}

/// fit's `TestProvision`: the params refused, by akit-config or by the load.
#[test]
fn provision() {
    load_sink(r#"{"urls": ["http://ch:8123"]}"#).unwrap();
    for (sink, params, want) in [
        (true, r#"{"urls": ["ftp://x"]}"#, "not an http"),
        (
            true,
            r#"{"urls": ["http://x"], "plain": true}"#,
            "deletes must be delete or ignore",
        ),
        (
            true,
            r#"{"urls": ["http://x"], "settings": {"param_x": "1"}}"#,
            "connector's to set",
        ),
        (
            true,
            r#"{"urls": ["http://x"], "settings": {"query": "1"}}"#,
            "connector's to set",
        ),
        (
            true,
            r#"{"urls": ["http://x"], "table": "{nope}"}"#,
            "brace",
        ),
        (
            true,
            r#"{"urls": ["http://x"], "plain": true, "deletes": "ignore", "version_field": "v"}"#,
            "no version",
        ),
        // fit reports both: akit-config refuses the missing user, the load the variable.
        (
            true,
            r#"{"urls": ["http://x"], "password_env": "AKIT_TEST_CH_NONE"}"#,
            "needs username",
        ),
        (
            true,
            r#"{"urls": ["http://x"], "username": "u", "password_env": "AKIT_TEST_CH_NONE"}"#,
            "not set",
        ),
        (
            true,
            r#"{"urls": ["http://x"], "deletes": "maybe"}"#,
            "is not one of",
        ),
        (
            false,
            r#"{"urls": ["http://x"], "key": ["id"]}"#,
            "either table or query",
        ),
        (
            false,
            r#"{"urls": ["http://x"], "table": "t", "query": "SELECT 1", "key": ["id"]}"#,
            "either table or query",
        ),
        (
            false,
            r#"{"urls": ["http://x"], "table": "t", "key": ["id"], "snapshot": "never"}"#,
            "needs a cursor",
        ),
        (
            false,
            r#"{"urls": ["http://x"], "table": "t", "key": ["at"], "cursor": "at"}"#,
            "the cursor",
        ),
        (
            false,
            r#"{"urls": ["http://x"], "table": "t", "key": []}"#,
            "no key columns",
        ),
        (false, r#"{"urls": ["http://x"], "table": "t"}"#, "key"),
        (
            false,
            r#"{"urls": ["http://x"], "table": "t", "key": ["id"], "page_rows": 1000001}"#,
            "page_rows",
        ),
    ] {
        let err = if sink {
            load_sink(params).map(|_| ()).unwrap_err()
        } else {
            load_source(params).map(|_| ()).unwrap_err()
        };
        assert!(err.contains(want), "{params}: {err}, want {want:?}");
    }
    // The defaults.
    let c = source_conf(r#"{"urls": ["http://x"], "query": "SELECT 1", "key": ["id"]}"#).unwrap();
    assert_eq!(c.namespace(), "clickhouse");
    assert_eq!(c.page_rows(), 10_000);
    let c = source_conf(r#"{"urls": ["http://x"], "table": "db.t", "key": ["id"]}"#).unwrap();
    assert_eq!(c.namespace(), "db.t");
    let c = sink_conf(r#"{"urls": ["http://x/"]}"#).unwrap();
    assert_eq!(c.conn.urls, vec!["http://x".to_owned()]);
    assert_eq!(c.version_column(), "_version");
    assert_eq!(c.deleted_column(), "_deleted");
    assert_eq!(c.max_request_bytes(), 8 << 20);
}

// ---- fake_test.go

/// fit's `TestSinkWrites`.
#[test]
fn sink_writes() {
    let f = Fake::ok();
    let s = fake_sink(
        &f,
        r#"{"username": "u", "password_env": "AKIT_TEST_CH_PW", "database": "db0", "settings": {"async_insert": "1"}}"#,
    );
    assert!(s.parallel_writes());
    let mut del2 = mk("db.t", Some(Op::Delete));
    del2.key = key_of(2);
    del2.commit_time = Some(Time::utc(5, 0));
    let mut msg = mk("db.u", Some(Op::Message));
    msg.after = row_of(9, "m");
    write(
        &s,
        vec![
            rec(1, Op::Insert, 1, "a"),
            rec(2, Op::Update, 1, "b"),
            mk("db.t", Some(Op::Ddl)),
            rec(3, Op::Delete, 1, "b"),
            del2,
            msg,
        ],
    )
    .unwrap();
    let reqs = f.requests();
    assert_eq!(reqs.len(), 3, "the DDL record ends a run: {reqs:?}");
    let r = &reqs[0];
    assert!(reqs.iter().all(|r| r.target == "POST /"), "{reqs:?}");
    assert_eq!(r.sql, "INSERT INTO `db`.`t` FORMAT JSONEachRow");
    assert_eq!(r.get("async_insert"), "1");
    assert_eq!(r.get("database"), "db0");
    assert!(
        r.get("insert_deduplication_token").starts_with("fit-"),
        "{r:?}"
    );
    assert_eq!(r.auth, "Basic dTpzZWNyZXQ=");
    assert_eq!(r.get("date_time_input_format"), "best_effort");
    let lines = format!("{}{}", r.body, reqs[1].body);
    let want = [
        r#"{"id":1,"v":"a","_version":1700000001000000000,"_deleted":0}"#,
        r#"{"id":1,"v":"b","_version":1700000002000000000,"_deleted":0}"#,
        r#"{"id":1,"v":"b","_version":1700000003000000000,"_deleted":1}"#,
        r#"{"id":2,"_version":5000000000,"_deleted":1}"#,
    ];
    assert_eq!(lines.trim(), want.join("\n"));
    assert_eq!(reqs[2].sql, "INSERT INTO `db`.`u` FORMAT JSONEachRow");
    assert_eq!(reqs[2].get("insert_deduplication_token"), "");
    assert_eq!(
        reqs[2].body,
        "{\"id\":9,\"v\":\"m\",\"_version\":0,\"_deleted\":0}\n"
    );
    // The query as Go's url.Values.Encode writes it: sorted by name.
    let mut q = Query::new();
    q.insert("query".into(), "SELECT 1 + 1".into());
    q.insert("b".into(), "a&b=c".into());
    assert_eq!(crate::encode_query(&q), "b=a%26b%3Dc&query=SELECT+1+%2B+1");
}

/// fit's `TestSinkDeletesAndPlain`.
#[test]
fn sink_deletes_and_plain() {
    let f = Fake::ok();
    let s = fake_sink(
        &f,
        r#"{"deletes": "delete", "plain": true, "table": "x_{$namespace}"}"#,
    );
    write(
        &s,
        vec![
            rec(1, Op::Insert, 1, "a"),
            rec(2, Op::Delete, 1, "a"),
            rec(3, Op::Delete, 2, "a"),
            rec(4, Op::Insert, 3, "c"),
        ],
    )
    .unwrap();
    let reqs = f.requests();
    assert_eq!(reqs.len(), 3, "{reqs:?}");
    assert_eq!(reqs[0].get("insert_deduplicate"), "0");
    assert_eq!(reqs[0].get("insert_deduplication_token"), "");
    assert_eq!(reqs[0].body, "{\"id\":1,\"v\":\"a\"}\n");
    assert_eq!(
        reqs[1].sql,
        "DELETE FROM `x_db`.`t` WHERE (`id` = 1) OR (`id` = 2)"
    );
    // ignore
    let f2 = Fake::ok();
    let s2 = fake_sink(&f2, r#"{"deletes": "ignore"}"#);
    write(&s2, vec![rec(1, Op::Delete, 1, "a")]).unwrap();
    assert!(f2.requests().is_empty());
    // A delete whose key is no map fails for good.
    let mut bad = mk("t", Some(Op::Delete));
    bad.key = Value::Int(1);
    let err = write(&s, vec![bad]).unwrap_err();
    assert_eq!(err.index, Some(0));
    assert!(err.permanent, "{err}");
    // A failing DELETE.
    f.set(|_, _, _| (500, 999, "boom".into()));
    let err = write(
        &s,
        vec![rec(1, Op::Insert, 1, "a"), rec(2, Op::Delete, 1, "a")],
    )
    .unwrap_err();
    assert_eq!(err.index, Some(0));
    assert!(!err.permanent, "{err}");
    f.set(|_, sql, _| {
        if sql.starts_with("DELETE") {
            (500, 999, "boom".into())
        } else {
            (200, 0, String::new())
        }
    });
    let err = write(
        &s,
        vec![rec(1, Op::Insert, 1, "a"), rec(2, Op::Delete, 1, "a")],
    )
    .unwrap_err();
    assert_eq!(err.index, Some(1), "{err}");
}

/// fit's `TestSinkBuildErrors`: records the sink cannot make a row of fail for good, before any
/// request.
#[test]
fn sink_build_errors() {
    let f = Fake::ok();
    let s = fake_sink(&f, r#"{"max_request_bytes": 60}"#);
    let sv = fake_sink(&f, r#"{"version_field": "ver"}"#);
    let with = |ns: &str, op: Option<Op>, after: Value| {
        let mut r = mk(ns, op);
        r.after = after;
        r
    };
    for (s, r, want) in [
        (&s, mk("t", None), "operation"),
        (
            &s,
            with("", Some(Op::Insert), row_of(1, "a")),
            "table is empty",
        ),
        (&s, with("t", Some(Op::Insert), Value::Int(1)), "not a map"),
        (&s, mk("t", Some(Op::Delete)), "row before, or key"),
        (
            &s,
            with("t", Some(Op::Insert), row_of(1, &"x".repeat(100))),
            "max_request_bytes",
        ),
        (
            &s,
            with(
                "t",
                Some(Op::Insert),
                Value::Map(vec![Field::new("f", Value::Float(f64::NAN))]),
            ),
            "JSON number",
        ),
        (&sv, with("t", Some(Op::Insert), row_of(1, "a")), "no ver"),
        (
            &sv,
            with(
                "t",
                Some(Op::Insert),
                Value::Map(vec![Field::new("ver", Value::Int(-1))]),
            ),
            "not a uint",
        ),
    ] {
        let err = write(s, vec![r]).unwrap_err();
        assert!(
            err.permanent && err.error.contains(want),
            "{err}, want {want:?}"
        );
    }
    assert!(f.requests().is_empty(), "{:?}", f.requests());
    let sp = fake_sink(&f, r#"{"plain": true, "deletes": "ignore"}"#);
    let r = with(
        "t",
        Some(Op::Insert),
        Value::Map(vec![Field::new("f", Value::Float(f64::INFINITY))]),
    );
    assert!(
        write(&sp, vec![r]).is_err(),
        "an infinite float written plain"
    );
}

/// fit's `TestSinkVersions`.
#[test]
fn sink_versions() {
    let f = Fake::ok();
    let s = fake_sink(&f, r#"{"version_field": "ver"}"#);
    let at = Time::utc(20, 5);
    let one = |name: &str, v: Value| Value::Map(vec![Field::new(name, v)]);
    for (row, key, want) in [
        (one("ver", Value::Uint(7)), Value::Null, 7),
        (one("ver", Value::Int(8)), Value::Null, 8),
        (one("ver", Value::Time(at)), Value::Null, 20_000_000_005),
        (one("ver", Value::Null), one("ver", Value::Uint(3)), 3),
        (
            one("ver", Value::Date(Date::new(1970, 1, 2))),
            Value::Null,
            86_400_000_000_000,
        ),
    ] {
        let mut r = Record::default();
        r.key = key;
        assert_eq!(s.version(&r, &row), Ok(want));
    }
    // Without a commit time, a snapshot's row: 0, below any change.
    let plain = fake_sink(&f, "{}");
    assert_eq!(plain.version(&Record::default(), &Value::Null), Ok(0));
    let mut r = Record::default();
    r.commit_time = Some(at);
    assert_eq!(plain.version(&r, &Value::Null), Ok(20_000_000_005));
    // Before 1970: 0, as fit's max(UnixNano, 0).
    r.commit_time = Some(Time::utc(-5, 0));
    assert_eq!(plain.version(&r, &Value::Null), Ok(0));
}

/// fit's `TestSinkSplitsAndBadRows`: a batch past `max_request_bytes` in several inserts; a row
/// the server cannot parse fails alone, those before it written again.
#[test]
fn sink_splits_and_bad_rows() {
    let st = Arc::new(Mutex::new((String::new(), Vec::<String>::new())));
    let s2 = Arc::clone(&st);
    let f = Fake::answering(move |_, _, body| {
        let mut g = lock(&s2);
        g.1.push(body.to_owned());
        let n = g.1.len();
        let lines: Vec<&str> = body.trim().split('\n').collect();
        match g.0.as_str() {
            "row" => {
                for (i, l) in lines.iter().enumerate() {
                    if l.contains(r#""bad""#) {
                        return (
                            400,
                            27,
                            format!(
                                "Code: 27. DB::Exception: Cannot parse input: (at row {})",
                                i + 1
                            ),
                        );
                    }
                }
            }
            "norow" => return (400, 6, "Code: 6. Cannot parse text".into()),
            "again" => {
                if n > 1 {
                    return (500, 999, "down".into());
                }
                return (400, 27, "(at row 3)".into());
            }
            "first" => return (400, 27, "(at row 1)".into()),
            _ => {}
        }
        (200, 0, String::new())
    });
    let s = fake_sink(&f, r#"{"max_request_bytes": 150}"#);
    let batch: Vec<Record> = (0..6).map(|i| rec(i + 1, Op::Insert, i, "v")).collect();
    write(&s, batch.clone()).unwrap();
    assert_eq!(lock(&st).1.len(), 3);
    let whole = fake_sink(&f, "{}");
    for (mode, idx, permanent, n) in [
        ("row", 2, true, 2),
        ("norow", 0, true, 1),
        ("again", 0, false, 2),
        ("first", 0, true, 1),
    ] {
        {
            let mut g = lock(&st);
            g.0 = mode.into();
            g.1.clear();
        }
        let b = vec![
            rec(1, Op::Insert, 1, "v"),
            rec(2, Op::Insert, 2, "v"),
            rec(3, Op::Insert, 3, "bad"),
        ];
        let err = write(&whole, b).unwrap_err();
        let got = lock(&st).1.len();
        assert_eq!(
            (err.index, err.permanent, got),
            (Some(idx), permanent, n),
            "{mode}: {err}"
        );
    }
    lock(&st).0.clear();
    f.set(|_, _, _| (500, 241, "memory".into()));
    let err = write(&s, batch[..1].to_vec()).unwrap_err();
    assert!(!err.permanent, "{err}");
}

/// fit's `TestLiterals`.
#[test]
fn literals() {
    for (v, want) in [
        (Value::Null, "NULL"),
        (Value::Bool(true), "true"),
        (Value::Uint(5), "5"),
        (Value::Float(0.5), "0.5"),
        (Value::Bytes(b"a\x00\r".to_vec()), r"'a\0\r'"),
        (Value::Array(vec![Value::Int(1)]), "'[1]'"),
    ] {
        let mut b = Vec::new();
        literal(&mut b, &v).unwrap();
        assert_eq!(String::from_utf8(b).unwrap(), want, "{v:?}");
    }
    let mut b = Vec::new();
    assert!(literal(&mut b, &Value::Float(f64::NAN)).is_err(), "NaN");
    assert!(
        literal(&mut b, &Value::Array(vec![Value::Float(f64::NAN)])).is_err(),
        "NaN in an array"
    );
    assert!(
        key_condition(&Value::Map(vec![Field::new(
            "f",
            Value::Float(f64::INFINITY)
        )]))
        .is_err(),
        "an infinite key"
    );
    assert_eq!(
        clip("x".repeat(600).as_bytes()),
        format!("{}...", "x".repeat(500))
    );
    let e = ServerError {
        status: 500,
        code: 1,
        message: "m".into(),
    };
    assert_eq!(e.to_string(), "ClickHouse answered 500: m");
    assert_eq!(e.row(), 0);
    assert!(!e.data_error());
    let e = ServerError {
        status: 400,
        code: 1,
        message: "Cannot parse (at row x) and (at row 12)".into(),
    };
    assert_eq!(e.row(), 12);
    assert!(e.data_error());
}

/// fit's `TestConnParams`: the TLS files and the params' refusals.
#[test]
fn conn_params() {
    let dir = TempDir::new();
    let (cert, key) = tls::write_self_signed(&dir);
    let junk = dir.join("junk");
    std::fs::write(&junk, "junk").unwrap();
    load_sink(&format!(
        r#"{{"urls": ["https://x"], "ca_file": {cert:?}, "cert_file": {cert:?}, "key_file": {key:?}, "server_name": "akit"}}"#
    ))
    .unwrap();
    let none = dir.join("none");
    for (params, want) in [
        (r#""urls": []"#.to_owned(), "no URLs"),
        (
            r#""urls": ["http://x"], "password_env": "1bad", "username": "u""#.to_owned(),
            "not an environment variable",
        ),
        (
            r#""urls": ["http://x"], "password_env": "AKIT_TEST_CH_EMPTY""#.to_owned(),
            "needs username",
        ),
        (
            r#""urls": ["http://x"], "password_env": "AKIT_TEST_CH_EMPTY", "username": "u""#
                .to_owned(),
            "not set, or empty",
        ),
        (
            r#""urls": ["http://x"], "username": "a:b""#.to_owned(),
            "no ':'",
        ),
        (
            format!(r#""urls": ["http://x"], "ca_file": {none:?}"#),
            "no such file",
        ),
        (
            format!(r#""urls": ["http://x"], "ca_file": {junk:?}"#),
            "no PEM",
        ),
        (
            format!(r#""urls": ["http://x"], "cert_file": {cert:?}"#),
            "go together",
        ),
        (
            format!(r#""urls": ["http://x"], "cert_file": {junk:?}, "key_file": {junk:?}"#),
            "cert_file",
        ),
        (
            r#""urls": ["http://x"], "settings": {"a-b": "1"}"#.to_owned(),
            "not a setting",
        ),
    ] {
        let err = load_sink(&format!("{{{params}}}")).map(|_| ()).unwrap_err();
        assert!(
            err.to_lowercase().contains(&want.to_lowercase()),
            "{params}: {err}, want {want:?}"
        );
    }
}

/// fit's `TestConnFailover`: the URLs in turn while one fails to answer.
#[test]
fn conn_failover() {
    let (down, _) = closed_url();
    let busy = Fake::answering(|_, _, _| (503, 0, "busy".into()));
    let ok = Fake::answering(|_, _, _| (200, 0, "1\n".into()));
    let s = load_sink(&format!(
        r#"{{"urls": [{down:?}, {:?}, "{}/"]}}"#,
        busy.url(),
        ok.url()
    ))
    .unwrap();
    let mut q = Query::new();
    q.insert("query".into(), "SELECT 1".into());
    let b = s.conn().send(&Ctx::new(), &q, &[]).unwrap();
    assert_eq!(b, b"1\n");
    assert_eq!(s.conn().current(), 2);
    // The one that answered is asked first.
    s.conn().send(&Ctx::new(), &q, &[]).unwrap();
    assert_eq!(ok.requests().len(), 2);
    assert_eq!(busy.requests().len(), 1);
    // Every URL failing: the last error.
    let s2 = load_sink(&format!(r#"{{"urls": [{:?}, {down:?}]}}"#, busy.url())).unwrap();
    let err = s2.conn().send(&Ctx::new(), &Query::new(), &[]).unwrap_err();
    assert!(
        matches!(&err, Error::Failed(e) if e.contains("connect") || e.contains("refused")),
        "{err}"
    );
    let s3 = load_sink(&format!(r#"{{"urls": [{down:?}, {:?}]}}"#, busy.url())).unwrap();
    let err = s3.conn().send(&Ctx::new(), &Query::new(), &[]).unwrap_err();
    assert_eq!(err.server().map(|e| e.status), Some(503), "{err}");
    // A 4xx or 5xx other than 502 to 504 is the answer: no other URL is asked.
    let bad = Fake::answering(|_, _, _| (500, 241, "Code: 241. Memory limit".into()));
    let s4 = load_sink(&format!(r#"{{"urls": [{:?}, {:?}]}}"#, bad.url(), ok.url())).unwrap();
    let err = s4.conn().send(&Ctx::new(), &q, &[]).unwrap_err();
    assert_eq!(
        err.server(),
        Some(&ServerError {
            status: 500,
            code: 241,
            message: "Code: 241. Memory limit".into()
        })
    );
    // A context ended.
    let ctx = Ctx::new();
    ctx.cancel();
    let err = s.conn().send(&ctx, &q, &[]).unwrap_err();
    assert_eq!(err, Error::Failed(Stopped.to_string()));
}

/// A request the server never answers is given up once the `Ctx` is done: the stand-in cancels
/// it when the request comes.
#[test]
fn conn_cancelled_while_waiting() {
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    let stand = Stand::new(Arc::new(move |_: &stand::Req| {
        c2.cancel();
        Reply::Hang
    }));
    let s = load_sink(&format!(r#"{{"urls": [{:?}]}}"#, stand.url())).unwrap();
    let err = s
        .write(&ctx, &arcs(vec![rec(1, Op::Insert, 1, "a")]))
        .unwrap_err();
    assert!(err.error.contains("stopping"), "{err}");
    assert_eq!(ctx.hook_count(), 0);
    stand.release();
    // A dropped connection fails the request, and the write.
    let drop = Stand::new(Arc::new(|_: &stand::Req| Reply::Drop));
    let s = load_sink(&format!(r#"{{"urls": [{:?}]}}"#, drop.url())).unwrap();
    let err = write(&s, vec![rec(1, Op::Insert, 1, "a")]).unwrap_err();
    assert!(!err.permanent && err.error.contains(&drop.host()), "{err}");
}

/// fit's `TestConnTest`: `SELECT 1` in the database, and the source's table with `LIMIT 0`.
#[test]
fn conn_test() {
    let st = Arc::new(Mutex::new(("1\n".to_owned(), String::new())));
    let s2 = Arc::clone(&st);
    let f = Fake::answering(move |q, sql, _| {
        let g = lock(&s2);
        if sql == "SELECT 1" {
            if q.get("database").map(String::as_str) != Some("db") {
                return (
                    404,
                    81,
                    "Code: 81. DB::Exception: Database x does not exist".into(),
                );
            }
            return (200, 0, g.0.clone());
        }
        if sql == "SELECT * FROM (SELECT * FROM `t`) LIMIT 0"
            && q.get("date_time_output_format").map(String::as_str) == Some("iso")
        {
            if !g.1.is_empty() {
                return (404, 60, g.1.clone());
            }
            return (200, 0, String::new());
        }
        (400, 62, format!("unexpected {sql}"))
    });
    let ctx = Ctx::new();
    let sink = fake_sink(&f, r#"{"database": "db"}"#);
    let src = fake_source(&f, r#"{"database": "db", "table": "t", "key": ["id"]}"#);
    sink.test(&ctx).unwrap();
    src.test(&ctx).unwrap();
    let err = fake_sink(&f, "{}").test(&ctx).unwrap_err();
    assert!(err.contains("does not exist"), "{err}");
    lock(&st).1 = "Code: 60. DB::Exception: Table db.t does not exist".into();
    let err = src.test(&ctx).unwrap_err();
    assert!(err.contains("Table db.t does not exist"), "{err}");
    lock(&st).0 = "<html>".into();
    let err = src.test(&ctx).unwrap_err();
    assert!(err.contains("not ClickHouse"), "{err}");
}

/// The answers' header lines.
const PAGE_HEAD: &str = "[\"id\", \"c\", \"gone\", \"__akit_0\", \"__akit_1\"]\n[\"UInt64\", \"DateTime\", \"Bool\", \"String\", \"String\"]\n";

fn page_row(id: u32, gone: bool) -> String {
    format!("[{id}, \"2026-01-01T00:00:0{id}Z\", {gone}, \"2026-01-01 00:00:0{id}\", \"{id}\"]\n")
}

/// Collects a run's records.
fn collect(
    s: &ClickHouseSource,
    ctx: &Ctx,
    from: Option<&str>,
    once: bool,
) -> (Result<(), String>, Vec<Record>) {
    let got = Mutex::new(Vec::new());
    let emit = |r: Record| {
        lock(&got).push(r);
        Ok(())
    };
    let res = s.run(ctx, &Run::new(from.map(str::to_owned), once, "p", &emit));
    (res, got.into_inner().unwrap())
}

/// fit's `TestSourceRun`.
#[test]
fn source_run() {
    let pages = Arc::new(Mutex::new(vec![
        format!("{PAGE_HEAD}{}{}", page_row(1, false), page_row(2, true)),
        format!("{PAGE_HEAD}{}", page_row(3, false)),
    ]));
    let p2 = Arc::clone(&pages);
    let f = Fake::answering(move |_, _, _| {
        let mut g = lock(&p2);
        if g.is_empty() {
            return (200, 0, PAGE_HEAD.into());
        }
        (200, 0, g.remove(0))
    });
    let s = fake_source(
        &f,
        r#"{"table": "db.t", "key": ["id"], "cursor": "c", "deleted_column": "gone", "page_rows": 2, "poll_interval": "1ms", "settings": {"max_threads": "2"}}"#,
    );
    let (res, got) = collect(&s, &Ctx::new(), None, true);
    res.unwrap();
    assert_eq!(got.len(), 3);
    assert_eq!(got[1].op, Some(Op::Delete));
    assert!(got[1].after.is_null() && !got[1].before.is_null());
    assert_eq!(got[0].namespace, "db.t");
    assert_eq!(got[0].source, "clickhouse");
    assert_eq!(got[0].key, key_of_u(1));
    let three = Time::utc(
        akit_observe::time::days_from_civil(2026, 1, 1) * 86_400 + 3,
        0,
    );
    assert_eq!(got[2].commit_time, Some(three));
    assert_eq!(
        got[2].position.as_deref(),
        Some(r#"{"after":[{"t":"DateTime","v":"2026-01-01 00:00:03"},{"t":"UInt64","v":"3"}]}"#)
    );
    let reqs = f.requests();
    let q = &reqs[1];
    assert_eq!(q.get("param_a0"), "2026-01-01 00:00:02");
    assert_eq!(q.get("param_a1"), "2");
    assert_eq!(q.get("max_threads"), "2");
    assert!(
        q.sql.contains(
            "WHERE (`c`, `id`) > ({a0:DateTime}, {a1:UInt64}) ORDER BY `c`, `id` LIMIT 2"
        ),
        "{}",
        q.sql
    );
    assert!(
        q.sql.starts_with("SELECT *, toString(`c`) AS `__akit_0`, toString(`id`) AS `__akit_1` FROM (SELECT * FROM `db`.`t`) AS `__akit`"),
        "{}",
        q.sql
    );
    assert!(
        q.sql
            .ends_with("FORMAT JSONCompactEachRowWithNamesAndTypes")
    );
    for (k, v) in crate::values::READ_SETTINGS {
        assert_eq!(q.get(k), v);
    }
    // From a position, polling until the context ends: the stand-in cancels it at the sixth
    // request.
    let ctx = Ctx::new();
    f.cancel_at(6, &ctx);
    let (res, _) = collect(&s, &ctx, got[2].position.as_deref(), false);
    assert_eq!(res, Err(Stopped.to_string()));
    assert!(f.requests().len() >= 6);
    // Emit's error ends it.
    let f2 = Fake::answering(|_, _, _| (200, 0, format!("{PAGE_HEAD}{}", page_row(1, false))));
    let s2 = fake_source(&f2, r#"{"table": "db.t", "key": ["id"], "cursor": "c"}"#);
    let emit = |_: Record| Err(Stopped);
    let res = s2.run(&Ctx::new(), &Run::new(None, false, "p", &emit));
    assert_eq!(res, Err(Stopped.to_string()));
    // Bad positions and answers.
    for from in [
        "nope",
        r#"{"after":[{},{},{}]}"#,
        r#"{"after":[{"t":1}]}"#,
        "[]",
    ] {
        let (res, _) = collect(&s, &Ctx::new(), Some(from), true);
        assert!(res.is_err(), "{from}: no error");
    }
    f.set(|_, _, _| (500, 60, "no table".into()));
    let (res, _) = collect(&s, &Ctx::new(), None, true);
    assert!(res.unwrap_err().contains("no table"));
    // An answer whose row cannot be read.
    f.set(|_, _, _| (200, 0, format!("{PAGE_HEAD}[1, 2]\n")));
    let (res, _) = collect(&s, &Ctx::new(), None, true);
    assert!(res.unwrap_err().contains("a row"));
}

fn key_of_u(id: u64) -> Value {
    Value::Map(vec![Field::new("id", Value::Uint(id))])
}

/// The position's bytes are fit's, Go's `json.Marshal` of its struct (`<`, `>` and `&`
/// escaped), and it reads back fit's forms (members in any case, others ignored, null).
#[test]
fn position_bytes() {
    let at = vec![
        Bound {
            t: "String".into(),
            v: "a<b>&\"c\"\n".into(),
        },
        Bound {
            t: "UInt64".into(),
            v: "7".into(),
        },
    ];
    let p = crate::position_of(&at);
    assert_eq!(
        p,
        r#"{"after":[{"t":"String","v":"a\u003cb\u003e\u0026\"c\"\n"},{"t":"UInt64","v":"7"}]}"#
    );
    assert_eq!(crate::source::parse_position(&p, 2).unwrap(), at);
    assert_eq!(
        crate::source::parse_position(r#"{"After":[{"T":"UInt64","V":"1","x":2}],"y":1}"#, 1)
            .unwrap(),
        vec![Bound {
            t: "UInt64".into(),
            v: "1".into()
        }]
    );
    assert!(
        crate::source::parse_position(r#"{"after":null}"#, 1)
            .unwrap()
            .is_empty()
    );
    let err = crate::source::parse_position(&p, 1).unwrap_err();
    assert!(err.contains("the cursor or the key changed"), "{err}");
}

/// fit's `TestSourceWithoutCursor`.
#[test]
fn source_without_cursor() {
    let f = Fake::answering(|_, _, _| {
        (
            200,
            0,
            "[\"id\", \"v\", \"__akit_0\"]\n[\"Int64\", \"String\", \"String\"]\n[1, \"a\", \"1\"]\n"
                .into(),
        )
    });
    let s = fake_source(&f, r#"{"query": "SELECT * FROM t;", "key": ["id"]}"#);
    let (res, got) = collect(&s, &Ctx::new(), None, false);
    res.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].namespace, "clickhouse");
    assert_eq!(got[0].commit_time, None);
    let sql = &f.requests()[0].sql;
    assert!(
        sql.contains("FROM (SELECT * FROM t) AS `__akit` ORDER BY `id` LIMIT 10000"),
        "{sql}"
    );
}

/// fit's `TestSourceSnapshotNever`.
#[test]
fn source_snapshot_never() {
    let answer = Arc::new(Mutex::new(r#"[3, "9", "UInt64"]"#.to_owned()));
    let a2 = Arc::clone(&answer);
    let f = Fake::answering(move |_, sql, _| {
        if sql.contains("max(") {
            return (200, 0, lock(&a2).clone());
        }
        (
            200,
            0,
            "[\"id\", \"c\", \"__akit_0\", \"__akit_1\"]\n[\"UInt64\", \"Nullable(UInt64)\", \"String\", \"String\"]\n".into(),
        )
    });
    let s = fake_source(
        &f,
        r#"{"table": "t", "key": ["id"], "cursor": "c", "snapshot": "never"}"#,
    );
    let (res, _) = collect(&s, &Ctx::new(), None, true);
    res.unwrap();
    let reqs = f.requests();
    assert!(
        reqs[0].sql.starts_with(
            "SELECT count(), toString(max(`c`)), toTypeName(max(`c`)) FROM (SELECT * FROM `t`)"
        ),
        "{}",
        reqs[0].sql
    );
    let q = &reqs[1];
    assert_eq!(q.get("param_a0"), "9");
    assert!(q.sql.contains("WHERE `c` > {a0:UInt64}"), "{}", q.sql);
    *lock(&answer) = r#"[0, "0", "UInt64"]"#.into();
    let (res, _) = collect(&s, &Ctx::new(), None, true);
    res.unwrap();
    assert!(!f.requests()[3].sql.contains("WHERE"), "no rows: no bound");
    for a in ["[1]", r#"["x", "1", "UInt64"]"#, "nope"] {
        *lock(&answer) = a.into();
        let (res, _) = collect(&s, &Ctx::new(), None, true);
        assert!(res.is_err(), "{a}: no error");
    }
    f.set(|_, _, _| (500, 1, "down".into()));
    let (res, _) = collect(&s, &Ctx::new(), None, true);
    assert!(res.is_err());
}

/// fit's `TestSourceChunks`.
#[test]
fn source_chunks() {
    let skips = Arc::new(Mutex::new(vec![
        r#"["2", "UInt64", "a", "String"]"#.to_owned(),
        r#"["4", "UInt64", "b", "String"]"#.to_owned(),
        String::new(),
    ]));
    let s2 = Arc::clone(&skips);
    let one_row = "[\"id\", \"k\", \"__akit_0\", \"__akit_1\"]\n[\"UInt64\", \"String\", \"String\", \"String\"]\n[1, \"a\", \"1\", \"a\"]\n";
    let f = Fake::answering(move |_, sql, _| {
        if sql.contains("count()") {
            return (200, 0, "[5]".into());
        }
        if sql.contains("OFFSET") {
            let mut g = lock(&s2);
            if g.is_empty() {
                return (200, 0, String::new());
            }
            return (200, 0, g.remove(0));
        }
        (200, 0, one_row.into())
    });
    let s = fake_source(
        &f,
        r#"{"table": "t", "key": ["id", "k"], "chunk_rows": 2, "page_rows": 1}"#,
    );
    let ch = s.chunker().unwrap();
    let plan = ch.chunks(&Ctx::new()).unwrap();
    assert_eq!(plan.len(), 3, "{plan:?}");
    assert_eq!(plan[0].lo, None);
    assert_eq!(plan[2].hi, None);
    assert_eq!(plan[2].rows, 1);
    assert_eq!(plan[0].rows, 2);
    assert_eq!(plan[0].namespace, "t");
    assert_eq!(
        plan[1].lo.as_deref(),
        Some(r#"[{"t":"UInt64","v":"2"},{"t":"String","v":"a"}]"#)
    );
    assert_eq!(plan[0].hi, plan[1].lo);
    let skip_sql = f
        .requests()
        .into_iter()
        .filter(|r| r.sql.contains("OFFSET"))
        .collect::<Vec<_>>();
    assert!(
        skip_sql[1].sql.contains("SELECT toString(`id`), toTypeName(`id`), toString(`k`), toTypeName(`k`) FROM (SELECT * FROM `t`) AS `__akit` WHERE (`id`, `k`) >= ({l0:UInt64}, {l1:String}) ORDER BY `id`, `k` LIMIT 1 OFFSET 2 FORMAT JSONCompactEachRow"),
        "{}",
        skip_sql[1].sql
    );
    // A chunk from a position, its pages full until the stand-in cancels the read.
    let from = r#"{"after":[{"t":"UInt64","v":"2"},{"t":"String","v":"a"}]}"#;
    let ctx = Ctx::new();
    f.cancel_at(f.requests().len() + 20, &ctx);
    let mut n = 0;
    let res = ch.read_chunk(&ctx, &plan[1], Some(from), &mut |_| {
        n += 1;
        Ok(())
    });
    assert!(res.is_err() && n > 0, "{res:?} {n}");
    let reqs = f.requests();
    let last = &reqs[reqs.len() - 1];
    assert!(
        last.sql.contains("(`id`, `k`) > ({a0:UInt64}, {a1:String}) AND (`id`, `k`) >= ({l0:UInt64}, {l1:String}) AND (`id`, `k`) < ({h0:UInt64}, {h1:String})"),
        "{}",
        last.sql
    );
    f.set(|_, _, _| {
        (
            200,
            0,
            "[\"id\", \"k\", \"__akit_0\", \"__akit_1\"]\n[\"UInt64\", \"String\", \"String\", \"String\"]\n".into(),
        )
    });
    ch.read_chunk(&Ctx::new(), &plan[0], None, &mut |_| Ok(()))
        .unwrap();
    f.set(move |_, _, _| (200, 0, one_row.into()));
    let res = ch.read_chunk(&Ctx::new(), &plan[0], None, &mut |_| Err(Stopped));
    assert_eq!(res, Err(Stopped.to_string()));
    let bad = Chunk {
        lo: Some("x".into()),
        ..Chunk::default()
    };
    assert!(
        ch.read_chunk(&Ctx::new(), &bad, None, &mut |_| Ok(()))
            .is_err(),
        "a bad chunk"
    );
    let three = Chunk {
        lo: Some(r#"[{"t":"a","v":"1"},{"t":"a","v":"1"},{"t":"a","v":"1"}]"#.into()),
        ..Chunk::default()
    };
    assert!(
        ch.read_chunk(&Ctx::new(), &three, None, &mut |_| Ok(()))
            .is_err(),
        "bounds past the key"
    );
    assert!(
        ch.read_chunk(&Ctx::new(), &plan[0], Some("x"), &mut |_| Ok(()))
            .is_err(),
        "a bad position"
    );
    f.set(|_, _, _| (500, 1, "down".into()));
    assert!(
        ch.read_chunk(&Ctx::new(), &plan[0], None, &mut |_| Ok(()))
            .is_err()
    );
    // Plans that cannot be.
    f.clear();
    lock(&skips).clear();
    type A = Box<dyn Fn(&BTreeMap<String, String>, &str, &str) -> (u16, i64, String) + Send + Sync>;
    let cases: Vec<(A, bool)> = vec![
        (Box::new(|_, _, _| (200, 0, "[0]".into())), true),
        (Box::new(|_, _, _| (200, 0, "[1000000]".into())), false),
        (Box::new(|_, _, _| (200, 0, "x".into())), false),
        (Box::new(|_, _, _| (500, 1, "down".into())), false),
        (
            Box::new(|_, sql, _| {
                if sql.contains("OFFSET") {
                    (500, 1, "down".into())
                } else {
                    (200, 0, "[5]".into())
                }
            }),
            false,
        ),
        (
            Box::new(|_, sql, _| {
                if sql.contains("OFFSET") {
                    (200, 0, r#"["1"]"#.into())
                } else {
                    (200, 0, "[5]".into())
                }
            }),
            false,
        ),
    ];
    for (answer, ok) in cases {
        f.set(answer);
        let s1 = fake_source(&f, r#"{"table": "t", "key": ["id"], "chunk_rows": 1}"#);
        let plan = s1.chunker().unwrap().chunks(&Ctx::new());
        assert_eq!(plan.is_ok(), ok, "{plan:?}");
        if ok {
            assert!(plan.unwrap().is_empty());
        }
    }
    let s0 = fake_source(&f, r#"{"table": "t", "key": ["id"]}"#);
    assert_eq!(s0.chunker().unwrap().chunks(&Ctx::new()), Ok(Vec::new()));
}

/// fit's `TestParseRowsErrors`, and `truthy`.
#[test]
fn parse_rows_errors() {
    for body in [
        "[\"id\"]",
        "x\n[\"UInt64\"]\n",
        "[\"id\", \"__akit_0\"]\n[\"UInt64\", \"String\"]\nx\n",
        "[\"id\", \"__akit_0\"]\n[\"UInt64\", \"String\"]\n[\"x\", \"1\"]\n",
        "[\"id\", \"__akit_0\"]\n[\"UInt64\", \"String\"]\n[1, null]\n",
        "[\"id\", \"__akit_0\"]\n[\"UInt64\"]\n",
    ] {
        assert!(
            parse_rows(body.as_bytes(), &["id".into()]).is_err(),
            "{body:?}: no error"
        );
    }
    for (v, want) in [
        (Value::Int(1), true),
        (Value::Uint(2), true),
        (Value::Int(0), false),
        (Value::String("x".into()), false),
        (Value::Bool(false), false),
        (Value::Bool(true), true),
    ] {
        assert_eq!(truthy(&v), want, "{v:?}");
    }
}

/// fit's `TestToValueErrors`.
#[test]
fn to_value_errors() {
    for (typ, raw) in [
        ("UInt8", "-1"),
        ("Float64", r#""x""#),
        ("Bool", "1"),
        ("Date", "1"),
        ("Date", r#""x""#),
        ("DateTime", "1"),
        ("DateTime", r#""x""#),
        ("String", "1"),
        ("Array(Int8)", "{}"),
        ("Array(Int8)", r#"["x"]"#),
    ] {
        let raw = akit_config::value::parse(raw).unwrap();
        assert!(to_value(typ, &raw).is_err(), "{typ} {raw:?}: no error");
    }
    let raw = akit_config::value::parse(r#""inf""#).unwrap();
    assert_eq!(to_value("Float32", &raw), Ok(Value::Float(f64::INFINITY)));
    let raw = akit_config::value::parse(r#""-9""#).unwrap();
    assert_eq!(to_value("Int64", &raw), Ok(Value::Int(-9)));
    // A time with an offset keeps it.
    let raw = akit_config::value::parse(r#""2026-01-01T08:00:00+08:00""#).unwrap();
    assert_eq!(
        to_value("DateTime", &raw),
        Ok(Value::Time(Time {
            secs: akit_observe::time::days_from_civil(2026, 1, 1) * 86_400,
            nanos: 0,
            offset: 8 * 3600
        }))
    );
    let raw = akit_config::value::parse(r#""2026-02-30""#).unwrap();
    assert!(to_value("Date", &raw).is_err());
    let _ = Json::Null;
}

/// A pipeline writes through the registered sink, generate's records into the stand-in, and a
/// job of the registered source reads the stand-in's table in chunks into memory.
#[test]
fn registered_in_a_pipeline() {
    let f = Fake::ok();
    let dir = TempDir::new();
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"source": {{"module": "generate", "params": {{"records": 30}}}},
		"sinks": [{{"name": "ch", "sink": {{"module": "clickhouse", "params": {{"urls": [{:?}], "table": "db.t"}}}}, "batch": {{"max_records": 10, "max_wait": "1ms"}}}}]}}]}}}}"#,
        dir.join("state"),
        f.url()
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let opts = Options {
        registry: register(Registry::standard()),
        ..Options::default()
    };
    let st = run_pipeline(c.sync.as_ref().unwrap(), "p", opts, &Ctx::new()).unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    let reqs = f.requests();
    let rows: usize = reqs.iter().map(|r| r.body.lines().count()).sum();
    assert_eq!(rows, 30, "{reqs:?}");
    assert!(
        reqs.iter()
            .all(|r| r.sql == "INSERT INTO `db`.`t` FORMAT JSONEachRow")
    );
    assert!(
        reqs.iter()
            .all(|r| r.get("insert_deduplication_token").starts_with("fit-"))
    );

    // The source: a table of 5 rows, keyed by id, in chunks of 2.
    let table = Arc::new((1..=5u64).collect::<Vec<_>>());
    let t2 = Arc::clone(&table);
    let g = Fake::answering(move |q, sql, _| {
        if sql.contains("count()") {
            return (200, 0, format!("[{}]", t2.len()));
        }
        let lo: u64 = q.get("param_l0").map_or(0, |v| v.parse().unwrap());
        let after: u64 = q.get("param_a0").map_or(0, |v| v.parse().unwrap());
        let hi: u64 = q.get("param_h0").map_or(u64::MAX, |v| v.parse().unwrap());
        let rows: Vec<u64> = t2
            .iter()
            .copied()
            .filter(|&id| id >= lo && id > after && id < hi)
            .collect();
        if sql.contains("OFFSET 2") {
            return match rows.get(2) {
                Some(id) => (200, 0, format!(r#"["{id}", "UInt64"]"#)),
                None => (200, 0, String::new()),
            };
        }
        let limit: usize = sql
            .rsplit("LIMIT ")
            .next()
            .and_then(|r| r.split(' ').next())
            .unwrap()
            .parse()
            .unwrap();
        let mut body =
            String::from("[\"id\", \"v\", \"__akit_0\"]\n[\"UInt64\", \"String\", \"String\"]\n");
        for id in rows.iter().take(limit) {
            body.push_str(&format!("[{id}, \"v{id}\", \"{id}\"]\n"));
        }
        (200, 0, body)
    });
    let dir = TempDir::new();
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once", "job": {{"max_parallel": 2}},
		"source": {{"module": "clickhouse", "params": {{"urls": [{:?}], "table": "t", "key": ["id"], "chunk_rows": 2, "page_rows": 1}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": "ch-job"}}}}}}]}}]}}}}"#,
        dir.join("state"),
        g.url()
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let opts = Options {
        registry: register(Registry::standard()),
        ..Options::default()
    };
    let st = run_pipeline(c.sync.as_ref().unwrap(), "p", opts, &Ctx::new()).unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    let job = st.job.unwrap();
    assert_eq!(job.chunks.len(), 3, "{job:?}");
    assert_eq!(job.read, 5, "{job:?}");
}
