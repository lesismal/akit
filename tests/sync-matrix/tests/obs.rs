//! The obs family's tests across connectors (fit's I222, `test/sync/vector_matrix_test.go`'s
//! `TestEmbedPostgresAcrossKills` and `test/sync/iot_test.go`'s `TestInfluxDBFromMQTT`):
//!
//! - [`embed_postgres_across_kills`]: the matrix's PostgreSQL source (a snapshot, then a load of
//!   inserts, updates, deletes, key changes and transactions, the pipeline killed at random
//!   points again and again) through the `embed` transform, against a stand-in embeddings API,
//!   into Qdrant and Milvus: each ends holding the source's rows, each with the vector of its
//!   text, the deletes gone.
//! - [`influxdb_from_mqtt`]: devices publish JSON readings to Mosquitto at QoS 1, kept by the
//!   source's session while the pipeline is away; the `mqtt` source decodes them and the
//!   `influxdb` sink writes a point a device and second into InfluxDB 2, the pipeline killed at
//!   random points: InfluxDB ends with every reading once.
//!
//! `tests/sync/run.sh`'s obs family starts their servers (PostgreSQL 17, Mosquitto, InfluxDB 2,
//! Qdrant, Milvus) and runs `cargo test -p akit-sync-matrix --test obs` with
//! `AKIT_SYNC_INTEROP=required`. They read `AKIT_SYNC_POSTGRES` (with `_PASSWORD` and `_CA`),
//! `AKIT_SYNC_QDRANT_URL`, `AKIT_SYNC_MILVUS_URL` and `AKIT_SYNC_MILVUS_TOKEN` (the sink's
//! `token_env`), `AKIT_SYNC_INFLUX2_URL` and `AKIT_SYNC_INFLUX2_TOKEN` (the sink's `token_env`;
//! the org and bucket `fit`), and `AKIT_SYNC_MQTT_MOSQUITTO`; without them a test says why and
//! passes, unless `AKIT_SYNC_INTEROP=required`. Every wait is bounded (rule 31).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    missing_docs,
    dead_code,
    unreachable_pub
)]

#[path = "matrix/model.rs"]
mod model;
#[path = "matrix/runner.rs"]
mod runner;
#[path = "matrix/servers.rs"]
mod servers;
#[path = "matrix/sinks.rs"]
mod sinks;
#[path = "matrix/sources.rs"]
mod sources;
#[path = "../../../crates/akit-sync-embed/src/tests/stand.rs"]
mod stand;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use akio_http::Method;
use akit_sync::{Ctx, Point, Value, parse_plain, run_pipeline};
use akit_sync_influxdb::rest::{Conn, Params, Request, encode_query};

use model::{Rnd, State, line};
use runner::{base36, nanos, options, run_source, size};
use servers::{Mqtt, Pg, env, js, required};
use sinks::SinkRun;
use sources::Source;
use stand::{Reply, Req, Stand};

/// The stand-in API's vectors' dimensions.
const DIMS: usize = 4;

/// A server's variable, or the test skipped (failed with `AKIT_SYNC_INTEROP=required`).
fn need(name: &str) -> Option<String> {
    if let Some(v) = env(name) {
        return Some(v.trim_end_matches('/').to_owned());
    }
    assert!(!required(), "{name} is not set");
    eprintln!("skipped: {name} is not set (tests/sync/run.sh's obs family sets it)");
    None
}

/// A client of a server's HTTP API.
fn client(url: &str, headers: Vec<(String, String)>) -> Conn {
    Conn::new(
        &Params {
            url: url.to_owned(),
            timeout: Duration::from_secs(60),
            max_response_bytes: 64 << 20,
            headers,
            ..Params::default()
        },
        None,
    )
    .unwrap_or_else(|e| panic!("a client of {url}: {e}"))
}

/// Sends a request of JSON; the answer's status and JSON.
fn call(c: &Conn, method: Method, path: &str, query: &str, body: &str) -> (u16, Value) {
    let mut r = Request::new(method, path).query(query);
    if !body.is_empty() {
        r = r
            .header("Content-Type", "application/json")
            .body(body.as_bytes().to_vec());
    }
    let resp = c
        .send(&Ctx::new(), &r)
        .unwrap_or_else(|e| panic!("{path}: {e}"));
    let text = String::from_utf8_lossy(&resp.body).into_owned();
    (
        resp.status,
        parse_plain(&text).unwrap_or(Value::String(text)),
    )
}

/// The vector of `text` (fit's `fakeVector`): the first bytes of its SHA-256, over 256.
fn fake_vector(text: &str) -> Vec<f64> {
    let h = akio_crypto::hash::Sha256::digest(text.as_bytes());
    h.iter().take(DIMS).map(|b| f64::from(*b) / 256.0).collect()
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Int(n) => Some(*n as f64),
        Value::Uint(n) => Some(*n as f64),
        Value::Float(f) => Some(*f),
        Value::Decimal(d) | Value::String(d) => d.parse().ok(),
        _ => None,
    }
}

fn floats(v: Option<&Value>) -> Vec<f64> {
    v.map(|v| v.elems().iter().filter_map(number).collect())
        .unwrap_or_default()
}

/// Whether `a` and `b` point the same way (Qdrant normalizes Cosine vectors).
fn same_direction(a: &[f64], b: &[f64]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f64 = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let nb: f64 = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    na > 0.0 && nb > 0.0 && (dot / (na * nb) - 1.0).abs() < 1e-5
}

/// A row's id and line from an object of `id`, `v`, `n` and `ver` (fit's `mxJSON`), or -1 and
/// what is wrong.
fn row_line(o: &Value) -> (i64, String) {
    let int = |k: &str| o.get(k).and_then(number).map(|f| f as i64);
    let (Some(id), Some(ver), Some(Value::String(v))) = (int("id"), int("ver"), o.get("v")) else {
        return (-1, format!("malformed: {o:?}"));
    };
    let n = match o.get("n") {
        None | Some(Value::Null) => None,
        Some(x) => match number(x) {
            Some(n) => Some(n as i64),
            None => return (-1, format!("malformed: {o:?}")),
        },
    };
    (id, line(id, v, n, ver))
}

/// Puts a row in `st`, a row whose vector is not its text's read as one no source holds.
fn keep(st: &mut State, o: &Value, vector_ok: bool) {
    let (id, mut l) = row_line(o);
    if !vector_ok {
        l = format!("a vector not of its text: {l}");
    }
    st.insert(id, l);
}

/// The stand-in embeddings API (OpenAI's `/v1/embeddings`), answering [`fake_vector`]'s
/// vectors and counting its requests.
fn embeddings(calls: &Arc<AtomicU32>) -> Stand {
    let seen = Arc::clone(calls);
    Stand::new(Arc::new(move |_, r: &Req| {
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
    }))
}

fn qdrant_conf(url: &str, run: &str) -> String {
    format!(
        r#"{{"module": "qdrant", "params": {{"url": {}, "collection": {}}}}}"#,
        js(url),
        js(run)
    )
}

fn milvus_conf(url: &str, run: &str) -> String {
    format!(
        r#"{{"module": "milvus", "params": {{"url": {}, "token_env": "AKIT_SYNC_MILVUS_TOKEN", "collection": {}}}}}"#,
        js(url),
        js(run)
    )
}

/// The `embed` transform against the stand-in API at `api` (fit's: the text `v`, batches of 16).
fn embed_conf(api: &str) -> String {
    format!(
        r#"{{"module": "embed", "params": {{"url": {}, "model": "fake", "fields": ["v"], "into": "embedding", "batch_records": 16}}}}"#,
        js(&format!("{api}/v1"))
    )
}

/// The collection `run` in Qdrant, made anew (a vector of [`DIMS`], Cosine), its sink and a
/// reader of its points as the matrix's rows (fit's `mxQdrantRows`).
fn qdrant_sink(url: &str, run: &str) -> SinkRun {
    let c = client(url, Vec::new());
    let path = format!("/collections/{run}");
    call(&c, Method::Delete, &path, "", "");
    let (st, v) = call(
        &c,
        Method::Put,
        &path,
        "",
        &format!(r#"{{"vectors": {{"size": {DIMS}, "distance": "Cosine"}}}}"#),
    );
    assert_eq!(st, 200, "Qdrant's collection {run}: {v:?}");
    let scroll = format!("{path}/points/scroll");
    let c2 = client(url, Vec::new());
    SinkRun {
        name: "qdrant",
        sink: qdrant_conf(url, run),
        read: Box::new(move || {
            let (st, v) = call(
                &c,
                Method::Post,
                &scroll,
                "",
                r#"{"limit": 100000, "with_payload": true, "with_vector": true}"#,
            );
            assert_eq!(st, 200, "Qdrant's scroll: {v:?}");
            let mut out = State::new();
            let points = v.get("result").and_then(|r| r.get("points"));
            for p in points.map(Value::elems).unwrap_or_default() {
                let Some(pl) = p.get("payload") else { continue };
                let text = pl.get("v").map(|t| t.text().to_owned()).unwrap_or_default();
                let ok = same_direction(&floats(p.get("vector")), &fake_vector(&text));
                keep(&mut out, pl, ok);
            }
            out
        }),
        cleanup: Box::new(move || {
            let _ = c2.send(&Ctx::new(), &Request::new(Method::Delete, &path));
        }),
    }
}

/// Milvus's RESTful API at `url`: `data` of a call, failing the test on a code other than 0.
fn milvus_call(c: &Conn, path: &str, body: &str) -> Value {
    let (st, v) = call(c, Method::Post, path, "", body);
    assert!(
        st == 200 && v.get("code").is_some_and(|c| *c == Value::Int(0)),
        "{path}: {st} {v:?}"
    );
    v.get("data").cloned().unwrap_or_default()
}

/// The collection `run` in Milvus, made anew (an Int64 primary key id, a vector `embedding` of
/// [`DIMS`], the dynamic field on), its sink and a reader of its entities as the matrix's rows
/// (fit's `mxMilvusRows`).
fn milvus_sink(url: &str, token: &str, run: &str) -> SinkRun {
    let c = client(
        url,
        vec![("Authorization".into(), format!("Bearer {token}"))],
    );
    milvus_call(
        &c,
        "/v2/vectordb/collections/drop",
        &format!(r#"{{"collectionName": {}}}"#, js(run)),
    );
    milvus_call(
        &c,
        "/v2/vectordb/collections/create",
        &format!(
            r#"{{"collectionName": {}, "dimension": {DIMS}, "primaryFieldName": "id", "idType": "Int64", "vectorFieldName": "embedding", "metricType": "L2", "autoId": false}}"#,
            js(run)
        ),
    );
    let (r2, query) = (
        run.to_owned(),
        format!(
            r#"{{"collectionName": {}, "filter": "id >= 0", "limit": 16384, "outputFields": ["*"], "consistencyLevel": "Strong"}}"#,
            js(run)
        ),
    );
    let c2 = client(
        url,
        vec![("Authorization".into(), format!("Bearer {token}"))],
    );
    SinkRun {
        name: "milvus",
        sink: milvus_conf(url, run),
        read: Box::new(move || {
            let data = milvus_call(&c, "/v2/vectordb/entities/query", &query);
            let mut out = State::new();
            for r in data.elems() {
                let text = r.get("v").map(|t| t.text().to_owned()).unwrap_or_default();
                let got = floats(r.get("embedding"));
                let ok = got.len() == DIMS
                    && got
                        .iter()
                        .zip(fake_vector(&text))
                        .all(|(a, b)| (*a as f32) == (b as f32));
                keep(&mut out, r, ok);
            }
            out
        }),
        cleanup: Box::new(move || {
            let _ = c2.send(
                &Ctx::new(),
                &Request::new(Method::Post, "/v2/vectordb/collections/drop")
                    .header("Content-Type", "application/json")
                    .body(format!(r#"{{"collectionName": {}}}"#, js(&r2)).into_bytes()),
            );
        }),
    }
}

/// fit's `TestEmbedPostgresAcrossKills` (I221, I222).
#[test]
fn embed_postgres_across_kills() {
    let (Some(qurl), Some(murl), Some(token)) = (
        need("AKIT_SYNC_QDRANT_URL"),
        need("AKIT_SYNC_MILVUS_URL"),
        need("AKIT_SYNC_MILVUS_TOKEN"),
    ) else {
        return;
    };
    let Some(pg) = Pg::from_env() else {
        assert!(!required(), "AKIT_SYNC_POSTGRES is not set");
        eprintln!("skipped: AKIT_SYNC_POSTGRES is not set");
        return;
    };
    let calls = Arc::new(AtomicU32::new(0));
    let api = embeddings(&calls);
    let embed = embed_conf(&api.url());
    let src = Source {
        name: format!("postgres{}", pg.version),
        family: "postgres",
        txs: true,
        rekey: true,
        setup: Box::new(move |run, m| {
            let mut r = sources::postgres(&pg, run, m);
            let t = r.transforms.trim();
            r.transforms = match t.strip_suffix(']') {
                Some(head) if head.trim_end().ends_with('[') => format!("[{embed}]"),
                Some(head) => format!("{head}, {embed}]"),
                None => format!("[{embed}]"),
            };
            r
        }),
    };
    run_source(
        &src,
        &|run| {
            // Qdrant's and Milvus's names: letters, digits and underscores.
            vec![qdrant_sink(&qurl, run), milvus_sink(&murl, &token, run)]
        },
        &size(),
    );
    eprintln!("{} embeddings requests", calls.load(Ordering::Relaxed));
}

/// The first value of the first series' first row of an InfluxQL query (fit's `influxQL`).
fn influx_ql(c: &Conn, db: &str, q: &str) -> f64 {
    let (st, v) = call(
        c,
        Method::Get,
        "/query",
        &encode_query(&[("db", db), ("q", q)]),
        "",
    );
    assert!(st < 300, "InfluxQL {q}: {st} {v:?}");
    let first = |v: &Value, k: &str| v.get(k).and_then(|a| a.elems().first().cloned());
    first(&v, "results")
        .and_then(|r| first(&r, "series"))
        .and_then(|s| first(&s, "values"))
        .and_then(|row| row.elems().get(1).and_then(number))
        .unwrap_or(0.0)
}

/// Runs the pipeline killed at a random crash point up to `rounds` times, then to its end (fit's
/// `runKilled`); how many times it was killed. A run that takes past 300 s is stopped and fails
/// the test.
fn run_killed(cfg: &akit_config::sync::Sync, rnd: &mut Rnd, rounds: usize) -> usize {
    let run = |crash: Option<akit_sync::CrashHook>| {
        let stop = Ctx::new();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let s2 = stop.clone();
        let guard = std::thread::spawn(move || {
            if done_rx.recv_timeout(Duration::from_secs(300)).is_err() {
                s2.cancel(); // a hang guard
            }
        });
        let st = run_pipeline(cfg, "p", options(crash), &stop)
            .unwrap_or_else(|e| panic!("the pipeline: {e}"));
        let _ = done_tx.send(());
        let _ = guard.join();
        st
    };
    let mut kills = 0;
    for round in 0..rounds {
        let at = if round == 0 {
            Point::Emitted
        } else {
            Point::ALL[rnd.below(Point::ALL.len())]
        };
        let nth = if matches!(at, Point::CheckpointWritten | Point::CheckpointSaved) {
            1 + rnd.below(3) as u64
        } else {
            1 + rnd.below(500) as u64
        };
        let seen = Arc::new(AtomicU64::new(0));
        let st = run(Some(Arc::new(move |_: &str, p: Point| {
            p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
        })));
        match st.state {
            "killed" => kills += 1,
            "finished" => return kills,
            _ => panic!("the pipeline is {}: {st:?}", st.state),
        }
    }
    let st = run(None);
    assert_eq!(st.state, "finished", "{st:?}");
    kills
}

/// The IoT pipeline (fit's): the session `name`'s readings under `name/#` as JSON, into the
/// measurement `m` of InfluxDB 2's org and bucket `fit`, a point a device and second.
fn iot_conf(
    dir: &str,
    queue: usize,
    broker: &str,
    name: &str,
    batch: usize,
    influx: &str,
    m: &str,
) -> String {
    format!(
        r#"{{"sync": {{"state_dir": {}, "pipelines": [{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
            "queue": {{"max_records": {queue}}},
            "source": {{"module": "mqtt", "params": {{"servers": [{}], "client_id": {}, "topics": [{}], "codec": {{"module": "json"}}, "idle": "2s"}}}},
            "sinks": [{{"name": "influx", "batch": {{"max_records": {batch}, "max_wait": "1ms"}},
                "sink": {{"module": "influxdb", "params": {{"url": {}, "org": "fit", "bucket": "fit", "token_env": "AKIT_SYNC_INFLUX2_TOKEN",
                    "measurement": {}, "tags": ["device"], "fields": ["temp", "seq"], "time_field": "at", "precision": "s"}}}}}}]}}]}}}}"#,
        js(dir),
        js(broker),
        js(name),
        js(&format!("{name}/#")),
        js(influx),
        js(m)
    )
}

/// fit's `TestInfluxDBFromMQTT` (I220's IoT pipeline end to end).
#[test]
fn influxdb_from_mqtt() {
    let (Some(u2), Some(token)) = (
        need("AKIT_SYNC_INFLUX2_URL"),
        need("AKIT_SYNC_INFLUX2_TOKEN"),
    ) else {
        return;
    };
    let Some(broker) = Mqtt::from_env().into_iter().find(|b| b.name == "mosquitto") else {
        assert!(!required(), "AKIT_SYNC_MQTT_MOSQUITTO is not set");
        eprintln!("skipped: AKIT_SYNC_MQTT_MOSQUITTO is not set");
        return;
    };
    use akit_sync_mqtt::wire::{Message, Subscription};
    let seed = nanos() as u64;
    eprintln!("influxdb_from_mqtt: seed {seed}");
    let mut rnd = Rnd::new(seed, 220);
    let name = format!("akit-iot-{}", base36(nanos()));
    let ctx = Ctx::new();

    // The source's session, subscribed before the devices publish.
    let mut sess = broker.dial(&name, false, Duration::from_secs(3600));
    sess.subscribe(
        &ctx,
        &[Subscription {
            filter: format!("{name}/#"),
            qos: 1,
            ..Subscription::default()
        }],
    )
    .unwrap_or_else(|e| panic!("subscribe: {e}"));
    sess.close();

    const DEVICES: usize = 6;
    const SECONDS: usize = 150;
    let mut publisher = broker.dial(&format!("{name}-pub"), true, Duration::ZERO);
    let mut tokens = Vec::new();
    let mut want_sum = 0usize;
    for s in 0..SECONDS {
        for d in 0..DEVICES {
            let at = format!("2026-11-10T00:{:02}:{:02}Z", s / 60, s % 60);
            let seq = s * DEVICES + d;
            want_sum += seq;
            let body = format!(
                r#"{{"device": "d{d}", "at": "{at}", "temp": {}.5, "seq": {seq}}}"#,
                20 + d
            );
            let msg = Message {
                topic: format!("{name}/d{d}"),
                qos: 1,
                payload: body.into_bytes(),
                ..Message::default()
            };
            if let Some(t) = publisher
                .send(&ctx, &msg)
                .unwrap_or_else(|e| panic!("publish: {e}"))
            {
                tokens.push(t);
            }
        }
    }
    for t in tokens {
        publisher
            .wait(&ctx, t)
            .unwrap_or_else(|e| panic!("publish: {e}"));
    }
    publisher.close();

    let m = format!("akit_iot_{}", nanos());
    let dir = std::env::temp_dir().join(format!("akit-iot-{}", base36(nanos())));
    let text = iot_conf(
        &dir.display().to_string(),
        20 + rnd.below(200),
        &broker.addr,
        &name,
        1 + rnd.below(100),
        &u2,
        &m,
    );
    let cfg = akit_config::from_json(&text, None)
        .unwrap_or_else(|e| panic!("the pipeline's config: {e:?}\n{text}"))
        .sync
        .expect("a sync section");
    let kills = run_killed(&cfg, &mut rnd, 6);
    let _ = std::fs::remove_dir_all(&dir);
    // The source's session, ended: a clean start of its client ID drops it.
    broker.dial(&name, true, Duration::ZERO).close();

    let c = client(
        &u2,
        vec![("Authorization".into(), format!("Token {token}"))],
    );
    let checks = [
        (
            format!("SELECT count(seq) FROM {m}"),
            (DEVICES * SECONDS) as f64,
        ),
        (format!("SELECT sum(seq) FROM {m}"), want_sum as f64),
        (
            format!("SELECT count(temp) FROM {m} WHERE device = 'd3'"),
            SECONDS as f64,
        ),
    ];
    // Asked again until a deadline, in case a write is not yet queryable.
    let deadline = Instant::now() + Duration::from_secs(30);
    for (q, want) in &checks {
        loop {
            let got = influx_ql(&c, "fit", q);
            if (got - want).abs() < f64::EPSILON {
                break;
            }
            assert!(Instant::now() < deadline, "{q}: {got}, want {want}");
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    eprintln!(
        "influxdb_from_mqtt: {} readings, each one point, across {kills} kills",
        DEVICES * SECONDS
    );
}

/// Both tests' pipelines checked against akit's registry without servers, in every test run, so
/// that a connector's renamed or refused field shows here, not only on the benchmark host.
#[test]
fn obs_configs_check() {
    let dir = std::env::temp_dir().join(format!("akit-obs-configs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ca = dir.join("ca.pem");
    let (cert, _) = akio_x509::generate_simple_self_signed(["localhost"]).unwrap();
    std::fs::write(&ca, cert.to_pem()).unwrap();
    let pg = Pg {
        version: "17".into(),
        addr: "127.0.0.1:1".into(),
        user: "akit".into(),
        password: String::new(),
        ca: ca.display().to_string(),
    };
    let run = "mx_obs_check_1";
    let state = js(&dir.display().to_string());
    let embed = format!(
        r#"{{"sync": {{"state_dir": {state}, "pipelines": [{{"name": "p", "on_error": "stop", "checkpoint_interval": "1ms",
            "queue": {{"max_records": 50}}, "source": {}, "transforms": [{}], "sinks": [{{"name": "q", "sink": {}}}, {{"name": "m", "sink": {}}}]}}]}}}}"#,
        sources::pg_source(&pg, run),
        embed_conf("http://127.0.0.1:2"),
        qdrant_conf("http://127.0.0.1:3", run),
        milvus_conf("http://127.0.0.1:4", run)
    );
    let iot = iot_conf(
        &dir.display().to_string(),
        50,
        "127.0.0.1:5",
        "akit-iot-check",
        10,
        "http://127.0.0.1:6",
        "akit_iot_check",
    );
    let reg = akit::sync_registry();
    let mut bad = Vec::new();
    for (name, text) in [("embed", embed), ("iot", iot)] {
        // Every secret from a variable every environment has.
        let text = text
            .replace("AKIT_SYNC_POSTGRES_PASSWORD", "PATH")
            .replace("AKIT_SYNC_MILVUS_TOKEN", "PATH")
            .replace("AKIT_SYNC_INFLUX2_TOKEN", "PATH");
        match akit_config::from_json(&text, None) {
            Err(e) => bad.push(format!("{name}: {e:?}")),
            Ok(c) => {
                if let Err(e) = akit_sync::check(c.sync.as_ref(), &reg) {
                    bad.push(format!("{name}: {e:?}"));
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
