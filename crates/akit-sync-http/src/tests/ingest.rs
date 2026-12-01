//! fit's `handler/syncingest` tests (`syncingest_test.go`, `edges_test.go`), ported: routes
//! served in the test's process with `sync_ingest` behind `basic_auth` and `respond` beside it,
//! and the sync role's pipeline run beside them, as a process runs them.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use akio::Engine;
use akit_config::value::Value;
use akit_runtime::upstream::EngineSlot;
use akit_runtime::{Env, GraphCell, compile};
use akit_sync::testconn::memory_store;
use akit_sync::{Ctx, Options, Record, Registry, Runtime};

use super::{Gate, HANG, TempDir, id_of, lock};
use crate::slot;

fn hash() -> &'static str {
    static H: OnceLock<String> = OnceLock::new();
    H.get_or_init(|| akio_crypto::bcrypt::hash(b"pw", akio_crypto::bcrypt::MIN_COST).unwrap())
}

/// A config with `sync_ingest` on `/ingest` behind `basic_auth` (user `fit`, password `pw`),
/// `respond` on `/ping`, and a pipeline `name` of an http source with `source` into the memory
/// store `name` (fit's `conf`).
fn conf(dir: &str, name: &str, source: &str, handler: &str) -> String {
    format!(
        r#"{{
  "listeners": [{{"name": "web", "address": "127.0.0.1:0"}}],
  "routes": [
    {{"match": {{"path": ["/ingest"]}},
     "middleware": [{{"module": "basic_auth", "params": {{"users": [{{"username": "fit", "password_hash": "{}"}}]}}}}],
     "handler": {{"module": "sync_ingest", "params": {handler}}}}},
    {{"match": {{"path": ["/ping"]}}, "handler": {{"module": "respond", "params": {{"body": "pong"}}}}}}
  ],
  "sync": {{"state_dir": {dir:?}, "pipelines": [{{"name": {name:?},
    "source": {{"module": "http", "params": {source}}},
    "sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {name:?}}}}}, "batch": {{"max_records": 50, "max_wait": "1ms"}}}}]}}]}}
}}"#,
        hash()
    )
}

/// akit serving routes and running sync, as a process does.
struct Akit {
    engine: Arc<Engine>,
    sync: Runtime,
    addr: SocketAddr,
    _cell: GraphCell,
}

impl Akit {
    fn start(doc: &str) -> Akit {
        let config = akit_config::from_json(doc, None).unwrap_or_else(|e| panic!("{doc}: {e}"));
        let slot = EngineSlot::new();
        let registry = akit_runtime::Registry::new(&[
            crate::MODULES,
            akit_middleware::MODULES,
            akit_handler::MODULES,
        ])
        .unwrap();
        let cell = GraphCell::new(compile(&config, &registry, &Env::new(slot.clone())).unwrap());
        let engine =
            Arc::new(akit_listener::engine(&cell, &akit_listener::Options::default()).unwrap());
        engine.start().unwrap();
        assert!(slot.set(Arc::clone(&engine)));
        let addr = engine.local_addrs()[0];
        let sync = Runtime::new(Options {
            registry: crate::register(Registry::standard()),
            ..Options::default()
        });
        sync.apply(config.sync.as_ref()).unwrap();
        Akit {
            engine,
            sync,
            addr,
            _cell: cell,
        }
    }

    /// Stops serving and sync, as akit's stop does.
    fn stop(&self) {
        self.engine.shutdown();
        self.sync.close(Duration::from_secs(30));
    }
}

impl Drop for Akit {
    fn drop(&mut self) {
        self.stop();
    }
}

fn wait_running(name: &str) {
    assert!(slot(name).wait(HANG).is_some(), "{name} never ran");
}

#[derive(Debug)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    records: i64,
    error: String,
}

impl Reply {
    fn header(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map_or("", |(_, v)| v.as_str())
    }
}

/// Reads a response off `s`.
fn read_reply(s: TcpStream) -> std::io::Result<Reply> {
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let status = line
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| std::io::Error::other(format!("status line {line:?}")))?;
    let mut headers = Vec::new();
    loop {
        let mut l = String::new();
        if r.read_line(&mut l)? == 0 {
            return Err(std::io::Error::other("cut off"));
        }
        let l = l.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((n, v)) = l.split_once(':') {
            headers.push((n.to_owned(), v.trim().to_owned()));
        }
    }
    let mut reply = Reply {
        status,
        headers,
        records: 0,
        error: String::new(),
    };
    let len: usize = reply.header("content-length").parse().unwrap_or(0);
    let mut b = vec![0; len];
    r.read_exact(&mut b)?;
    if let Ok(v) = akit_config::value::parse(&String::from_utf8_lossy(&b)) {
        if let Some(Value::Number(n)) = v.get("records") {
            reply.records = n.parse().unwrap_or(0);
        }
        if let Some(Value::String(e)) = v.get("error") {
            reply.error.clone_from(e);
        }
    }
    Ok(reply)
}

fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    fields: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<Reply> {
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(10))?;
    s.set_read_timeout(Some(HANG))?;
    s.set_write_timeout(Some(HANG))?;
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (n, v) in fields {
        req.push_str(&format!("{n}: {v}\r\n"));
    }
    req.push_str("\r\n");
    // Head and body in one write: written apart, Nagle holds the body until
    // the server's delayed ACK of the head, 40 ms on Linux.
    let mut out = req.into_bytes();
    out.extend_from_slice(body);
    (&s).write_all(&out)?;
    read_reply(s)
}

const AUTH: (&str, &str) = ("Authorization", "Basic Zml0OnB3");
const JSON: (&str, &str) = ("Content-Type", "application/json");

fn post(addr: SocketAddr, body: &str, auth: bool) -> std::io::Result<Reply> {
    let fields: &[(&str, &str)] = if auth { &[AUTH, JSON] } else { &[JSON] };
    request(addr, "POST", "/ingest", fields, body.as_bytes())
}

/// Clients sending each record again until it is answered 200 lose none across a restart of
/// akit, which stops serving and sync and starts them again on another address (fit's
/// `TestRetryingClientLosesNothing`).
#[test]
fn retrying_client_loses_nothing() {
    const NAME: &str = "ingest-restart";
    const IDS: usize = 400;
    const CLIENTS: usize = 8;
    let store = memory_store(NAME);
    store.reset();
    // Slow writes, so that requests are under way when akit stops.
    store.set_hook(Some(Arc::new(|_: &Ctx, _: &[Arc<Record>]| {
        std::thread::sleep(Duration::from_millis(1));
        Ok(())
    })));
    let dir = TempDir::new();
    let doc = conf(
        &dir.join("state"),
        NAME,
        "{}",
        r#"{"pipeline": "ingest-restart", "timeout": "10s"}"#,
    );
    let a = Akit::start(&doc);
    wait_running(NAME);
    let base = Arc::new(Mutex::new(a.addr));
    let answered = Arc::new((Mutex::new(0usize), Condvar::new()));
    let failures = Arc::new(Mutex::new(Vec::<String>::new()));
    let deadline = Instant::now() + HANG;
    let clients: Vec<_> = (0..CLIENTS)
        .map(|c| {
            let (base, answered, failures) = (
                Arc::clone(&base),
                Arc::clone(&answered),
                Arc::clone(&failures),
            );
            std::thread::spawn(move || {
                for id in (c..IDS).step_by(CLIENTS) {
                    loop {
                        let addr = *lock(&base);
                        match post(addr, &format!(r#"{{"id": {id}}}"#), true) {
                            Ok(r) if r.status == 200 && r.records == 1 => {
                                *lock(&answered.0) += 1;
                                answered.1.notify_all();
                                break;
                            }
                            Ok(r) if r.status != 503 && r.status != 404 => {
                                lock(&failures).push(format!("record {id}: {r:?}"));
                                return;
                            }
                            _ => {}
                        }
                        if Instant::now() > deadline {
                            lock(&failures).push(format!("record {id} never answered"));
                            return;
                        }
                        // The client's own pause before it sends again.
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
            })
        })
        .collect();
    {
        let mut g = lock(&answered.0);
        while *g < IDS / 3 && Instant::now() < deadline {
            g = answered
                .1
                .wait_timeout(g, deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
    drop(a);
    let b = Akit::start(&doc);
    *lock(&base) = b.addr;
    for c in clients {
        c.join().unwrap();
    }
    assert!(lock(&failures).is_empty(), "{:?}", lock(&failures));
    let seen: std::collections::BTreeSet<String> =
        store.records().iter().map(|r| id_of(r)).collect();
    for id in 0..IDS {
        assert!(seen.contains(&id.to_string()), "record {id} is lost");
    }
    drop(b);
    store.reset();
}

/// A request past the source's pending requests is answered 503 at once, with Retry-After,
/// while one is held, the I/O threads go on serving meanwhile, and the held one is answered once
/// the sink has its records (fit's `TestFullQueueAnswers503`).
#[test]
fn full_queue_answers_503() {
    const NAME: &str = "ingest-full";
    let store = memory_store(NAME);
    store.reset();
    let gate = Gate::new();
    store.set_hook(Some(gate.hook()));
    let dir = TempDir::new();
    let a = Akit::start(&conf(
        &dir.join("state"),
        NAME,
        r#"{"max_pending_requests": 1}"#,
        r#"{"pipeline": "ingest-full", "retry_after": "3s"}"#,
    ));
    wait_running(NAME);
    let addr = a.addr;
    let held = std::thread::spawn(move || post(addr, r#"{"id": 1}"#, true).unwrap());
    assert!(gate.entered(1), "the sink never got the record");
    let r = post(a.addr, r#"{"id": 2}"#, true).unwrap();
    assert!(r.status == 503 && r.header("Retry-After") == "3", "{r:?}");
    assert_eq!(r.header("Cache-Control"), "no-store");
    for _ in 0..20 {
        let r = request(a.addr, "GET", "/ping", &[], b"").unwrap();
        assert_eq!(r.status, 200);
    }
    gate.release();
    let r = held.join().unwrap();
    assert!(r.status == 200 && r.records == 1, "{r:?}");
    store.reset();
}

/// The route's other answers: the middleware's 401, 405, 413, 415, 400, 503 past the timeout
/// and while no pipeline runs (fit's `TestAnswers`).
#[test]
fn answers() {
    const NAME: &str = "ingest-answers";
    let store = memory_store(NAME);
    store.reset();
    let dir = TempDir::new();
    let a = Akit::start(&conf(
        &dir.join("state"),
        NAME,
        "{}",
        r#"{"pipeline": "ingest-answers", "timeout": "100ms", "max_body_bytes": 64}"#,
    ));
    wait_running(NAME);

    let r = post(a.addr, r#"{"id": 1}"#, false).unwrap();
    assert_eq!(r.status, 401, "no credentials: {r:?}");
    assert!(store.is_empty());
    let r = request(a.addr, "GET", "/ingest", &[AUTH], b"").unwrap();
    assert!(r.status == 405 && r.header("Allow") == "POST", "GET: {r:?}");
    let r = post(a.addr, &format!(r#"{{"id": "{}"}}"#, "x".repeat(100)), true).unwrap();
    assert!(
        r.status == 413 && r.error.contains("too large"),
        "too large: {r:?}"
    );
    let r = post(a.addr, r#"{"id": "#, true).unwrap();
    assert!(r.status == 400 && !r.error.is_empty(), "bad JSON: {r:?}");
    let r = request(
        a.addr,
        "POST",
        "/ingest",
        &[AUTH, ("Content-Type", "text/csv")],
        b"a,b",
    )
    .unwrap();
    assert_eq!(r.status, 415, "csv: {r:?}");
    let r = post(a.addr, r#"{"id": 5}"#, true).unwrap();
    assert!(r.status == 200 && r.records == 1, "{r:?}");
    assert_eq!(r.header("Content-Type"), "application/json");

    let gate = Gate::new();
    store.set_hook(Some(gate.hook()));
    let r = post(a.addr, r#"{"id": 2}"#, true).unwrap();
    assert!(
        r.status == 503 && r.header("Retry-After") == "1" && r.error.contains("in time"),
        "past the timeout: {r:?}"
    );
    gate.release();

    a.sync.close(Duration::from_secs(30));
    let r = post(a.addr, r#"{"id": 3}"#, true).unwrap();
    assert!(
        r.status == 503 && r.error.contains("not running"),
        "no pipeline: {r:?}"
    );
    store.reset();
}

/// A chunked body past `max_body_bytes` is answered 413, a body cut off by its client writes
/// nothing, and a pipeline that stops while a body arrives answers it 503 (fit's
/// `TestBodyEdges`).
#[test]
fn body_edges() {
    const NAME: &str = "ingest-body";
    let store = memory_store(NAME);
    store.reset();
    let dir = TempDir::new();
    let a = Akit::start(&conf(
        &dir.join("state"),
        NAME,
        "{}",
        r#"{"pipeline": "ingest-body", "max_body_bytes": 4194304}"#,
    ));
    wait_running(NAME);

    // Chunked, so no Content-Length tells the size first.
    {
        let s = TcpStream::connect(a.addr).unwrap();
        s.set_read_timeout(Some(HANG)).unwrap();
        s.set_write_timeout(Some(HANG)).unwrap();
        let head = "POST /ingest HTTP/1.1\r\nHost: x\r\nAuthorization: Basic Zml0OnB3\r\nTransfer-Encoding: chunked\r\n\r\n";
        let mut ok = (&s).write_all(head.as_bytes()).is_ok();
        let chunk = vec![b'x'; 1 << 20];
        for _ in 0..6 {
            if !ok {
                break;
            }
            let c = format!("{:x}\r\n", chunk.len());
            ok = (&s).write_all(c.as_bytes()).is_ok()
                && (&s).write_all(&chunk).is_ok()
                && (&s).write_all(b"\r\n").is_ok();
        }
        if ok {
            let _ = (&s).write_all(b"0\r\n\r\n");
        }
        // The server may close before the client is done sending.
        if let Ok(r) = read_reply(s) {
            assert_eq!(r.status, 413, "chunked: {r:?}");
        }
    }

    let head = |n: usize| {
        format!(
            "POST /ingest HTTP/1.1\r\nHost: x\r\nAuthorization: Basic Zml0OnB3\r\nContent-Type: application/json\r\nContent-Length: {n}\r\n\r\n"
        )
    };
    let mut body = br#"{"id": 1}"#.to_vec();
    body.resize(3 << 20, b' ');

    // Cut off: half a body, then the connection closes.
    {
        let s = TcpStream::connect(a.addr).unwrap();
        (&s).write_all(head(body.len()).as_bytes()).unwrap();
        (&s).write_all(&body[..1 << 20]).unwrap();
    }

    // A body still arriving when the pipeline stops: answered 503 either way, at its head or at
    // its end.
    let s = TcpStream::connect(a.addr).unwrap();
    s.set_read_timeout(Some(HANG)).unwrap();
    s.set_write_timeout(Some(HANG)).unwrap();
    (&s).write_all(head(body.len()).as_bytes()).unwrap();
    (&s).write_all(&body[..1 << 20]).unwrap();
    a.sync.close(Duration::from_secs(30));
    let _ = (&s).write_all(&body[1 << 20..]);
    let r = read_reply(s).unwrap();
    assert!(r.status == 503 && r.error.contains("not running"), "{r:?}");
    assert!(store.is_empty(), "{} records written", store.len());
}

/// A handler naming no pipeline is refused (fit's `TestProvisionRefuses`).
#[test]
fn provision_refuses() {
    let dir = TempDir::new();
    let err = akit_config::from_json(
        &conf(
            &dir.join("state"),
            "ingest-none",
            "{}",
            r#"{"pipeline": ""}"#,
        ),
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("pipeline"), "{err}");
}

/// Several pipelines' handlers find their own sources.
#[test]
fn routes_find_their_pipelines() {
    static N: AtomicUsize = AtomicUsize::new(0);
    let name = format!("ingest-own-{}", N.fetch_add(1, Ordering::Relaxed));
    let store = memory_store(&name);
    store.reset();
    let dir = TempDir::new();
    let a = Akit::start(&conf(
        &dir.join("state"),
        &name,
        r#"{"namespace": "own"}"#,
        &format!(r#"{{"pipeline": {name:?}}}"#),
    ));
    wait_running(&name);
    let r = post(a.addr, r#"[{"id": 1}, {"id": 2}]"#, true).unwrap();
    assert!(r.status == 200 && r.records == 2, "{r:?}");
    assert!(store.records().iter().all(|r| r.namespace == "own"));
    store.reset();
}
