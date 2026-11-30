//! fit's `sync/tdengine` tests (`sink_test.go`), ported: the sink against a stand-in taosAdapter
//! on a port of 127.0.0.1 ([`stand`]), which checks the credentials, keeps the bodies written
//! and refuses or fails them as TDengine does. fit's interop test (`test/sync/tsdb_test.go`'s
//! `TestTDengineConverges`) is in [`interop`], `#[ignore]`d.
//!
//! Every wait has a deadline, a guard against a hang, not a measure of speed.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use akit_config::sync::{SinkModule, TdengineSink as SinkConf};
use akit_sync::{Ctx, Field, Op, Record, Registry, Sink as _, Time, Value};
use akit_sync_influxdb::rest::Response;

use crate::TdengineSink;
use crate::sink::{error_of, refused};
use stand::{Reply, Stand, closed_url};

mod interop;
pub(crate) mod stand;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "TD_PW" => Some("pw".into()),
        "TD_BAD" => Some("bad".into()),
        "TD_NONE" => None,
        other => std::env::var(other).ok(),
    }
}

pub(crate) fn sink_conf(params: &str) -> Result<SinkConf, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "tdengine", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::Tdengine(c) => Ok((**c).clone()),
        other => panic!("{other:?}"),
    }
}

/// The sink of `params` (fit's `load`), or the config's or the load's error.
fn load(params: &str) -> Result<TdengineSink, String> {
    TdengineSink::with_env(&sink_conf(params)?, &Registry::standard(), &env)
        .map(|s| s.with_backoff(Duration::from_millis(1), Duration::from_millis(2)))
}

/// fit's `fake`: taosAdapter, keeping the bodies written; a body holding `refuse` is refused as
/// TDengine refuses a bad row, `busy` requests fail with a 503 of another kind.
#[derive(Default)]
struct FakeState {
    bodies: Vec<String>,
    paths: Vec<String>,
    refuse: String,
    busy: usize,
    answer: String,
}

struct Fake {
    stand: Stand,
    st: Arc<Mutex<FakeState>>,
}

impl Fake {
    fn new() -> Fake {
        let st = Arc::new(Mutex::new(FakeState::default()));
        let s2 = Arc::clone(&st);
        let stand = Stand::new(Arc::new(move |_, req| {
            let mut f = lock(&s2);
            f.paths.push(req.target.clone());
            // root:pw
            if req.header("Authorization") != "Basic cm9vdDpwdw==" {
                return Reply::Answer(
                    500,
                    r#"{"code":"internal error","message":"[0x357] Authentication failure"}"#
                        .into(),
                );
            }
            if f.busy > 0 {
                f.busy -= 1;
                return Reply::Answer(503, "not ready".into());
            }
            let sql = req.target.starts_with("/rest/sql");
            let body = String::from_utf8(req.body.clone()).unwrap();
            if !f.refuse.is_empty() && body.contains(&f.refuse) {
                if sql {
                    return Reply::Answer(200, r#"{"code":534,"desc":"syntax error"}"#.into());
                }
                return Reply::Answer(
                    500,
                    r#"{"code":"internal error","message":"[0x3002] SML type mismatch"}"#.into(),
                );
            }
            f.bodies.push(body);
            if sql {
                if !f.answer.is_empty() {
                    return Reply::Answer(200, f.answer.clone());
                }
                return Reply::Answer(200, r#"{"code":0,"data":[[1]]}"#.into());
            }
            Reply::Answer(204, String::new())
        }));
        Fake { stand, st }
    }

    fn url(&self) -> String {
        self.stand.url()
    }

    fn written(&self) -> Vec<String> {
        lock(&self.st).bodies.clone()
    }

    fn paths(&self) -> Vec<String> {
        lock(&self.st).paths.clone()
    }

    fn set(&self, f: impl FnOnce(&mut FakeState)) {
        f(&mut lock(&self.st));
    }

    /// fit's `params`: the sink's params with `extra` (members of raw JSON), which replace
    /// those of the same name.
    fn params(&self, extra: &[(&str, &str)]) -> String {
        let url = format!("{:?}", self.url());
        let mut p = vec![
            ("url", url.as_str()),
            ("username", r#""root""#),
            ("password_env", r#""TD_PW""#),
            ("database", r#""db""#),
            ("tags", r#"["dev"]"#),
        ];
        p.extend_from_slice(extra);
        obj(&p)
    }
}

/// A JSON object of `pairs` (raw JSON values), a later one replacing an earlier of its name.
fn obj(pairs: &[(&str, &str)]) -> String {
    let mut out: Vec<(&str, &str)> = Vec::new();
    for &(k, v) in pairs {
        match out.iter_mut().find(|(n, _)| *n == k) {
            Some(slot) => slot.1 = v,
            None => out.push((k, v)),
        }
    }
    let members: Vec<String> = out.iter().map(|(k, v)| format!("{k:?}: {v}")).collect();
    format!("{{{}}}", members.join(", "))
}

fn fld(name: &str, v: Value) -> Field {
    Field::new(name, v)
}

fn s(v: &str) -> Value {
    Value::String(v.into())
}

/// fit's `rec`: a record of namespace `m` committed at 1700000000s.
fn rec(op: Op, fields: Vec<Field>) -> Arc<Record> {
    let mut r = Record::default();
    "m".clone_into(&mut r.namespace);
    r.op = Some(op);
    r.commit_time = Some(Time::utc(1_700_000_000, 0));
    if op == Op::Delete {
        r.before = Value::Map(fields);
    } else {
        r.after = Value::Map(fields);
    }
    Arc::new(r)
}

/// Writes lines of TDengine's flavor to `/influxdb/v1/write`, and finds the row TDengine refuses
/// (fit's `TestSchemaless`).
#[test]
fn schemaless() {
    let f = Fake::new();
    let sink = load(&f.params(&[])).unwrap();
    let mut ddl = Record::default();
    ddl.op = Some(Op::Ddl);
    let batch = vec![
        rec(
            Op::Insert,
            vec![
                fld("dev", s("d1")),
                fld("v", Value::Int(1)),
                fld("u", Value::Uint(2)),
                fld("f", Value::Float(1.5)),
            ],
        ),
        rec(Op::Delete, vec![fld("dev", s("d1"))]),
        Arc::new(ddl),
        rec(Op::Update, vec![fld("dev", s("d2")), fld("v", s("x"))]),
    ];
    sink.write(&Ctx::new(), &batch).unwrap();
    assert_eq!(
        f.written(),
        vec!["m,dev=d1 v=1i64,u=2u64,f=1.5f64 1700000000000\nm,dev=d2 v=\"x\" 1700000000000\n"]
    );
    assert_eq!(f.paths()[0], "/influxdb/v1/write?db=db&precision=ms");
    f.set(|f| f.refuse = "v=2i64".into());
    let recs: Vec<_> = (0..4)
        .map(|i| rec(Op::Insert, vec![fld("v", Value::Int(i))]))
        .collect();
    let err = sink.write(&Ctx::new(), &recs).unwrap_err();
    assert_eq!((err.index, err.permanent), (Some(2), true), "{err}");
    // A 503 is tried again.
    f.set(|f| {
        f.refuse.clear();
        f.busy = 2;
    });
    sink.write(&Ctx::new(), &recs[..1]).unwrap();
    sink.test(&Ctx::new()).unwrap();
    let last = f.paths().last().unwrap().clone();
    assert_eq!(last, "/rest/sql/db");
    assert!(sink.parallel_writes());
}

/// Writes INSERTs into subtables, USING the super table, splits them by `max_request_bytes` and
/// finds the row refused (fit's `TestSQL`).
#[test]
fn sql() {
    let f = Fake::new();
    let sink = load(&f.params(&[
        ("mode", r#""sql""#),
        ("subtable", r#""d_{dev}""#),
        ("precision", r#""ns""#),
        ("measurement", r#""{namespace}""#),
        ("time_field", r#""at""#),
        ("max_request_bytes", "300"),
    ]))
    .unwrap();
    let at = Value::Time(Time::utc(1, 5));
    let batch = vec![
        rec(
            Op::Insert,
            vec![
                fld("dev", s("d1")),
                fld("at", at.clone()),
                fld("v", Value::Int(1)),
                fld("s", s(r"it's \")),
                fld("b", Value::Bytes(vec![1])),
                fld("ok", Value::Bool(true)),
                fld("u", Value::Uint(3)),
                fld("f", Value::Float(0.5)),
                fld("d", Value::Decimal("1.25".into())),
            ],
        ),
        rec(
            Op::Insert,
            vec![
                fld("dev", s("d2")),
                fld("at", at.clone()),
                fld("v", Value::Int(2)),
            ],
        ),
        rec(
            Op::Insert,
            vec![
                fld("dev", s("d3")),
                fld("at", at.clone()),
                fld("v", Value::Int(3)),
            ],
        ),
    ];
    sink.write(&Ctx::new(), &batch).unwrap();
    let got = f.written();
    let want = r"INSERT INTO `db`.`d_d1` USING `db`.`m` (`dev`) TAGS ('d1') (`ts`, `v`, `s`, `b`, `ok`, `u`, `f`, `d`) VALUES (1000000005, 1, 'it\'s \\', 'AQ==', true, 3, 0.5, 1.25)";
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].starts_with(want), "{}", got[0]);
    assert!(got[1].starts_with("INSERT INTO `db`.`d_d3`"), "{}", got[1]);
    assert_eq!(f.paths()[0], "/rest/sql");
    f.set(|f| f.refuse = "VALUES (1000000005, 2)".into());
    let err = sink.write(&Ctx::new(), &batch).unwrap_err();
    assert_eq!((err.index, err.permanent), (Some(1), true), "{err}");
    // A subtable named from its tags.
    let s2 = load(&f.params(&[
        ("mode", r#""sql""#),
        ("tags", r#"["dev", "zone"]"#),
        ("time_column", r#""t""#),
    ]))
    .unwrap();
    f.set(|f| f.refuse.clear());
    s2.write(
        &Ctx::new(),
        &[rec(
            Op::Insert,
            vec![fld("dev", s("d1")), fld("v", Value::Int(1))],
        )],
    )
    .unwrap();
    let last = f.written().last().unwrap().clone();
    assert!(last.starts_with("INSERT INTO `db`.`t_"), "{last}");
    assert!(
        last.contains("(`dev`, `zone`) TAGS ('d1', NULL) (`t`, `v`)"),
        "{last}"
    );
    // t_ and the MD5 of "m", "\0dev=d1": the same each time, 32 hex digits.
    let sub = last
        .strip_prefix("INSERT INTO `db`.`")
        .unwrap()
        .split('`')
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(sub.len(), 34, "{sub}");
    s2.write(
        &Ctx::new(),
        &[rec(
            Op::Insert,
            vec![fld("dev", s("d1")), fld("v", Value::Int(2))],
        )],
    )
    .unwrap();
    assert!(f.written().last().unwrap().contains(&sub));
}

/// Reads TDengine's errors: refused, other errors, and answers that are not TDengine's (fit's
/// `TestAnswers`).
#[test]
fn answers() {
    let f = Fake::new();
    let sink = load(&f.params(&[("mode", r#""sql""#)])).unwrap();
    let one = [rec(Op::Insert, vec![fld("v", Value::Int(1))])];
    f.set(|f| f.answer = r#"{"code":9731,"desc":"Table does not exist"}"#.into());
    let err = sink.write(&Ctx::new(), &one).unwrap_err();
    assert!(!err.permanent && err.error.contains("0x2603"), "{err}");
    assert!(sink.test(&Ctx::new()).is_err());
    f.set(|f| f.answer = "not json".into());
    let err = sink.write(&Ctx::new(), &one).unwrap_err();
    assert!(!err.permanent, "{err}");
    let bad = load(&f.params(&[("password_env", r#""TD_BAD""#)])).unwrap();
    let err = bad.write(&Ctx::new(), &one).unwrap_err();
    assert!(!err.permanent && err.error.contains("0x357"), "{err}");
    for (code, want) in [
        (0x216, true),
        (0x2603, false),
        (0x2662, false),
        (0x2650, true),
        (0x3002, true),
        (0x357, false),
    ] {
        assert_eq!(refused(code), want, "0x{code:x}");
    }
    for (status, body, want) in [
        (204, "", 0),
        (500, "", -1),
        (500, r#"{"message":"plain"}"#, -1),
        (
            500,
            r#"{"code":"internal error","message":"[0x3002] SML"}"#,
            0x3002,
        ),
        (200, r#"{"code":534,"desc":"x"}"#, 534),
        (200, r#"{"code":0,"desc":5}"#, -1),
        (200, "[1]", -1),
    ] {
        let r = Response {
            status,
            retry_after: None,
            body: body.as_bytes().to_vec(),
        };
        assert_eq!(error_of(&r).0, want, "{body}");
    }
    let (dead, _) = closed_url();
    let dead = load(&format!(
        r#"{{"url": "{dead}", "username": "root", "password_env": "TD_PW", "database": "db", "timeout": "1s"}}"#
    ))
    .unwrap();
    assert!(dead.test(&Ctx::new()).is_err());
    assert!(dead.write(&Ctx::new(), &one).is_err());
}

/// Fails the records that cannot be rows, those before them written (fit's `TestBadRecords`).
#[test]
fn bad_records() {
    let f = Fake::new();
    let sql = load(&f.params(&[
        ("mode", r#""sql""#),
        ("deletes", r#""fail""#),
        ("subtable", r#""{sub}""#),
        ("max_request_bytes", "200"),
    ]))
    .unwrap();
    let sub = |v: &str| fld("sub", s(v));
    let good = rec(Op::Insert, vec![sub("s"), fld("v", Value::Int(1))]);
    for bad in [
        rec(Op::Delete, vec![sub("s")]),
        Arc::new(Record::default()),
        rec(Op::Insert, vec![fld("v", Value::Int(1))]),
        rec(Op::Insert, vec![sub("a`b"), fld("v", Value::Int(1))]),
        rec(Op::Insert, vec![sub("s"), fld("v", Value::Float(f64::NAN))]),
        rec(
            Op::Insert,
            vec![sub("s"), fld("v", Value::Decimal("x".into()))],
        ),
        rec(Op::Insert, vec![sub("s"), fld("v", s("a\0"))]),
        rec(Op::Insert, vec![sub("s"), fld("v", s(&"x".repeat(300)))]),
        rec(
            Op::Insert,
            vec![sub("s"), fld("dev", s("a\0")), fld("v", Value::Int(1))],
        ),
        rec(Op::Insert, vec![sub("s"), fld("v`", Value::Int(1))]),
    ] {
        let n = f.written().len();
        let err = sql
            .write(&Ctx::new(), &[Arc::clone(&good), Arc::clone(&bad)])
            .unwrap_err();
        assert_eq!(
            (err.index, err.permanent),
            (Some(1), true),
            "{bad:?}: {err}"
        );
        assert_eq!(f.written().len(), n + 1);
    }
    let sml = load(&f.params(&[("fields", r#"["v"]"#)])).unwrap();
    let err = sml
        .write(
            &Ctx::new(),
            &[rec(Op::Insert, vec![fld("v", Value::Float(f64::INFINITY))])],
        )
        .unwrap_err();
    assert!(err.permanent, "{err}");
}

/// The params the sink refuses (fit's `TestProvisionErrors`).
#[test]
fn provision_errors() {
    let base: &[(&str, &str)] = &[
        ("url", r#""http://x""#),
        ("username", r#""root""#),
        ("password_env", r#""TD_PW""#),
        ("database", r#""db""#),
    ];
    for (extra, want) in [
        (&[("database", r#""a`b""#)][..], "database"),
        (
            &[("mode", r#""sql""#), ("time_column", r#""a`""#)][..],
            "time_column",
        ),
        (&[("username", r#""a:b""#)][..], "username"),
        (&[("username", r#""""#)][..], "username"),
        (&[("password_env", r#""TD_NONE""#)][..], "password_env"),
        (&[("password_env", r#""1X""#)][..], "password_env"),
        (&[("tags", r#"["a", "a"]"#)][..], "tags"),
        (&[("subtable", r#""x""#)][..], "subtable"),
        (&[("time_column", r#""t""#)][..], "subtable"),
        (
            &[("mode", r#""sql""#), ("subtable", r#""{""#)][..],
            "subtable",
        ),
        (&[("url", r#""ftp://x""#)][..], "url"),
        (&[("precision", r#""s""#)][..], "precision"),
        (&[("mode", r#""rest""#)][..], "mode"),
    ] {
        let mut pairs = base.to_vec();
        pairs.extend_from_slice(extra);
        let p = obj(&pairs);
        match load(&p) {
            Ok(_) => panic!("{p}: loaded"),
            Err(e) => assert!(e.contains(want), "{p}: {e}"),
        }
    }
    for missing in ["url", "username", "password_env", "database"] {
        let pairs: Vec<_> = base
            .iter()
            .copied()
            .filter(|(k, _)| *k != missing)
            .collect();
        let p = obj(&pairs);
        let e = load(&p).err().unwrap_or_else(|| panic!("{p}: loaded"));
        assert!(e.contains(missing), "{p}: {e}");
    }
    load(&obj(base)).unwrap();
}
