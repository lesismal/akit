//! fit's interop tests (`test/sync/elasticsearch_test.go`), against real clusters: Elasticsearch
//! 8 and OpenSearch 2, each a single node with security on (TLS from its own CA, basic
//! authentication), as fit's `test/sync/run.sh` starts them
//! (`docker.elastic.co/elasticsearch/elasticsearch:8.19.3` and
//! `opensearchproject/opensearch:2.19.3`), the backpressure test wanting a write thread pool of
//! one thread and a queue of one (`thread_pool.write.size: 1`, `thread_pool.write.queue_size:
//! 1`).
//!
//! They are `#[ignore]`d, and run with `cargo test -p akit-sync-elasticsearch -- --ignored`
//! when the environment names the clusters: `AKIT_SYNC_ES_URL`, `AKIT_SYNC_ES_CA` and
//! `AKIT_SYNC_ES_PASSWORD` (the user `elastic`), `AKIT_SYNC_OS_URL`, `AKIT_SYNC_OS_CA` and
//! `AKIT_SYNC_OS_PASSWORD` (the user `admin`); a cluster not named is skipped, unless
//! `AKIT_SYNC_INTEROP=required`, which fails instead.

use std::sync::Arc;

use akio_http::Method;
use akit_config::value::Value as Json;
use akit_sync::{Ctx, Field, Op, Options, Record, Registry, Sink, Value, run_pipeline};

use super::{TempDir, conf};
use crate::conn::{Conn, ConnParams};
use crate::{ElasticsearchSink, register};

/// A cluster the tests write to.
struct Cluster {
    name: &'static str,
    env: &'static str,
    url: String,
    ca: String,
    user: &'static str,
    password: String,
    admin: Conn,
}

fn clusters() -> Vec<Cluster> {
    let mut cs = Vec::new();
    for (name, env, user) in [
        ("elasticsearch", "ES", "elastic"),
        ("opensearch", "OS", "admin"),
    ] {
        let var = |k: &str| std::env::var(format!("AKIT_SYNC_{env}_{k}")).unwrap_or_default();
        let url = var("URL");
        if url.is_empty() {
            assert!(
                std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
                "AKIT_SYNC_{env}_URL is not set"
            );
            eprintln!("skipped {name}: AKIT_SYNC_{env}_URL is not set");
            continue;
        }
        let (ca, password) = (var("CA"), var("PASSWORD"));
        let p = ConnParams {
            urls: vec![url.trim_end_matches('/').to_owned()],
            username: user.into(),
            password_env: "PASSWORD".into(),
            ca_file: ca.clone(),
            timeout: std::time::Duration::from_secs(60),
            ..ConnParams::default()
        };
        let pw = password.clone();
        let admin = Conn::with_env(&p, None, &move |_| Some(pw.clone())).unwrap();
        cs.push(Cluster {
            name,
            env,
            url,
            ca,
            user,
            password,
            admin,
        });
    }
    cs
}

impl Cluster {
    /// Sends a request as the cluster's admin, failing the test on a status past 299.
    fn call(&self, method: Method, path: &str, body: &str) -> Json {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let r = self
            .admin
            .send(
                &Ctx::new(),
                method,
                path,
                query,
                body.as_bytes(),
                "application/json",
            )
            .unwrap();
        let text = String::from_utf8_lossy(&r.body).into_owned();
        assert!(r.status <= 299, "{path}: {} {text}", r.status);
        akit_config::value::parse(&text).unwrap_or(Json::Null)
    }

    /// The index's documents by `_id`, each compact.
    fn docs(&self, index: &str) -> std::collections::BTreeMap<String, String> {
        self.call(Method::Post, &format!("/{index}/_refresh"), "");
        let r = self.call(
            Method::Post,
            &format!("/{index}/_search"),
            r#"{"size": 10000, "query": {"match_all": {}}}"#,
        );
        let mut out = std::collections::BTreeMap::new();
        if let Some(Json::Array(hits)) = r.get("hits").and_then(|h| h.get("hits")) {
            for h in hits {
                let id = match h.get("_id") {
                    Some(Json::String(s)) => s.clone(),
                    _ => continue,
                };
                let src = h.get("_source").map(Json::to_json).unwrap_or_default();
                out.insert(id, akit_sync::json::compact(&src).unwrap());
            }
        }
        out
    }

    fn count(&self, index: &str) -> i64 {
        self.call(Method::Post, &format!("/{index}/_refresh"), "");
        match self
            .call(Method::Get, &format!("/{index}/_count"), "")
            .get("count")
        {
            Some(Json::Number(n)) => n.parse().unwrap(),
            other => panic!("{other:?}"),
        }
    }

    /// How many writes the write thread pools have refused (429).
    fn rejected(&self) -> i64 {
        let r = self.call(Method::Get, "/_nodes/stats/thread_pool", "");
        let mut n = 0;
        if let Some(Json::Object(nodes)) = r.get("nodes") {
            for (_, node) in nodes {
                if let Some(Json::Number(x)) = node
                    .get("thread_pool")
                    .and_then(|t| t.get("write"))
                    .and_then(|w| w.get("rejected"))
                {
                    n += x.parse::<i64>().unwrap_or(0);
                }
            }
        }
        n
    }

    /// The sink with the cluster's URL, CA and credentials, or `params` in their place.
    fn sink(&self, params: &str) -> ElasticsearchSink {
        let params = if params.is_empty() {
            format!(
                r#"{{"urls": [{:?}], "ca_file": {:?}, "username": {:?}, "password_env": "PASSWORD"}}"#,
                self.url, self.ca, self.user
            )
        } else {
            params.to_owned()
        };
        let pw = self.password.clone();
        ElasticsearchSink::with_env(&conf(&params).unwrap(), &Registry::standard(), &move |_| {
            Some(pw.clone())
        })
        .unwrap()
    }
}

fn rec(ns: &str, op: Op, id: i64, v: &str) -> Arc<Record> {
    let row = Value::Map(vec![
        Field::new("id", Value::Int(id)),
        Field::new("v", Value::String(v.into())),
    ]);
    let mut r = super::mk(ns, Some(op), Value::Null);
    r.key = Value::Map(vec![Field::new("id", Value::Int(id))]);
    if op == Op::Delete {
        r.before = row;
    } else {
        r.after = row;
    }
    Arc::new(r)
}

fn write(s: &ElasticsearchSink, recs: &[Arc<Record>], size: usize) {
    for chunk in recs.chunks(size) {
        s.write(&Ctx::new(), chunk).unwrap();
    }
}

/// fit's `TestElasticsearchConverges`: inserts, updates and deletes of the same documents,
/// replayed from the middle and from the start, as a pipeline does after a crash: the index
/// ends as the changes say.
#[test]
#[ignore = "needs Elasticsearch or OpenSearch: AKIT_SYNC_ES_URL, AKIT_SYNC_OS_URL"]
fn interop_converges() {
    for c in clusters() {
        let index = "akit-sync-converge";
        c.call(
            Method::Delete,
            &format!("/{index}?ignore_unavailable=true"),
            "",
        );
        let mut recs = Vec::new();
        let mut want = std::collections::BTreeMap::new();
        for i in 0..200 {
            recs.push(rec(index, Op::Insert, i, "v1"));
            want.insert(i.to_string(), format!(r#"{{"id":{i},"v":"v1"}}"#));
        }
        for i in 0..200 {
            if i % 10 == 0 {
                recs.push(rec(index, Op::Delete, i, "v1"));
                recs.push(rec(index, Op::Insert, i, "v3"));
                want.insert(i.to_string(), format!(r#"{{"id":{i},"v":"v3"}}"#));
            } else if i % 5 == 0 {
                recs.push(rec(index, Op::Delete, i, "v1"));
                want.remove(&i.to_string());
            } else if i % 2 == 0 {
                recs.push(rec(index, Op::Update, i, "v2"));
                want.insert(i.to_string(), format!(r#"{{"id":{i},"v":"v2"}}"#));
            }
        }
        let s = c.sink("");
        write(&s, &recs, 37);
        write(&s, &recs[recs.len() / 2..], 23);
        write(&s, &recs, 101);
        assert_eq!(c.docs(index), want, "{}", c.name);
    }
}

/// fit's `TestElasticsearchBadDocument`: a bulk with one document its index's mapping refuses:
/// only that one fails, permanently, at its record.
#[test]
#[ignore = "needs Elasticsearch or OpenSearch: AKIT_SYNC_ES_URL, AKIT_SYNC_OS_URL"]
fn interop_bad_document() {
    for c in clusters() {
        let index = "akit-sync-bad";
        c.call(
            Method::Delete,
            &format!("/{index}?ignore_unavailable=true"),
            "",
        );
        c.call(
            Method::Put,
            &format!("/{index}"),
            r#"{"mappings": {"properties": {"id": {"type": "integer"}, "v": {"type": "integer"}}}}"#,
        );
        let recs: Vec<_> = (0..10)
            .map(|i| {
                let v = if i == 4 {
                    "not a number".to_owned()
                } else {
                    i.to_string()
                };
                rec(index, Op::Insert, i, &v)
            })
            .collect();
        let e = c.sink("").write(&Ctx::new(), &recs).unwrap_err();
        assert_eq!(e.index, Some(4), "{}: {e}", c.name);
        assert!(
            e.permanent && e.error.contains("parsing"),
            "{}: {e}",
            c.name
        );
        assert_eq!(c.count(index), 9, "{}", c.name);
    }
}

/// fit's `TestElasticsearchBackpressure`: a job of eight writers against a cluster with one
/// write thread and a queue of one, which refuses bulks with 429: the pipeline slows down and
/// writes every record.
#[test]
#[ignore = "needs Elasticsearch or OpenSearch: AKIT_SYNC_ES_URL, AKIT_SYNC_OS_URL"]
fn interop_backpressure() {
    for c in clusters() {
        let index = "akit-sync-backpressure";
        c.call(
            Method::Delete,
            &format!("/{index}?ignore_unavailable=true"),
            "",
        );
        c.call(
            Method::Put,
            &format!("/{index}"),
            r#"{"mappings": {"dynamic": false}}"#,
        );
        let before = c.rejected();
        const RECORDS: i64 = 20_000;
        let dir = TempDir::new();
        let src = format!(
            r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "bp", "mode": "once", "on_error": "stop", "job": {{"max_parallel": 8}},
            "source": {{"module": "generate", "params": {{"records": {RECORDS}, "chunk_records": 500}}}},
            "sinks": [{{"name": "es", "batch": {{"max_records": 100, "max_wait": "10ms"}},
              "sink": {{"module": "elasticsearch", "params": {{"urls": [{:?}], "ca_file": {:?}, "username": {:?}, "password_env": "AKIT_SYNC_{}_PASSWORD", "index": {index:?}}}}}}}]}}]}}}}"#,
            dir.join("state"),
            c.url,
            c.ca,
            c.user,
            c.env
        );
        let cfg = akit_config::from_json(&src, None).unwrap();
        let opts = Options {
            registry: register(Registry::standard()),
            ..Options::default()
        };
        let st = run_pipeline(cfg.sync.as_ref().unwrap(), "bp", opts, &Ctx::new()).unwrap();
        assert_eq!(st.state, "finished", "{}: {st:?}", c.name);
        assert_eq!(st.job.as_ref().map(|j| j.failed), Some(0), "{}", c.name);
        // generate's every seventh record deletes a document never written.
        assert_eq!(c.count(index), RECORDS - RECORDS / 7, "{}", c.name);
        let after = c.rejected();
        assert!(
            after > before,
            "{}: the cluster refused no write ({after} rejected): no 429 was tested",
            c.name
        );
        eprintln!(
            "{}: the cluster refused {} writes with 429",
            c.name,
            after - before
        );
    }
}

/// fit's `TestElasticsearchAPIKey`: an Elasticsearch API key writes; OpenSearch, which has
/// none, is refused one.
#[test]
#[ignore = "needs Elasticsearch or OpenSearch: AKIT_SYNC_ES_URL, AKIT_SYNC_OS_URL"]
fn interop_api_key() {
    for c in clusters() {
        let index = "akit-sync-apikey";
        let key = if c.name == "elasticsearch" {
            match c
                .call(
                    Method::Post,
                    "/_security/api_key",
                    r#"{"name": "akit-sync-test", "expiration": "1h"}"#,
                )
                .get("encoded")
            {
                Some(Json::String(s)) => s.clone(),
                other => panic!("{other:?}"),
            }
        } else {
            "a2V5OnNlY3JldA==".to_owned()
        };
        let params = format!(
            r#"{{"urls": [{:?}], "ca_file": {:?}, "api_key_env": "KEY"}}"#,
            c.url, c.ca
        );
        let s =
            ElasticsearchSink::with_env(&conf(&params).unwrap(), &Registry::standard(), &|_| {
                Some(key.clone())
            })
            .unwrap();
        let r = s.write(&Ctx::new(), &[rec(index, Op::Insert, 1, "k")]);
        if c.name == "opensearch" {
            let e = r.unwrap_err();
            assert!(e.error.contains("no API keys"), "{e}");
            continue;
        }
        r.unwrap();
        assert_eq!(
            c.docs(index).get("1").map(String::as_str),
            Some(r#"{"id":1,"v":"k"}"#)
        );
    }
}
