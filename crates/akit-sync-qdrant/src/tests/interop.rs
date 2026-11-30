//! fit's interop test of the qdrant sink (`test/sync/vector_test.go`'s `TestQdrantConverges`),
//! against a real Qdrant: `qdrant/qdrant:v1.15.4`, as fit's `test/sync/obs.sh` starts it. (The
//! pipeline across kills into Qdrant and Milvus is akit-sync-milvus's.)
//!
//! It is `#[ignore]`d, and runs with `cargo test -p akit-sync-qdrant -- --ignored` when
//! `AKIT_SYNC_QDRANT_URL` names the server (`http://127.0.0.1:6333`); without it it is skipped,
//! unless `AKIT_SYNC_INTEROP=required`, which fails instead. Qdrant applies a write before it
//! answers (`wait=true`), so what the test wrote is there to read once its writes return.

use std::sync::Arc;
use std::time::Duration;

use akio_http::Method;
use akit_config::sync::LogConn;
use akit_sync::{Ctx, Field, Op, Record, Sink as _, Value, parse_plain};
use akit_sync_loki::rest::{Conn, Request};

use super::load;

/// The size of the tests' vectors (fit's `vecDims`).
pub(crate) const DIMS: usize = 4;

fn base() -> Option<String> {
    match std::env::var("AKIT_SYNC_QDRANT_URL") {
        Ok(u) if !u.is_empty() => Some(u.trim_end_matches('/').to_owned()),
        _ => {
            assert!(
                std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
                "AKIT_SYNC_QDRANT_URL is not set"
            );
            eprintln!(
                "skipped: AKIT_SYNC_QDRANT_URL is not set (fit's test/sync/obs.sh starts Qdrant)"
            );
            None
        }
    }
}

/// The vector of `text` (fit's `fakeVector`): the first bytes of its SHA-256, over 256.
pub(crate) fn fake_vector(text: &str) -> Vec<f64> {
    let h = akio_crypto::hash::Sha256::digest(text.as_bytes());
    h.iter().take(DIMS).map(|b| f64::from(*b) / 256.0).collect()
}

/// A record of `id` with text `v` and its vector (fit's `vecRec`).
pub(crate) fn vec_rec(ns: &str, op: Op, id: i64, v: &str, vec: &[f64]) -> Arc<Record> {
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
pub(crate) fn vec_changes(ns: &str) -> (Vec<Arc<Record>>, std::collections::BTreeMap<i64, String>) {
    let mut recs = Vec::new();
    let mut want = std::collections::BTreeMap::new();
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

/// Whether `a` and `b` point the same way: Qdrant keeps a cosine collection's vectors
/// normalized (fit's `sameDirection`).
pub(crate) fn same_direction(a: &[f64], b: &[f64]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let (mut dot, mut na, mut nb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    dot * dot > 0.9999 * na * nb
}

/// A Qdrant the test calls itself.
pub(crate) struct Qdrant {
    conn: Conn,
}

impl Qdrant {
    pub(crate) fn new(url: &str) -> Qdrant {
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
        Qdrant { conn }
    }

    /// Sends a request, its answer's body; a status past 299 fails unless `any`.
    pub(crate) fn call(&self, method: Method, path: &str, body: &str, any: bool) -> Value {
        let r = self
            .conn
            .send(
                &Ctx::new(),
                &Request {
                    method,
                    path: path.to_owned(),
                    headers: vec![("Content-Type".into(), "application/json".into())],
                    body: body.as_bytes().to_vec(),
                },
            )
            .unwrap();
        let text = String::from_utf8_lossy(&r.body).into_owned();
        assert!(any || r.status < 300, "{path}: {} {text}", r.status);
        parse_plain(&text).unwrap_or_default()
    }

    /// Makes the collection `name` anew, of vectors of [`DIMS`] (fit's `collection`).
    pub(crate) fn collection(&self, name: &str) {
        self.call(Method::Delete, &format!("/collections/{name}"), "", true);
        self.call(
            Method::Put,
            &format!("/collections/{name}"),
            &format!(r#"{{"vectors": {{"size": {DIMS}, "distance": "Cosine"}}}}"#),
            false,
        );
    }

    /// The collection's points' payload field `field`, by the payload's id, each vector checked
    /// to be [`fake_vector`]'s of it (fit's `points`).
    pub(crate) fn points(
        &self,
        name: &str,
        field: &str,
    ) -> std::collections::BTreeMap<i64, String> {
        let v = self.call(
            Method::Post,
            &format!("/collections/{name}/points/scroll"),
            r#"{"limit": 100000, "with_payload": true, "with_vector": true}"#,
            false,
        );
        let mut out = std::collections::BTreeMap::new();
        let pts = v.get("result").and_then(|r| r.get("points")).unwrap();
        for p in pts.elems() {
            let pl = p.get("payload").unwrap();
            let id = match pl.get("id") {
                Some(Value::Int(n)) => *n,
                other => panic!("{other:?}"),
            };
            let text = pl
                .get(field)
                .map(|t| t.text().to_owned())
                .unwrap_or_default();
            let vec: Vec<f64> = p
                .get("vector")
                .unwrap()
                .elems()
                .iter()
                .map(|e| match e {
                    Value::Float(f) => *f,
                    Value::Int(n) => *n as f64,
                    other => panic!("{other:?}"),
                })
                .collect();
            assert!(
                same_direction(&vec, &fake_vector(&text)),
                "point {id}'s vector {vec:?} is not of {text:?}"
            );
            out.insert(id, text);
        }
        out
    }
}

pub(crate) fn write_all(s: &dyn akit_sync::Sink, recs: &[Arc<Record>], n: usize) {
    for chunk in recs.chunks(n) {
        s.write(&Ctx::new(), chunk).unwrap();
    }
}

/// fit's `TestQdrantConverges`: points upserted and deleted, then the batch again from its
/// middle and from its start: the collection ends as the changes say; a vector of the wrong size
/// fails for good at its record.
#[test]
#[ignore = "needs a Qdrant: AKIT_SYNC_QDRANT_URL"]
fn qdrant_converges() {
    let Some(base) = base() else { return };
    let q = Qdrant::new(&base);
    q.collection("akit_converge");
    let s = load(&format!(
        r#"{{"url": {base:?}, "collection": "akit_{{namespace}}"}}"#
    ))
    .unwrap();
    let (recs, want) = vec_changes("converge");
    write_all(&s, &recs, 37);
    write_all(&s, &recs[recs.len() / 2..], 23);
    write_all(&s, &recs, 101);
    assert_eq!(q.points("akit_converge", "v"), want);
    load(&format!(
        r#"{{"url": {base:?}, "collection": "akit_converge"}}"#
    ))
    .unwrap()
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
