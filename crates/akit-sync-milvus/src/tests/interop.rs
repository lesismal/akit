//! fit's interop tests of the milvus sink (`test/sync/vector_test.go`'s `TestMilvusConverges`
//! and `TestMilvusDeleteKeyTypes`), against a real Milvus: `milvusdb/milvus:v2.5.17` standalone,
//! as fit's `test/sync/obs.sh` starts it; and its `TestEmbedToVectorsAcrossKills`: generate's
//! records through the `embed` transform (against a stand-in embeddings API), and again each
//! given a fixed vector by the `fields` transform, into Qdrant and Milvus, the pipeline killed at
//! random points.
//!
//! They are `#[ignore]`d, and run with `cargo test -p akit-sync-milvus -- --ignored` when
//! `AKIT_SYNC_MILVUS_URL` names the server (`http://127.0.0.1:19530`, with
//! `AKIT_SYNC_MILVUS_TOKEN`, `root:Milvus` by default) and, for the test into both,
//! `AKIT_SYNC_QDRANT_URL` the Qdrant; without them they are skipped, unless
//! `AKIT_SYNC_INTEROP=required`, which fails instead. Each read asks for strong consistency.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use akio_http::Method;
use akit_config::sync::LogConn;
use akit_sync::{
    Ctx, Field, Op, Options, Point, Record, Registry, Sink as _, Value, parse_plain, run_pipeline,
};
use akit_sync_loki::rest::{Conn, Request};

use super::load;

#[allow(dead_code, unreachable_pub)]
#[path = "../../../akit-sync-embed/src/tests/stand.rs"]
mod stand;

use stand::{Reply, Req, Stand};

const DIMS: usize = 4;

fn env_or_skip(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(u) if !u.is_empty() => Some(u.trim_end_matches('/').to_owned()),
        _ => {
            assert!(
                std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
                "{name} is not set"
            );
            eprintln!("skipped: {name} is not set (fit's test/sync/obs.sh starts the servers)");
            None
        }
    }
}

fn token() -> String {
    std::env::var("AKIT_SYNC_MILVUS_TOKEN")
        .ok()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "root:Milvus".into())
}

/// The vector of `text` (fit's `fakeVector`): the first bytes of its SHA-256, over 256.
fn fake_vector(text: &str) -> Vec<f64> {
    let h = akio_crypto::hash::Sha256::digest(text.as_bytes());
    h.iter().take(DIMS).map(|b| f64::from(*b) / 256.0).collect()
}

/// A record of `id` with text `v` and its vector (fit's `vecRec`).
fn vec_rec(ns: &str, op: Op, id: i64, v: &str, vec: &[f64]) -> Arc<Record> {
    let row = Value::Map(vec![
        Field::new("id", Value::Int(id)),
        Field::new("v", Value::String(v.into())),
        Field::new(
            "embedding",
            Value::Array(vec.iter().map(|f| Value::Float(*f)).collect()),
        ),
    ]);
    let mut r = record! {
        namespace: ns.into(),
        op: Some(op),
        key: Value::Map(vec![Field::new("id", Value::Int(id))]),
    };
    if op == Op::Delete {
        r.before = row;
    } else {
        r.after = row;
    }
    Arc::new(r)
}

/// Inserts of 200 ids, then updates, deletes and inserts again of some, and the text each id
/// is left with (fit's `vecChanges`).
fn vec_changes(ns: &str) -> (Vec<Arc<Record>>, BTreeMap<i64, String>) {
    let mut recs = Vec::new();
    let mut want = BTreeMap::new();
    let mut add = |op: Op, id: i64, v: String| {
        recs.push(vec_rec(ns, op, id, &v, &fake_vector(&v)));
        if op == Op::Delete {
            want.remove(&id);
        } else {
            want.insert(id, v);
        }
    };
    for id in 0..200 {
        add(Op::Insert, id, format!("v1-{id}"));
    }
    for id in 0..200 {
        if id % 10 == 0 {
            add(Op::Delete, id, format!("v1-{id}"));
            add(Op::Insert, id, format!("v3-{id}"));
        } else if id % 5 == 0 {
            add(Op::Delete, id, format!("v1-{id}"));
        } else if id % 2 == 0 {
            add(Op::Update, id, format!("v2-{id}"));
        }
    }
    (recs, want)
}

fn floats(v: &Value) -> Vec<f64> {
    v.elems()
        .iter()
        .map(|e| match e {
            Value::Float(f) => *f,
            #[allow(clippy::cast_precision_loss)]
            Value::Int(n) => *n as f64,
            other => panic!("{other:?}"),
        })
        .collect()
}

fn int(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Int(n)) => *n,
        other => panic!("{other:?}"),
    }
}

/// A server the tests call themselves, JSON in and out.
struct Server {
    conn: Conn,
    headers: Vec<(String, String)>,
}

impl Server {
    fn new(url: &str, headers: Vec<(String, String)>) -> Server {
        let conn = Conn::new(
            &LogConn {
                urls: vec![url.to_owned()],
                timeout: Duration::from_secs(60),
                ..LogConn::default()
            },
            Vec::new(),
            None,
        )
        .unwrap();
        Server { conn, headers }
    }

    /// Sends a request; its answer's status and JSON.
    fn call(&self, method: Method, path: &str, body: &str) -> (u16, Value) {
        let mut headers = self.headers.clone();
        headers.push(("Content-Type".into(), "application/json".into()));
        let r = self
            .conn
            .send(
                &Ctx::new(),
                &Request {
                    method,
                    path: path.to_owned(),
                    headers,
                    body: body.as_bytes().to_vec(),
                },
            )
            .unwrap();
        let text = String::from_utf8_lossy(&r.body).into_owned();
        (r.status, parse_plain(&text).unwrap_or(Value::String(text)))
    }
}

/// The Milvus of the tests (fit's `milvus`).
struct Milvus {
    url: String,
    s: Server,
}

impl Milvus {
    fn new(url: &str) -> Milvus {
        Milvus {
            url: url.to_owned(),
            s: Server::new(
                url,
                vec![("Authorization".into(), format!("Bearer {}", token()))],
            ),
        }
    }

    /// Calls the RESTful API; its `data`, failing the test on a code other than 0.
    fn call(&self, path: &str, body: &str) -> Value {
        let (st, v) = self.s.call(Method::Post, path, body);
        assert!(
            st == 200 && v.get("code").is_some_and(|c| *c == Value::Int(0)),
            "{path}: {st} {v:?}"
        );
        v.get("data").cloned().unwrap_or_default()
    }

    /// Makes the collection anew: an Int64 primary key id, a vector of [`DIMS`], the dynamic
    /// field on, loaded (fit's `collection`).
    fn collection(&self, name: &str) {
        self.call(
            "/v2/vectordb/collections/drop",
            &format!(r#"{{"collectionName": "{name}"}}"#),
        );
        self.call(
            "/v2/vectordb/collections/create",
            &format!(
                r#"{{"collectionName": "{name}", "dimension": {DIMS}, "primaryFieldName": "id", "idType": "Int64", "vectorFieldName": "embedding", "metricType": "L2", "autoId": false}}"#
            ),
        );
    }

    /// The collection's field `field`, by id, each vector checked to be [`fake_vector`]'s of it
    /// (fit's `entities`).
    fn entities(&self, name: &str, field: &str) -> BTreeMap<i64, String> {
        let data = self.call(
            "/v2/vectordb/entities/query",
            &format!(
                r#"{{"collectionName": "{name}", "filter": "id >= 0", "limit": 16384, "outputFields": ["id", "{field}", "embedding"], "consistencyLevel": "Strong"}}"#
            ),
        );
        let mut out = BTreeMap::new();
        for r in data.elems() {
            let id = int(r.get("id"));
            let text = r
                .get(field)
                .map(|t| t.text().to_owned())
                .unwrap_or_default();
            let got = floats(r.get("embedding").unwrap());
            let want = fake_vector(&text);
            #[allow(clippy::cast_possible_truncation)]
            let same = got.len() == DIMS
                && got
                    .iter()
                    .zip(&want)
                    .all(|(a, b)| (*a as f32) == (*b as f32));
            assert!(same, "entity {id}'s vector {got:?} is not of {text:?}");
            out.insert(id, text);
        }
        out
    }

    fn count(&self, c: &str) -> i64 {
        let data = self.call(
            "/v2/vectordb/entities/query",
            &format!(
                r#"{{"collectionName": "{c}", "filter": "", "outputFields": ["count(*)"], "consistencyLevel": "Strong"}}"#
            ),
        );
        let rows = data.elems();
        assert_eq!(rows.len(), 1, "{c}: {data:?}");
        int(rows[0].get("count(*)"))
    }

    fn sink(&self, params: &str) -> crate::MilvusSink {
        load(&format!(
            r#"{{"url": {:?}, "token_env": "AKIT_TEST_MILVUS_TOKEN"{params}}}"#,
            self.url
        ))
        .unwrap()
    }
}

fn write_all(s: &dyn akit_sync::Sink, recs: &[Arc<Record>], n: usize) {
    for chunk in recs.chunks(n) {
        s.write(&Ctx::new(), chunk).unwrap();
    }
}

/// fit's `TestMilvusConverges`: entities upserted and deleted, then the batch again from its
/// middle and from its start: the collection ends as the changes say; a vector of the wrong size
/// fails for good at its record.
#[test]
#[ignore = "needs a Milvus: AKIT_SYNC_MILVUS_URL"]
fn milvus_converges() {
    let Some(url) = env_or_skip("AKIT_SYNC_MILVUS_URL") else {
        return;
    };
    let m = Milvus::new(&url);
    m.collection("akit_converge");
    let s = m.sink(r#", "collection": "akit_{namespace}""#);
    let (recs, want) = vec_changes("converge");
    write_all(&s, &recs, 37);
    write_all(&s, &recs[recs.len() / 2..], 23);
    write_all(&s, &recs, 101);
    assert_eq!(m.entities("akit_converge", "v"), want);
    m.sink(r#", "collection": "akit_converge""#)
        .test(&Ctx::new())
        .unwrap();
    let bad = [
        vec_rec("converge", Op::Insert, 1000, "a", &fake_vector("a")),
        vec_rec("converge", Op::Insert, 1001, "b", &[1.0, 2.0]),
        vec_rec("converge", Op::Insert, 1002, "c", &fake_vector("c")),
    ];
    let e = s.write(&Ctx::new(), &bad).unwrap_err();
    assert_eq!(e.index, Some(1), "{e:?}");
    assert!(e.permanent, "{e:?}");
    eprintln!("{e}");
}

/// fit's `TestMilvusDeleteKeyTypes`: deletes by keys of the other type than the collection's
/// primary key, int keys into a VarChar key, strings of digits into an Int64 one.
#[test]
#[ignore = "needs a Milvus: AKIT_SYNC_MILVUS_URL"]
fn milvus_delete_key_types() {
    let Some(url) = env_or_skip("AKIT_SYNC_MILVUS_URL") else {
        return;
    };
    let m = Milvus::new(&url);
    m.call(
        "/v2/vectordb/collections/drop",
        r#"{"collectionName": "akit_keys_varchar"}"#,
    );
    m.call(
        "/v2/vectordb/collections/create",
        &format!(
            r#"{{"collectionName": "akit_keys_varchar", "dimension": {DIMS}, "primaryFieldName": "id", "idType": "VarChar", "params": {{"max_length": 64}}, "vectorFieldName": "embedding", "metricType": "L2", "autoId": false}}"#
        ),
    );
    m.collection("akit_keys_int64");
    let vec: Vec<Value> = (0..DIMS).map(|i| Value::Float(i as f64)).collect();
    let recs = |ns: &str, key: &dyn Fn(i64) -> Value, op: Op| -> Vec<Arc<Record>> {
        (0..10)
            .map(|i| {
                let row = Value::Map(vec![
                    Field::new("v", Value::String(i.to_string())),
                    Field::new("embedding", Value::Array(vec.clone())),
                ]);
                let mut r = record! {
                    namespace: ns.into(),
                    op: Some(op),
                    key: key(i),
                };
                if op == Op::Delete {
                    r.before = row;
                } else {
                    r.after = row;
                }
                Arc::new(r)
            })
            .collect()
    };
    let s = m.sink(r#", "collection": "akit_keys_{namespace}""#);
    let int_key = |i: i64| Value::Map(vec![Field::new("id", Value::Int(i))]);
    let digits = |i: i64| Value::String(i.to_string());
    write_all(&s, &recs("varchar", &int_key, Op::Insert), 10);
    write_all(&s, &recs("int64", &digits, Op::Insert), 10);
    assert_eq!(
        (m.count("akit_keys_varchar"), m.count("akit_keys_int64")),
        (10, 10)
    );
    write_all(&s, &recs("varchar", &int_key, Op::Delete)[..6], 10);
    write_all(&s, &recs("int64", &digits, Op::Delete)[..6], 10);
    assert_eq!(
        (m.count("akit_keys_varchar"), m.count("akit_keys_int64")),
        (4, 4)
    );
}

/// A small generator of the seeded random choices.
struct Rand(u64);

impl Rand {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Runs the pipeline killed at a random point up to 8 times, then to its end (fit's
/// `runKilled`); returns how many times it was killed.
fn run_killed(cfg: &akit_config::sync::Sync, reg: &dyn Fn() -> Registry, rnd: &mut Rand) -> usize {
    let mut kills = 0;
    for round in 0..8 {
        let at = if round == 0 {
            Point::Emitted
        } else {
            Point::ALL[usize::try_from(rnd.below(Point::ALL.len() as u64)).unwrap()]
        };
        let nth = if matches!(at, Point::CheckpointWritten | Point::CheckpointSaved) {
            1 + u32::try_from(rnd.below(3)).unwrap()
        } else {
            1 + u32::try_from(rnd.below(500)).unwrap()
        };
        let seen = Arc::new(AtomicU32::new(0));
        let st = run_pipeline(
            cfg,
            "p",
            Options {
                registry: reg(),
                crash: Some(Arc::new(move |_, p| {
                    p == at && seen.fetch_add(1, Ordering::AcqRel) + 1 == nth
                })),
                ..Options::default()
            },
            &Ctx::new(),
        )
        .unwrap();
        match st.state {
            "killed" => kills += 1,
            "finished" => return kills,
            _ => panic!("the pipeline is {}: {st:?}", st.state),
        }
    }
    let st = run_pipeline(
        cfg,
        "p",
        Options {
            registry: reg(),
            ..Options::default()
        },
        &Ctx::new(),
    )
    .unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    kills
}

/// fit's `TestEmbedToVectorsAcrossKills`, without `embed`: generate's inserts, updates and
/// deletes, each row given the same vector by the `fields` transform, into Qdrant and Milvus,
/// killed at random points and started again from the checkpoint: both end with every row the
/// records leave, and the deletes gone.
#[test]
#[ignore = "needs a Milvus and a Qdrant: AKIT_SYNC_MILVUS_URL, AKIT_SYNC_QDRANT_URL"]
fn vectors_across_kills() {
    across_kills(
        "akit_kills",
        r#"{"module": "fields", "params": {"set": {"embedding": [{"float": 0.25}, {"float": 0.5}, {"float": 0.75}, {"float": 1}]}}}"#,
        &|r| r,
        // Qdrant normalizes a Cosine collection's vectors.
        &|_, v| same_direction(v, &[0.25, 0.5, 0.75, 1.0]),
    );
}

/// fit's `TestEmbedToVectorsAcrossKills`: generate's inserts, updates and deletes through the
/// `embed` transform, against a stand-in embeddings API making [`fake_vector`]'s vectors, into
/// Qdrant and Milvus, killed at random points and started again from the checkpoint: both end
/// with every row the records leave, each with the vector of its text, and the deletes gone.
#[test]
#[ignore = "needs a Milvus and a Qdrant: AKIT_SYNC_MILVUS_URL, AKIT_SYNC_QDRANT_URL"]
fn embed_to_vectors_across_kills() {
    let calls = Arc::new(AtomicU32::new(0));
    let seen = Arc::clone(&calls);
    let api = Stand::new(Arc::new(move |_, r: &Req| {
        seen.fetch_add(1, Ordering::Relaxed);
        let v = parse_plain(std::str::from_utf8(&r.body).unwrap_or("")).unwrap_or_default();
        let (true, Some(Value::Array(input))) = (r.target == "/v1/embeddings", v.get("input"))
        else {
            return Reply::status(400, "no");
        };
        let mut b = String::from(r#"{"data":["#);
        for (i, t) in input.iter().enumerate() {
            let Value::String(t) = t else {
                return Reply::status(400, "not a string");
            };
            if i > 0 {
                b.push(',');
            }
            let v: Vec<String> = fake_vector(t).iter().map(f64::to_string).collect();
            b.push_str(&format!(r#"{{"index":{i},"embedding":[{}]}}"#, v.join(",")));
        }
        b.push_str("]}");
        Reply::Answer(
            200,
            vec![("Content-Type".into(), "application/json".into())],
            b.into_bytes(),
        )
    }));
    let url = format!("{}/v1", api.url());
    across_kills(
        "akit_embed",
        &format!(
            r#"{{"module": "embed", "params": {{"url": {url:?}, "model": "fake", "fields": ["name"], "into": "embedding"}}}}"#
        ),
        &akit_sync_embed::register,
        &|name, v| same_direction(v, &fake_vector(name)),
    );
    eprintln!("{} embeddings requests", calls.load(Ordering::Relaxed));
}

/// Whether `a` and `b` point the same way (Qdrant normalizes Cosine vectors; Milvus keeps
/// float32s).
fn same_direction(a: &[f64], b: &[f64]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f64 = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let nb: f64 = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    na > 0.0 && nb > 0.0 && (dot / (na * nb) - 1.0).abs() < 1e-5
}

/// generate's 3,000 records through `transform` into the collection `name` of Qdrant and of
/// Milvus, killed at random points (fit's `TestEmbedToVectorsAcrossKills`); each row's vector
/// is checked by `vector_of` against its text.
fn across_kills(
    name: &str,
    transform: &str,
    more: &dyn Fn(Registry) -> Registry,
    vector_of: &dyn Fn(&str, &[f64]) -> bool,
) {
    let (Some(murl), Some(qurl)) = (
        env_or_skip("AKIT_SYNC_MILVUS_URL"),
        env_or_skip("AKIT_SYNC_QDRANT_URL"),
    ) else {
        return;
    };
    let m = Milvus::new(&murl);
    m.collection(name);
    let q = Server::new(&qurl, Vec::new());
    q.call(Method::Delete, &format!("/collections/{name}"), "");
    let (st, v) = q.call(
        Method::Put,
        &format!("/collections/{name}"),
        &format!(r#"{{"vectors": {{"size": {DIMS}, "distance": "Cosine"}}}}"#),
    );
    assert_eq!(st, 200, "{v:?}");
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seed = u64::try_from(nanos % u128::from(u64::MAX)).unwrap() | 1;
    eprintln!("seed {seed}");
    let mut rnd = Rand(seed);
    let dir = std::env::temp_dir().join(format!("akit-vector-kills-{nanos}"));
    const RECORDS: i64 = 3000;
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
		"source": {{"module": "generate", "params": {{"records": {RECORDS}, "tx_size": 10}}}},
		"transforms": [{transform}],
		"sinks": [
			{{"name": "q", "sink": {{"module": "qdrant", "params": {{"url": {qurl:?}, "collection": {name:?}, "payload": ["id", "name"]}}}}, "batch": {{"max_records": 97, "max_wait": "1ms"}}}},
			{{"name": "m", "sink": {{"module": "milvus", "params": {{"url": {murl:?}, "token_env": "AKIT_TEST_MILVUS_TOKEN", "collection": {name:?}, "fields": ["name", "embedding"]}}}}, "batch": {{"max_records": 131, "max_wait": "1ms"}}}}]}}]}}}}"#,
        dir.join("state"),
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let reg = || {
        let r = more(akit_sync_qdrant::register(Registry::standard()));
        r.sink_of("milvus", |s, reg| match s {
            akit_config::sync::SinkModule::Milvus(c) => {
                Ok(Arc::new(crate::MilvusSink::with_env(c, reg, &super::env)?)
                    as Arc<dyn akit_sync::Sink>)
            }
            other => Err(format!("{:?}", other.name())),
        })
    };
    let kills = run_killed(c.sync.as_ref().unwrap(), &reg, &mut rnd);
    let _ = std::fs::remove_dir_all(&dir);
    let want: BTreeMap<i64, String> = (0..RECORDS)
        .filter(|n| n % 7 != 6)
        .map(|n| (n, format!("record-{n}")))
        .collect();
    let (st, v) = q.call(
        Method::Post,
        &format!("/collections/{name}/points/scroll"),
        r#"{"limit": 100000, "with_payload": true, "with_vector": true}"#,
    );
    assert_eq!(st, 200, "{v:?}");
    let mut got_q = BTreeMap::new();
    for p in v.get("result").unwrap().get("points").unwrap().elems() {
        let pl = p.get("payload").unwrap();
        let (id, text) = (int(pl.get("id")), pl.get("name").unwrap().text().to_owned());
        assert!(
            vector_of(&text, &floats(p.get("vector").unwrap())),
            "Qdrant's point {id}'s vector is not of {text:?}"
        );
        got_q.insert(id, text);
    }
    assert_eq!(got_q, want, "Qdrant");
    let data = m.call(
        "/v2/vectordb/entities/query",
        &format!(
            r#"{{"collectionName": {name:?}, "filter": "id >= 0", "limit": 16384, "outputFields": ["id", "name", "embedding"], "consistencyLevel": "Strong"}}"#
        ),
    );
    let mut got_m = BTreeMap::new();
    for r in data.elems() {
        let (id, text) = (int(r.get("id")), r.get("name").unwrap().text().to_owned());
        assert!(
            vector_of(&text, &floats(r.get("embedding").unwrap())),
            "Milvus's entity {id}'s vector is not of {text:?}"
        );
        got_m.insert(id, text);
    }
    assert_eq!(got_m, want, "Milvus");
    eprintln!("{} rows across {kills} kills", want.len());
}
