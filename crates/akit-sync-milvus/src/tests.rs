//! fit's `sync/milvus` tests (`sink_test.go`), ported: the sink against a stand-in Milvus
//! RESTful API on a port of 127.0.0.1 ([`stand`]) that keeps entities by collection and primary
//! key; the bodies byte for byte as fit's sink writes them; a pipeline through the registry; a
//! stop during a backoff; and fit's interop tests against a real Milvus (and Qdrant), ignored
//! unless `AKIT_SYNC_MILVUS_URL` names one ([`interop`]).
//!
//! Every wait has a deadline: the client's `timeout`, the stand-in's idle limit; none waits
//! after a time to see what happened.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use akit_config::sync::{MilvusSink as Params, SinkModule};
use akit_sync::{
    Ctx, Field, Op, Options, Record, Registry, Sink as _, Value, append_plain, parse_plain,
    run_pipeline,
};

use super::MilvusSink;
use crate::{busy, literal_for, primary_key, refused};
use stand::{Reply, Stand, closed_url};

pub(crate) mod stand;

mod interop;

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "MILVUS_TOKEN" => Some("root:Milvus".into()),
        "MILVUS_PW" => Some("pw".into()),
        "MILVUS_NONE" => None,
        // The interop tests' token: AKIT_SYNC_MILVUS_TOKEN, root:Milvus by default.
        "AKIT_TEST_MILVUS_TOKEN" => Some(
            std::env::var("AKIT_SYNC_MILVUS_TOKEN")
                .ok()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "root:Milvus".into()),
        ),
        other => std::env::var(other).ok(),
    }
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// The modules of the tests' pipelines: the sink `milvus`, its secrets read from [`env`], its
/// backoff shortened.
fn registry() -> Registry {
    Registry::standard().sink_of("milvus", |s, reg| match s {
        SinkModule::Milvus(c) => Ok(Arc::new(
            MilvusSink::with_env(c, reg, &env)?.with_backoff(ms(1), ms(2)),
        ) as Arc<dyn akit_sync::Sink>),
        other => Err(format!("{:?}", other.name())),
    })
}

pub(crate) fn conf(params: &str) -> Result<Params, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "milvus", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::Milvus(c) => Ok((**c).clone()),
        other => panic!("{other:?}"),
    }
}

/// Loads a sink of `params`, its backoff shortened (fit's tests set fibrest's to 1-2ms).
pub(crate) fn load(params: &str) -> Result<MilvusSink, String> {
    let c = conf(params)?;
    Ok(MilvusSink::with_env(&c, &Registry::standard(), &env)?.with_backoff(ms(1), ms(2)))
}

fn plain(v: &Value) -> String {
    let mut b = String::new();
    append_plain(&mut b, v).unwrap();
    b
}

/// `v`'s plain JSON, a map's members sorted by name, as Go's `json.Marshal` of a map writes it.
fn sorted(v: &Value) -> String {
    match v {
        Value::Map(fs) => {
            let mut fs = fs.clone();
            fs.sort_by(|a, b| a.name.cmp(&b.name));
            plain(&Value::Map(fs))
        }
        other => plain(other),
    }
}

/// What a stand-in Milvus keeps (fit's `fake`): entities by collection and primary key, the
/// requests (path and body), the last `Authorization`; an entity holding `refuse` refused
/// (1804); `busy` requests answered code 8; every answer `answer` when not empty; describe's
/// primary key's type `pk_type` (no fields when empty, code 100 when `no_coll`).
#[derive(Default)]
struct MState {
    entities: BTreeMap<String, BTreeMap<String, String>>,
    bodies: Vec<String>,
    auth: String,
    refuse: String,
    busy: usize,
    answer: String,
    pk_type: String,
    no_coll: bool,
}

struct Fake {
    stand: Stand,
    st: Arc<Mutex<MState>>,
}

fn ok(body: &str) -> Reply {
    Reply::status(200, body)
}

impl Fake {
    fn new() -> Fake {
        let st = Arc::new(Mutex::new(MState::default()));
        let s = Arc::clone(&st);
        let stand = Stand::new(Arc::new(move |_, r| {
            let mut g = lock(&s);
            let body = String::from_utf8_lossy(&r.body).into_owned();
            g.bodies.push(format!("{} {body}", r.target));
            g.auth = r.header("Authorization").to_owned();
            if !g.answer.is_empty() {
                return ok(&g.answer.clone());
            }
            if g.busy > 0 {
                g.busy -= 1;
                return ok(r#"{"code":8,"message":"rate limit exceeded"}"#);
            }
            let Ok(req) = parse_plain(&body) else {
                return Reply::status(400, "not JSON");
            };
            let coll = req
                .get("collectionName")
                .map(|c| c.text().to_owned())
                .unwrap_or_default();
            let st = &mut *g;
            let c = st.entities.entry(coll).or_default();
            match r.target.as_str() {
                "/v2/vectordb/collections/describe" => {
                    return if st.no_coll {
                        ok(r#"{"code":100,"message":"can't find collection"}"#)
                    } else if !st.pk_type.is_empty() {
                        ok(&format!(
                            r#"{{"code":0,"data":{{"fields":[{{"name":"v","type":"FloatVector"}},{{"name":"id","type":"{}","primaryKey":true}}]}}}}"#,
                            st.pk_type
                        ))
                    } else {
                        ok(r#"{"code":0,"data":{}}"#)
                    };
                }
                "/v2/vectordb/entities/upsert" => {
                    let data = req.get("data").unwrap().elems().to_vec();
                    if !st.refuse.is_empty() && data.iter().any(|d| sorted(d).contains(&st.refuse))
                    {
                        return ok(r#"{"code":1804,"message":"fail to deal the insert data"}"#);
                    }
                    for d in &data {
                        c.insert(plain(d.get("id").unwrap_or(&Value::Null)), sorted(d));
                    }
                }
                "/v2/vectordb/entities/delete" => {
                    let f = req
                        .get("filter")
                        .map(|f| f.text().to_owned())
                        .unwrap_or_default();
                    let Some(list) = f
                        .split_once(" in [")
                        .filter(|(name, _)| {
                            !name.is_empty()
                                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                        })
                        .and_then(|(_, rest)| rest.strip_suffix(']'))
                    else {
                        return ok(r#"{"code":1100,"message":"bad filter"}"#);
                    };
                    let Ok(Value::Array(ids)) = parse_plain(&format!("[{list}]")) else {
                        return ok(r#"{"code":1100,"message":"bad filter"}"#);
                    };
                    for id in &ids {
                        c.remove(&plain(id));
                    }
                }
                _ => {}
            }
            ok(r#"{"code":0,"data":{}}"#)
        }));
        Fake { stand, st }
    }

    fn sink(&self, extra: &str) -> MilvusSink {
        load(&format!(r#"{{"url": {:?}{extra}}}"#, self.stand.url())).unwrap()
    }

    fn entities(&self, c: &str) -> BTreeMap<String, String> {
        lock(&self.st).entities.get(c).cloned().unwrap_or_default()
    }

    fn bodies(&self) -> Vec<String> {
        lock(&self.st).bodies.clone()
    }

    fn last(&self) -> String {
        lock(&self.st).bodies.last().cloned().unwrap_or_default()
    }

    fn describes(&self) -> usize {
        lock(&self.st)
            .bodies
            .iter()
            .filter(|b| b.starts_with("/v2/vectordb/collections/describe "))
            .count()
    }
}

fn fld(name: &str, v: Value) -> Field {
    Field::new(name, v)
}

/// A record in `docs` of `key`, its row `fields` (fit's `rec`).
fn rec(op: Option<Op>, key: Value, fields: Vec<Field>) -> Arc<Record> {
    let mut r = record! {
        namespace: "docs".into(),
        op: op,
        key: key,
    };
    if op == Some(Op::Delete) {
        r.before = Value::Map(fields);
    } else {
        r.after = Value::Map(fields);
    }
    Arc::new(r)
}

fn id(n: i64) -> Value {
    Value::Map(vec![fld("id", Value::Int(n))])
}

/// fit's TestWrite: each key's last record upserted and deletes by filter, by collection, with
/// the token.
#[test]
fn write() {
    let f = Fake::new();
    let s = f.sink(r#", "token_env": "MILVUS_TOKEN", "collection": "c_{namespace}", "database": "db", "max_request_bytes": 300"#);
    lock(&f.st)
        .entities
        .entry("c_docs".into())
        .or_default()
        .insert("9".into(), "old".into());
    let v = Value::Array(vec![Value::Float(0.5), Value::Int(1)]);
    let batch = vec![
        rec(
            Some(Op::Insert),
            id(1),
            vec![
                fld("id", Value::Int(100)),
                fld("t", Value::String("a".into())),
                fld("embedding", v.clone()),
            ],
        ),
        rec(Some(Op::Insert), id(2), vec![fld("embedding", v.clone())]),
        rec(
            Some(Op::Update),
            id(1),
            vec![
                fld("t", Value::String("b".into())),
                fld("embedding", v.clone()),
            ],
        ),
        rec(Some(Op::Delete), id(9), vec![]),
        Arc::new(record! {
            op: Some(Op::Ddl),
        }),
        rec(Some(Op::Insert), id(3), vec![fld("embedding", v.clone())]),
        rec(Some(Op::Delete), id(3), vec![]),
    ];
    lock(&f.st).busy = 1;
    let ctx = Ctx::new();
    s.write(&ctx, &batch).unwrap();
    let got = f.entities("c_docs");
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got["1"], r#"{"embedding":[0.5,1],"id":1,"t":"b"}"#);
    assert_eq!(got["2"], r#"{"embedding":[0.5,1],"id":2}"#);
    // The busy answer to describe, describe again, the delete.
    let b = f.bodies();
    assert_eq!(lock(&f.st).auth, "Bearer root:Milvus");
    assert_eq!(
        b[1],
        r#"/v2/vectordb/collections/describe {"collectionName":"c_docs","dbName":"db"}"#
    );
    assert!(b[2].contains(r#""dbName":"db""#), "{b:?}");
    assert!(b[2].contains(r#""filter":"id in [9,3]""#), "{b:?}");
    // String keys, fields kept, user and password.
    let str_sink = f.sink(r#", "username": "u", "password_env": "MILVUS_PW", "collection": "s", "primary_key": "pk", "fields": ["v"]"#);
    let two = Value::Map(vec![
        fld("a", Value::String(r#"x"y"#.into())),
        fld("b", Value::Int(2)),
    ]);
    str_sink
        .write(
            &ctx,
            &[
                rec(
                    Some(Op::Insert),
                    two,
                    vec![fld("v", Value::Int(1)), fld("w", Value::Int(2))],
                ),
                rec(Some(Op::Delete), Value::String("k".into()), vec![]),
            ],
        )
        .unwrap();
    let b = f.bodies();
    assert_eq!(lock(&f.st).auth, "Bearer u:pw");
    assert!(b[b.len() - 2].contains(r#"pk in [\"k\"]"#), "{b:?}");
    assert!(b[b.len() - 1].contains(r#"{"pk":"x\"y:2","v":1}"#), "{b:?}");
    s.test(&ctx).unwrap();
    str_sink.test(&ctx).unwrap();
    let b = f.bodies();
    assert_eq!(
        b[b.len() - 2],
        r#"/v2/vectordb/collections/list {"dbName":"db"}"#
    );
    assert_eq!(
        b[b.len() - 1],
        r#"/v2/vectordb/collections/describe {"collectionName":"s"}"#
    );
    lock(&f.st).answer = r#"{"code":100,"message":"can't find collection"}"#.into();
    assert!(str_sink.test(&ctx).is_err());
    let e = str_sink.write(&ctx, &batch[..1]).unwrap_err();
    assert!(!e.permanent, "{e:?}");
    lock(&f.st).answer = "not json".into();
    let e = str_sink.write(&ctx, &batch[..1]).unwrap_err();
    assert!(!e.permanent, "{e:?}");
    assert!(s.parallel_writes());
}

/// The requests byte for byte as fit's sink sends them (`tests/fit_bodies.txt`, printed by a
/// test added to fit's package through `go test -overlay`), cut at max_request_bytes.
#[test]
fn bodies() {
    let f = Fake::new();
    lock(&f.st).pk_type = "Int64".into();
    let s = f.sink(r#", "collection": "c", "database": "d<b>", "max_request_bytes": 330"#);
    let batch: Vec<_> = (1..=3)
        .map(|i| {
            rec(
                Some(Op::Insert),
                id(i),
                vec![
                    fld("name", Value::String(format!("<{i}>"))),
                    fld(
                        "embedding",
                        Value::Array(vec![Value::Float(0.25), Value::Float(-1.5e-7)]),
                    ),
                ],
            )
        })
        .chain([
            rec(Some(Op::Delete), id(4), vec![]),
            rec(Some(Op::Delete), Value::String("5".into()), vec![]),
        ])
        .collect();
    s.write(&Ctx::new(), &batch).unwrap();
    let got: Vec<String> = f
        .stand
        .requests()
        .iter()
        .map(|r| format!("{} {}", r.target, String::from_utf8_lossy(&r.body)))
        .collect();
    let want: Vec<&str> = include_str!("tests/fit_bodies.txt").lines().collect();
    assert_eq!(got, want);
}

/// fit's TestRefused: the entity Milvus refuses is found; statuses refused or not.
#[test]
fn refused_records() {
    let f = Fake::new();
    let s = f.sink(r#", "collection": "c""#);
    lock(&f.st).refuse = r#""bad""#.into();
    let batch = vec![
        rec(Some(Op::Insert), id(1), vec![fld("v", Value::Int(1))]),
        rec(
            Some(Op::Insert),
            id(2),
            vec![fld("v", Value::String("bad".into()))],
        ),
        rec(Some(Op::Insert), id(3), vec![fld("v", Value::Int(3))]),
    ];
    let e = s.write(&Ctx::new(), &batch).unwrap_err();
    assert_eq!(e.index, Some(1), "{e:?}");
    assert!(e.permanent);
    assert_eq!(f.entities("c").len(), 1);
    for (st, permanent) in [(400, true), (404, false), (503, false)] {
        let stand = Stand::new(Arc::new(move |_, _| Reply::status(st, "")));
        let s = load(&format!(
            r#"{{"url": {:?}, "collection": "c"}}"#,
            stand.url()
        ))
        .unwrap();
        let e = s.write(&Ctx::new(), &batch[..1]).unwrap_err();
        assert_eq!(e.permanent, permanent, "{st}: {e:?}");
    }
}

/// fit's TestBadRecords: the records that cannot be entities fail.
#[test]
fn bad_records() {
    let f = Fake::new();
    let s = f.sink(r#", "collection": "{coll}", "max_request_bytes": 400"#);
    let c = || fld("coll", Value::String("c".into()));
    let good = rec(Some(Op::Insert), id(1), vec![c()]);
    let bads = vec![
        Arc::new(Record::default()),
        rec(Some(Op::Insert), Value::Null, vec![c()]),
        rec(Some(Op::Insert), id(2), vec![]),
        rec(
            Some(Op::Insert),
            id(2),
            vec![fld("coll", Value::String(String::new()))],
        ),
        Arc::new(record! {
            op: Some(Op::Insert),
            key: id(2),
            after: Value::Int(1),
        }),
        rec(
            Some(Op::Insert),
            id(2),
            vec![c(), fld("f", Value::Float(f64::NAN))],
        ),
        rec(
            Some(Op::Insert),
            id(2),
            vec![c(), fld("big", Value::String("x".repeat(300)))],
        ),
    ];
    for bad in bads {
        let e = s
            .write(&Ctx::new(), &[Arc::clone(&good), Arc::clone(&bad)])
            .unwrap_err();
        assert_eq!(e.index, Some(1), "{bad:?}: {e:?}");
        assert!(e.permanent, "{bad:?}: {e:?}");
        assert_eq!(f.entities("c").len(), 1);
    }
}

/// fit's TestPrimaryKey.
#[test]
fn primary_keys() {
    for (key, want) in [
        (Value::Int(-5), "-5"),
        (Value::Uint(6), "6"),
        (id(7), "7"),
        (Value::String("a".into()), r#""a""#),
        (Value::Bytes(vec![0xff]), r#""/w==""#),
    ] {
        assert_eq!(primary_key(&key).unwrap(), want, "{key:?}");
    }
    assert!(primary_key(&Value::Null).is_err());
    for (code, want) in [
        (1100, true),
        (1804, true),
        (100, false),
        (8, false),
        (65535, false),
    ] {
        assert_eq!(refused(code), want, "{code}");
    }
    assert!(busy(1) && busy(9) && !busy(0) && !busy(10));
}

/// fit's TestProvisionErrors, the checks made when the sink loads.
#[test]
fn provision_errors() {
    for (p, want) in [
        (r#"{"url": "http://x", "collection": "{"}"#, "collection"),
        (
            r#"{"url": "http://x", "collection": "c", "primary_key": "a b"}"#,
            "primary_key",
        ),
        (
            r#"{"url": "http://x", "collection": "c", "token_env": "MILVUS_TOKEN", "username": "u"}"#,
            "token_env",
        ),
        (
            r#"{"url": "http://x", "collection": "c", "token_env": "MILVUS_NONE"}"#,
            "token_env",
        ),
        (
            r#"{"url": "http://x", "collection": "c", "username": "u", "password_env": "MILVUS_NONE"}"#,
            "password_env",
        ),
        (
            r#"{"url": "http://x", "collection": "c", "username": "u"}"#,
            "username",
        ),
        (
            r#"{"url": "http://x", "collection": "c", "username": "a:b", "password_env": "MILVUS_TOKEN"}"#,
            "username",
        ),
        (r#"{"url": "ftp://x", "collection": "c"}"#, "url"),
    ] {
        let e = load(p).unwrap_err();
        assert!(e.contains(want), "{p}: {e}");
    }
    let dead = load(&format!(
        r#"{{"url": {:?}, "collection": "c", "timeout": "1s"}}"#,
        closed_url()
    ))
    .unwrap();
    assert!(dead.test(&Ctx::new()).is_err());
}

/// fit's TestDeleteKeyType: deletes by the key as the collection's primary key's type, which
/// describe gives at the first delete.
#[test]
fn delete_key_type() {
    let f = Fake::new();
    let s = f.sink(r#", "collection": "c""#);
    let ctx = Ctx::new();
    lock(&f.st).pk_type = "VarChar".into();
    s.write(
        &ctx,
        &[
            rec(Some(Op::Delete), id(9), vec![]),
            rec(Some(Op::Delete), Value::String("k".into()), vec![]),
        ],
    )
    .unwrap();
    assert!(
        f.last().contains(r#""filter":"id in [\"9\",\"k\"]""#),
        "{:?}",
        f.bodies()
    );
    assert_eq!(f.describes(), 1);
    // Described once: the type is kept.
    lock(&f.st).pk_type = "Int64".into();
    s.write(&ctx, &[rec(Some(Op::Delete), id(8), vec![])])
        .unwrap();
    assert!(f.last().contains(r#"id in [\"8\"]"#), "{:?}", f.bodies());
    assert_eq!(f.describes(), 1);
    // An Int64 key given as a string of digits.
    let n = f.sink(r#", "collection": "n""#);
    n.write(
        &ctx,
        &[
            rec(Some(Op::Delete), Value::String("42".into()), vec![]),
            rec(Some(Op::Delete), Value::String("k".into()), vec![]),
            rec(Some(Op::Delete), id(7), vec![]),
        ],
    )
    .unwrap();
    assert!(
        f.last().contains(r#"id in [42,\"k\",7]"#),
        "{:?}",
        f.bodies()
    );
    // No collection yet: the key as it is, described again next time.
    lock(&f.st).no_coll = true;
    let m = f.sink(r#", "collection": "m""#);
    let before = f.describes();
    for _ in 0..2 {
        m.write(&ctx, &[rec(Some(Op::Delete), id(1), vec![])])
            .unwrap();
    }
    assert!(f.last().contains("id in [1]"), "{:?}", f.bodies());
    assert_eq!(f.describes(), before + 2);
    // describe not answered, after the tries: the batch fails, to be tried again.
    {
        let mut g = lock(&f.st);
        g.no_coll = false;
        g.answer = r#"{"code":8,"message":"rate limit exceeded"}"#.into();
    }
    let e = m
        .write(&ctx, &[rec(Some(Op::Delete), id(1), vec![])])
        .unwrap_err();
    assert!(!e.permanent, "{e:?}");
    let dead = load(&format!(
        r#"{{"url": {:?}, "collection": "c", "timeout": "1s"}}"#,
        closed_url()
    ))
    .unwrap();
    let e = dead
        .write(&ctx, &[rec(Some(Op::Delete), id(1), vec![])])
        .unwrap_err();
    assert!(!e.permanent, "{e:?}");
    for (typ, pk, want) in [
        ("VarChar", "5", r#""5""#),
        ("VarChar", r#""a""#, r#""a""#),
        ("Int64", r#""-5""#, "-5"),
        ("Int64", r#""x""#, r#""x""#),
        (
            "Int64",
            r#""99999999999999999999""#,
            r#""99999999999999999999""#,
        ),
        ("", "5", "5"),
        ("VarChar", "", ""),
    ] {
        assert_eq!(literal_for(typ, pk), want, "{typ} {pk}");
    }
}

/// A busy Milvus is asked five times in all; a stop during the backoff ends the write at once.
#[test]
fn busy_and_stop() {
    let f = Fake::new();
    lock(&f.st).answer = r#"{"code":8,"message":"rate limit exceeded"}"#.into();
    let s = f.sink(r#", "collection": "c""#);
    let e = s
        .write(&Ctx::new(), &[rec(Some(Op::Insert), id(1), vec![])])
        .unwrap_err();
    assert!(e.error.contains("Milvus answered 8"), "{e:?}");
    assert_eq!(f.bodies().len(), 5);
    let c = conf(&format!(
        r#"{{"url": {:?}, "collection": "c"}}"#,
        f.stand.url()
    ))
    .unwrap();
    let slow = Arc::new(
        MilvusSink::with_env(&c, &Registry::standard(), &env)
            .unwrap()
            .with_backoff(Duration::from_secs(60), Duration::from_secs(60)),
    );
    let ctx = Ctx::new();
    let (c2, s2) = (ctx.clone(), Arc::clone(&slow));
    let w = std::thread::spawn(move || s2.write(&c2, &[rec(Some(Op::Insert), id(1), vec![])]));
    assert!(
        f.stand.wait_requests(6, Duration::from_secs(10)),
        "no request"
    );
    let start = Instant::now();
    ctx.cancel();
    assert!(w.join().unwrap().is_err());
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// A pipeline through the registry: generate's records, a vector set by the fields transform,
/// into a stand-in Milvus, its first answers busy.
#[test]
fn pipeline() {
    let f = Fake::new();
    {
        let mut g = lock(&f.st);
        g.busy = 2;
        g.pk_type = "Int64".into();
    }
    let dir = std::env::temp_dir().join(format!("akit-sync-milvus-{}", std::process::id()));
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"retry": {{"max_attempts": 100, "backoff": "1ms", "max_backoff": "1ms"}},
		"source": {{"module": "generate", "params": {{"records": 30}}}},
		"transforms": [{{"module": "fields", "params": {{"set": {{"embedding": [{{"float": 0.5}}, {{"float": 1}}]}}}}}}],
		"sinks": [{{"name": "m", "sink": {{"module": "milvus", "params": {{"url": {:?}, "collection": "c_{{namespace}}", "fields": ["name", "embedding"]}}}},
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
    let got = f.entities("c_generate.records");
    let want: Vec<String> = (0..30)
        .filter(|n| n % 7 != 6)
        .map(|n| n.to_string())
        .collect();
    let mut keys: Vec<String> = got.keys().cloned().collect();
    keys.sort_by_key(|k| k.parse::<i64>().unwrap());
    assert_eq!(keys, want);
    assert_eq!(
        got["3"],
        r#"{"embedding":[0.5,1],"id":3,"name":"record-3"}"#
    );
}

/// A write gives up once its Ctx is done, during a request that hangs; every request is a POST.
#[test]
fn stop_during_request() {
    let stand = Stand::new(Arc::new(|_, _| Reply::Hang));
    let s = Arc::new(
        load(&format!(
            r#"{{"url": {:?}, "collection": "c"}}"#,
            stand.url()
        ))
        .unwrap(),
    );
    let ctx = Ctx::new();
    let (c2, s2) = (ctx.clone(), Arc::clone(&s));
    let w = std::thread::spawn(move || s2.write(&c2, &[rec(Some(Op::Delete), id(1), vec![])]));
    assert!(
        stand.wait_requests(1, Duration::from_secs(10)),
        "no request"
    );
    let start = Instant::now();
    ctx.cancel();
    assert!(w.join().unwrap().is_err());
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(stand.requests().iter().all(|r| r.method == "POST"));
    stand.release();
}
