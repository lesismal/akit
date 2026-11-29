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
use akit_sync::{
    Ctx, Field, Op, Options, Record, Registry, Sink, Source as _, Value, run_pipeline,
};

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

/// How many documents the source's snapshot test reads (fit's `FIT_SYNC_SOURCE_DOCS`):
/// `AKIT_SYNC_SOURCE_DOCS`, 100,000 when unset; the plan's million is
/// `AKIT_SYNC_SOURCE_DOCS=1000000`.
fn source_docs() -> usize {
    match std::env::var("AKIT_SYNC_SOURCE_DOCS") {
        Ok(s) => match s.parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => panic!("AKIT_SYNC_SOURCE_DOCS={s:?}"),
        },
        Err(_) => 100_000,
    }
}

impl Cluster {
    /// Writes documents to `index` with `_bulk`, 5,000 at a time, sending again what the
    /// cluster is too busy for (after fit's waits: a real cluster's backpressure), then
    /// refreshes it.
    fn bulk(&self, index: &str, ids: &[String], docs: &[String]) {
        const N: usize = 5000;
        for start in (0..ids.len()).step_by(N) {
            let mut pending: Vec<usize> = (start..ids.len().min(start + N)).collect();
            while !pending.is_empty() {
                let mut b = String::new();
                for &j in &pending {
                    b.push_str(&format!(
                        "{{\"index\":{{\"_index\":{index:?},\"_id\":{:?}}}}}\n{}\n",
                        ids[j], docs[j]
                    ));
                }
                let r = self
                    .admin
                    .send(
                        &Ctx::new(),
                        Method::Post,
                        "/_bulk",
                        "",
                        b.as_bytes(),
                        "application/x-ndjson",
                    )
                    .unwrap();
                if r.status == 429 {
                    let _ = Ctx::new().sleep(std::time::Duration::from_millis(100));
                    continue;
                }
                let text = String::from_utf8_lossy(&r.body).into_owned();
                assert_eq!(r.status, 200, "_bulk: {text}");
                let v = akit_config::value::parse(&text).unwrap();
                let Some(Json::Array(items)) = v.get("items") else {
                    panic!("_bulk: {text}");
                };
                assert_eq!(items.len(), pending.len(), "_bulk's items");
                let mut busy = Vec::new();
                for (k, it) in items.iter().enumerate() {
                    if let Json::Object(ms) = it {
                        for (_, res) in ms {
                            let st: i64 = match res.get("status") {
                                Some(Json::Number(n)) => n.parse().unwrap_or(0),
                                _ => 0,
                            };
                            if st == 429 {
                                busy.push(pending[k]);
                            } else {
                                assert!(st <= 299, "_bulk item: {st} {}", res.to_json());
                            }
                        }
                    }
                }
                pending = busy;
                if !pending.is_empty() {
                    // Only the items refused for being busy, again.
                    let _ = Ctx::new().sleep(std::time::Duration::from_millis(50));
                }
            }
        }
        self.call(Method::Post, &format!("/{index}/_refresh"), "");
    }

    /// The source `elasticsearch` with the cluster's URL, CA and credentials and `params`'
    /// members after them.
    fn source(&self, params: &str) -> crate::ElasticsearchSource {
        let p = format!(
            r#"{{"urls": [{:?}], "ca_file": {:?}, "username": {:?}, "password_env": "PASSWORD", {params}}}"#,
            self.url, self.ca, self.user
        );
        let c = super::source::conf(&p).unwrap();
        let pw = self.password.clone();
        crate::ElasticsearchSource::with_env(&c, &Registry::standard(), &move |_| Some(pw.clone()))
            .unwrap()
    }

    /// The points in time and scrolls open.
    fn open_pits(&self) -> i64 {
        let r = self.call(Method::Get, "/_nodes/stats/indices/search", "");
        let mut n = 0;
        if let Some(Json::Object(nodes)) = r.get("nodes") {
            for (_, node) in nodes {
                let s = node.get("indices").and_then(|i| i.get("search"));
                for k in ["point_in_time_current", "scroll_current"] {
                    if let Some(Json::Number(x)) = s.and_then(|s| s.get(k)) {
                        n += x.parse::<i64>().unwrap_or(0);
                    }
                }
            }
        }
        n
    }
}

fn id_of(r: &Record) -> String {
    r.key.fields()[0].value.text().to_owned()
}

/// fit's `TestElasticsearchSourceSnapshot`: `AKIT_SYNC_SOURCE_DOCS` documents bulk loaded and
/// read through a point in time: each once, OpenSearch's in the `_id` order it pages by, and the
/// point in time closed at the end.
#[test]
#[ignore = "needs Elasticsearch or OpenSearch: AKIT_SYNC_ES_URL, AKIT_SYNC_OS_URL"]
fn interop_source_snapshot() {
    let n = source_docs();
    for c in clusters() {
        let index = "akit-sync-src-snapshot";
        c.call(
            Method::Delete,
            &format!("/{index}?ignore_unavailable=true"),
            "",
        );
        c.call(
            Method::Put,
            &format!("/{index}"),
            r#"{"settings": {"number_of_shards": 2, "number_of_replicas": 0, "refresh_interval": "-1"}}"#,
        );
        let ids: Vec<String> = (0..n).map(|i| format!("doc-{i:07}")).collect();
        let docs: Vec<String> = (0..n)
            .map(|i| format!(r#"{{"seq":{i},"price":{i}.5,"name":"n{i}"}}"#))
            .collect();
        let start = std::time::Instant::now();
        c.bulk(index, &ids, &docs);
        eprintln!("{}: {n} documents loaded in {:?}", c.name, start.elapsed());
        let s = c.source(&format!(r#""index": {index:?}, "page_size": 5000"#));
        let seen = std::sync::Mutex::new((vec![false; n], 0usize, String::new()));
        let name = c.name;
        let emit = |r: Record| {
            let mut g = seen.lock().unwrap();
            let seq = r.after.get("seq").cloned().unwrap_or_default();
            let i = usize::try_from(seq.as_int()).unwrap_or(usize::MAX);
            assert!(
                seq.kind() == akit_sync::Kind::Int && i < n && !g.0[i],
                "document {}: seq {seq:?}",
                id_of(&r)
            );
            assert_eq!(
                r.after.get("price").map(Value::kind),
                Some(akit_sync::Kind::Float)
            );
            let id = id_of(&r);
            if name == "opensearch" {
                assert!(id > g.2, "{id} after {}: not in the _id order", g.2);
            }
            g.0[i] = true;
            g.1 += 1;
            g.2 = id;
            Ok(())
        };
        let start = std::time::Instant::now();
        s.run(&Ctx::new(), &akit_sync::Run::new(None, true, "p", &emit))
            .unwrap();
        assert_eq!(seen.lock().unwrap().1, n, "{}", c.name);
        eprintln!("{}: {n} documents read in {:?}", c.name, start.elapsed());
        assert_eq!(c.open_pits(), 0, "{}: points in time left open", c.name);
    }
}

/// `t` seconds after 2026-01-01T00:00:00Z, in RFC 3339.
fn at(t: i64) -> String {
    format!(
        "2026-01-01T{:02}:{:02}:{:02}Z",
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}

/// fit's `TestElasticsearchSourcePolls`: a snapshot during which documents are changed, many to
/// one cursor value, then polls: the changes are read once each; a restart from the last
/// checkpoint reads only what came after it.
#[test]
#[ignore = "needs Elasticsearch or OpenSearch: AKIT_SYNC_ES_URL, AKIT_SYNC_OS_URL"]
fn interop_source_polls() {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::mpsc;
    use std::time::Duration;
    for c in clusters() {
        let index = "akit-sync-src-poll";
        c.call(
            Method::Delete,
            &format!("/{index}?ignore_unavailable=true"),
            "",
        );
        c.call(
            Method::Put,
            &format!("/{index}"),
            r#"{"settings": {"number_of_shards": 2, "number_of_replicas": 0},
            "mappings": {"properties": {"u": {"type": "date"}, "v": {"type": "keyword"}}}}"#,
        );
        let doc = |t: i64, v: &str| format!(r#"{{"u":"{}","v":"{v}"}}"#, at(t));
        let ids: Vec<String> = (0..2000).map(|i| format!("d{i:04}")).collect();
        let docs: Vec<String> = (0..2000).map(|i| doc(i / 10, "v1")).collect();
        c.bulk(index, &ids, &docs);
        // 125 documents changed, and 5 written, at one time, while the snapshot is read.
        let t1 = 3600;
        let mut changed: Vec<String> = (0..2000).step_by(16).map(|i| format!("d{i:04}")).collect();
        changed.extend((0..5).map(|i| format!("new{i}")));
        let changes: Vec<String> = changed.iter().map(|_| doc(t1, "v2")).collect();
        let want: BTreeSet<String> = changed.iter().cloned().collect();
        let s = c.source(&format!(
            r#""index": {index:?}, "cursor": "u", "page_size": 50, "poll_interval": "100ms""#
        ));
        let ctx = Ctx::new();
        let recs = std::sync::Mutex::new((Vec::<Record>::new(), None::<String>));
        let (mid_tx, mid_rx) = mpsc::channel::<()>();
        let (written_tx, written_rx) = mpsc::channel::<()>();
        let (mid_tx, written_rx) = (
            std::sync::Mutex::new(mid_tx),
            std::sync::Mutex::new(written_rx),
        );
        let emit = |r: Record| {
            let (n, got) = {
                let mut g = recs.lock().unwrap();
                if let Some(p) = &r.position {
                    g.1 = Some(p.clone());
                }
                g.0.push(r);
                let got = g
                    .0
                    .iter()
                    .skip(2000)
                    .filter(|x| {
                        want.contains(&id_of(x)) && x.after.get("v").map(Value::text) == Some("v2")
                    })
                    .count();
                (g.0.len(), got)
            };
            if n == 100 {
                let _ = mid_tx.lock().unwrap().send(());
                let _ = written_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(300));
            }
            if got >= want.len() {
                ctx.cancel();
            }
            Ok(())
        };
        let res = std::thread::scope(|sc| {
            let h = sc.spawn(|| s.run(&ctx, &akit_sync::Run::new(None, false, "p", &emit)));
            mid_rx
                .recv_timeout(Duration::from_secs(300))
                .expect("the source ended before the snapshot's 100th record");
            c.bulk(index, &changed, &changes);
            written_tx.send(()).unwrap();
            h.join().unwrap()
        });
        assert_eq!(res, Err(akit_sync::Stopped.to_string()), "{}", c.name);
        let (all, checkpoint) = recs.into_inner().unwrap();
        let (snapshot, polled) = all.split_at(2000);
        let snap_ids: BTreeSet<String> = snapshot.iter().map(id_of).collect();
        assert_eq!(snap_ids.len(), 2000, "{}", c.name);
        assert!(snapshot.iter().all(|r| r.op == Some(Op::Insert)));
        let t1_time = akit_sync::Time::utc(
            akit_observe::time::days_from_civil(2026, 1, 1) * 86_400 + t1,
            0,
        );
        let mut polled_once: BTreeMap<String, usize> = BTreeMap::new();
        for r in polled {
            let id = id_of(r);
            if !want.contains(&id) {
                continue;
            }
            *polled_once.entry(id.clone()).or_insert(0) += 1;
            let op = if id.starts_with("new") {
                Op::Insert
            } else {
                Op::Update
            };
            assert_eq!(r.op, Some(op), "{}: {id}", c.name);
            assert_eq!(r.commit_time, Some(t1_time), "{}: {id}", c.name);
        }
        for (id, k) in &polled_once {
            assert_eq!(*k, 1, "{}: {id} polled {k} times", c.name);
        }
        // Written after the checkpoint: three more at t1, one later.
        let late: Vec<String> = ["late0", "late1", "late2", "later"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let late_docs = vec![
            doc(t1, "v3"),
            doc(t1, "v3"),
            doc(t1, "v3"),
            doc(t1 + 1, "v3"),
        ];
        c.bulk(index, &late, &late_docs);
        let again = std::sync::Mutex::new(Vec::new());
        let emit = |r: Record| {
            again.lock().unwrap().push(id_of(&r));
            Ok(())
        };
        s.run(
            &Ctx::new(),
            &akit_sync::Run::new(checkpoint, true, "p", &emit),
        )
        .unwrap();
        let mut again = again.into_inner().unwrap();
        again.sort();
        assert_eq!(again, late, "{}: after the restart", c.name);
    }
}

/// fit's `TestElasticsearchSourceJob`: an index copied to another by a job whose snapshot is
/// read in slices, four at a time: every document is copied, with its `_id`.
#[test]
#[ignore = "needs Elasticsearch or OpenSearch: AKIT_SYNC_ES_URL, AKIT_SYNC_OS_URL"]
fn interop_source_job() {
    for c in clusters() {
        let (from, to) = ("akit-sync-src-job", "akit-sync-src-job-copy");
        for index in [from, to] {
            c.call(
                Method::Delete,
                &format!("/{index}?ignore_unavailable=true"),
                "",
            );
        }
        const N: usize = 20_000;
        let ids: Vec<String> = (0..N).map(|i| format!("j{i:05}")).collect();
        let docs: Vec<String> = (0..N)
            .map(|i| {
                format!(
                    r#"{{"seq":{i},"tags":["a","t{}"],"o":{{"x":1.5,"n":null}},"at":"2026-11-08T00:00:00Z"}}"#,
                    i % 7
                )
            })
            .collect();
        c.bulk(from, &ids, &docs);
        let conn = format!(
            r#""urls": [{:?}], "ca_file": {:?}, "username": {:?}, "password_env": "AKIT_SYNC_{}_PASSWORD""#,
            c.url, c.ca, c.user, c.env
        );
        let dir = TempDir::new();
        let src = format!(
            r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "copy", "mode": "once", "on_error": "stop", "job": {{"max_parallel": 4}},
            "source": {{"module": "elasticsearch", "params": {{{conn}, "index": {from:?}, "chunk_documents": 3000}}}},
            "sinks": [{{"name": "es", "batch": {{"max_records": 500, "max_wait": "10ms"}},
              "sink": {{"module": "elasticsearch", "params": {{{conn}, "index": {to:?}}}}}}}]}}]}}}}"#,
            dir.join("state")
        );
        let cfg = akit_config::from_json(&src, None).unwrap();
        let opts = Options {
            registry: register(Registry::standard()),
            source_attempts: 3,
            ..Options::default()
        };
        let st = run_pipeline(cfg.sync.as_ref().unwrap(), "copy", opts, &Ctx::new()).unwrap();
        assert_eq!(st.state, "finished", "{}: {st:?}", c.name);
        let job = st.job.as_ref().unwrap();
        assert_eq!((job.failed, job.chunks_done), (0, 7), "{}: {st:?}", c.name);
        assert_eq!(c.count(to), i64::try_from(N).unwrap(), "{}", c.name);
        let d = c.call(Method::Get, &format!("/{to}/_doc/j01234"), "");
        let got =
            akit_sync::json::compact(&d.get("_source").map(Json::to_json).unwrap_or_default())
                .unwrap();
        assert_eq!(
            got,
            r#"{"seq":1234,"tags":["a","t2"],"o":{"x":1.5,"n":null},"at":"2026-11-08T00:00:00Z"}"#,
            "{}",
            c.name
        );
        assert_eq!(c.open_pits(), 0, "{}: points in time left open", c.name);
    }
}
