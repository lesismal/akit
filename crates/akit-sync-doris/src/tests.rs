//! fit's `sync/doris` tests (`sink_test.go`, `source_test.go`, `mini_test.go`), ported: the sink
//! against a stand-in frontend that redirects each load to a stand-in backend ([`stand`]), the
//! source against a fake connection and, through akit-sync-mysql's client, a small MySQL server
//! ([`source`]); fit's interop tests (`test/sync/olap_test.go`), which need Doris or StarRocks,
//! `#[ignore]`d ([`interop`]).
//!
//! Every wait has a deadline: the stand-in's connections time out, and a test that stops a run
//! cancels its `Ctx` on a condition the fake sees, never after a time.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::type_complexity
)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use akit_config::sync::{DorisSink as SinkConf, DorisSource as SourceConf, SinkModule};
use akit_sync::{
    Ctx, Date, Field, Op, Options, Origin, Record, Registry, Sink, Time, Value, run_pipeline,
};

use super::{DorisSink, LoadError, LoadResult, label, path_escape, register};
use crate::conn::{EXPECT_CONTINUE_TIMEOUT, Url};
use stand::{Continue, Reply, Stand};

mod interop;
mod source;
mod stand;

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids, so the secrets are
/// read from this instead of the process's.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "AKIT_TEST_DORIS_PW" => Some("secret".into()),
        "AKIT_TEST_DORIS_EMPTY" => Some(String::new()),
        other => std::env::var(other).ok(),
    }
}

/// A directory of the test's own, removed when it is dropped.
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-doris-test-{}-{}",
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

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A Stream Load the fake backend took.
#[derive(Debug, Clone)]
struct Load {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
    /// The body had not come with the head (it waited for `100 Continue`).
    held: bool,
    /// From the head to the body.
    waited: Duration,
}

impl Load {
    fn header(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map_or("", |(_, v)| v.as_str())
    }
}

type Answer = Arc<dyn Fn(&Load) -> Option<(u16, String)> + Send + Sync>;

#[derive(Default)]
struct FakeState {
    loads: Vec<Load>,
    labels: std::collections::HashSet<String>,
    answer: Option<Answer>,
}

/// A frontend that redirects each load to a backend, which keeps the loads and refuses a label
/// it loaded already, as Doris does; `answer`, when set, answers a load in place of that (fit's
/// `fakeDoris`). The frontend answers its redirect to the load's head, as Doris's does, never
/// reading a body; the backend answers `100 Continue`, or, made with [`Continue::Never`], never.
struct Fake {
    st: Arc<Mutex<FakeState>>,
    fe_down: Arc<AtomicBool>,
    fe: Stand,
    _be: Stand,
}

impl Fake {
    fn new() -> Fake {
        Fake::with(Continue::Send)
    }

    fn with(cont: Continue) -> Fake {
        let st = Arc::new(Mutex::new(FakeState::default()));
        let s = Arc::clone(&st);
        let be = Stand::with(
            Arc::new(move |req: &stand::Req| {
                let l = Load {
                    method: req.method.clone(),
                    path: req.path.clone(),
                    headers: req.headers.clone(),
                    body: String::from_utf8_lossy(&req.body).into_owned(),
                    held: req.held,
                    waited: req.waited,
                };
                let mut g = lock(&s);
                if req.header("authorization").is_empty() {
                    return Reply::Answer(401, Vec::new(), String::new());
                }
                if let Some(a) = g.answer.clone() {
                    if let Some((status, out)) = a(&l) {
                        return Reply::Answer(status, Vec::new(), out);
                    }
                }
                let label = req.header("label").to_owned();
                if !label.is_empty() && g.labels.contains(&label) {
                    return Reply::Answer(
                        200,
                        Vec::new(),
                        format!(
                            r#"{{"Status":"Label Already Exists","ExistingJobStatus":"FINISHED","Label":"{label}"}}"#
                        ),
                    );
                }
                g.labels.insert(label.clone());
                g.loads.push(l);
                Reply::Answer(
                    200,
                    Vec::new(),
                    format!(r#"{{"Status":"Success","Label":"{label}","NumberLoadedRows":1}}"#),
                )
            }),
            None,
            cont,
        );
        let be_url = be.url();
        let fe_down = Arc::new(AtomicBool::new(false));
        let down = Arc::clone(&fe_down);
        let down2 = Arc::clone(&fe_down);
        let redirect: stand::Head = Arc::new(move |req: &stand::Req| {
            if down2.load(Ordering::Acquire) {
                return Some(Reply::Drop);
            }
            Some(Reply::Answer(
                307,
                vec![(
                    "Location".into(),
                    format!(
                        "{}{}?",
                        be_url.replacen("http://", "http://root:@", 1),
                        req.path
                    ),
                )],
                String::new(),
            ))
        });
        let fe = Stand::with(
            Arc::new(move |req: &stand::Req| {
                if down.load(Ordering::Acquire) {
                    return Reply::Drop;
                }
                if req.path == "/api/health" {
                    return Reply::Answer(200, Vec::new(), r#"{"msg":"success","code":0}"#.into());
                }
                Reply::Answer(
                    200,
                    Vec::new(),
                    r#"{"Status":"Fail","Message":"There is no 100-continue header"}"#.into(),
                )
            }),
            Some(redirect),
            Continue::Send,
        );
        Fake {
            st,
            fe_down,
            fe,
            _be: be,
        }
    }

    fn set(&self, a: impl Fn(&Load) -> Option<(u16, String)> + Send + Sync + 'static) {
        lock(&self.st).answer = Some(Arc::new(a));
    }

    fn clear(&self) {
        lock(&self.st).answer = None;
    }

    fn got(&self) -> Vec<Load> {
        lock(&self.st).loads.clone()
    }

    fn url(&self) -> String {
        self.fe.url()
    }

    /// The loads the frontend answered on their heads, and the bytes of body it was sent all
    /// the same, once their connections are closed.
    fn fe_early(&self) -> (usize, usize) {
        self.fe.early_settled()
    }

    /// Takes the frontend down: its connections dropped, no new one taken.
    fn down(&mut self) {
        self.fe_down.store(true, Ordering::Release);
        self.fe.close();
    }
}

/// A config of one pipeline whose sink is `doris` with `params`.
pub(crate) fn sink_conf(params: &str) -> Result<SinkConf, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "doris", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::Doris(c) => Ok(c.clone()),
        other => panic!("{other:?}"),
    }
}

/// A config of one pipeline whose source is `doris` with `params`.
pub(crate) fn source_conf(params: &str) -> Result<SourceConf, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "doris", "params": {params}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].source {
        akit_config::sync::Source::Doris(c) => Ok(c.clone()),
        other => panic!("{other:?}"),
    }
}

/// The sink of the fake with `params` added to its URL and user (fit's `fakeSink`).
fn fake_sink(f: &Fake, params: &str) -> DorisSink {
    let mut p = format!(r#""urls": [{:?}], "username": "root""#, f.url());
    if !params.is_empty() {
        p.push_str(", ");
        p.push_str(params);
    }
    let s = DorisSink::with_env(
        &sink_conf(&format!("{{{p}}}")).unwrap(),
        &Registry::standard(),
        &env,
    )
    .unwrap();
    s.conn()
        .set_backoff(Duration::from_millis(1), Duration::from_millis(2));
    s
}

fn time(y: i64, mo: u32, d: u32, h: i64, mi: i64, s: i64, nanos: u32) -> Time {
    Time::utc(
        akit_observe::time::days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s,
        nanos,
    )
}

/// The n-th change: op on id with value v, at position n (fit's `rec`).
pub(crate) fn rec(table: &str, n: usize, op: Op, id: i64, v: &str) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = table.into();
    r.op = Some(op);
    r.key = Value::Map(vec![Field::new("id", Value::Int(id))]);
    r.commit_time = Some(Time::utc(1_700_000_000 + i64::try_from(n).unwrap(), 0));
    r.position = Some(format!(r#"{{"n":{n}}}"#));
    let row = Value::Map(vec![
        Field::new("id", Value::Int(id)),
        Field::new("v", Value::String(v.into())),
        Field::new("at", Value::Time(time(2026, 1, 2, 3, 4, 5, 6000))),
    ]);
    if op == Op::Delete {
        r.before = row;
    } else {
        r.after = row;
    }
    Arc::new(r)
}

fn record(ns: &str, op: Option<Op>, after: Value) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = ns.into();
    r.op = op;
    r.after = after;
    Arc::new(r)
}

/// fit's `TestLoadJSON`: a batch of two tables, a delete and a DDL: a load a table, through the
/// frontend's redirect, its columns named and its rows a line each; loaded again, refused as
/// already loaded and taken as done.
#[test]
fn load_json() {
    let f = Fake::new();
    let s = fake_sink(
        &f,
        r#""properties": {"strict_mode": "true"}, "time_zone": "Asia/Shanghai""#,
    );
    let batch = vec![
        rec("shop.orders", 1, Op::Insert, 1, "a"),
        rec("shop.orders", 2, Op::Delete, 2, "b"),
        rec("shop.other", 3, Op::Update, 3, "c\""),
        record("shop.orders", Some(Op::Ddl), Value::Null),
    ];
    s.write(&Ctx::new(), &batch).unwrap();
    let got = f.got();
    assert_eq!(got.len(), 2, "{got:?}");
    // Redirected on their heads, the loads' bodies went to the backend alone.
    assert_eq!(f.fe_early(), (2, 0));
    assert!(got.iter().all(|l| l.held), "{got:?}");
    let l = &got[0];
    assert_eq!(l.path, "/api/shop/orders/_stream_load");
    assert_eq!(l.method, "PUT");
    assert_eq!(l.header("format"), "json");
    assert_eq!(l.header("read_json_by_line"), "true");
    assert_eq!(l.header("columns"), "`id`,`v`,`at`,`__DORIS_DELETE_SIGN__`");
    assert_eq!(l.header("strict_mode"), "true");
    assert!(l.header("label").starts_with("fit_"), "{l:?}");
    assert_eq!(l.header("label").len(), 44);
    assert!(l.header("authorization").starts_with("Basic "));
    let want = "{\"id\":1,\"v\":\"a\",\"at\":\"2026-01-02 11:04:05.000006\",\"__DORIS_DELETE_SIGN__\":0}\n{\"id\":2,\"v\":\"b\",\"at\":\"2026-01-02 11:04:05.000006\",\"__DORIS_DELETE_SIGN__\":1}\n";
    assert_eq!(l.body, want);
    assert_eq!(got[1].header("columns"), "`id`,`v`,`at`");
    assert!(got[1].body.contains(r#""v":"c\"""#), "{}", got[1].body);
    // Loaded again: refused as already loaded, and taken as done.
    s.write(&Ctx::new(), &batch).unwrap();
    assert_eq!(f.got().len(), 2);
    s.test(&Ctx::new()).unwrap();
}

/// fit's `TestLoadStarRocksAndCSV`: StarRocks's JSON array, `__op` and `partial_update`; CSV with
/// its quoting, escapes and nulls, a delete of the key alone.
#[test]
fn load_starrocks_and_csv() {
    let f = Fake::new();
    let s = fake_sink(
        &f,
        r#""flavor": "starrocks", "partial_columns": true, "database": "shop", "table": "t_{$namespace}", "label_prefix": "p-1""#,
    );
    let mut del = Record::own(rec("a", 2, Op::Delete, 1, "x"));
    del.before = Value::Null;
    let batch = vec![rec("a", 1, Op::Insert, 1, "x"), Arc::new(del)];
    s.write(&Ctx::new(), &batch).unwrap();
    let l = &f.got()[0];
    assert_eq!(l.path, "/api/shop/t_a/_stream_load");
    assert_eq!(l.header("strip_outer_array"), "true");
    assert_eq!(l.header("partial_update"), "true");
    assert_eq!(l.header("columns"), "`id`,`v`,`at`,`__op`");
    assert!(l.header("label").starts_with("p-1_"), "{l:?}");
    assert_eq!(
        l.body,
        r#"[{"id":1,"v":"x","at":"2026-01-02 03:04:05.000006","__op":0},{"id":1,"__op":1}]"#
    );

    let c = fake_sink(&f, r#""format": "csv", "partial_columns": true"#);
    let row = Value::Map(vec![
        Field::new("id", Value::Int(7)),
        Field::new("s", Value::String(r#"a"b\c,d"#.into())),
        Field::new("n", Value::Null),
        Field::new("f", Value::Float(1.5)),
        Field::new("ok", Value::Bool(true)),
        Field::new("d", Value::Date(Date::new(2026, 3, 4))),
        Field::new("t", Value::Time(Time::utc(0, 0))),
        Field::new("x", Value::Bytes(vec![1])),
        Field::new("j", Value::Json(r#"{"a": 1}"#.into())),
        Field::new("dec", Value::Decimal("2.50".into())),
    ]);
    let mut r = Record::own(record("db.csv", Some(Op::Insert), row));
    r.position = Some(r#"{"n":1}"#.into());
    let mut del = Record::own(record("db.csv", Some(Op::Delete), Value::Null));
    del.key = Value::Map(vec![Field::new("id", Value::Int(8))]);
    c.write(&Ctx::new(), &[Arc::new(r), Arc::new(del)]).unwrap();
    let l = &f.got()[1];
    assert_eq!(l.header("format"), "csv");
    assert_eq!(l.header("enclose"), "\"");
    assert_eq!(l.header("escape"), "\\");
    assert_eq!(l.header("trim_double_quotes"), "true");
    assert_eq!(l.header("partial_columns"), "true");
    assert_eq!(
        l.header("columns"),
        "`id`,`s`,`n`,`f`,`ok`,`d`,`t`,`x`,`j`,`dec`,`__DORIS_DELETE_SIGN__`"
    );
    let want = "7,\"a\\\"b\\\\c,d\",\\N,1.5,true,\"2026-03-04\",\"1970-01-01 00:00:00\",\"AQ==\",\"{\\\"a\\\":1}\",2.50,0\n8,\\N,\\N,\\N,\\N,\\N,\\N,\\N,\\N,\\N,1\n";
    assert_eq!(l.body, want);
    // StarRocks's CSV null, which it unescapes first.
    let sr = fake_sink(&f, r#""format": "csv", "flavor": "starrocks""#);
    let mut n = Record::own(record(
        "db.t",
        Some(Op::Insert),
        Value::Map(vec![
            Field::new("id", Value::Int(1)),
            Field::new("n", Value::Null),
        ]),
    ));
    n.position = Some(r#"{"n":9}"#.into());
    sr.write(&Ctx::new(), &[Arc::new(n)]).unwrap();
    let l = &f.got()[2];
    assert_eq!(l.body, "1,\\\\N\n");
    assert_eq!(l.header("trim_double_quotes"), "");
}

/// fit's `TestBadRow`: a load the server refuses for its data is split until the row is found:
/// those before it loaded, it failing for good.
#[test]
fn bad_row() {
    let f = Fake::new();
    f.set(|l| {
        l.body.contains("\"bad\"").then(|| {
            (200, r#"{"Status":"Fail","Message":"[DATA_QUALITY_ERROR]too many filtered rows","NumberTotalRows":3,"NumberFilteredRows":1,"ErrorURL":"http://be/err"}"#.to_owned())
        })
    });
    let s = fake_sink(&f, "");
    let batch: Vec<Arc<Record>> = (1..=9)
        .map(|i| {
            rec(
                "d.t",
                i,
                Op::Insert,
                i as i64,
                if i == 7 { "bad" } else { "ok" },
            )
        })
        .collect();
    let err = s.write(&Ctx::new(), &batch).unwrap_err();
    assert_eq!(err.index, Some(6), "{err}");
    assert!(err.permanent, "{err}");
    assert!(err.error.contains("http://be/err"), "{err}");
    assert!(err.error.contains("1 of 3 rows"), "{err}");
    let n: usize = f.got().iter().map(|l| l.body.matches('\n').count()).sum();
    assert_eq!(n, 6, "rows loaded");
    // The bad row first: none loaded.
    let err = s.write(&Ctx::new(), &batch[6..8]).unwrap_err();
    assert_eq!(err.index, Some(0), "{err}");
    // Refused whole, but taken in halves.
    f.set(|l| {
        (l.body.matches('\n').count() > 2).then(|| {
            (
                200,
                r#"{"Status":"Fail","Message":"Reason: parse json failed"}"#.to_owned(),
            )
        })
    });
    s.write(&Ctx::new(), &batch[..4]).unwrap();
}

/// fit's `TestLoadAnswers`: Stream Load's answers, and the server's statuses.
#[test]
fn load_answers() {
    let mut f = Fake::new();
    let s = fake_sink(&f, "");
    let batch = vec![rec("d.t", 1, Op::Insert, 1, "a")];
    for (status, body, ok, permanent, want) in [
        (200, r#"{"Status":"Publish Timeout"}"#, true, false, ""),
        (
            200,
            r#"{"Status":"Label Already Exists","ExistingJobStatus":"VISIBLE"}"#,
            true,
            false,
            "",
        ),
        (
            200,
            r#"{"Status":"Label Already Exists","ExistingJobStatus":"RUNNING"}"#,
            false,
            false,
            "still running",
        ),
        (
            200,
            r#"{"Status":"Fail","Message":"unknown table"}"#,
            false,
            false,
            "unknown table",
        ),
        (
            200,
            r#"{"status":"FAILED","msg":"errCode = 2, detailMessage = denied"}"#,
            false,
            false,
            "denied",
        ),
        (200, "not json", false, false, "not Stream Load's"),
        (403, "denied", false, false, "403"),
        (500, "down", false, false, "500"),
    ] {
        f.set(move |_| Some((status, body.to_owned())));
        let res = s.write(&Ctx::new(), &batch);
        match res {
            Ok(()) => assert!(ok, "{status} {body}: passed"),
            Err(e) => {
                assert!(!ok, "{status} {body}: {e}");
                assert_eq!(e.index, Some(0), "{status} {body}: {e}");
                assert_eq!(e.permanent, permanent, "{status} {body}: {e}");
                assert!(e.error.contains(want), "{status} {body}: {e}");
            }
        }
    }
    f.clear();
    // A record without a position has no label: loaded again, it is loaded again.
    let mut nopos = Record::own(rec("d.t", 1, Op::Insert, 1, "a"));
    nopos.position = None;
    let nopos = Arc::new(nopos);
    s.write(&Ctx::new(), std::slice::from_ref(&nopos)).unwrap();
    s.write(&Ctx::new(), std::slice::from_ref(&nopos)).unwrap();
    let got = f.got();
    assert_eq!(got.len(), 2);
    assert_eq!(got[1].header("label"), "", "{:?}", got[1]);
    f.down();
    assert!(s.test(&Ctx::new()).is_err(), "a closed server passed");
}

/// A Stream Load waits for `100 Continue` (A332, fit's 1s): the frontend answers its redirect
/// to the head alone and is never sent the body; a backend that answers `100 Continue` gets the
/// body then, without the wait running out, and one that never does gets it once the wait has.
#[test]
fn expect_continue() {
    for cont in [Continue::Send, Continue::Never] {
        let f = Fake::with(cont);
        let s = fake_sink(&f, "");
        s.write(&Ctx::new(), &[rec("d.t", 1, Op::Insert, 1, "a")])
            .unwrap();
        let got = f.got();
        assert_eq!(got.len(), 1, "{cont:?}: {got:?}");
        let l = &got[0];
        assert_eq!(l.header("expect"), "100-continue", "{l:?}");
        assert!(l.held, "{cont:?}: the body came with the head");
        assert!(l.body.starts_with(r#"{"id":1,"#), "{cont:?}: {l:?}");
        let wait = EXPECT_CONTINUE_TIMEOUT;
        if cont == Continue::Send {
            assert!(
                l.waited < wait / 2,
                "the body came {:?} after 100 Continue",
                l.waited
            );
        } else {
            assert!(
                l.waited >= wait.saturating_sub(Duration::from_millis(100)),
                "the body came {:?} after the head, before the wait ran out",
                l.waited
            );
        }
        assert_eq!(f.fe_early(), (1, 0), "{cont:?}: the frontend's loads");
    }
}

/// A 5xx is sent again, five times in all, then fails for the pipeline to retry; a 503's
/// `Retry-After` is waited for, up to the backoff's most.
#[test]
fn retries() {
    let f = Fake::new();
    let s = fake_sink(&f, "");
    let n = Arc::new(AtomicU64::new(0));
    let c = Arc::clone(&n);
    f.set(move |_| {
        let k = c.fetch_add(1, Ordering::SeqCst);
        (k < 2).then(|| (503, "busy".to_owned()))
    });
    s.write(&Ctx::new(), &[rec("d.t", 1, Op::Insert, 1, "a")])
        .unwrap();
    assert_eq!(n.load(Ordering::SeqCst), 3, "two 503s, then the load");
    let c = Arc::clone(&n);
    c.store(0, Ordering::SeqCst);
    f.set(move |_| {
        c.fetch_add(1, Ordering::SeqCst);
        Some((500, "down".to_owned()))
    });
    let err = s
        .write(&Ctx::new(), &[rec("d.t", 2, Op::Insert, 2, "a")])
        .unwrap_err();
    assert!(!err.permanent && err.error.contains("500"), "{err}");
    assert_eq!(n.load(Ordering::SeqCst), 5);
}

/// fit's `TestRecordErrors`: records the sink cannot load fail for good; deletes ignored; runs
/// cut at `max_request_bytes`.
#[test]
fn record_errors() {
    let f = Fake::new();
    let s = fake_sink(&f, r#""max_request_bytes": 200"#);
    let map = |fs: Vec<Field>| Value::Map(fs);
    for (r, want) in [
        (
            record("nodb", Some(Op::Insert), map(vec![])),
            "has no database",
        ),
        (
            record("d.", Some(Op::Insert), map(vec![])),
            "no table's name",
        ),
        (record("d.t", None, map(vec![])), "operation"),
        (record("d.t", Some(Op::Insert), Value::Int(1)), "not a map"),
        (
            record(
                "d.t",
                Some(Op::Insert),
                map(vec![Field::new("a,b", Value::Int(1))]),
            ),
            "cannot be named",
        ),
        (
            record(
                "d.t",
                Some(Op::Insert),
                map(vec![Field::new("a", Value::String("x".repeat(300)))]),
            ),
            "max_request_bytes",
        ),
        (
            record(
                "d.t",
                Some(Op::Insert),
                map(vec![Field::new("f", Value::Float(f64::NAN))]),
            ),
            "not a JSON number",
        ),
    ] {
        let err = s.write(&Ctx::new(), &[Arc::clone(&r)]).unwrap_err();
        assert!(err.permanent && err.index == Some(0), "{r:?}: {err}");
        assert!(err.error.contains(want), "{r:?}: {err}, want {want:?}");
    }
    let c = fake_sink(&f, r#""format": "csv""#);
    for v in [
        Value::Float(f64::NAN),
        Value::Array(vec![Value::Float(f64::NAN)]),
    ] {
        let r = record("d.t", Some(Op::Insert), map(vec![Field::new("f", v)]));
        let err = c.write(&Ctx::new(), &[r]).unwrap_err();
        assert!(err.permanent && err.index == Some(0), "{err}");
    }
    let ign = fake_sink(&f, r#""deletes": "ignore""#);
    ign.write(&Ctx::new(), &[rec("d.t", 1, Op::Delete, 1, "x")])
        .unwrap();
    assert_eq!(f.got().len(), 0);
    // Runs are cut at max_request_bytes, each a load.
    let small = fake_sink(&f, r#""max_request_bytes": 100"#);
    small
        .write(
            &Ctx::new(),
            &[
                rec("d.t", 1, Op::Insert, 1, "x"),
                rec("d.t", 2, Op::Insert, 2, "x"),
            ],
        )
        .unwrap();
    assert_eq!(f.got().len(), 2);
}

/// fit's `TestSinkProvisionErrors`, those of its checks made when the sink loads: the password's
/// variable and the time zone.
#[test]
fn sink_load_errors() {
    for (p, want) in [
        (
            r#"{"urls": ["http://x"], "username": "u", "time_zone": "Nowhere/None"}"#,
            "time_zone",
        ),
        (
            r#"{"urls": ["http://x"], "username": "u", "password_env": "AKIT_TEST_DORIS_EMPTY"}"#,
            "not set, or empty",
        ),
        (
            r#"{"urls": ["http://x"], "username": "u", "ca_file": "/nonexistent/ca.pem"}"#,
            "ca_file",
        ),
    ] {
        let err =
            DorisSink::with_env(&sink_conf(p).unwrap(), &Registry::standard(), &env).unwrap_err();
        assert!(err.contains(want), "{p}: {err}, want {want:?}");
    }
    let s = DorisSink::with_env(
        &sink_conf(
            r#"{"urls": ["http://x"], "username": "u", "password_env": "AKIT_TEST_DORIS_PW"}"#,
        )
        .unwrap(),
        &Registry::standard(),
        &env,
    );
    assert!(s.is_ok());
}

fn with_origin(r: &Arc<Record>, stream: &str, n: [u64; 4]) -> Record {
    let mut o = Record::own(Arc::clone(r));
    o.origin = Origin {
        stream: stream.into(),
        n,
    };
    o
}

/// fit's `TestLabel`: labels of the same records are the same, of others not; a record without
/// a position is placed by its neighbours; a record with an origin is labelled by it.
#[test]
fn labels() {
    let a = rec("d.t", 1, Op::Insert, 1, "a");
    let b = rec("d.t", 2, Op::Insert, 2, "b");
    let none = Arc::new(Record::default());
    let l1 = label("fit", "d", "t", &[Arc::clone(&a), Arc::clone(&b)]).unwrap();
    assert_eq!(
        Some(&l1),
        label("fit", "d", "t", &[Arc::clone(&a), Arc::clone(&b)]).as_ref()
    );
    assert_ne!(
        Some(&l1),
        label("fit", "d", "t", &[Arc::clone(&a)]).as_ref()
    );
    assert_ne!(
        Some(&l1),
        label("fit", "d", "u", &[Arc::clone(&a), Arc::clone(&b)]).as_ref()
    );
    // The checkpoint's lineage changes the label; none keeps it as it was.
    let mut la = (*a).clone();
    la.set_lineage(Some("abc"));
    let la = Arc::new(la);
    assert_ne!(
        Some(&l1),
        label("fit", "d", "t", &[Arc::clone(&la), Arc::clone(&b)]).as_ref()
    );
    assert_eq!(label("fit", "d", "t", &[Arc::clone(&none)]), None);
    assert!(label("fit", "d", "t", &[Arc::clone(&none), Arc::clone(&a)]).is_some());
    assert!(label("fit", "d", "t", &[Arc::clone(&a), Arc::clone(&none)]).is_some());
    // A record with an origin is labelled by it, at whatever position.
    let o1 = with_origin(&a, "orders", [1, 7, 0, 0]);
    let o2 = with_origin(&b, "orders", [2, 3, 0, 0]);
    let l2 = label(
        "fit",
        "d",
        "t",
        &[Arc::new(o1.clone()), Arc::new(o2.clone())],
    )
    .unwrap();
    let (mut p1, mut p2) = (o1, o2);
    p1.position = Some(r#"{"x":1}"#.into());
    p2.position = None;
    assert_ne!(l2, l1);
    assert_eq!(l2, FIT_LABEL_ORIGINS);
    assert_eq!(
        Some(l2),
        label("fit", "d", "t", &[Arc::new(p1), Arc::new(p2)])
    );
    // fit's own labels of these records (syncdoris.Label, by a Go program of fit's).
    assert_eq!(l1, FIT_LABEL_AB);
    assert_eq!(
        label("p-1", "shop", "t_a", &[Arc::clone(&b)]).as_deref(),
        Some(FIT_LABEL_B)
    );
}

/// `syncdoris.Label("fit", "d", "t", [rec 1, rec 2])` as fit computes it.
const FIT_LABEL_AB: &str = "fit_0f16fcff65cbf18ed8ad4c77b9f706e5a29d0e6b";
/// `syncdoris.Label("p-1", "shop", "t_a", [rec 2])` as fit computes it.
const FIT_LABEL_B: &str = "p-1_19b7592caccc388dac608b11eca3e668a954097d";
/// `syncdoris.Label("fit", "d", "t", [rec 1, rec 2])` of the records with origins.
const FIT_LABEL_ORIGINS: &str = "fit_e9cec50a3e06b60e2f7db7e5fe7f16a2528dc5ce";

/// Go's `url.PathEscape`, and redirects' URLs as Go's `url.Parse` resolves them.
#[test]
fn urls() {
    assert_eq!(path_escape("a b/c?d;e,f"), "a%20b%2Fc%3Fd%3Be%2Cf");
    assert_eq!(path_escape("x$&+:=@-_.~"), "x$&+:=@-_.~");
    assert_eq!(path_escape("中"), "%E4%B8%AD");
    let u = Url::parse("http://fe:8030/api/d/t/_stream_load").unwrap();
    let r = |l: &str| {
        u.resolve(l)
            .map(|x| format!("{}://{}{}", x.scheme, x.host, x.path))
    };
    assert_eq!(
        r("http://be:8040/api/d/t/_stream_load?x=1").as_deref(),
        Some("http://be:8040/api/d/t/_stream_load?x=1")
    );
    assert_eq!(r("//be:8040/p").as_deref(), Some("http://be:8040/p"));
    // A frontend's Location names the user, which the request's Authorization stands for.
    assert_eq!(
        r("http://root:@127.0.0.1:8040/api/d/t/_stream_load?").as_deref(),
        Some("http://127.0.0.1:8040/api/d/t/_stream_load?")
    );
    assert_eq!(r("//u:p@be/x").as_deref(), Some("http://be/x"));
    assert_eq!(r("/q").as_deref(), Some("http://fe:8030/q"));
    assert_eq!(r("q").as_deref(), Some("http://fe:8030/api/d/t/q"));
    assert_eq!(r("ftp://x/y"), None);
    assert_eq!(r(""), None);
    assert!(Url::parse("http://").is_none());
    assert!(Url::parse("http://u@h/").is_none());
}

/// A redirect from https to http is refused rather than followed, which would send the
/// credentials in the clear; one to a URL that is not http is refused too.
#[test]
fn redirects_refused() {
    let to = Arc::new(Mutex::new(String::new()));
    let t = Arc::clone(&to);
    let fe = Stand::new(Arc::new(move |_: &stand::Req| {
        Reply::Answer(
            307,
            vec![("Location".into(), lock(&t).clone())],
            String::new(),
        )
    }));
    let s = DorisSink::with_env(
        &sink_conf(&format!(r#"{{"urls": [{:?}], "username": "u"}}"#, fe.url())).unwrap(),
        &Registry::standard(),
        &env,
    )
    .unwrap();
    s.conn()
        .set_backoff(Duration::from_millis(1), Duration::from_millis(2));
    *lock(&to) = "ftp://x/y".into();
    let err = s
        .write(&Ctx::new(), &[rec("d.t", 1, Op::Insert, 1, "a")])
        .unwrap_err();
    assert!(err.error.contains("not an http or https URL"), "{err}");
    // Redirected again and again: past the most followed, the redirect is the answer.
    *lock(&to) = "/again".into();
    let err = s
        .write(&Ctx::new(), &[rec("d.t", 1, Op::Insert, 1, "a")])
        .unwrap_err();
    assert!(err.error.contains("answered 307"), "{err}");
}

/// Stream Load's answers as Go's `encoding/json` reads them: names in any case.
#[test]
fn load_results() {
    let r = LoadResult::parse(
        br#"{"status":"Fail","Msg":"m","NumberFilteredRows":2,"ErrorURL":"u","msg":"exact"}"#,
    )
    .unwrap();
    assert_eq!(
        (r.status.as_str(), r.msg.as_str(), r.filtered_rows),
        ("Fail", "exact", 2)
    );
    assert!(LoadResult::parse(b"[1]").is_none());
    let e = LoadError::Load {
        label: "l".into(),
        result: Box::new(r),
        running: false,
    };
    assert!(e.data_error());
    assert!(e.to_string().contains("2 of 0 rows filtered"), "{e}");
    assert!(!LoadError::Other("x".into()).data_error());
}

/// A pipeline loads generate's records through the registered sink and the stand-in's
/// redirect: every record once, in loads labelled from their positions.
#[test]
fn registered_in_a_pipeline() {
    let f = Fake::new();
    let dir = TempDir::new();
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"source": {{"module": "generate", "params": {{"records": 30, "namespace": "d.t"}}}},
		"sinks": [{{"name": "d", "sink": {{"module": "doris", "params": {{"urls": [{:?}], "username": "root"}}}}, "batch": {{"max_records": 10, "max_wait": "1ms"}}}}]}}]}}}}"#,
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
    let rows: usize = f.got().iter().map(|l| l.body.matches('\n').count()).sum();
    assert!(rows >= 30, "{rows} rows");
    for l in f.got() {
        assert!(l.header("label").starts_with("fit_"), "{l:?}");
    }
}
