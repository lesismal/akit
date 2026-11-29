//! fit's `sync/elasticsearch` sink tests (`sink_test.go`, `client_test.go`, the sink's part of
//! `edges_test.go`), ported against a stand-in cluster on a port of 127.0.0.1 ([`stand`]); the
//! TLS options against an akio TLS server ([`tls`]); fit's interop tests (`test/sync`), which
//! need a real cluster, `#[ignore]`d ([`interop`]).
//!
//! Every wait has a deadline: the stand-in's connections time out, a hanging answer is released
//! when the test ends, and a test that waits on the sink cancels its `Ctx` on a condition the
//! stand-in sees, never after a time.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use akio_http::Method;
use akit_config::sync::SinkModule;
use akit_config::value::Value as Json;
use akit_sync::{
    Ctx, Field, Op, Options, Record, Registry, Sink, Stopped, Time, Value, WriteError, run_pipeline,
};

use super::{ElasticsearchSink, ITEM_ATTEMPTS, MAX_ID_BYTES, doc_id, register};
use stand::{Reply, Stand, closed_url};

mod interop;
mod source;
mod stand;
mod tls;

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids, so the sink's
/// secrets are read from this instead of the process's.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "AKIT_TEST_ES_PASSWORD" => Some("pw".into()),
        "AKIT_TEST_ES_KEY" => Some("a2V5".into()),
        other => std::env::var(other).ok(),
    }
}

/// A directory of the test's own, removed when it is dropped.
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-es-test-{}-{}",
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

type ItemFn = Arc<dyn Fn(&str, usize) -> u16 + Send + Sync>;

/// A cluster of one node keeping documents in memory, whose answers a test can change (fit's
/// `fakeES`).
#[derive(Default)]
struct FakeState {
    distribution: String,
    docs: BTreeMap<String, String>,
    routing: BTreeMap<String, String>,
    writes: Vec<String>,
    bulks: usize,
    queries: Vec<String>,
    auth: String,
    /// Answers the next `busy` bulks 429 whole.
    busy: usize,
    /// Answers an item by its index/_id and the times it was seen: 0 to apply it.
    item: Option<ItemFn>,
    seen: HashMap<String, usize>,
    /// Cancels the `Ctx` once this many bulks have come.
    cancel_at: Option<(usize, Ctx)>,
}

struct Fake {
    st: Arc<Mutex<FakeState>>,
    /// Drops the connection of every `_bulk`.
    drop_bulk: Arc<AtomicBool>,
    /// Drops the connection of every request.
    drop_all: Arc<AtomicBool>,
    stand: Stand,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn json_text(v: Option<&Json>) -> String {
    match v {
        Some(Json::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn quote(s: &str) -> String {
    let mut b = String::new();
    akit_sync::json::append_string(&mut b, s);
    b
}

impl FakeState {
    fn serve(&mut self, req: &stand::Req) -> Reply {
        self.auth = req.header("authorization").to_owned();
        if req.path == "/" {
            let dist = if self.distribution.is_empty() {
                String::new()
            } else {
                format!(r#", "distribution": {}"#, quote(&self.distribution))
            };
            return Reply::Answer(
                200,
                format!(
                    r#"{{"name": "n1", "version": {{"number": "8.19.3"{dist}}}, "tagline": "You Know, for Search"}}"#
                ),
            );
        }
        if req.path != "/_bulk"
            || req.method != "POST"
            || req.header("content-type") != "application/x-ndjson"
        {
            return Reply::Answer(400, "no".into());
        }
        self.bulks += 1;
        self.queries.push(req.query.clone());
        if let Some((n, ctx)) = &self.cancel_at {
            if self.bulks >= *n {
                ctx.cancel();
            }
        }
        if self.busy > 0 {
            self.busy -= 1;
            return Reply::Answer(429, "{\"status\": 429}\n".into());
        }
        let body = String::from_utf8_lossy(&req.body).into_owned();
        let mut lines = body.split('\n').filter(|l| !l.is_empty());
        let mut items = Vec::new();
        while let Some(line) = lines.next() {
            let Ok(Json::Object(head)) = akit_config::value::parse(line) else {
                return Reply::Answer(400, format!("not an action: {line}"));
            };
            for (action, meta) in head {
                let (index, mid) = (json_text(meta.get("_index")), json_text(meta.get("_id")));
                let id = if mid.is_empty() {
                    format!("{index}/auto-{}", self.docs.len())
                } else {
                    format!("{index}/{mid}")
                };
                let doc = if action == "delete" {
                    String::new()
                } else {
                    lines.next().unwrap_or_default().to_owned()
                };
                let seen = {
                    let n = self.seen.entry(id.clone()).or_insert(0);
                    *n += 1;
                    *n
                };
                let mut st = self.item.as_ref().map_or(0, |f| f(&id, seen));
                let exists = self.docs.contains_key(&id);
                if st == 0 {
                    st = if action == "delete" && !exists {
                        404
                    } else if action == "delete" {
                        self.docs.remove(&id);
                        200
                    } else if action == "create" && exists {
                        409
                    } else {
                        self.docs.insert(id.clone(), doc);
                        self.routing
                            .insert(id.clone(), json_text(meta.get("routing")));
                        201
                    };
                }
                if st < 300 {
                    self.writes.push(format!("{action} {id}"));
                }
                let mut res = format!(r#"{{"{action}": {{"_id": {}, "status": {st}"#, quote(&id));
                if st >= 300 {
                    res.push_str(&format!(
                        r#", "error": {{"type": "e{st}", "reason": "status {st}"}}"#
                    ));
                }
                items.push(res + "}}");
            }
        }
        Reply::Answer(
            200,
            format!(
                r#"{{"took": 1, "errors": true, "items": [{}]}}"#,
                items.join(",")
            ),
        )
    }
}

impl Fake {
    fn new() -> Fake {
        let st = Arc::new(Mutex::new(FakeState::default()));
        let drop_bulk = Arc::new(AtomicBool::new(false));
        let drop_all = Arc::new(AtomicBool::new(false));
        let (s, db, da) = (
            Arc::clone(&st),
            Arc::clone(&drop_bulk),
            Arc::clone(&drop_all),
        );
        let stand = Stand::new(Arc::new(move |req| {
            if da.load(Ordering::Acquire) || (req.path == "/_bulk" && db.load(Ordering::Acquire)) {
                return Reply::Drop;
            }
            lock(&s).serve(req)
        }));
        Fake {
            st,
            drop_bulk,
            drop_all,
            stand,
        }
    }

    fn url(&self) -> String {
        self.stand.url()
    }

    fn st(&self) -> std::sync::MutexGuard<'_, FakeState> {
        lock(&self.st)
    }

    fn doc(&self, id: &str) -> String {
        self.st().docs.get(id).cloned().unwrap_or_default()
    }

    fn set_item(&self, f: impl Fn(&str, usize) -> u16 + Send + Sync + 'static) {
        self.st().item = Some(Arc::new(f));
    }
}

/// The sink's config of `params`, or the config's error.
pub(crate) fn conf(params: &str) -> Result<akit_config::sync::ElasticsearchSink, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "elasticsearch", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::Elasticsearch(c) => Ok(c.clone()),
        other => panic!("{other:?}"),
    }
}

/// The sink of `params`, or the config's or the load's error (fit's `loadErr`).
fn load_err(params: &str) -> Result<ElasticsearchSink, String> {
    let c = conf(params)?;
    ElasticsearchSink::with_env(&c, &Registry::standard(), &env)
}

/// The sink of `params`, its backoff 1ms to 5ms (fit's tests' `backoffFirst` and
/// `backoffMost`).
pub(crate) fn load(params: &str) -> ElasticsearchSink {
    let mut s = load_err(params).unwrap();
    s.backoff = (Duration::from_millis(1), Duration::from_millis(5));
    s
}

fn row(id: i64, v: &str) -> Value {
    Value::Map(vec![
        Field::new("id", Value::Int(id)),
        Field::new("v", Value::String(v.into())),
    ])
}

/// 2026-11-08T23:30:00Z.
fn commit() -> Time {
    let days = akit_observe::time::days_from_civil(2026, 11, 8);
    Time::utc(days * 86_400 + 23 * 3600 + 30 * 60, 0)
}

/// A record of `ns` and `op`, its row `after`, no key.
pub(crate) fn mk(ns: &str, op: Option<Op>, after: Value) -> Record {
    let mut r = Record::default();
    r.namespace = ns.into();
    r.op = op;
    r.after = after;
    r
}

pub(crate) fn rec(op: Op, id: i64, v: &str) -> Record {
    let mut r = mk("shop.orders", Some(op), Value::Null);
    r.key = Value::Map(vec![Field::new("id", Value::Int(id))]);
    r.commit_time = Some(commit());
    if op == Op::Delete {
        r.before = row(id, v);
    } else {
        r.after = row(id, v);
    }
    r
}

fn batch(recs: Vec<Record>) -> Vec<Arc<Record>> {
    recs.into_iter().map(Arc::new).collect()
}

fn write(s: &ElasticsearchSink, recs: Vec<Record>) -> Result<(), WriteError> {
    s.write(&Ctx::new(), &batch(recs))
}

/// fit's `TestDocID`.
#[test]
fn doc_ids() {
    let cases = [
        (Value::Int(-5), "-5"),
        (Value::String("a:b".into()), "a:b"),
        (Value::Map(vec![Field::new("id", Value::Uint(7))]), "7"),
        (
            Value::Map(vec![
                Field::new("a", Value::String(r"x:y\z".into())),
                Field::new("b", Value::Int(2)),
            ]),
            r"x\:y\\z:2",
        ),
        (
            Value::Map(vec![
                Field::new("a", Value::Date(akit_sync::Date::new(2026, 1, 2))),
                Field::new("b", Value::Bytes(vec![0xff, 0])),
            ]),
            "2026-01-02:/wA=",
        ),
        (
            Value::Array(vec![Value::String("a".into()), Value::Int(1)]),
            r#"["a",1]"#,
        ),
    ];
    for (key, want) in cases {
        assert_eq!(doc_id(&key).as_deref(), Some(want), "{key:?}");
    }
    assert_eq!(doc_id(&Value::Null), None);
}

/// fit's `TestIDTextNotJSON`: a key JSON cannot say is its text.
#[test]
fn id_text_not_json() {
    let v = Value::Map(vec![Field::new("f", Value::Float(f64::INFINITY))]);
    let want = String::from_utf8_lossy(&akit_sync::text_of(&v)).into_owned();
    assert!(!want.is_empty());
    assert_eq!(crate::sink::id_text(&v), want);
}

/// fit's `TestIndexTemplate`.
#[test]
fn index_template() {
    let f = Fake::new();
    let s = load(&format!(
        r#"{{"urls": [{:?}], "index": "logs-{{namespace}}-{{yyyy.MM.dd}}-{{HH}}{{{{x", "time_zone": "Asia/Shanghai"}}"#,
        f.url()
    ));
    let now = Time::now();
    assert_eq!(
        s.index_of(&rec(Op::Insert, 1, "a"), &now),
        "logs-shop.orders-2026.11.09-07{x"
    );
    let mut r = rec(Op::Insert, 1, "a");
    r.commit_time = None;
    let now = Time::utc(akit_observe::time::days_from_civil(2025, 2, 3) * 86_400, 0);
    assert_eq!(s.index_of(&r, &now), "logs-shop.orders-2025.02.03-08{x");
    // yy, UTC by default, and the separators.
    let s = load(&format!(
        r#"{{"urls": [{:?}], "index": "x_{{yy_MM-dd}}"}}"#,
        f.url()
    ));
    assert_eq!(s.index_of(&rec(Op::Insert, 1, "a"), &now), "x_26_11-08");
    for bad in [
        r#""{namespace""#,
        r#""{yyyy/MM}""#,
        r#""{}""#,
        r#""{name}""#,
    ] {
        let e = load_err(&format!(r#"{{"urls": [{:?}], "index": {bad}}}"#, f.url())).unwrap_err();
        assert!(e.contains("index"), "{bad}: {e}");
    }
}

/// fit's `TestProvisionRefuses` and `TestConnRefuses`.
#[test]
fn provision_refuses() {
    let dir = TempDir::new();
    let junk = dir.join("junk.pem");
    std::fs::write(&junk, "not a certificate").unwrap();
    let cases = [
        (r#"{"urls": []}"#.to_owned(), "no URLs"),
        (r#"{}"#.to_owned(), "urls"),
        (
            r#"{"urls": ["ftp://x"]}"#.to_owned(),
            "not an http or https URL",
        ),
        (
            r#"{"urls": ["http://u:p@x"]}"#.to_owned(),
            "not an http or https URL",
        ),
        (
            r#"{"urls": ["http://x/?a=1"]}"#.to_owned(),
            "not an http or https URL",
        ),
        (
            r#"{"urls": ["http://x"], "username": "u"}"#.to_owned(),
            "go together",
        ),
        (
            r#"{"urls": ["http://x"], "username": "u", "password_env": "AKIT_TEST_ES_UNSET_7Q"}"#
                .to_owned(),
            "is not set",
        ),
        (
            r#"{"urls": ["http://x"], "username": "u", "api_key_env": "AKIT_TEST_ES_KEY"}"#
                .to_owned(),
            "not both",
        ),
        (
            r#"{"urls": ["http://x"], "api_key_env": "1X"}"#.to_owned(),
            "not an environment variable",
        ),
        (
            r#"{"urls": ["http://x"], "ca_file": "/nonexistent.pem"}"#.to_owned(),
            "nonexistent",
        ),
        (
            r#"{"urls": ["http://x"], "cert_file": "c.pem"}"#.to_owned(),
            "go together",
        ),
        (
            r#"{"urls": ["http://x"], "action": "update"}"#.to_owned(),
            "update",
        ),
        (
            r#"{"urls": ["http://x"], "max_request_bytes": -1}"#.to_owned(),
            "max_request_bytes",
        ),
        (r#"{"urls": ["http://x"], "bogus": 1}"#.to_owned(), "bogus"),
        (
            r#"{"urls": ["http://x"], "username": "a:b", "password_env": "AKIT_TEST_ES_PASSWORD"}"#
                .to_owned(),
            "no ':'",
        ),
        (
            format!(r#"{{"urls": ["http://x"], "ca_file": {junk:?}}}"#),
            "holds no PEM certificate",
        ),
        (
            format!(r#"{{"urls": ["http://x"], "cert_file": {junk:?}, "key_file": {junk:?}}}"#),
            "cert_file",
        ),
        (
            r#"{"urls": ["http://x"], "time_zone": "Nowhere/Zone"}"#.to_owned(),
            "Nowhere/Zone",
        ),
    ];
    for (params, want) in cases {
        match load_err(&params) {
            Ok(_) => panic!("{params}: loaded, want {want:?}"),
            Err(e) => assert!(e.contains(want), "{params}: {e}, want {want:?}"),
        }
    }
    // What loads: the defaults, and a trailing / dropped.
    let c = conf(r#"{"urls": ["https://es1:9200/", "http://es2/prefix"]}"#).unwrap();
    assert_eq!(c.urls, ["https://es1:9200", "http://es2/prefix"]);
    assert_eq!(c.timeout(), akit_config::sync::DEFAULT_ES_TIMEOUT);
    assert_eq!(
        c.max_request_bytes(),
        akit_config::sync::DEFAULT_ES_MAX_REQUEST_BYTES
    );
    assert_eq!(c.index, [akit_config::sync::EsIndexPart::Namespace]);
}

/// fit's `TestWrite`: inserts, updates and deletes, written again as a replay writes them, and
/// DDL, which is skipped; basic authentication, the ingest pipeline and routing.
#[test]
fn writes() {
    let f = Fake::new();
    let s = load(&format!(
        r#"{{"urls": [{:?}], "username": "elastic", "password_env": "AKIT_TEST_ES_PASSWORD", "pipeline": "p1", "routing": "v"}}"#,
        f.url()
    ));
    let mut upd = rec(Op::Update, 1, "a");
    upd.after = Value::Map(vec![
        Field::new("id", Value::Int(1)),
        Field::new("v", Value::String("a".into())),
        Field::new("n", Value::Float(1.5)),
    ]);
    let ddl = mk(
        "shop.orders",
        Some(Op::Ddl),
        Value::String("ALTER TABLE".into()),
    );
    let recs = vec![
        rec(Op::Insert, 1, "a"),
        rec(Op::Insert, 2, "b"),
        upd,
        ddl,
        rec(Op::Delete, 2, "b"),
        rec(Op::Delete, 3, "c"),
    ];
    for _ in 0..2 {
        write(&s, recs.clone()).unwrap();
    }
    assert_eq!(f.doc("shop.orders/1"), r#"{"id":1,"v":"a","n":1.5}"#);
    {
        let st = f.st();
        assert_eq!(st.docs.len(), 1, "{:?}", st.docs);
        assert_eq!(st.routing["shop.orders/1"], "a");
        assert_eq!(st.auth, "Basic ZWxhc3RpYzpwdw==");
        assert_eq!(
            st.queries[0],
            "filter_path=errors%2Citems.%2A.status%2Citems.%2A.error.type%2Citems.%2A.error.reason&pipeline=p1"
        );
    }
    // A message without a key gets an _id from the cluster; an update without one fails.
    let msg = mk("m", Some(Op::Message), row(9, "x"));
    let upd = mk("m", Some(Op::Update), row(9, "y"));
    let e = write(&s, vec![msg, upd]).unwrap_err();
    assert_eq!(e.index, Some(1), "{e}");
    assert!(e.permanent && e.error.contains("no key"), "{e}");
    assert_eq!(f.doc("m/auto-1"), r#"{"id":9,"v":"x"}"#);
}

/// The bulk's bytes are fit's: the action line as Go's `json.Marshal` writes a map (its keys
/// sorted, `<`, `>` and `&` escaped), and the row as plain JSON.
#[test]
fn bulk_bytes() {
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let b = Arc::clone(&bodies);
    let stand = Stand::new(Arc::new(move |req| {
        if req.path == "/" {
            return Reply::Answer(200, r#"{"version": {"number": "7.17.0"}}"#.into());
        }
        lock(&b).push(String::from_utf8_lossy(&req.body).into_owned());
        let n = req
            .body
            .split(|&c| c == b'\n')
            .filter(|l| l.starts_with(b"{\""))
            .count();
        let items = vec![r#"{"index": {"status": 201}}"#; n / 2 + n % 2];
        Reply::Answer(200, format!(r#"{{"items": [{}]}}"#, items.join(",")))
    }));
    let s = load(&format!(
        r#"{{"urls": [{:?}], "routing": "r", "index": "a<b>&{{namespace}}"}}"#,
        stand.url()
    ));
    let mut r = rec(Op::Insert, 1, "x");
    r.after = Value::Map(vec![
        Field::new("id", Value::Int(1)),
        Field::new("r", Value::String("k&1".into())),
        Field::new("b", Value::Bytes(vec![1, 2])),
        Field::new("t", Value::Time(Time::utc(0, 5))),
        Field::new("s", Value::String("<\u{2028}>".into())),
    ]);
    write(&s, vec![r]).unwrap();
    assert_eq!(
        lock(&bodies)[0],
        "{\"index\":{\"_id\":\"1\",\"_index\":\"a\\u003cb\\u003e\\u0026shop.orders\",\"routing\":\"k\\u00261\"}}\n\
         {\"id\":1,\"r\":\"k\\u00261\",\"b\":\"AQI=\",\"t\":\"1970-01-01T00:00:00.000000005Z\",\"s\":\"\\u003c\\u2028\\u003e\"}\n"
    );
    // A delete: the action line alone.
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, stand.url()));
    let mut d = rec(Op::Delete, 2, "y");
    d.key = Value::Map(vec![
        Field::new("a", Value::Int(2)),
        Field::new("b", Value::String("x".into())),
    ]);
    s.write(&Ctx::new(), &batch(vec![d])).ok();
    assert_eq!(
        lock(&bodies)[1],
        "{\"delete\":{\"_id\":\"2:x\",\"_index\":\"shop.orders\"}}\n"
    );
}

/// fit's `TestCreate`: a document already there counts as written.
#[test]
fn create() {
    let f = Fake::new();
    let s = load(&format!(
        r#"{{"urls": [{:?}], "action": "create", "index": "logs-{{yyyy.MM}}"}}"#,
        f.url()
    ));
    for _ in 0..2 {
        write(&s, vec![rec(Op::Insert, 1, "a"), rec(Op::Update, 1, "b")]).unwrap();
    }
    assert_eq!(f.doc("logs-2026.11/1"), r#"{"id":1,"v":"a"}"#);
}

/// fit's `TestOneBadDocument`: only the record the cluster refuses fails, permanently, at it;
/// those after it are written.
#[test]
fn one_bad_document() {
    let f = Fake::new();
    f.set_item(|id, _| if id == "shop.orders/3" { 400 } else { 0 });
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, f.url()));
    let e = write(&s, (0..6).map(|i| rec(Op::Insert, i, "v")).collect()).unwrap_err();
    assert_eq!(e.index, Some(3), "{e}");
    assert!(e.permanent && e.error.contains("e400: status 400"), "{e}");
    let st = f.st();
    assert_eq!((st.docs.len(), st.bulks), (5, 1));
}

/// fit's `TestItemsSentAgain`: items the cluster was busy or failing for are sent again, alone
/// and with the later writes of their documents, so that a document's last write stays last.
#[test]
fn items_sent_again() {
    let f = Fake::new();
    f.set_item(|id, seen| match (id, seen) {
        ("shop.orders/1", 0..=3) => 429,
        ("shop.orders/2", 1) => 503,
        _ => 0,
    });
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, f.url()));
    let recs = vec![
        rec(Op::Insert, 1, "a"),
        rec(Op::Insert, 2, "b"),
        rec(Op::Insert, 3, "c"),
        rec(Op::Update, 1, "a2"),
        rec(Op::Delete, 3, "c"),
    ];
    write(&s, recs.clone()).unwrap();
    assert_eq!(f.doc("shop.orders/1"), r#"{"id":1,"v":"a2"}"#);
    assert_eq!(f.doc("shop.orders/3"), "");
    assert_ne!(f.doc("shop.orders/2"), "");
    assert_eq!(
        f.st().writes.join(","),
        "index shop.orders/3,delete shop.orders/3,index shop.orders/2,index shop.orders/1,index shop.orders/1,index shop.orders/1"
    );
    // A 5xx that lasts fails the write at its record, after ITEM_ATTEMPTS.
    f.set_item(|id, _| if id == "shop.orders/2" { 500 } else { 0 });
    f.st().bulks = 0;
    let e = write(&s, recs).unwrap_err();
    assert_eq!(e.index, Some(1), "{e}");
    assert!(!e.permanent, "{e}");
    assert_eq!(f.st().bulks, ITEM_ATTEMPTS);
}

/// fit's `TestBusyCluster`: a cluster answering 429 to whole bulks is waited out, losing
/// nothing, and only while the pipeline runs.
#[test]
fn busy_cluster() {
    let f = Fake::new();
    f.st().busy = 8;
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, f.url()));
    write(&s, vec![rec(Op::Insert, 1, "a")]).unwrap();
    assert_eq!(f.st().bulks, 9);
    assert_ne!(f.doc("shop.orders/1"), "");
    // It waits only while the pipeline runs: stopped once the cluster has refused three more.
    let ctx = Ctx::new();
    {
        let mut st = f.st();
        st.busy = usize::MAX;
        st.cancel_at = Some((12, ctx.clone()));
    }
    let e = s
        .write(&ctx, &batch(vec![rec(Op::Insert, 2, "a")]))
        .unwrap_err();
    assert_eq!(e.error, Stopped.to_string(), "{e}");
    assert_eq!(f.st().bulks, 12);
}

/// fit's `TestBusyWarns`: a 429 that lasts, to whole bulks or to items, is logged as a warning
/// with the cluster's answer; a short one is not.
#[test]
fn busy_warns() {
    let warned = Arc::new(Mutex::new(Vec::<String>::new()));
    let f = Fake::new();
    let mut s = load(&format!(r#"{{"urls": [{:?}]}}"#, f.url()));
    let w = Arc::clone(&warned);
    s.warn = Arc::new(move |m| lock(&w).push(m.to_owned()));
    s.warn_every = Duration::from_millis(10);
    let got = || std::mem::take(&mut *lock(&warned)).join("\n");
    // Whole bulks: at least 1ms of backoff each, 30 times past 10ms.
    f.st().busy = 30;
    write(&s, vec![rec(Op::Insert, 1, "a")]).unwrap();
    let w = got();
    assert!(
        w.contains("answered 429 for") && w.contains(r#"{"status": 429}"#),
        "warned {w:?}"
    );
    // Items.
    f.set_item(|_, seen| if seen <= 30 { 429 } else { 0 });
    write(&s, vec![rec(Op::Insert, 2, "b")]).unwrap();
    let w = got();
    assert!(
        w.contains("answered 429 for") && w.contains("e429: status 429"),
        "warned {w:?}"
    );
    // A short 429 is not warned of.
    s.warn_every = Duration::from_secs(3600);
    f.st().busy = 2;
    write(&s, vec![rec(Op::Insert, 3, "c")]).unwrap();
    assert_eq!(got(), "");
}

/// fit's `TestFailover`: the next URL when one does not answer, or answers 503; a batch split
/// into bulks of `max_request_bytes`.
#[test]
fn failover() {
    let f = Fake::new();
    let down = Stand::answering(503, "down");
    let (closed, _) = closed_url();
    let s = load(&format!(
        r#"{{"urls": [{closed:?}, {:?}, {:?}], "max_request_bytes": 200}}"#,
        down.url(),
        f.url()
    ));
    let recs: Vec<Record> = (0..10).map(|i| rec(Op::Insert, i, "v")).collect();
    let ctx = Ctx::new();
    s.write(&ctx, &batch(recs.clone())).unwrap();
    // Each request's hook on the Ctx is taken back once it is answered.
    assert_eq!(ctx.hook_count(), 0);
    {
        let st = f.st();
        assert_eq!(st.docs.len(), 10);
        assert!(st.bulks >= 3, "{} bulks", st.bulks);
    }
    f.drop_all.store(true, Ordering::Release);
    let e = write(&s, recs).unwrap_err();
    assert_eq!(e.index, Some(0), "{e}");
    assert!(!e.permanent, "{e}");
}

/// fit's `TestOpenSearch`: told by the root endpoint, and refused an API key.
#[test]
fn open_search() {
    let f = Fake::new();
    f.st().distribution = "opensearch".into();
    let params = format!(
        r#"{{"urls": [{:?}], "api_key_env": "AKIT_TEST_ES_KEY"}}"#,
        f.url()
    );
    let s = load(&params);
    let e = write(&s, vec![rec(Op::Insert, 1, "a")]).unwrap_err();
    assert!(e.error.contains("no API keys"), "{e}");
    assert_eq!(e.index, None);
    f.st().distribution.clear();
    let s = load(&params);
    write(&s, vec![rec(Op::Insert, 1, "a")]).unwrap();
    assert_eq!(f.st().auth, "ApiKey a2V5");
    let info = s.conn().info(&Ctx::new()).unwrap();
    assert!(!info.open_search());
    assert_eq!(info.version, "8.19.3");
    // OpenSearch's distribution.
    f.st().distribution = "opensearch".into();
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, f.url()));
    let info = s.conn().info(&Ctx::new()).unwrap();
    assert!(info.open_search());
}

/// fit's `TestPipelineSkipsBadDocument`: a pipeline whose sink refuses a document for good:
/// on_error skip takes it at once, without the retries, and the rest is written.
#[test]
fn pipeline_skips_bad_document() {
    let f = Fake::new();
    f.set_item(|id, _| if id == "generate.records/10" { 400 } else { 0 });
    let dir = TempDir::new();
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once", "on_error": "skip",
		"retry": {{"max_attempts": 50, "backoff": "1s"}},
		"source": {{"module": "generate", "params": {{"records": 50}}}},
		"sinks": [{{"name": "es", "sink": {{"module": "elasticsearch", "params": {{"urls": [{:?}]}}}}, "batch": {{"max_records": 20, "max_wait": "1ms"}}}}]}}]}}}}"#,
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
    // A permanent refusal is not retried: the bad document was sent once.
    assert_eq!(f.st().seen["generate.records/10"], 1);
    // 50 records, a seventh of them deletes of documents never written.
    assert_eq!(f.st().docs.len(), 50 - 7 - 1);
    assert_eq!(st.job.as_ref().map(|j| j.failed), Some(1), "{st:?}");
}

/// The sink declares parallel writes, as fit's is a `ParallelSink`, and its client runs on the
/// registry's engine when the role gives one.
#[test]
fn parallel_and_the_roles_engine() {
    let f = Fake::new();
    let engine = akio::Engine::builder().client_threads(1).build().unwrap();
    engine.start().unwrap();
    let engine = Arc::new(engine);
    let reg = Registry::standard().engine(Arc::clone(&engine));
    let c = conf(&format!(r#"{{"urls": [{:?}]}}"#, f.url())).unwrap();
    let s = ElasticsearchSink::with_env(&c, &reg, &env).unwrap();
    assert!(s.parallel_writes());
    write(&s, vec![rec(Op::Insert, 1, "a")]).unwrap();
    assert_ne!(f.doc("shop.orders/1"), "");
    drop(s);
    engine.shutdown();
    engine.wait();
    // Made through the registry `akit` builds.
    let reg = register(Registry::standard());
    let cfg = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "elasticsearch", "params": {{"urls": [{:?}]}}}}}}]}}]}}}}"#,
            f.url()
        ),
        None,
    )
    .unwrap();
    akit_sync::check(cfg.sync.as_ref(), &reg).unwrap();
}

/// fit's `TestConnRoot`: what the root endpoint answers that is not a cluster's.
#[test]
fn conn_root() {
    let answer = Arc::new(Mutex::new((0u16, String::new())));
    let a = Arc::clone(&answer);
    let srv = Stand::new(Arc::new(move |_| {
        let (st, body) = lock(&a).clone();
        Reply::Answer(st, body)
    }));
    let s = load(&format!(
        r#"{{"urls": [{:?}], "api_key_env": "AKIT_TEST_ES_KEY"}}"#,
        srv.url()
    ));
    let long = "x".repeat(400);
    let cases = [
        (
            401,
            "no".to_owned(),
            "answered 401 (an OpenSearch cluster, which has no API keys, answers so to one): no"
                .to_owned(),
        ),
        (
            500,
            long.clone(),
            format!("answered 500: {}...", &long[..300]),
        ),
        (
            200,
            "<html>".to_owned(),
            "is not Elasticsearch's or OpenSearch's: <html>".to_owned(),
        ),
        (
            200,
            r#"{"version": {}}"#.to_owned(),
            "is not Elasticsearch's".to_owned(),
        ),
    ];
    for (st, body, want) in cases {
        *lock(&answer) = (st, body);
        let e = s.conn().info(&Ctx::new()).unwrap_err();
        assert!(e.contains(&want), "{st}: {e}, want {want:?}");
    }
}

/// fit's `TestConnStops`: requests whose `Ctx` ends, waiting or not yet sent, end; a request
/// every URL fails to answer fails with the last one's host.
#[test]
fn conn_stops() {
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    let arrived = Arc::new(AtomicUsize::new(0));
    let a = Arc::clone(&arrived);
    let hang = Stand::new(Arc::new(move |_| {
        a.fetch_add(1, Ordering::AcqRel);
        // The request is here and waits: the pipeline stops.
        c2.cancel();
        Reply::Hang
    }));
    let s = load(&format!(
        r#"{{"urls": [{:?}], "timeout": "1h"}}"#,
        hang.url()
    ));
    let e = s
        .conn()
        .send(&ctx, Method::Get, "/", "", &[], "")
        .unwrap_err();
    assert_eq!(e, Stopped.to_string());
    assert_eq!(arrived.load(Ordering::Acquire), 1);
    let e = s
        .conn()
        .send(&ctx, Method::Get, "/", "", &[], "")
        .unwrap_err();
    assert_eq!(e, Stopped.to_string());
    assert_eq!(arrived.load(Ordering::Acquire), 1, "sent though stopped");
    hang.release();
    let (closed, host) = closed_url();
    let s = load(&format!(r#"{{"urls": [{closed:?}]}}"#));
    let e = s
        .conn()
        .send(&Ctx::new(), Method::Get, "/", "", &[], "")
        .unwrap_err();
    assert!(e.starts_with(&format!("{host}: ")), "{e}");
}

/// fit's `TestBuildRefuses`: records the sink cannot make an item of are refused for good,
/// without a request.
#[test]
fn build_refuses() {
    let f = Fake::new();
    let s = load(&format!(
        r#"{{"urls": [{:?}], "max_request_bytes": 300}}"#,
        f.url()
    ));
    let routed = load(&format!(r#"{{"urls": [{:?}], "routing": "r"}}"#, f.url()));
    let mut no_key = rec(Op::Update, 1, "a");
    no_key.key = Value::Null;
    let mut long_id = rec(Op::Insert, 1, "a");
    long_id.key = Value::Map(vec![Field::new(
        "id",
        Value::String("i".repeat(MAX_ID_BYTES + 1)),
    )]);
    let mut not_map = rec(Op::Insert, 1, "a");
    not_map.after = Value::String("x".into());
    let mut nan = rec(Op::Insert, 1, "a");
    nan.after = Value::Map(vec![Field::new("f", Value::Float(f64::NAN))]);
    let big = rec(Op::Insert, 1, &"v".repeat(400));
    let no_op = mk("n", None, Value::Null);
    let cases: [(&ElasticsearchSink, Record, &str); 7] = [
        (&s, no_op, "a record of operation"),
        (&s, no_key, "has no key to make the _id of"),
        (&s, long_id, "more than 512"),
        (&s, not_map, "not a map to make a document of"),
        (&s, nan, "NaN"),
        (&s, big, "more than max_request_bytes"),
        (&routed, rec(Op::Insert, 1, "a"), "no r to route by"),
    ];
    for (sink, r, want) in cases {
        let e = write(sink, vec![r]).unwrap_err();
        assert_eq!(e.index, Some(0), "{e}");
        assert!(e.permanent && e.error.contains(want), "{e}, want {want:?}");
    }
    assert_eq!(f.st().bulks, 0);
    // A delete routed by its key.
    let mut del = rec(Op::Delete, 1, "a");
    del.key = Value::Map(vec![
        Field::new("id", Value::Int(1)),
        Field::new("r", Value::String("shard7".into())),
    ]);
    write(&routed, vec![del]).unwrap();
    assert_eq!(f.st().bulks, 1);
}

/// fit's `TestBulkFails`: bulks the sink cannot use fail the batch at its first record, to be
/// sent again.
#[test]
fn bulk_fails() {
    let answer = Arc::new(Mutex::new((0u16, String::new())));
    let a = Arc::clone(&answer);
    let srv = Stand::new(Arc::new(move |req| {
        if req.path == "/" {
            return Reply::Answer(200, r#"{"version": {"number": "8.19.3"}}"#.into());
        }
        match lock(&a).clone() {
            (0, _) => Reply::Drop,
            (st, body) => Reply::Answer(st, body),
        }
    }));
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, srv.url()));
    let cases = [
        (
            413,
            "too large",
            "_bulk answered 413: too large: lower max_request_bytes".to_owned(),
        ),
        (200, "nope", "_bulk's answer".to_owned()),
        (
            200,
            r#"{"errors": false, "items": []}"#,
            "_bulk answered 0 items for 2".to_owned(),
        ),
        (0, "", srv.host()),
    ];
    for (st, body, want) in cases {
        *lock(&answer) = (st, body.to_owned());
        let e = write(&s, vec![rec(Op::Insert, 1, "a"), rec(Op::Insert, 2, "b")]).unwrap_err();
        assert_eq!(e.index, Some(0), "{st}: {e}");
        assert!(
            !e.permanent && e.error.contains(&want),
            "{st}: {e}, want {want:?}"
        );
    }
}

/// fit's `TestSinkFailsAtRefused`: a bulk failing whole fails the batch at its first record not
/// written, with that record's own error when the cluster refused it for good before, else with
/// the bulk's.
#[test]
fn sink_fails_at_refused() {
    let f = Fake::new();
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, f.url()));
    // The root endpoint asked first, dropped: the node's error.
    let root = Stand::new(Arc::new(|_| Reply::Drop));
    let sr = load(&format!(r#"{{"urls": [{:?}]}}"#, root.url()));
    let e = write(&sr, vec![rec(Op::Insert, 1, "a")]).unwrap_err();
    assert!(e.error.contains(&root.host()), "root: {e}");
    f.drop_bulk.store(true, Ordering::Release);
    // An update without a key is refused before anything is sent.
    let upd = mk("m", Some(Op::Update), row(9, "y"));
    let e = write(&s, vec![upd, rec(Op::Insert, 1, "a")]).unwrap_err();
    assert_eq!(e.index, Some(0), "{e}");
    assert!(
        e.permanent && e.error.contains("no key"),
        "refused first: {e}"
    );
    // A 503 for the first item, then the bulk sending it again fails: the bulk's error, at it.
    f.drop_bulk.store(false, Ordering::Release);
    let db = Arc::clone(&f.drop_bulk);
    f.set_item(move |id, seen| {
        if id == "shop.orders/1" && seen == 1 {
            db.store(true, Ordering::Release);
            503
        } else {
            0
        }
    });
    let e = write(&s, vec![rec(Op::Insert, 1, "a"), rec(Op::Insert, 2, "b")]).unwrap_err();
    let msg = e.error.replace(&f.stand.host(), "");
    assert_eq!(e.index, Some(0), "{e}");
    assert!(!e.permanent && !msg.contains("503"), "sent again: {e}");
}

/// The sink stops waiting between items sent again once its `Ctx` is done.
#[test]
fn stops_between_items() {
    let f = Fake::new();
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    f.set_item(move |_, seen| {
        if seen >= 3 {
            c2.cancel();
        }
        429
    });
    let s = load(&format!(r#"{{"urls": [{:?}]}}"#, f.url()));
    let e = s
        .write(&ctx, &batch(vec![rec(Op::Insert, 1, "a")]))
        .unwrap_err();
    assert_eq!(e.error, Stopped.to_string(), "{e}");
    assert_eq!(f.st().seen["shop.orders/1"], 3);
}
