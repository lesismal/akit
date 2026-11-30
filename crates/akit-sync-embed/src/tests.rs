//! fit's `sync/embed` tests (`embed_test.go`), ported: the transform against a stand-in
//! embeddings API on a port of 127.0.0.1 ([`stand`]) whose vector of a text is its length and
//! its first byte; the request bodies byte for byte as fit's (`fit_bodies.txt`, printed by Go's
//! `json.Marshal` of fit's map); llm.proxy's API on loopback, over TLS with its certificate
//! pinned ([`tls`]); a stop during a request; and a pipeline through the registry. The pipeline
//! through akit's own llm.proxy role is `tests/llm_proxy.rs`.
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

use akit_config::sync::{Embed as Params, EmbedProxy, Transform as TransformConf};
use akit_sync::{
    BatchTransform as _, Ctx, Field, Op, Options, Record, Registry, Transform as _, Value,
    parse_plain, run_pipeline, testconn::memory_store,
};

use crate::{EmbedTransform, proxy_url};
use stand::{Reply, Req, Stand, closed_url};

pub(crate) mod stand;

mod tls;

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "EMBED_KEY" => Some("k".into()),
        "EMBED_NONE" => None,
        other => std::env::var(other).ok(),
    }
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// The transform's params as the config reads them; `llm` a member `llm` of the config, or
/// empty.
pub(crate) fn conf(params: &str, llm: &str) -> Result<Params, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{{llm}"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "transforms": [{{"module": "embed", "params": {params}}}], "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].transforms[0] {
        TransformConf::Embed(e) => Ok(e.clone()),
        other => panic!("{other:?}"),
    }
}

/// The transform of `p`, its key read from [`env`], its backoff shortened.
pub(crate) fn make(p: &Params) -> Result<EmbedTransform, String> {
    Ok(EmbedTransform::with_env(p, &Registry::standard(), &env)?.with_backoff(ms(1), ms(2)))
}

pub(crate) fn load(params: &str) -> Result<EmbedTransform, String> {
    make(&conf(params, "")?)
}

/// What the stand-in API answers: every request `status` when not 0, else `answer` when not
/// empty.
#[derive(Default)]
struct ApiState {
    status: u16,
    answer: String,
}

/// An embeddings API (fit's `api`): a text's vector is its length and its first byte; a text
/// holding `refuse` is refused (400).
struct Api {
    stand: Stand,
    st: Arc<Mutex<ApiState>>,
}

/// The JSON strings of `input`.
fn inputs(r: &Req) -> Vec<String> {
    let v = parse_plain(std::str::from_utf8(&r.body).unwrap_or("")).unwrap_or_default();
    match v.get("input") {
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                other => format!("{other:?}"),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The answer of a request of `input`: each vector at its index, listed backwards.
pub(crate) fn answer(input: &[String]) -> Reply {
    if input.iter().any(|s| s.contains("refuse")) {
        return Reply::status(400, r#"{"error": "bad input"}"#);
    }
    let mut b = String::from(r#"{"data":["#);
    for (n, i) in (0..input.len()).rev().enumerate() {
        if n > 0 {
            b.push(',');
        }
        let s = &input[i];
        let first = s.as_bytes().first().copied().unwrap_or(0);
        b.push_str(&format!(
            r#"{{"index":{i},"embedding":[{},{first}]}}"#,
            s.len()
        ));
    }
    b.push_str("]}");
    Reply::Answer(
        200,
        vec![("Content-Type".into(), "application/json".into())],
        b.into_bytes(),
    )
}

impl Api {
    fn new() -> Api {
        let st = Arc::new(Mutex::new(ApiState::default()));
        let s2 = Arc::clone(&st);
        let stand = Stand::new(Arc::new(move |_, r: &Req| {
            let (status, ans) = {
                let g = lock(&s2);
                (g.status, g.answer.clone())
            };
            if r.target != "/v1/embeddings" {
                return Reply::status(404, &r.target);
            }
            if status != 0 {
                return Reply::status(status, "no");
            }
            if !ans.is_empty() {
                return Reply::Answer(200, Vec::new(), ans.into_bytes());
            }
            answer(&inputs(r))
        }));
        Api { stand, st }
    }

    fn url(&self) -> String {
        format!("{}/v1", self.stand.url())
    }

    fn calls(&self) -> usize {
        self.stand.requests().len()
    }

    fn set(&self, status: u16, answer: &str) {
        let mut g = lock(&self.st);
        g.status = status;
        answer.clone_into(&mut g.answer);
    }
}

fn f(name: &str, v: Value) -> Field {
    Field::new(name, v)
}

fn s(v: &str) -> Value {
    Value::String(v.into())
}

fn rec(op: Op, fields: Vec<Field>) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = "docs".into();
    r.op = Some(op);
    if op == Op::Delete {
        r.before = Value::Map(fields);
    } else {
        r.after = Value::Map(fields);
    }
    Arc::new(r)
}

type Outcome = (
    Vec<Option<Arc<Record>>>,
    BTreeMap<usize, String>,
    Result<(), String>,
);

/// Puts `input` through `e`: what each record became, the errors, and the batch's error.
fn run(e: &mut EmbedTransform, input: &[Arc<Record>]) -> Outcome {
    let mut out = vec![None; input.len()];
    let mut errs = BTreeMap::new();
    let res = e.apply_batch(input, &mut |i, o| out[i] = Some(o), &mut |i, err| {
        errs.insert(i, err);
    });
    (out, errs, res)
}

fn vec_of(r: &Record, field: &str) -> Vec<f64> {
    match r.after.get(field) {
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| match v {
                Value::Float(f) => *f,
                other => panic!("{other:?}"),
            })
            .collect(),
        other => panic!("no {field} in {:?}: {other:?}", r.after),
    }
}

/// fit's TestEmbed: each insert's and update's vector set, each text sent once, deletes and
/// records without text passed, the vectors taken from the cache the second time; the bodies
/// as fit's.
#[test]
fn embed() {
    let a = Api::new();
    let mut e = load(&format!(
        r#"{{"url": {:?}, "model": "m", "api_key_env": "EMBED_KEY", "fields": ["title", "body"], "separator": " | ", "dimensions": 2, "batch_records": 2, "max_parallel": 2}}"#,
        a.url()
    ))
    .unwrap();
    let input = vec![
        rec(Op::Insert, vec![f("title", s("a")), f("body", s("bb"))]),
        rec(
            Op::Update,
            vec![
                f("title", s("c")),
                f("embedding", Value::Int(1)),
                f("body", Value::Null),
            ],
        ),
        rec(Op::Delete, vec![f("title", s("a"))]),
        Arc::new({
            let mut r = Record::default();
            r.op = Some(Op::Ddl);
            r
        }),
        rec(Op::Insert, vec![f("other", s("x"))]),
        rec(Op::Insert, vec![f("title", Value::Int(42))]),
        rec(Op::Message, vec![f("title", s("a")), f("body", s("bb"))]),
        Arc::new({
            let mut r = Record::default();
            r.op = Some(Op::Insert);
            r.after = s("not a map");
            r
        }),
    ];
    let (out, errs, res) = run(&mut e, &input);
    assert!(res.is_ok() && errs.is_empty(), "{res:?} {errs:?}");
    let out: Vec<Arc<Record>> = out.into_iter().map(Option::unwrap).collect();
    assert_eq!(vec_of(&out[0], "embedding"), [6.0, f64::from(b'a')]);
    assert_eq!(vec_of(&out[1], "embedding"), [1.0, f64::from(b'c')]);
    assert_eq!(
        out[1].after.fields()[1].name,
        "embedding",
        "replaced in place"
    );
    for i in [2, 3, 4, 7] {
        assert!(Arc::ptr_eq(&out[i], &input[i]), "record {i} passed changed");
    }
    assert_eq!(vec_of(&out[5], "embedding"), [2.0, f64::from(b'4')]);
    assert_eq!(vec_of(&out[6], "embedding")[0], 6.0);
    assert!(
        input[0].after.get("embedding").is_none(),
        "the source's record changed"
    );
    let reqs = a.stand.requests();
    assert_eq!(reqs.len(), 2);
    let mut bodies: Vec<String> = reqs
        .iter()
        .map(|r| String::from_utf8(r.body.clone()).unwrap())
        .collect();
    bodies.sort();
    let fit: Vec<&str> = include_str!("tests/fit_bodies.txt").lines().collect();
    assert_eq!(bodies, [fit[1], fit[0]]);
    for r in &reqs {
        assert_eq!(r.method, "POST");
        assert_eq!(r.header("authorization"), "Bearer k");
        assert_eq!(r.header("content-type"), "application/json");
    }
    // Again: every vector is cached.
    let (_, errs, res) = run(&mut e, &input);
    assert!(res.is_ok() && errs.is_empty());
    assert_eq!((a.calls(), e.cached()), (2, 3));
    let mut got = Vec::new();
    e.apply(Arc::clone(&input[0]), &mut |o| got.push(o))
        .unwrap();
    assert_eq!(got.len(), 1);
}

/// The bodies of texts Go's `json.Marshal` escapes, and of a model asked no dimensions, as fit's.
#[test]
fn bodies() {
    let a = Api::new();
    let fit: Vec<&str> = include_str!("tests/fit_bodies.txt").lines().collect();
    for (params, text, want) in [
        (r#""dimensions": 2"#, "<&> \u{2028} é \u{1}", fit[2]),
        (r#""attempts": 1"#, "x", fit[3]),
    ] {
        let mut e = load(&format!(
            r#"{{"url": {:?}, "model": "m", "fields": ["t"], {params}}}"#,
            a.url()
        ))
        .unwrap();
        let before = a.calls();
        let (_, errs, res) = run(&mut e, &[rec(Op::Insert, vec![f("t", s(text))])]);
        assert!(res.is_ok() && errs.is_empty(), "{errs:?}");
        let r = &a.stand.requests()[before];
        assert_eq!(String::from_utf8_lossy(&r.body), want);
        assert_eq!(r.header("authorization"), "", "no key");
    }
}

/// fit's TestFailures: the records of a request that fails, or a text refused, failed alone; a
/// text too long; every record once the pipeline stops.
#[test]
fn failures() {
    let a = Api::new();
    let mut e = load(&format!(
        r#"{{"url": {:?}, "model": "m", "fields": ["t"], "max_text_bytes": 10, "attempts": 2}}"#,
        a.url()
    ))
    .unwrap();
    let one = |t: &str| rec(Op::Insert, vec![f("t", s(t))]);
    let input = [
        one("ok"),
        one("refuse"),
        one("too long a text"),
        one("fine"),
    ];
    let (out, errs, res) = run(&mut e, &input);
    assert!(res.is_ok(), "{res:?}");
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert!(errs[&1].contains("answered 400"), "{errs:?}");
    assert!(errs[&2].contains("max_text_bytes"), "{errs:?}");
    assert!(out[0].is_some() && out[3].is_some());
    // The batch once, then each text alone.
    assert_eq!(a.calls(), 4);
    let err = e
        .apply(Arc::clone(&input[1]), &mut |_| panic!("emitted"))
        .unwrap_err();
    assert!(err.contains("answered 400"), "{err}");
    for (status, answer, calls) in [
        (500, "", 2),
        (401, "", 1),
        (0, "not json", 1),
        (0, r#"{"data": []}"#, 1),
        (0, r#"{"data": [{"index": 3, "embedding": [1]}]}"#, 1),
        (0, r#"{"data": [{"index": 0, "embedding": []}]}"#, 1),
        (0, r#"{"data": [{"index": 0, "embedding": ["x"]}]}"#, 1),
    ] {
        a.set(status, answer);
        let before = a.calls();
        let (out, errs, res) = run(&mut e, &[one(&format!("x{status}{}", answer.len()))]);
        assert!(
            res.is_ok() && out[0].is_none() && errs.contains_key(&0),
            "{status} {answer}: {res:?} {errs:?}"
        );
        assert_eq!(a.calls() - before, calls, "{status} {answer}: {errs:?}");
    }
    a.set(0, "");
    let mut dead = load(&format!(
        r#"{{"url": "{}/v1", "model": "m", "fields": ["t"], "attempts": 1, "timeout": "1s"}}"#,
        closed_url()
    ))
    .unwrap();
    let (_, errs, _) = run(&mut dead, &[one("a")]);
    assert!(errs[&0].contains("127.0.0.1:"), "{errs:?}");
    // The pipeline's run stops: every record fails.
    let ctx = Ctx::new();
    e.bind(&ctx);
    ctx.cancel();
    let (_, _, res) = run(&mut e, &[one("after")]);
    assert!(res.unwrap_err().contains("stopping"));
}

/// A request under way when the pipeline stops is let go at once, not after its timeout.
#[test]
fn stop_during_request() {
    let stand = Arc::new(Stand::new(Arc::new(|_, _: &Req| Reply::Hang)));
    let mut e = load(&format!(
        r#"{{"url": "{}/v1", "model": "m", "fields": ["t"], "timeout": "30s"}}"#,
        stand.url()
    ))
    .unwrap();
    let ctx = Ctx::new();
    e.bind(&ctx);
    let canceller = {
        let (stand, ctx) = (Arc::clone(&stand), ctx.clone());
        std::thread::spawn(move || {
            assert!(stand.wait_requests(1, Duration::from_secs(10)));
            ctx.cancel();
        })
    };
    let started = Instant::now();
    let (_, _, res) = run(&mut e, &[rec(Op::Insert, vec![f("t", s("x"))])]);
    canceller.join().unwrap();
    assert!(res.unwrap_err().contains("stopping"));
    assert!(started.elapsed() < Duration::from_secs(10));
}

/// fit's TestLLMProxy, the transform's part: llm.proxy's API called on loopback; its URL of each
/// address; a certificate that does not read refused. The TLS part is [`tls`]'s.
#[test]
fn llm_proxy() {
    let a = Api::new();
    let port = a.stand.url().rsplit_once(':').unwrap().1.to_owned();
    let mut p = conf(r#"{"url": "http://x", "model": "m", "fields": ["t"]}"#, "").unwrap();
    p.url.clear();
    // Given neither, as only a config the checks did not run on could.
    let err = make(&p).unwrap_err();
    assert!(err.contains("llm.proxy"), "{err}");
    p.proxy = Some(EmbedProxy {
        address: format!("0.0.0.0:{port}"),
        cert_file: String::new(),
    });
    let mut e = make(&p).unwrap();
    let (_, errs, res) = run(&mut e, &[rec(Op::Insert, vec![f("t", s("hi"))])]);
    assert!(res.is_ok() && errs.is_empty(), "{res:?} {errs:?}");
    assert_eq!(a.stand.requests()[0].target, "/v1/embeddings");
    for (address, want) in [
        ("[::]:8080", "http://[::1]:8080/v1"),
        ("10.0.0.1:8080", "http://10.0.0.1:8080/v1"),
        (":8080", "http://127.0.0.1:8080/v1"),
        ("localhost:8080", "http://localhost:8080/v1"),
        ("[::1]:8080", "http://[::1]:8080/v1"),
    ] {
        let api = EmbedProxy {
            address: address.into(),
            cert_file: String::new(),
        };
        assert_eq!(
            proxy_url(&api).unwrap(),
            (want.to_owned(), None),
            "{address}"
        );
    }
    let dir = std::env::temp_dir().join(format!("akit-sync-embed-pem-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bad = dir.join("bad.pem");
    std::fs::write(
        &bad,
        "-----BEGIN CERTIFICATE-----\neA==\n-----END CERTIFICATE-----\n",
    )
    .unwrap();
    let empty = dir.join("empty.pem");
    std::fs::write(&empty, "x").unwrap();
    for (address, cert) in [
        ("nohost", String::new()),
        (":1", bad.display().to_string()),
        (":1", empty.display().to_string()),
        (":1", dir.join("none").display().to_string()),
    ] {
        p.proxy = Some(EmbedProxy {
            address: address.into(),
            cert_file: cert.clone(),
        });
        let err = make(&p).unwrap_err();
        assert!(err.contains("llm.proxy"), "{address} {cert}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// fit's TestProvisionErrors, the check that reads the environment; the others are the
/// config's (`akit-config`'s `sync::embed` tests).
#[test]
fn provision_errors() {
    let err =
        load(r#"{"url": "http://x", "model": "m", "fields": ["t"], "api_key_env": "EMBED_NONE"}"#)
            .unwrap_err();
    assert!(err.contains("api_key_env"), "{err}");
}

/// A pipeline: generate's records through `embed` into memory, each insert and update with the
/// vector of its name, the deletes passed, the API's first two answers 503 tried again.
#[test]
fn pipeline() {
    let stand = Stand::new(Arc::new(|n, r: &Req| {
        if n <= 2 {
            Reply::status(503, "busy")
        } else {
            answer(&inputs(r))
        }
    }));
    let dir = std::env::temp_dir().join(format!("akit-sync-embed-{}", std::process::id()));
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"source": {{"module": "generate", "params": {{"records": 30}}}},
		"transforms": [{{"module": "embed", "params": {{"url": "{}/v1", "model": "m", "fields": ["name"], "batch_records": 4}}}}],
		"sinks": [{{"name": "s", "sink": {{"module": "memory", "params": {{"store": "embed-pipeline"}}}}}}]}}]}}}}"#,
        dir.join("state"),
        stand.url()
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let opts = Options {
        registry: crate::register(Registry::standard()),
        ..Options::default()
    };
    let store = memory_store("embed-pipeline");
    store.reset();
    let st = run_pipeline(c.sync.as_ref().unwrap(), "p", opts, &Ctx::new()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(st.state, "finished", "{st:?}");
    let recs = store.records();
    assert_eq!(recs.len(), 30);
    let mut deletes = 0;
    for r in &recs {
        if r.op == Some(Op::Delete) {
            deletes += 1;
            assert!(r.after.get("embedding").is_none());
            continue;
        }
        let Some(Value::String(name)) = r.after.get("name") else {
            panic!("{r:?}")
        };
        assert_eq!(
            vec_of(r, "embedding"),
            [name.len() as f64, f64::from(name.as_bytes()[0])]
        );
    }
    assert!(deletes > 0);
    // Each text once, in requests of at most 4 texts.
    let reqs = stand.requests();
    assert!(reqs.iter().all(|r| inputs(r).len() <= 4));
}
