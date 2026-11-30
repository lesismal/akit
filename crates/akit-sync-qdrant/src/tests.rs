//! fit's `sync/qdrant` tests (`sink_test.go`), ported: the sink against a stand-in Qdrant on a
//! port of 127.0.0.1 ([`stand`]) that keeps points by collection and ID; the bodies byte for
//! byte as fit's sink writes them; a pipeline through the registry; a stop during a request; and
//! fit's interop tests against a real Qdrant, ignored unless `AKIT_SYNC_QDRANT_URL` names one
//! ([`interop`]).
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

use akit_config::sync::{QdrantSink as Params, SinkModule};
use akit_sync::{
    Ctx, Field, Op, Options, Record, Registry, Sink as _, Value, WriteError, append_plain,
    parse_plain, run_pipeline,
};

use super::QdrantSink;
use crate::{path_escape, point_id, vector};
use stand::{Reply, Stand, closed_url};

pub(crate) mod stand;

mod interop;

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "QDRANT_KEY" => Some("k".into()),
        "QDRANT_NONE" => None,
        other => std::env::var(other).ok(),
    }
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// The modules of the tests' pipelines: the sink `qdrant`, its secrets read from [`env`], its
/// backoff shortened.
fn registry() -> Registry {
    Registry::standard().sink_of("qdrant", |s, reg| match s {
        SinkModule::Qdrant(c) => Ok(Arc::new(
            QdrantSink::with_env(c, reg, &env)?.with_backoff(ms(1), ms(2)),
        ) as Arc<dyn akit_sync::Sink>),
        other => Err(format!("{:?}", other.name())),
    })
}

pub(crate) fn conf(params: &str) -> Result<Params, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "qdrant", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::Qdrant(c) => Ok((**c).clone()),
        other => panic!("{other:?}"),
    }
}

/// Loads a sink of `params`, its backoff shortened (fit's tests set fibrest's to 1-2ms).
pub(crate) fn load(params: &str) -> Result<QdrantSink, String> {
    let c = conf(params)?;
    Ok(QdrantSink::with_env(&c, &Registry::standard(), &env)?.with_backoff(ms(1), ms(2)))
}

/// What a stand-in Qdrant keeps: points by collection and ID, the requests (method, target,
/// API key), a point refused when its JSON holds `refuse`, every answer `status` when not 0.
#[derive(Default)]
struct QState {
    points: BTreeMap<String, BTreeMap<String, String>>,
    reqs: Vec<String>,
    refuse: String,
    status: u16,
    /// How many requests are answered 503 first.
    busy: usize,
}

/// Qdrant's points API keeping points (fit's `fake`).
struct Fake {
    stand: Stand,
    st: Arc<Mutex<QState>>,
}

fn plain(v: &Value) -> String {
    let mut b = String::new();
    append_plain(&mut b, v).unwrap();
    b
}

impl Fake {
    fn new() -> Fake {
        let st = Arc::new(Mutex::new(QState::default()));
        let s = Arc::clone(&st);
        let stand = Stand::new(Arc::new(move |_, r| {
            let mut g = lock(&s);
            g.reqs
                .push(format!("{} {} {}", r.method, r.target, r.header("api-key")));
            if g.busy > 0 {
                g.busy -= 1;
                return Reply::status(503, "busy");
            }
            if g.status != 0 {
                return Reply::status(g.status, r#"{"status":{"error":"no"}}"#);
            }
            if r.method == "GET" {
                return Reply::status(200, r#"{"result":{}}"#);
            }
            let path = r.target.split('?').next().unwrap_or_default().to_owned();
            let coll = path.split('/').nth(2).unwrap_or_default().to_owned();
            let body = match parse_plain(&String::from_utf8_lossy(&r.body)) {
                Ok(v) => v,
                Err(e) => return Reply::status(400, &e),
            };
            let Some(Value::Array(points)) = body.get("points").cloned() else {
                return Reply::status(400, "no points");
            };
            let st = &mut *g;
            let c = st.points.entry(coll).or_default();
            if path.ends_with("/delete") {
                for id in &points {
                    c.remove(&plain(id));
                }
            } else {
                if !st.refuse.is_empty() && points.iter().any(|p| plain(p).contains(&st.refuse)) {
                    return Reply::status(
                        400,
                        r#"{"status":{"error":"Wrong input: Vector dimension error"}}"#,
                    );
                }
                for p in &points {
                    c.insert(plain(p.get("id").unwrap()), plain(p));
                }
            }
            Reply::status(200, r#"{"status":"ok"}"#)
        }));
        Fake { stand, st }
    }

    fn sink(&self, extra: &str) -> QdrantSink {
        load(&format!(r#"{{"url": {:?}{extra}}}"#, self.stand.url())).unwrap()
    }

    fn points(&self, c: &str) -> BTreeMap<String, String> {
        lock(&self.st).points.get(c).cloned().unwrap_or_default()
    }

    fn reqs(&self) -> Vec<String> {
        lock(&self.st).reqs.clone()
    }
}

fn fld(name: &str, v: Value) -> Field {
    Field::new(name, v)
}

fn vec_of(fs: &[f64]) -> Value {
    Value::Array(fs.iter().map(|f| Value::Float(*f)).collect())
}

/// A record of `id` in `docs`, its row the id and `fields` (fit's `rec`).
fn rec(op: Option<Op>, id: i64, fields: Vec<Field>) -> Arc<Record> {
    let mut row = vec![fld("id", Value::Int(id))];
    row.extend(fields);
    let mut r = record! {
        namespace: "docs".into(),
        op: op,
        key: Value::Map(vec![fld("id", Value::Int(id))]),
    };
    if op == Some(Op::Delete) {
        r.before = Value::Map(row);
    } else {
        r.after = Value::Map(row);
    }
    Arc::new(r)
}

fn ddl() -> Arc<Record> {
    Arc::new(record! {
        op: Some(Op::Ddl),
    })
}

fn is_permanent(e: &WriteError) -> bool {
    e.permanent
}

/// fit's TestWrite: each ID's last record upserted and deletes, by collection, with the API
/// key, waiting for them.
#[test]
fn write() {
    let f = Fake::new();
    let s = f.sink(
        r#", "api_key_env": "QDRANT_KEY", "collection": "c_{namespace}", "max_request_bytes": 200"#,
    );
    lock(&f.st)
        .points
        .entry("c_docs".into())
        .or_default()
        .insert("9".into(), "old".into());
    let batch = vec![
        rec(
            Some(Op::Insert),
            1,
            vec![
                fld("t", Value::String("a".into())),
                fld("embedding", vec_of(&[0.5, 1.0])),
            ],
        ),
        rec(
            Some(Op::Insert),
            2,
            vec![fld("embedding", Value::Json("[1, 2]".into()))],
        ),
        rec(
            Some(Op::Update),
            1,
            vec![
                fld("t", Value::String("b".into())),
                fld(
                    "embedding",
                    Value::Array(vec![
                        Value::Int(1),
                        Value::Uint(2),
                        Value::Decimal("0.5".into()),
                    ]),
                ),
            ],
        ),
        rec(Some(Op::Delete), 9, vec![]),
        ddl(),
        rec(
            Some(Op::Insert),
            3,
            vec![fld("embedding", vec_of(&[1.0, 1.0]))],
        ),
        rec(Some(Op::Delete), 3, vec![]),
    ];
    let ctx = Ctx::new();
    s.write(&ctx, &batch).unwrap();
    let got = f.points("c_docs");
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(
        got["1"],
        r#"{"id":1,"vector":[1,2,0.5],"payload":{"id":1,"t":"b"}}"#
    );
    assert_eq!(got["2"], r#"{"id":2,"vector":[1,2],"payload":{"id":2}}"#);
    let reqs = f.reqs();
    assert!(
        reqs[0].starts_with("POST /collections/c_docs/points/delete?wait=true k"),
        "{reqs:?}"
    );
    assert!(
        reqs[1].starts_with("PUT /collections/c_docs/points?wait=true k"),
        "{reqs:?}"
    );
    // A named vector, a payload of some fields.
    let named = f.sink(
        r#", "collection": "n", "vector_name": "text", "vector_field": "v", "payload": ["t"]"#,
    );
    named
        .write(
            &ctx,
            &[rec(
                Some(Op::Insert),
                5,
                vec![
                    fld("t", Value::String("x".into())),
                    fld("u", Value::Int(1)),
                    fld("v", vec_of(&[1.0])),
                ],
            )],
        )
        .unwrap();
    assert_eq!(
        f.points("n")["5"],
        r#"{"id":5,"vector":{"text":[1]},"payload":{"t":"x"}}"#
    );
    s.test(&ctx).unwrap();
    named.test(&ctx).unwrap();
    let reqs = f.reqs();
    assert!(
        reqs[reqs.len() - 1].starts_with("GET /collections/n "),
        "{reqs:?}"
    );
    assert!(
        reqs[reqs.len() - 2].starts_with("GET /collections "),
        "{reqs:?}"
    );
    lock(&f.st).status = 404;
    assert!(s.test(&ctx).is_err());
    let e = s.write(&ctx, &batch).unwrap_err();
    assert!(!is_permanent(&e), "{e:?}");
    assert!(s.parallel_writes());
}

/// The requests byte for byte as fit's sink sends them (`tests/fit_bodies.txt`, printed by a
/// test added to fit's package through `go test -overlay`), cut at max_request_bytes. fit
/// escapes a collection's name in the path twice (`c%2520a`, so Qdrant would look for `c%20a`);
/// akit once.
#[test]
fn bodies() {
    let stand = Stand::new(Arc::new(|_, _| Reply::status(200, "{}")));
    let load_c = |c: &str| {
        load(&format!(
            r#"{{"url": {:?}, "collection": {c:?}, "max_request_bytes": 150}}"#,
            stand.url()
        ))
        .unwrap()
    };
    let batch: Vec<_> = (1..=3)
        .map(|i| {
            rec(
                Some(Op::Insert),
                i,
                vec![
                    fld("name", Value::String(format!("<{i}>"))),
                    fld("embedding", vec_of(&[0.25, -1.5e-7])),
                ],
            )
        })
        .chain([
            rec(Some(Op::Delete), 4, vec![]),
            Arc::new(record! {
                namespace: "docs".into(),
                op: Some(Op::Delete),
                key: Value::String("k".into()),
            }),
        ])
        .collect();
    let e = load_c("c a!/{namespace}")
        .write(&Ctx::new(), &batch)
        .unwrap_err();
    assert_eq!(e.index, Some(0));
    assert!(
        e.error
            .contains(r#""c a!/docs" is not a collection's name"#),
        "{e:?}"
    );
    load_c("c a+:{namespace}")
        .write(&Ctx::new(), &batch)
        .unwrap();
    let got: Vec<String> = stand
        .requests()
        .iter()
        .map(|r| format!("{} {}", r.target, String::from_utf8_lossy(&r.body)))
        .collect();
    let want: Vec<String> = include_str!("tests/fit_bodies.txt")
        .lines()
        .map(|l| l.replace("%2520", "%20"))
        .collect();
    assert_eq!(got, want);
    for r in stand.requests() {
        assert_eq!(r.header("Content-Type"), "application/json");
    }
}

/// fit's TestRefused: the point Qdrant refuses is found.
#[test]
fn refused() {
    let f = Fake::new();
    let s = f.sink(r#", "collection": "c""#);
    lock(&f.st).refuse = r#""vector":[7]"#.into();
    let batch = vec![
        rec(Some(Op::Insert), 1, vec![fld("embedding", vec_of(&[1.0]))]),
        rec(Some(Op::Insert), 2, vec![fld("embedding", vec_of(&[7.0]))]),
        rec(Some(Op::Insert), 3, vec![fld("embedding", vec_of(&[3.0]))]),
    ];
    let e = s.write(&Ctx::new(), &batch).unwrap_err();
    assert_eq!(e.index, Some(1), "{e:?}");
    assert!(is_permanent(&e));
    assert_eq!(f.points("c").len(), 1);
    // 413 and 422 refuse too; 404 and 503 do not.
    for (st, permanent) in [(413, true), (422, true), (404, false), (503, false)] {
        let g = Fake::new();
        lock(&g.st).status = st;
        let e = g
            .sink(r#", "collection": "c""#)
            .write(&Ctx::new(), &batch[..1])
            .unwrap_err();
        assert_eq!(is_permanent(&e), permanent, "{st}: {e:?}");
    }
}

/// fit's TestBadRecords: the records that cannot be points fail.
#[test]
fn bad_records() {
    let f = Fake::new();
    let s = f.sink(r#", "collection": "{coll}", "max_request_bytes": 200"#);
    let c = || fld("coll", Value::String("c".into()));
    let good = rec(
        Some(Op::Insert),
        1,
        vec![c(), fld("embedding", vec_of(&[1.0]))],
    );
    let bads = vec![
        Arc::new(Record::default()),
        Arc::new(record! {
            op: Some(Op::Insert),
            after: Value::Map(vec![c()]),
        }),
        rec(Some(Op::Insert), 2, vec![fld("embedding", vec_of(&[1.0]))]),
        rec(
            Some(Op::Insert),
            2,
            vec![
                fld("coll", Value::String("a/b".into())),
                fld("embedding", vec_of(&[1.0])),
            ],
        ),
        Arc::new(record! {
            op: Some(Op::Insert),
            key: Value::Int(2),
            after: Value::Int(1),
        }),
        rec(Some(Op::Insert), 2, vec![c()]),
        rec(
            Some(Op::Insert),
            2,
            vec![c(), fld("embedding", Value::String("x".into()))],
        ),
        rec(
            Some(Op::Insert),
            2,
            vec![c(), fld("embedding", Value::Array(vec![]))],
        ),
        rec(
            Some(Op::Insert),
            2,
            vec![
                c(),
                fld("embedding", Value::Array(vec![Value::String("x".into())])),
            ],
        ),
        rec(
            Some(Op::Insert),
            2,
            vec![c(), fld("embedding", vec_of(&[f64::NAN]))],
        ),
        rec(
            Some(Op::Insert),
            2,
            vec![c(), fld("embedding", Value::Json("{}".into()))],
        ),
        rec(
            Some(Op::Insert),
            2,
            vec![
                c(),
                fld("embedding", vec_of(&[1.0])),
                fld("f", Value::Float(f64::INFINITY)),
            ],
        ),
        rec(
            Some(Op::Insert),
            2,
            vec![
                c(),
                fld("embedding", vec_of(&[1.0])),
                fld("big", Value::String("x".repeat(200))),
            ],
        ),
    ];
    for bad in bads {
        let n = f.points("c").len();
        let e = s
            .write(&Ctx::new(), &[Arc::clone(&good), Arc::clone(&bad)])
            .unwrap_err();
        assert_eq!(e.index, Some(1), "{bad:?}: {e:?}");
        assert!(is_permanent(&e), "{bad:?}: {e:?}");
        assert_eq!(f.points("c").len(), n.max(1));
    }
}

/// fit's TestPointID.
#[test]
fn point_ids() {
    for (key, want) in [
        (Value::Int(5), "5"),
        (Value::Uint(6), "6"),
        (
            Value::Map(vec![fld(
                "id",
                Value::String("5C56C793-69F3-4FBF-87E6-C4BF54C28C26".into()),
            )]),
            r#""5c56c793-69f3-4fbf-87e6-c4bf54c28c26""#,
        ),
        (Value::Int(-1), r#""1bad6b8c-f971-81fc-aab8-543e81f77571""#),
        (
            Value::String("abc".into()),
            r#""ba7816bf-8f01-8fea-8141-40de5dae2223""#,
        ),
        (
            Value::String("5c56c793-69f3-4fbf-87e6-c4bf54c28c2g".into()),
            r#""13ae51d6-3c24-8ad4-b93b-88b9355ee86e""#,
        ),
        (
            Value::String("5c56c793x69f3-4fbf-87e6-c4bf54c28c26".into()),
            r#""836db880-db59-85b5-b098-fcfe3db41f4c""#,
        ),
    ] {
        assert_eq!(point_id(&key).unwrap(), want, "{key:?}");
    }
    assert!(point_id(&Value::Null).is_err());
}

#[test]
fn vectors_and_paths() {
    assert_eq!(
        vector(&Value::Json(" [1, 2.5 ,-3e2]".into())).unwrap(),
        "[1,2.5,-3e2]"
    );
    for bad in ["[]", "[1,\"x\"]", "[1,null]", "1", "{}", "[1"] {
        assert!(vector(&Value::Json(bad.into())).is_err(), "{bad}");
    }
    assert!(vector(&vec_of(&[f64::NEG_INFINITY])).is_err());
    assert_eq!(path_escape("a b/c?d$&+:=@~é"), "a%20b%2Fc%3Fd$&+:=@~%C3%A9");
}

/// fit's TestProvisionErrors, the checks made when the sink loads.
#[test]
fn provision_errors() {
    for (p, want) in [
        (r#"{"url": "http://x", "collection": "{"}"#, "collection"),
        (
            r#"{"url": "http://x", "collection": "c", "api_key_env": "QDRANT_NONE"}"#,
            "api_key_env",
        ),
        (r#"{"url": "ftp://x", "collection": "c"}"#, "url"),
        (
            r#"{"url": "https://x", "collection": "c", "ca_file": "/nonexistent/ca.pem"}"#,
            "ca_file",
        ),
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

/// A 503 is tried again, a Retry-After waited; five tries in all.
#[test]
fn retries() {
    let tries = Arc::new(Mutex::new(0usize));
    let t = Arc::clone(&tries);
    let stand = Stand::new(Arc::new(move |_, _| {
        let mut g = lock(&t);
        *g += 1;
        if *g < 3 {
            Reply::Answer(
                503,
                vec![("Retry-After".into(), "0".into())],
                b"busy".to_vec(),
            )
        } else {
            Reply::status(200, "{}")
        }
    }));
    let s = load(&format!(
        r#"{{"url": {:?}, "collection": "c"}}"#,
        stand.url()
    ))
    .unwrap();
    s.write(
        &Ctx::new(),
        &[rec(
            Some(Op::Insert),
            1,
            vec![fld("embedding", vec_of(&[1.0]))],
        )],
    )
    .unwrap();
    assert_eq!(*lock(&tries), 3);
    let always = Stand::new(Arc::new(|_, _| Reply::status(500, "down")));
    let s = load(&format!(
        r#"{{"url": {:?}, "collection": "c"}}"#,
        always.url()
    ))
    .unwrap();
    let e = s
        .write(&Ctx::new(), &[rec(Some(Op::Delete), 1, vec![])])
        .unwrap_err();
    assert!(!e.permanent && e.error.contains("500"), "{e:?}");
    assert_eq!(always.requests().len(), 5);
}

/// A write gives up once its Ctx is done, during a request that hangs.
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
    let w = std::thread::spawn(move || s2.write(&c2, &[rec(Some(Op::Delete), 1, vec![])]));
    assert!(
        stand.wait_requests(1, Duration::from_secs(10)),
        "no request"
    );
    let start = Instant::now();
    ctx.cancel();
    let r = w.join().unwrap();
    assert!(r.is_err());
    assert!(start.elapsed() < Duration::from_secs(5));
    stand.release();
}

/// A pipeline through the registry: generate's records, a vector set by the fields transform,
/// into a stand-in Qdrant, its first answers 503.
#[test]
fn pipeline() {
    let f = Fake::new();
    lock(&f.st).busy = 2;
    let dir = std::env::temp_dir().join(format!("akit-sync-qdrant-{}", std::process::id()));
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"retry": {{"max_attempts": 100, "backoff": "1ms", "max_backoff": "1ms"}},
		"source": {{"module": "generate", "params": {{"records": 30}}}},
		"transforms": [{{"module": "fields", "params": {{"set": {{"embedding": [{{"float": 0.5}}, {{"float": 1}}]}}}}}}],
		"sinks": [{{"name": "q", "sink": {{"module": "qdrant", "params": {{"url": {:?}, "collection": "c_{{namespace}}", "payload": ["id", "name"]}}}},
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
    let got = f.points("c_generate.records");
    // Every seventh record (n % 7 == 6) is a delete.
    let want: Vec<String> = (0..30)
        .filter(|n| n % 7 != 6)
        .map(|n| n.to_string())
        .collect();
    let mut keys: Vec<String> = got.keys().cloned().collect();
    keys.sort_by_key(|k| k.parse::<i64>().unwrap());
    assert_eq!(keys, want);
    assert_eq!(
        got["3"],
        r#"{"id":3,"vector":[0.5,1],"payload":{"id":3,"name":"record-3"}}"#
    );
}
