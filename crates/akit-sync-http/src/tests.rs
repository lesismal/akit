//! fit's `sync/httpsync` tests (`source_test.go`, `sink_test.go`, `edges_test.go`), ported: the
//! source in pipelines into the `memory` sink and run alone, the sink against a stand-in
//! endpoint on a port of 127.0.0.1 ([`stand`]), its TLS against an akio TLS server ([`tls`]);
//! and fit's `handler/syncingest` tests, the handler serving routes in the test's process
//! ([`ingest`]).
//!
//! Every wait has a deadline ([`HANG`]), a guard against a hang, not a measure of speed: the
//! answers come on channels, a held sink waits on a gate its `Ctx` also opens, and a test waits
//! for the stand-in's requests or the source's registration on a condition, never after a time.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use akit_config::sync::{HttpSink as SinkConf, HttpSource as SourceConf, SinkModule};
use akit_sync::testconn::{MemStore, memory_store};
use akit_sync::{
    Ctx, Field, Op, Options, Origin, Record, Registry, Run, Runtime, Sink as _, Source as _,
    Stopped, Value, WriteError, run_pipeline, text_of,
};

use super::{
    HttpSink, HttpSource, Intake, Outcome, Refused, idempotency_key, json_type, lookup, slot,
};
use crate::source::{elements, parse_pos, test_intake};
use stand::{Reply, Stand, closed_url};

mod ingest;
mod stand;
mod tls;

/// Bounds every wait of the tests.
pub(crate) const HANG: Duration = Duration::from_secs(120);

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids, so the secrets are
/// read from this instead of the process's.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "HTTPSYNC_TOKEN" => Some("s3cret".into()),
        "HTTPSYNC_PASSWORD" => Some("pw".into()),
        "HTTPSYNC_SET" => Some("x".into()),
        "HTTPSYNC_BROKEN" => Some("a\nb".into()),
        "AKIT_TEST_HTTP_TOKEN" => Some("tok".into()),
        "HTTPSYNC_UNSET" => None,
        other => std::env::var(other).ok(),
    }
}

/// The modules of the tests' pipelines: the source and the sink `http`, the sink's secrets read
/// from [`env`].
pub(crate) fn registry() -> Registry {
    super::register(Registry::standard()).sink_of("http", |s, reg| match s {
        SinkModule::Http(c) => {
            Ok(Arc::new(HttpSink::with_env(c, reg, &env)?) as Arc<dyn akit_sync::Sink>)
        }
        other => Err(format!("{:?}", other.name())),
    })
}

/// A directory of the test's own, removed when it is dropped.
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-http-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    pub(crate) fn join(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A sink held until released, or until its `Ctx` is done; it tells when it was entered.
#[derive(Default)]
pub(crate) struct Gate {
    m: Mutex<(usize, bool)>,
    cv: Condvar,
}

impl Gate {
    pub(crate) fn new() -> Arc<Gate> {
        Arc::new(Gate::default())
    }

    /// Enters, and waits until released or `ctx` is done.
    pub(crate) fn hold(self: &Arc<Gate>, ctx: &Ctx) {
        let g2 = Arc::clone(self);
        let key = ctx.on_cancel(move || {
            let _g = lock(&g2.m);
            g2.cv.notify_all();
        });
        let mut g = lock(&self.m);
        g.0 += 1;
        self.cv.notify_all();
        while !g.1 && !ctx.is_done() {
            g = self
                .cv
                .wait_timeout(g, HANG)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        drop(g);
        if let Some(k) = key {
            ctx.forget(k);
        }
    }

    /// Waits until it was entered `n` times.
    pub(crate) fn entered(&self, n: usize) -> bool {
        let mut g = lock(&self.m);
        while g.0 < n {
            let (ng, t) = self
                .cv
                .wait_timeout(g, HANG)
                .unwrap_or_else(PoisonError::into_inner);
            g = ng;
            if t.timed_out() {
                return false;
            }
        }
        true
    }

    pub(crate) fn release(&self) {
        lock(&self.m).1 = true;
        self.cv.notify_all();
    }

    /// A memory store's hook holding each batch at the gate.
    pub(crate) fn hook(self: &Arc<Gate>) -> akit_sync::testconn::MemHook {
        let g = Arc::clone(self);
        Arc::new(move |ctx: &Ctx, _: &[Arc<Record>]| {
            g.hold(ctx);
            Ok(())
        })
    }
}

/// A pipeline of an http source into a memory store, run by a runtime of its own.
struct Pipe {
    rt: Runtime,
    src: Arc<Intake>,
    store: Arc<MemStore>,
    _dir: TempDir,
}

/// Runs a pipeline named `name` of an http source with `params` into the memory store `name`
/// (fit's `startPipeline`), `extra` added to the pipeline.
fn start_pipeline(name: &str, params: &str, extra: &str) -> Pipe {
    let store = memory_store(name);
    store.reset();
    let dir = TempDir::new();
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": {name:?},
		"source": {{"module": "http", "params": {params}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {name:?}}}}}, "batch": {{"max_records": 100, "max_wait": "1ms"}}}}]{extra}}}]}}}}"#,
        dir.join("state")
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let rt = Runtime::new(Options {
        registry: registry(),
        ..Options::default()
    });
    rt.apply(c.sync.as_ref()).unwrap();
    let src = slot(name).wait(HANG).expect("the source never ran");
    Pipe {
        rt,
        src,
        store,
        _dir: dir,
    }
}

/// Offers `body`, and returns the channel its outcome comes on.
fn offer(it: &Intake, body: &str, ct: &str) -> Result<Receiver<Outcome>, Refused> {
    let (tx, rx) = mpsc::channel();
    it.offer(
        body.as_bytes().to_vec(),
        ct,
        Box::new(move |o| {
            let _ = tx.send(o);
        }),
    )
    .map_err(|(e, _)| e)?;
    Ok(rx)
}

fn await_(rx: &Receiver<Outcome>) -> Outcome {
    rx.recv_timeout(HANG).expect("no answer")
}

fn id_of(r: &Record) -> String {
    String::from_utf8_lossy(&text_of(r.after.get("id").unwrap_or(&Value::Null))).into_owned()
}

/// A request is answered 200 only once the sink has its records, in JSON, NDJSON and arrays
/// alike (fit's `TestSourceAnswersOnceWritten`).
#[test]
fn source_answers_once_written() {
    let p = start_pipeline("src-written", r#"{"namespace": "events"}"#, "");
    let gate = Gate::new();
    p.store.set_hook(Some(gate.hook()));
    let out = offer(
        &p.src,
        "{\"id\": 1}\n[{\"id\": 2}, {\"id\": 3}]\n",
        "application/x-ndjson",
    )
    .unwrap();
    assert!(gate.entered(1));
    assert!(out.try_recv().is_err(), "answered before the sink wrote");
    gate.release();
    let o = await_(&out);
    assert_eq!((o.status, o.records), (200, 3), "{o:?}");
    let recs = p.store.records();
    assert_eq!(recs.len(), 3);
    for (i, r) in recs.iter().enumerate() {
        assert_eq!(r.namespace, "events");
        assert_eq!(r.source, "http");
        assert_eq!(id_of(r), (i + 1).to_string());
        assert!(r.commit_time.is_some());
        assert!(!r.tx.id.is_empty() && r.tx.first == (i == 0) && r.tx.last == (i == 2));
        assert_eq!(r.position.is_some(), i == 2, "{r:?}");
    }
    let (run, n) = parse_pos(recs[2].position.as_deref().unwrap()).unwrap();
    assert_eq!(run.len(), 12);
    assert_eq!(recs[2].tx.id, format!("http-{run}-{n}"));
    p.store.set_hook(None);
    let out = offer(&p.src, r#"{"id": 4}"#, "application/json; charset=utf-8").unwrap();
    let o = await_(&out);
    assert_eq!((o.status, o.records), (200, 1), "{o:?}");
    let last = p.store.records().pop().unwrap();
    assert!(last.tx.id.is_empty() && last.position.is_some());
    let out = offer(&p.src, "", "").unwrap();
    let o = await_(&out);
    assert_eq!((o.status, o.records), (200, 0), "an empty body: {o:?}");
    assert_eq!(p.src.pending(), (0, 0));
}

/// Bad bodies are answered 400 and write nothing, other media types refused (415) (fit's
/// `TestSourceRefuses`).
#[test]
fn source_refuses() {
    let p = start_pipeline("src-refuses", "{}", "");
    for body in [
        r#"{"id": 1} {"id": "#,
        "[1, 2]",
        r#""text""#,
        "{\"id\": 1}\nnope",
        "[{\"id\": 1},]",
        "]",
    ] {
        let out = offer(&p.src, body, "application/json").unwrap();
        let o = await_(&out);
        assert!(o.status == 400 && !o.error.is_empty(), "{body:?}: {o:?}");
    }
    assert_eq!(
        offer(&p.src, "a,b", "text/csv").err(),
        Some(Refused::MediaType)
    );
    assert!(p.store.is_empty());
}

/// A codec reads each line, or the whole body (fit's `TestSourceCodec`).
#[test]
fn source_codec() {
    let p = start_pipeline(
        "src-codec",
        r#"{"codec": {"module": "csv", "params": {"columns": ["id", "name"]}}}"#,
        "",
    );
    let out = offer(&p.src, "1,ann\r\n\n2,bob\n", "text/csv").unwrap();
    let o = await_(&out);
    assert_eq!((o.status, o.records), (200, 2), "{o:?}");
    let recs = p.store.records();
    assert_eq!(recs.len(), 2);
    assert_eq!(recs[1].after.get("name").unwrap().text(), "bob");

    let p = start_pipeline(
        "src-body",
        r#"{"codec": {"module": "line"}, "framing": "body"}"#,
        "",
    );
    let out = offer(&p.src, "one\ntwo\n", "").unwrap();
    let o = await_(&out);
    assert_eq!((o.status, o.records), (200, 1), "{o:?}");
    assert_eq!(
        p.store.records()[0].after.get("line").unwrap().text(),
        "one\ntwo\n"
    );
}

/// Form record keeps a record's operation, key and namespace (fit's `TestSourceRecordForm`).
#[test]
fn source_record_form() {
    let p = start_pipeline("src-form", r#"{"form": "record"}"#, "");
    let out = offer(
        &p.src,
        r#"{"namespace": "shop.orders", "op": "delete", "key": {"map": {"id": {"int": 7}}}}"#,
        "",
    )
    .unwrap();
    assert_eq!(await_(&out).status, 200);
    let r = &p.store.records()[0];
    assert_eq!(r.op, Some(Op::Delete));
    assert_eq!(r.namespace, "shop.orders");
}

/// Requests past `max_pending_requests` are refused at once while the sink is stalled, and those
/// taken are answered once it goes on (fit's `TestSourceFull`).
#[test]
fn source_full() {
    let p = start_pipeline(
        "src-full",
        r#"{"max_pending_requests": 3, "max_pending_bytes": 1000}"#,
        "",
    );
    let gate = Gate::new();
    p.store.set_hook(Some(gate.hook()));
    let outs: Vec<_> = (0..3)
        .map(|i| offer(&p.src, &format!(r#"{{"id": {i}}}"#), "").unwrap())
        .collect();
    assert!(gate.entered(1));
    assert_eq!(
        offer(&p.src, r#"{"id": 9}"#, "").err(),
        Some(Refused::Busy),
        "a fourth request"
    );
    gate.release();
    for out in &outs {
        assert_eq!(await_(out).status, 200);
    }
    p.store.set_hook(None);
    let out = offer(&p.src, r#"{"id": 10}"#, "").unwrap();
    assert_eq!(await_(&out).status, 200);
    assert_eq!(p.store.len(), 4);
}

/// A body past `max_pending_bytes` is refused while another waits to be read (fit's
/// `TestSourceBytesBound`).
#[test]
fn source_bytes_bound() {
    let it = test_intake(10, 100);
    let nop = || Box::new(|_| {}) as super::Answer;
    assert!(it.offer(vec![b' '; 90], "", nop()).is_ok());
    assert_eq!(
        it.offer(vec![b' '; 20], "", nop()).err().map(|e| e.0),
        Some(Refused::Busy)
    );
    assert!(it.offer(vec![b' '; 10], "", nop()).is_ok());
    assert_eq!(it.pending(), (2, 100));
    // One body always fits when none waits.
    let it = test_intake(10, 100);
    assert!(it.offer(vec![b' '; 500], "", nop()).is_ok());
}

/// The pipeline's stop answers 503 a request its sink did not acknowledge, and no source is
/// found once it stopped (fit's `TestSourceStopAnswers`).
#[test]
fn source_stop_answers() {
    let p = start_pipeline("src-stop", "{}", "");
    let gate = Gate::new();
    let g = Arc::clone(&gate);
    // The sink fails once the pipeline stops: nothing is acknowledged.
    p.store
        .set_hook(Some(Arc::new(move |ctx: &Ctx, _: &[Arc<Record>]| {
            g.hold(ctx);
            Err(WriteError::whole(Stopped.to_string()))
        })));
    let first = offer(&p.src, r#"{"id": 1}"#, "").unwrap();
    assert!(gate.entered(1));
    p.rt.close(Duration::from_millis(100));
    let o = await_(&first);
    assert_eq!(o.status, 503, "{o:?}");
    assert!(lookup("src-stop").is_none(), "the source is still found");
    assert_eq!(offer(&p.src, r#"{"id": 2}"#, "").err(), Some(Refused::Busy));
}

/// A record on_error skips still lets its request be answered 200, as the pipeline's policy has
/// it (fit's `TestSourceSkippedAnswered`).
#[test]
fn source_skipped_answered() {
    let p = start_pipeline(
        "src-skip",
        "{}",
        r#", "on_error": "skip", "retry": {"max_attempts": 1}"#,
    );
    p.store
        .set_hook(Some(Arc::new(|_: &Ctx, _: &[Arc<Record>]| {
            Err(WriteError::whole("down"))
        })));
    let out = offer(&p.src, r#"{"id": 1}"#, "").unwrap();
    assert_eq!(await_(&out).status, 200);
}

fn source_conf(params: &str) -> Result<SourceConf, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "http", "params": {params}}}, "sinks": [{{"name": "m", "sink": {{"module": "memory"}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].source {
        akit_config::sync::Source::Http(c) => Ok(c.clone()),
        other => panic!("{other:?}"),
    }
}

fn load_source(params: &str) -> Arc<HttpSource> {
    Arc::new(HttpSource::new(&source_conf(params).unwrap(), &Registry::standard()).unwrap())
}

/// Framing needs a codec, and a codec that does not load fails the source (fit's
/// `TestSourceProvision`, `TestSourceProvisionCodec`).
#[test]
fn source_provision() {
    let e = source_conf(r#"{"framing": "body"}"#).unwrap_err();
    assert!(e.contains("framing"), "{e}");
    let e = source_conf(r#"{"codec": {"module": "csv", "params": {"comma": "ab"}}}"#).unwrap_err();
    assert!(e.contains("comma"), "{e}");
    let e =
        sink_conf(r#"{"url": "http://h", "codec": {"module": "csv", "params": {"comma": "ab"}}}"#)
            .unwrap_err();
    assert!(e.contains("comma"), "{e}");
}

/// A source run alone, as a pipeline runs it, under the pipeline `name`.
struct Running {
    ctx: Ctx,
    h: Option<JoinHandle<()>>,
}

impl Running {
    fn stop(mut self) {
        self.ctx.cancel();
        if let Some(h) = self.h.take() {
            h.join().unwrap();
        }
    }
}

fn run_source(
    s: &Arc<HttpSource>,
    name: &str,
    emit: impl Fn(Record) -> Result<(), Stopped> + Send + Sync + 'static,
) -> Running {
    let ctx = Ctx::new();
    let (c, src, n) = (ctx.clone(), Arc::clone(s), name.to_owned());
    let h = std::thread::spawn(move || {
        let run = Run::new(None, false, &n, &emit);
        let _ = src.run(&c, &run);
    });
    let it = Arc::clone(s.intake());
    assert!(
        slot(name).wait_until(HANG, |c| c.is_some_and(|c| Arc::ptr_eq(c, &it))),
        "the source never registered"
    );
    Running { ctx, h: Some(h) }
}

/// A run called again, as after the source fails, answers 503 what the earlier run emitted and
/// was not acknowledged, and an acknowledgement of the earlier run's position answers nothing
/// (fit's `TestSourceRunAgain`).
#[test]
fn source_run_again() {
    let s = load_source("{}");
    let (tx, rx) = mpsc::channel::<Record>();
    let tx = Mutex::new(tx);
    let r = run_source(&s, "again", move |r| {
        let _ = lock(&tx).send(r);
        Ok(())
    });
    let out = offer(s.intake(), r#"{"id": 1}"#, "").unwrap();
    let last = rx.recv_timeout(HANG).expect("nothing emitted");
    r.stop();
    let r = run_source(&s, "again", |_| Ok(()));
    let o = await_(&out);
    assert!(o.status == 503 && o.error.contains("restarted"), "{o:?}");
    // The earlier run's position, and positions that are not the source's, answer nothing and
    // break nothing.
    s.acknowledged(last.position.as_deref().unwrap());
    s.acknowledged("not json");
    s.acknowledged(r#"{"run":"x"}"#);
    r.stop();
}

/// A stop while a body waits to be read, and one is held in `emit`, answers both 503; what was
/// emitted and not acknowledged is answered when the source is dropped (fit's
/// `TestSourceStopsWithInbox`).
#[test]
fn source_stops_with_inbox() {
    let s = load_source("{}");
    let (etx, erx) = mpsc::channel::<()>();
    let etx = Mutex::new(etx);
    let r = run_source(&s, "inbox", move |_| {
        let _ = lock(&etx).send(());
        Err(Stopped)
    });
    let first = offer(s.intake(), r#"{"id": 1}"#, "").unwrap();
    erx.recv_timeout(HANG).unwrap();
    let o = await_(&first);
    assert_eq!(o.status, 503, "held in emit: {o:?}");
    // Run returned at emit's error: a body offered now finds it stopped.
    let it = Arc::clone(s.intake());
    assert!(slot("inbox").wait_until(HANG, |_| !it.running()));
    assert_eq!(
        offer(s.intake(), r#"{"id": 2}"#, "").err(),
        Some(Refused::Busy)
    );
    r.stop();

    // A body in the inbox when run returns is answered then.
    let s2 = load_source("{}");
    let (etx, erx) = mpsc::channel::<()>();
    let (rtx, rrx) = mpsc::channel::<()>();
    let (etx, rrx) = (Mutex::new(etx), Mutex::new(rrx));
    let r2 = run_source(&s2, "inbox2", move |_| {
        let _ = lock(&etx).send(());
        let _ = lock(&rrx).recv_timeout(HANG);
        Err(Stopped)
    });
    let held = offer(s2.intake(), r#"{"id": 1}"#, "").unwrap();
    erx.recv_timeout(HANG).unwrap();
    let waiting = offer(s2.intake(), r#"{"id": 2}"#, "").unwrap();
    rtx.send(()).unwrap();
    r2.stop();
    for out in [held, waiting] {
        let o = await_(&out);
        assert_eq!(o.status, 503, "{o:?}");
    }

    // What was emitted and not acknowledged when the pipeline stops is answered when the
    // source is dropped.
    let s3 = load_source("{}");
    let (etx, erx) = mpsc::channel::<()>();
    let etx = Mutex::new(etx);
    let r3 = run_source(&s3, "inbox3", move |_| {
        let _ = lock(&etx).send(());
        Ok(())
    });
    let kept = offer(s3.intake(), r#"{"id": 1}"#, "").unwrap();
    erx.recv_timeout(HANG).unwrap();
    r3.stop();
    assert!(kept.try_recv().is_err());
    drop(s3);
    let o = await_(&kept);
    assert!(o.status == 503 && o.error.contains("stopped"), "{o:?}");
}

/// A second source running under the same pipeline name takes it over, the first refusing
/// bodies, and the first's end leaves the second registered (fit's `TestSourceTakenOver`).
#[test]
fn source_taken_over() {
    let (a, b) = (load_source("{}"), load_source("{}"));
    let ra = run_source(&a, "over", |_| Ok(()));
    let rb = run_source(&b, "over", |_| Ok(()));
    assert_eq!(offer(a.intake(), "{}", "").err(), Some(Refused::Busy));
    ra.stop();
    assert!(Arc::ptr_eq(&lookup("over").unwrap(), b.intake()));
    rb.stop();
    assert!(lookup("over").is_none());
}

/// A codec's failure by line and by body, a last line without a newline, and Content-Types
/// (fit's `TestSourceDecodeEdges`).
#[test]
fn source_decode_edges() {
    let s = load_source(r#"{"codec": {"module": "json"}}"#);
    let recs = s.intake().decode(b"{\"a\": 1}\n{\"a\": 2}").unwrap();
    assert_eq!(recs.len(), 2);
    let e = s.intake().decode(b"{\"a\": 1}\nnope\n").unwrap_err();
    assert!(e.contains("line 2"), "{e}");
    let b = load_source(r#"{"codec": {"module": "json"}, "framing": "body"}"#);
    assert!(b.intake().decode(b"{\"a\": 1}\n{\"a\": 2}\n").is_err());
    assert!(!json_type("application/json; ="));
    assert!(!json_type("text/csv"));
    assert!(json_type("application/problem+json"));
    assert!(json_type("Application/JSON; charset=utf-8"));
    assert!(json_type(""));
    // Without a codec: values one after the other, arrays of objects among them.
    let j = load_source("{}");
    let recs = j
        .intake()
        .decode(b" {\"a\": \"}]\\\"\"}\n[]\n[{\"a\": 2} , {\"a\": [3]}]{\"a\":4}")
        .unwrap();
    assert_eq!(recs.len(), 4);
    assert_eq!(recs[0].after.get("a").unwrap().text(), "}]\"");
    let e = j
        .intake()
        .decode(b"{\"a\": 1}\n[{\"a\": 2}, 3]")
        .unwrap_err();
    assert!(e.starts_with("value 2, element 2:"), "{e}");
    assert_eq!(elements(b"[ ]").unwrap(), vec![]);
    assert!(elements(b"[1 2]").is_err());
}

// ---- The sink.

pub(crate) fn sink_conf(params: &str) -> Result<SinkConf, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "http", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::Http(c) => Ok(c.clone()),
        other => panic!("{other:?}"),
    }
}

/// The sink of `params`, or the config's or the load's error (fit's `loadSinkErr`).
pub(crate) fn load_sink(params: &str) -> Result<HttpSink, String> {
    HttpSink::with_env(&sink_conf(params)?, &Registry::standard(), &env)
}

/// fit's `recs`: records of namespace `t`, `id` 0 to n-1, each at position `{"n":i}`.
pub(crate) fn recs(n: usize) -> Vec<Arc<Record>> {
    (0..n)
        .map(|i| {
            let mut r = Record::default();
            "t".clone_into(&mut r.namespace);
            r.op = Some(Op::Insert);
            r.after = Value::Map(vec![Field::new(
                "id",
                Value::Int(i64::try_from(i).unwrap()),
            )]);
            r.position = Some(format!(r#"{{"n":{i}}}"#));
            Arc::new(r)
        })
        .collect()
}

/// A record whose row is `v`, at no position.
fn row(name: &str, v: Value) -> Arc<Record> {
    let mut r = Record::default();
    r.after = Value::Map(vec![Field::new(name, v)]);
    Arc::new(r)
}

fn answering(f: impl Fn(usize) -> u16 + Send + Sync + 'static) -> stand::Handler {
    Arc::new(move |n, _| {
        let st = f(n);
        Reply::Answer(st, format!("status {st}"))
    })
}

/// A pipeline's retries, after a 503 and after a timeout, send the same body with the same
/// idempotency key, and every record arrives (fit's `TestSinkRetriesKeepKey`).
#[test]
fn sink_retries_keep_key() {
    let rv = Stand::new(Arc::new(|n, _| match n {
        1 => Reply::Answer(503, "status 503".into()),
        2 => Reply::Hang,
        _ => Reply::Answer(200, "status 200".into()),
    }));
    let dir = TempDir::new();
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"retry": {{"max_attempts": 10, "backoff": "1ms", "max_backoff": "1ms"}},
		"source": {{"module": "generate", "params": {{"records": 30}}}},
		"sinks": [{{"name": "h", "sink": {{"module": "http", "params": {{"url": "{}/ingest", "timeout": "200ms",
			"bearer_token_env": "HTTPSYNC_TOKEN", "headers": {{"x-tenant": "acme"}}}}}},
			"batch": {{"max_records": 30, "max_wait": "1h"}}}}]}}]}}}}"#,
        dir.join("state"),
        rv.url()
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let opts = Options {
        registry: registry(),
        ..Options::default()
    };
    let st = run_pipeline(c.sync.as_ref().unwrap(), "p", opts, &Ctx::new()).unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    let reqs = rv.requests();
    assert_eq!(reqs.len(), 3, "{reqs:?}");
    for (i, r) in reqs.iter().enumerate() {
        let key = r.header("Idempotency-Key");
        assert!(
            !key.is_empty() && key == reqs[0].header("Idempotency-Key") && r.body == reqs[0].body,
            "request {i}"
        );
        assert_eq!(r.header("Authorization"), "Bearer s3cret");
        assert!(
            r.headers
                .iter()
                .any(|(k, v)| k == "X-Tenant" && v == "acme"),
            "{:?}",
            r.headers
        );
        assert_eq!(r.header("Content-Type"), "application/x-ndjson");
        assert_eq!((r.method.as_str(), r.target.as_str()), ("POST", "/ingest"));
    }
    let body = String::from_utf8(reqs[2].body.clone()).unwrap();
    let rows: Vec<&str> = body.lines().collect();
    assert_eq!(rows.len(), 30);
    assert!(rows.iter().all(|l| l.starts_with('{') && l.ends_with('}')));
}

/// A batch past `max_request_bytes` goes in several JSON arrays, in order, each with a key of
/// its own, and a request failing past the first names its first record (fit's
/// `TestSinkSplits`).
#[test]
fn sink_splits() {
    let rv = Stand::ok();
    let s = load_sink(&format!(
        r#"{{"url": {:?}, "format": "json", "form": "record", "max_request_bytes": 400, "method": "PUT"}}"#,
        rv.url()
    ))
    .unwrap();
    let batch = recs(10);
    s.write(&Ctx::new(), &batch).unwrap();
    let reqs = rv.requests();
    assert!(reqs.len() >= 2, "{} requests", reqs.len());
    let mut got = Vec::new();
    let mut keys = std::collections::BTreeSet::new();
    for r in &reqs {
        assert!(r.body.len() <= 400, "{} bytes", r.body.len());
        assert_eq!(r.header("Content-Type"), "application/json");
        assert_eq!(r.method, "PUT");
        for (a, b) in elements(&r.body).unwrap() {
            let rec = Record::from_json(std::str::from_utf8(&r.body[a..b]).unwrap()).unwrap();
            got.push(rec.after.get("id").unwrap().as_int());
        }
        keys.insert(r.header("Idempotency-Key").to_owned());
    }
    assert_eq!(got, (0..10).collect::<Vec<_>>());
    assert_eq!(keys.len(), reqs.len());

    // The second request fails: those of the first are written.
    let first = reqs.len();
    rv.set(answering(move |n| if n == first + 2 { 502 } else { 200 }));
    let err = s.write(&Ctx::new(), &batch).unwrap_err();
    let i = err.index.unwrap();
    assert!(i > 0 && !err.permanent, "{err}");
    // Written again from that record, the request has the key it had.
    let failed = rv.requests()[first + 1].clone();
    s.write(&Ctx::new(), &batch[i..]).unwrap();
    let again = rv.requests()[first + 2].clone();
    assert_eq!(
        again.header("Idempotency-Key"),
        failed.header("Idempotency-Key")
    );
}

/// A 4xx fails for good, a 429 and a 408 not, and a record too large fails alone (fit's
/// `TestSinkPermanent`).
#[test]
fn sink_permanent() {
    let rv = Stand::ok();
    let s = load_sink(&format!(
        r#"{{"url": {:?}, "max_request_bytes": 100}}"#,
        rv.url()
    ))
    .unwrap();
    for (st, permanent) in [
        (400, true),
        (404, true),
        (301, true),
        (408, false),
        (429, false),
        (500, false),
    ] {
        rv.set(answering(move |_| st));
        let err = s.write(&Ctx::new(), &recs(1)).unwrap_err();
        assert_eq!(err.permanent, permanent, "{st}: {err}");
        assert!(err.error.contains(&format!("answered {st}")), "{err}");
    }
    rv.set(answering(|_| 200));
    let mut big = recs(3);
    big[1] = row("v", Value::String("x".repeat(200)));
    let err = s.write(&Ctx::new(), &big).unwrap_err();
    assert!(err.index == Some(1) && err.permanent, "{err}");
}

/// The key follows the positions and the body, an origin in place of a position; its bytes are
/// fit's (fit's `TestIdempotencyKey`, and keys fit's `IdempotencyKey` gave).
#[test]
fn idempotency_keys() {
    let (a, mut b) = (recs(2), recs(2));
    assert_eq!(idempotency_key(&a, b"x"), idempotency_key(&b, b"x"));
    Arc::make_mut(&mut b[1]).position = Some(r#"{"n":9}"#.into());
    assert_ne!(idempotency_key(&a, b"x"), idempotency_key(&b, b"x"));
    assert_ne!(idempotency_key(&a, b"x"), idempotency_key(&a, b"y"));
    assert_eq!(idempotency_key(&a, b"").len(), 32);
    // The checkpoint's lineage changes the key; none keeps it as it was.
    let mut l = recs(2);
    Arc::make_mut(&mut l[0]).set_lineage(Some("abc"));
    assert_ne!(idempotency_key(&a, b"x"), idempotency_key(&l, b"x"));
    Arc::make_mut(&mut l[0]).set_lineage(None);
    assert_eq!(idempotency_key(&a, b"x"), idempotency_key(&l, b"x"));
    // Records with an origin keep the key at other positions, as a Kafka source's records
    // replayed after a restart.
    let (mut c, mut d) = (recs(2), recs(2));
    for i in 0..2 {
        let o = Origin {
            stream: "orders".into(),
            n: [0, u64::try_from(i).unwrap(), 0, 0],
        };
        Arc::make_mut(&mut c[i]).origin = o.clone();
        Arc::make_mut(&mut d[i]).origin = o;
    }
    Arc::make_mut(&mut d[1]).position = Some(r#"{"n":9}"#.into());
    assert_eq!(idempotency_key(&c, b"x"), idempotency_key(&d, b"x"));
    assert_ne!(idempotency_key(&c, b"x"), idempotency_key(&a, b"x"));
    // fit's keys, byte for byte.
    assert_eq!(
        idempotency_key(&a, b"x"),
        "a05ebda91d383a92df8423ab9b7d03c8"
    );
    assert_eq!(idempotency_key(&a, b""), "587f9e6acbe64a325c48664df1ff9a31");
    Arc::make_mut(&mut c[0]).position = None;
    assert_eq!(
        idempotency_key(&c, b"x"),
        "923fae80a4fb515b3e1a2eeaa24e38f2"
    );
    let mut e = recs(3);
    Arc::make_mut(&mut e[1]).position = None;
    assert_eq!(
        idempotency_key(&e, b"{\"id\":0}\n"),
        "9534b44cff56a2e481d4ea60ec660348"
    );
}

/// Basic authentication and a codec's body; the bodies of the formats are fit's (fit's
/// `TestSinkBasicAuthAndCodec`).
#[test]
fn sink_basic_auth_and_codec() {
    let rv = Stand::ok();
    let s = load_sink(&format!(
        r#"{{"url": {:?}, "username": "fit", "password_env": "HTTPSYNC_PASSWORD",
		"codec": {{"module": "csv"}}, "content_type": "text/csv", "idempotency_header": "X-Dedup"}}"#,
        rv.url()
    ))
    .unwrap();
    s.write(&Ctx::new(), &recs(2)).unwrap();
    let r = &rv.requests()[0];
    assert_eq!(r.header("Authorization"), "Basic Zml0OnB3");
    assert_eq!(r.header("Content-Type"), "text/csv");
    assert_eq!(r.body, b"0\n1\n");
    assert!(r.header("Idempotency-Key").is_empty() && r.header("X-Dedup").len() == 32);

    // fit's bodies: NDJSON of plain rows, a JSON array of whole records.
    for (params, want) in [
        ("", "{\"id\":0}\n{\"id\":1}\n"),
        (
            r#", "format": "json", "form": "record""#,
            r#"[{"namespace":"t","op":"insert","after":{"map":{"id":{"int":0}}},"position":{"n":0}},{"namespace":"t","op":"insert","after":{"map":{"id":{"int":1}}},"position":{"n":1}}]"#,
        ),
    ] {
        let rv = Stand::ok();
        let s = load_sink(&format!(r#"{{"url": {:?}{params}}}"#, rv.url())).unwrap();
        s.write(&Ctx::new(), &recs(2)).unwrap();
        assert_eq!(String::from_utf8_lossy(&rv.requests()[0].body), want);
    }
}

/// The params the sink refuses (fit's `TestSinkProvisionRefuses`).
#[test]
fn sink_provision_refuses() {
    for (params, want) in [
        (r#"{"url": "ftp://h/x"}"#, "url"),
        (
            r#"{"url": "http://h", "headers": {"Authorization": "x"}}"#,
            "headers",
        ),
        (
            r#"{"url": "http://h", "headers": {"Idempotency-Key": "x"}}"#,
            "headers",
        ),
        (
            r#"{"url": "http://h", "headers": {"Bad Name": "x"}}"#,
            "headers",
        ),
        (r#"{"url": "http://h", "username": "u"}"#, "username"),
        (
            r#"{"url": "http://h", "bearer_token_env": "HTTPSYNC_UNSET"}"#,
            "not set",
        ),
        (
            r#"{"url": "http://h", "bearer_token_env": "HTTPSYNC_SET", "username": "u"}"#,
            "not both",
        ),
        (
            r#"{"url": "http://h", "content_type": "text/csv"}"#,
            "codec",
        ),
        (
            r#"{"url": "http://h", "codec": {"module": "csv"}, "format": "json"}"#,
            "not both",
        ),
        (r#"{"url": "http://h", "cert_file": "/x"}"#, "together"),
        (
            r#"{"url": "http://h", "idempotency_header": "a b"}"#,
            "idempotency_header",
        ),
    ] {
        let err = load_sink(params).unwrap_err();
        assert!(err.contains(want), "{params}: {err}");
    }
}

/// TLS files that are missing or hold no PEM, and values that would break a header (fit's
/// `TestSinkProvisionFiles`).
#[test]
fn sink_provision_files() {
    let dir = TempDir::new();
    let not_pem = dir.join("x.pem");
    std::fs::write(&not_pem, "not a certificate").unwrap();
    for (params, want) in [
        (
            r#"{"url": "http://h", "ca_file": "/nonexistent/ca.pem"}"#.to_owned(),
            "ca_file",
        ),
        (
            format!(r#"{{"url": "http://h", "ca_file": {not_pem:?}}}"#),
            "no PEM",
        ),
        (
            format!(r#"{{"url": "http://h", "cert_file": {not_pem:?}, "key_file": {not_pem:?}}}"#),
            "cert_file",
        ),
        (
            r#"{"url": "http://h", "headers": {"X-A": "a\nb"}}"#.to_owned(),
            "line break",
        ),
        (
            r#"{"url": "http://h", "headers": {"": "a"}}"#.to_owned(),
            "valid header",
        ),
        (
            r#"{"url": "http://h", "bearer_token_env": "1BAD"}"#.to_owned(),
            "environment variable",
        ),
        (
            r#"{"url": "http://h", "bearer_token_env": "HTTPSYNC_BROKEN"}"#.to_owned(),
            "line break",
        ),
        (
            r#"{"url": "http://h", "username": "a:b", "password_env": "HTTPSYNC_BROKEN"}"#
                .to_owned(),
            "no ':'",
        ),
        (
            r#"{"url": "http://h", "codec": {"module": "line"}, "content_type": "text/x\r\nX: y"}"#
                .to_owned(),
            "line break",
        ),
    ] {
        let err = load_sink(&params).unwrap_err();
        assert!(err.contains(want), "{params}: {err}");
    }
}

/// A write returns once its `Ctx` is done, with the request still unanswered (fit's
/// `TestSinkStopsAtCancel`).
#[test]
fn sink_stops_at_cancel() {
    let rv = Arc::new(Stand::new(Arc::new(|_, _| Reply::Hang)));
    let s = Arc::new(load_sink(&format!(r#"{{"url": {:?}}}"#, rv.url())).unwrap());
    let ctx = Ctx::new();
    let (tx, rx) = mpsc::channel();
    let (c, s2) = (ctx.clone(), Arc::clone(&s));
    std::thread::spawn(move || {
        let _ = tx.send(s2.write(&c, &recs(1)));
    });
    assert!(rv.wait_requests(1));
    ctx.cancel();
    let err = rx
        .recv_timeout(HANG)
        .expect("the write did not return")
        .unwrap_err();
    assert_eq!(err.error, Stopped.to_string(), "{err}");
}

/// An empty batch sends nothing, a record that cannot be encoded fails alone after those before
/// it are sent, the failure of those before it is the write's, and an answer's long body is
/// clipped in the error (fit's `TestSinkWriteEdges`).
#[test]
fn sink_write_edges() {
    let rv = Stand::ok();
    let s = load_sink(&format!(
        r#"{{"url": {:?}, "max_request_bytes": 100}}"#,
        rv.url()
    ))
    .unwrap();
    s.write(&Ctx::new(), &[]).unwrap();
    assert!(rv.requests().is_empty());
    let mut bad = recs(3);
    bad[1] = row("v", Value::Float(f64::NAN));
    let err = s.write(&Ctx::new(), &bad).unwrap_err();
    assert!(
        err.index == Some(1) && err.permanent && rv.requests().len() == 1,
        "{err}"
    );

    // The records before the bad one, or the large one, fail to send.
    rv.set(answering(|_| 503));
    let err = s.write(&Ctx::new(), &bad).unwrap_err();
    assert!(
        err.index.is_none() && !err.permanent,
        "before a bad record: {err}"
    );
    let mut big = recs(3);
    big[1] = row("v", Value::String("x".repeat(200)));
    let err = s.write(&Ctx::new(), &big).unwrap_err();
    assert!(
        err.index.is_none() && !err.permanent,
        "before a large record: {err}"
    );

    let long = Stand::new(Arc::new(|_, _| Reply::Answer(400, "e".repeat(1000))));
    let s = load_sink(&format!(r#"{{"url": {:?}}}"#, long.url())).unwrap();
    let err = s.write(&Ctx::new(), &recs(1)).unwrap_err();
    assert!(
        err.error.ends_with("...") && err.error.len() <= 400,
        "{}",
        err.error
    );
}

/// A job writes through several writers of the sink at once, every record arriving (fit's
/// `TestSinkInJob`).
#[test]
fn sink_in_job() {
    let rv = Stand::ok();
    let dir = TempDir::new();
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once", "job": {{"max_parallel": 4}},
		"source": {{"module": "generate", "params": {{"records": 200, "chunk_records": 20}}}},
		"sinks": [{{"name": "h", "sink": {{"module": "http", "params": {{"url": {:?}}}}}, "batch": {{"max_records": 10, "max_wait": "1ms"}}}}]}}]}}}}"#,
        dir.join("state"),
        rv.url()
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let opts = Options {
        registry: registry(),
        ..Options::default()
    };
    let st = run_pipeline(c.sync.as_ref().unwrap(), "p", opts, &Ctx::new()).unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    let n: usize = rv
        .requests()
        .iter()
        .map(|r| r.body.iter().filter(|&&b| b == b'\n').count())
        .sum();
    assert!(n >= 200, "{n} records");
    assert!(
        load_sink(r#"{"url": "http://h"}"#)
            .unwrap()
            .parallel_writes()
    );
}

/// `test` sends HEAD with the headers and credentials and no body, passing on 2xx and on 4xx
/// but those refusing credentials (fit's `TestConnTest`).
#[test]
fn sink_test() {
    let rv = Arc::new(Stand::ok());
    let s = load_sink(&format!(
        r#"{{"url": {:?}, "headers": {{"X-Tenant": "t1"}}, "bearer_token_env": "AKIT_TEST_HTTP_TOKEN"}}"#,
        rv.url()
    ))
    .unwrap();
    for (status, want) in [
        (200, ""),
        (405, ""),
        (404, ""),
        (401, "answered HEAD 401: the credentials are refused"),
        (403, "answered HEAD 403"),
        (407, "answered HEAD 407"),
        (302, "a redirect"),
        (503, "answered HEAD 503"),
    ] {
        rv.set(answering(move |_| status));
        let res = s.test(&Ctx::new());
        if want.is_empty() {
            assert!(res.is_ok(), "{status}: {res:?}");
        } else {
            assert!(
                res.as_ref().is_err_and(|e| e.contains(want)),
                "{status}: {res:?}"
            );
        }
    }
    for r in rv.requests() {
        assert_eq!(r.method, "HEAD");
        assert!(r.body.is_empty() && r.header("Idempotency-Key").is_empty());
        assert_eq!(r.header("Authorization"), "Bearer tok");
        assert_eq!(r.header("X-Tenant"), "t1");
    }
    rv.set(Arc::new(|_, _| Reply::Hang));
    let ctx = Ctx::new();
    let (c, r2, n) = (ctx.clone(), Arc::clone(&rv), rv.requests().len());
    let stopper = std::thread::spawn(move || {
        if r2.wait_requests(n + 1) {
            c.cancel();
        }
    });
    let err = s.test(&ctx).unwrap_err();
    assert_eq!(err, Stopped.to_string(), "stalled");
    stopper.join().unwrap();
    rv.release();
    let (url, host) = closed_url();
    let err = load_sink(&format!(r#"{{"url": {url:?}}}"#))
        .unwrap()
        .test(&Ctx::new())
        .unwrap_err();
    assert!(err.contains(&host), "down: {err}");
}

/// The registered sink's and source's refusals of each other's params.
#[test]
fn registered() {
    let reg = super::register(Registry::standard());
    let dir = TempDir::new();
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "reg", "mode": "once",
		"source": {{"module": "generate", "params": {{"records": 5}}}},
		"sinks": [{{"name": "h", "sink": {{"module": "http", "params": {{"url": "http://127.0.0.1:1"}}}}}}]}}]}}}}"#,
        dir.join("state")
    );
    let c = akit_config::from_json(&src, None).unwrap();
    akit_sync::check(c.sync.as_ref(), &reg).unwrap();
}
