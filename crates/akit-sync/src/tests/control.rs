//! fit's `sync/control_test.go`, ported (I195): pause and resume, the status's counts and JSON,
//! the checkpoint shown, set and reset, a new snapshot, a stopped pipeline resumed, the
//! connection tests, the dry run, and the controls on a checkpoint that cannot be read.

use super::*;
use crate::{
    CtlError, DryRunOptions, Sink, TestResult, dry_run_pipeline, parse_pipeline, passed,
    test_pipeline,
};

/// The test's source whose connection test fails: `generate`'s records.
struct FailingTest(u64);

impl Source for FailingTest {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        Flaky {
            records: self.0,
            fail_at: u64::MAX,
        }
        .run(ctx, run)
    }

    fn connection_test(&self, _ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(Err("connection refused".into()))
    }
}

/// A sink with no connection test.
struct Untested;

impl Sink for Untested {
    fn write(&self, _ctx: &Ctx, _batch: &[Arc<Record>]) -> Result<(), WriteError> {
        Ok(())
    }
}

/// A sink whose test passes with a warning.
struct Warned;

impl Sink for Warned {
    fn write(&self, _ctx: &Ctx, _batch: &[Arc<Record>]) -> Result<(), WriteError> {
        Ok(())
    }

    fn connection_test(&self, _ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(Ok(vec!["a column loses data".into()]))
    }
}

/// A source that emits one record and then waits a while, whatever its context says.
struct Stubborn;

impl Source for Stubborn {
    fn run(&self, _ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let _ = run.emit(generate_record("", 0, 0, 1));
        std::thread::sleep(Duration::from_millis(200));
        Ok(())
    }
}

fn ctl_registry() -> Registry {
    registry()
        .source("untestable", |p| {
            Ok(
                Arc::new(FailingTest(u64::try_from(param_i64(p, "records")).unwrap()))
                    as Arc<dyn Source>,
            )
        })
        .source("stubborn", |_| Ok(Arc::new(Stubborn) as Arc<dyn Source>))
        .sink("untested", |_| Ok(Arc::new(Untested) as Arc<dyn Sink>))
        .sink("warned", |_| Ok(Arc::new(Warned) as Arc<dyn Sink>))
}

fn ctl_runtime() -> Runtime {
    Runtime::new(Options {
        registry: ctl_registry(),
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    })
}

fn apply_one(rt: &Runtime, dir: &str, pipeline: &str) {
    let src = format!(r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{pipeline}]}}}}"#);
    let c = akit_config::from_json(&src, None).unwrap_or_else(|e| panic!("{e}\n{src}"));
    rt.apply(c.sync.as_ref()).unwrap();
}

fn checkpoint_file(dir: &Path, name: &str) -> Vec<u8> {
    std::fs::read(dir.join(format!("{name}.json"))).unwrap_or_default()
}

/// Waits until `cond`, `T` at most.
fn wait_for(rt: &Runtime, what: &str, mut cond: impl FnMut() -> bool) {
    let until = Instant::now() + T;
    while !cond() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        // The runtime's events, and the sinks' writes, which are not among them.
        let _ = rt.wait(Duration::from_millis(5), |_| false);
    }
}

fn mem(store: &str) -> String {
    format!(r#"{{"module": "memory", "params": {{"store": {store:?}}}}}"#)
}

/// fit's `TestPauseResume`: a pause holds the source, while what it read is written and the
/// checkpoint saved up to it; a resume lets it go on.
#[test]
fn pause_resume() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("pause");
    let rt = ctl_runtime();
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "checkpoint_interval": "5ms",
            "source": {{"module": "generate", "params": {{"interval": "1ms"}}}},
            "sinks": [{{"name": "m", "sink": {}, "batch": {{"max_wait": "1ms"}}}}]}}"#,
            mem(&sn)
        ),
    );
    wait_for(&rt, "records", || s.records().len() > 20);
    assert!(matches!(rt.pause("none"), Err(CtlError::NoPipeline(_))));
    let st = rt.pause("p").unwrap();
    assert!(st.paused && st.state == "paused", "{st:?}");
    // Everything read gets written, and the checkpoint reaches it.
    wait_for(
        &rt,
        "the queue to drain and the checkpoint to cover it",
        || {
            let st = state(&rt, "p");
            let n = s.records().len() as u64;
            st.queue.records == 0 && st.read == n && saved_n(dir.path(), "p") == n
        },
    );
    let n = s.records().len();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(s.records().len(), n, "paused, the sink went on");
    let st = state(&rt, "p");
    assert!(
        st.acknowledged == n as u64 && st.read == n as u64 && st.max_records > 0,
        "{st:?}"
    );
    // A second pause changes nothing.
    assert!(rt.pause("p").unwrap().paused);
    let st = rt.resume("p").unwrap();
    assert!(!st.paused && st.state == "running", "{st:?}");
    wait_for(&rt, "records after the resume", || {
        s.records().len() > n + 20
    });
    check_exactly_once(&s.records()[..n + 20], (n + 20) as i64);
    rt.close(T);
}

/// fit's `TestPausedPipelineStops`: a pipeline paused stops when asked.
#[test]
fn paused_pipeline_stops() {
    let dir = TempDir::new();
    let (_s, sn) = mem_store("pstop");
    let rt = ctl_runtime();
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "source": {{"module": "generate"}},
            "sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}, "max_records": 1000000000}}}}}}]}}"#
        ),
    );
    rt.pause("p").unwrap();
    rt.pause("p").unwrap();
    rt.close(T);
}

/// fit's `TestStatusCounts`: the counts, throughput, lag and checkpoint the status shows, and its
/// JSON.
#[test]
fn status_counts() {
    let dir = TempDir::new();
    let (_s, sn) = mem_store("counts");
    let rt = ctl_runtime();
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "checkpoint_interval": "5ms",
            "source": {{"module": "generate", "params": {{"interval": "1ms", "tx_size": 2}}}},
            "sinks": [{{"name": "m", "sink": {}, "batch": {{"max_wait": "1ms"}}}}]}}"#,
            mem(&sn)
        ),
    );
    wait_for(&rt, "a throughput", || {
        let st = state(&rt, "p");
        st.throughput > 0.0 && st.checkpoint.is_some() && st.last_commit.is_some()
    });
    let st = state(&rt, "p");
    assert!(
        st.read >= st.acknowledged
            && st.acknowledged > 0
            && st.errors == 0
            && st.failed == 0
            && st.lag_seconds > 0.0
            && st.read_bytes > 0,
        "{st:?}"
    );
    let mut b = String::new();
    st.append_json(&mut b);
    let v = akit_config::value::parse(&b).unwrap();
    let get = |k: &str| v.get(k).cloned();
    assert_eq!(get("name"), Some(Params::String("p".into())), "{b}");
    assert_eq!(get("state"), Some(Params::String("running".into())), "{b}");
    assert!(
        v.get("checkpoint").and_then(|c| c.get("n")).is_some(),
        "{b}"
    );
    assert_eq!(
        v.get("queue").and_then(|q| q.get("max_records")).cloned(),
        Some(Params::Number("10000".into())),
        "{b}"
    );
    assert!(get("error").is_none() && get("paused").is_none(), "{b}");
    for k in [
        "read",
        "acknowledged",
        "failed",
        "throughput",
        "last_commit",
        "lag_seconds",
        "read_bytes",
    ] {
        assert!(get(k).is_some(), "{k}: {b}");
    }
    assert!(rt.pipeline("none").is_none());
    rt.close(T);
}

/// fit's `TestCheckpointControls`: the checkpoint shown, set and reset, and a new snapshot, each
/// moving it only with confirm.
#[test]
fn checkpoint_controls() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("ckctl");
    let rt = ctl_runtime();
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "mode": "once",
            "source": {{"module": "generate", "params": {{"records": 100}}}},
            "sinks": [{{"name": "m", "sink": {}, "batch": {{"max_wait": "1ms"}}}}]}}"#,
            mem(&sn)
        ),
    );
    let (rt, s) = (&rt, &s);
    let finished = |n: usize| move || state(rt, "p").state == "finished" && s.records().len() == n;
    wait_for(rt, "the job", finished(100));
    let c = rt.checkpoint("p").unwrap().unwrap();
    assert!(
        c.contains(r#""position":{"n":100}"#) && c.contains(r#""finished":"#),
        "{c}"
    );

    // Set: another position needs confirm; the same one does not.
    match rt.set_checkpoint("p", r#"{"n": 60}"#, false) {
        Err(CtlError::Confirm(e)) => assert!(e.contains(r#"{"n":100}"#), "{e}"),
        other => panic!("set without confirm: {other:?}"),
    }
    rt.set_checkpoint("p", r#"{"n" : 100}"#, false).unwrap();
    assert!(matches!(
        rt.set_checkpoint("p", "null", true),
        Err(CtlError::Invalid(_))
    ));
    assert!(matches!(
        rt.set_checkpoint("p", r#"{"n":"#, true),
        Err(CtlError::Invalid(_))
    ));
    // The job, finished, goes on from the position set.
    wait_for(rt, "the job to finish again", finished(100));
    let lineage = |d: &Path| read_checkpoint(&d.join("p.json")).unwrap().lineage;
    let before = lineage(dir.path());
    assert!(before.is_some());
    let c = rt
        .set_checkpoint("p", r#"{"n": 60}"#, true)
        .unwrap()
        .unwrap();
    assert!(c.contains(r#""position":{"n":60}"#), "{c}");
    // A position set by hand starts a lineage (decision 298).
    let set = lineage(dir.path());
    assert!(set.is_some() && set != before, "{before:?} {set:?}");
    wait_for(rt, "the job from 60", finished(140));
    let got = ids(&s.records()[100..]);
    assert!(got[0] == 60 && got[39] == 99, "{got:?}");

    // Reset: needs confirm while there is a checkpoint; the job then runs anew.
    assert!(matches!(
        rt.reset_checkpoint("p", false),
        Err(CtlError::Confirm(_))
    ));
    rt.reset_checkpoint("p", true).unwrap();
    wait_for(rt, "the job anew", finished(240));
    let got = ids(&s.records()[140..]);
    assert!(got[0] == 0 && got[99] == 99, "{got:?}");

    // Snapshot: the same, at once.
    assert!(matches!(rt.snapshot("p", false), Err(CtlError::Confirm(_))));
    rt.snapshot("p", true).unwrap();
    wait_for(rt, "the snapshot", finished(340));
    let none =
        |r: Result<(), CtlError>| assert!(matches!(r, Err(CtlError::NoPipeline(_))), "{r:?}");
    none(rt.checkpoint("none").map(|_| ()));
    none(rt.set_checkpoint("none", "{}", true).map(|_| ()));
    none(rt.reset_checkpoint("none", true).map(|_| ()));
    none(rt.snapshot("none", true).map(|_| ()));
    none(rt.resume("none").map(|_| ()));
    none(rt.test("none", &Ctx::new()).map(|_| ()));
    none(rt.dry_run("none", &DryRunOptions::default()).map(|_| ()));
    rt.close(T);
}

/// fit's `TestSnapshotOfAScheduledJob`: a new snapshot runs a job at once, without waiting for
/// its schedule; a reset without a checkpoint needs no confirm.
#[test]
fn snapshot_of_a_scheduled_job() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("ckctl");
    let rt = ctl_runtime();
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "mode": "once", "job": {{"schedule": "0 0 1 1 *"}},
            "source": {{"module": "generate", "params": {{"records": 10}}}},
            "sinks": [{{"name": "m", "sink": {}, "batch": {{"max_wait": "1ms"}}}}]}}"#,
            mem(&sn)
        ),
    );
    wait_state(&rt, "p", "scheduled");
    rt.reset_checkpoint("p", false).unwrap();
    wait_state(&rt, "p", "scheduled");
    assert!(s.records().is_empty(), "a reset ran a scheduled job");
    rt.snapshot("p", false).unwrap();
    wait_for(&rt, "the snapshot", || {
        s.records().len() == 10 && state(&rt, "p").state == "scheduled"
    });
    rt.close(T);
}

/// fit's `TestResumeAStoppedPipeline`: resume starts again a pipeline on_error stopped, from its
/// checkpoint.
#[test]
fn resume_a_stopped_pipeline() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("resume");
    s.set_hook(Some(Arc::new(|_: &Ctx, batch: &[Arc<Record>]| match batch
        .iter()
        .position(|r| key_id(r) == 30)
    {
        Some(i) => Err(WriteError::at(i, "refused").permanent()),
        None => Ok(()),
    })));
    let rt = ctl_runtime();
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "mode": "once",
            "source": {{"module": "generate", "params": {{"records": 50}}}},
            "sinks": [{{"name": "m", "sink": {}, "batch": {{"max_wait": "1ms"}}}}]}}"#,
            mem(&sn)
        ),
    );
    wait_state(&rt, "p", "stopped");
    let st = state(&rt, "p");
    assert!(
        st.errors > 0
            && st.error.as_deref().is_some_and(|e| e.contains("refused"))
            && st.error_at.is_some(),
        "{st:?}"
    );
    s.set_hook(None);
    rt.resume("p").unwrap();
    wait_state(&rt, "p", "finished");
    let got = ids(&s.records());
    assert!(got.len() >= 50 && got[got.len() - 1] == 49, "{got:?}");
    // The counts are the pipeline's across its restarts.
    assert!(state(&rt, "p").errors >= st.errors);
    rt.close(T);
}

/// fit's `TestDryRun`: a dry run reads through the transforms and leaves the checkpoint and the
/// sinks as they were.
#[test]
fn dry_run() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("dry");
    let rt = ctl_runtime();
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "mode": "once", "on_error": "skip",
            "source": {{"module": "generate", "params": {{"records": 20}}}},
            "transforms": [{{"module": "test", "params": {{"drop": 3, "split": 5, "fail": 4}}}}],
            "sinks": [{{"name": "m", "sink": {}, "batch": {{"max_wait": "1ms"}}}}]}}"#,
            mem(&sn)
        ),
    );
    wait_state(&rt, "p", "finished");
    let (before, n) = (checkpoint_file(dir.path(), "p"), s.records().len());

    let d = rt
        .dry_run(
            "p",
            &DryRunOptions {
                from_start: true,
                limit: 6,
                ..DryRunOptions::default()
            },
        )
        .unwrap();
    assert!(
        d.records.len() == 6 && !d.ended && !d.timed_out && d.from.is_none(),
        "{d:?}"
    );
    let outs = [0, 1, 1, 0, 0, 2]; // 0 and 3 dropped, 4 failed, 5 split
    for (i, r) in d.records.iter().enumerate() {
        assert_eq!(r.out.len(), outs[i], "record {i}: {r:?}");
        assert_eq!(i == 4, r.error.is_some(), "record {i}: {r:?}");
        assert!(
            r.input.contains(&format!(r#""id":{{"int":{i}}}"#)),
            "record {i}: {r:?}"
        );
    }
    assert!(
        d.records[4]
            .error
            .as_deref()
            .unwrap()
            .contains("transform 0 (test)"),
        "{:?}",
        d.records[4]
    );
    let mut b = String::new();
    d.append_json(&mut b);
    assert!(
        b.starts_with(r#"{"records":[{"in":{"#) && b.contains(r#""error":"transform 0 (test)"#),
        "{b}"
    );
    // From the checkpoint, at the source's end: nothing, and the end.
    let d = rt.dry_run("p", &DryRunOptions::default()).unwrap();
    assert!(
        d.records.is_empty() && d.ended && d.from.as_deref() == Some(r#"{"n":20}"#),
        "{d:?}"
    );
    assert_eq!(
        before,
        checkpoint_file(dir.path(), "p"),
        "the dry run changed the checkpoint"
    );
    assert_eq!(s.records().len(), n, "the dry run wrote");

    let reg = ctl_registry();
    let q = |src: &str| {
        parse_pipeline(&format!(
            r#"{{"name": "q", "source": {src}, "sinks": [{{"name": "m", "sink": {{"module": "untested"}}}}]}}"#
        ))
        .unwrap()
    };
    // A source that ends.
    let c = q(r#"{"module": "generate", "params": {"records": 3}}"#);
    let d = dry_run_pipeline(
        &c,
        None,
        &reg,
        &DryRunOptions {
            limit: 10,
            ..DryRunOptions::default()
        },
    )
    .unwrap();
    assert!(d.records.len() == 3 && d.ended, "{d:?}");
    // A stream with no new records times out with what it read.
    let c = q(r#"{"module": "generate", "params": {"interval": "1h"}}"#);
    let d = dry_run_pipeline(
        &c,
        None,
        &reg,
        &DryRunOptions {
            limit: 10,
            timeout: Duration::from_millis(20),
            from_start: false,
        },
    )
    .unwrap();
    assert!(d.records.len() == 1 && d.timed_out && !d.ended, "{d:?}");
    // A source that fails says so.
    let c = q(r#"{"module": "generate", "params": {"records": 3}}"#);
    let d = dry_run_pipeline(
        &c,
        Some(r#"{"n": "x"}"#.into()),
        &reg,
        &DryRunOptions::default(),
    )
    .unwrap();
    assert!(d.source_error.is_some(), "{d:?}");
    // A source that does not stop when asked is answered without, at its limit.
    let c = q(r#"{"module": "stubborn"}"#);
    let d = dry_run_pipeline(
        &c,
        None,
        &reg,
        &DryRunOptions {
            limit: 1,
            ..DryRunOptions::default()
        },
    )
    .unwrap();
    assert!(d.records.len() == 1 && !d.ended && !d.timed_out, "{d:?}");
    // Modules that do not load.
    for (src, tr) in [
        (r#"{"module": "nope"}"#, ""),
        (
            r#"{"module": "generate"}"#,
            r#""transforms": [{"module": "nope"}], "#,
        ),
    ] {
        let c = parse_pipeline(&format!(
            r#"{{"name": "q", "source": {src}, {tr}"sinks": [{{"name": "m", "sink": {{"module": "untested"}}}}]}}"#
        ))
        .unwrap();
        assert!(
            matches!(
                dry_run_pipeline(&c, None, &reg, &DryRunOptions::default()),
                Err(CtlError::Invalid(_))
            ),
            "{src} {tr}"
        );
    }
    rt.close(T);
}

/// fit's `TestParsePipeline`: a pipeline posted is checked as a config's is.
#[test]
fn parse_pipelines() {
    for bad in [
        "",
        "[]",
        r#"{"name": "x""#,
        r#"{"name": "x"}, {"name": "y"}"#,
        r#"{"name": "bad name", "source": {"module": "generate"}, "sinks": [{"name": "m", "sink": {"module": "memory"}}]}"#,
    ] {
        assert!(parse_pipeline(bad).is_err(), "{bad}: no error");
    }
    let p = parse_pipeline(
        r#"{"name": "q", "source": {"module": "generate"}, "sinks": [{"name": "m", "sink": {"module": "memory"}}]}"#,
    )
    .unwrap();
    assert_eq!(p.name, "q");
}

/// fit's `TestConnectionTests`: each connector's test, through the running modules or a
/// pipeline's config.
#[test]
fn connection_tests() {
    let dir = TempDir::new();
    let (_s, sn) = mem_store("conntest");
    let rt = ctl_runtime();
    let p = format!(
        r#"{{"name": "p", "on_error": "dead_letter",
        "source": {{"module": "untestable", "params": {{"records": 1}}}},
        "sinks": [{{"name": "m", "sink": {}}}, {{"name": "u", "sink": {{"module": "untested"}}}},
            {{"name": "w", "sink": {{"module": "warned"}}}}],
        "dead_letter": {{"name": "d", "sink": {{"module": "stdout"}}}}}}"#,
        mem(&sn)
    );
    apply_one(&rt, &dir.s(), &p);
    let check = |res: Vec<TestResult>| {
        type Want<'a> = (&'a str, &'a str, bool, bool, Option<&'a str>, &'a [&'a str]);
        let want: [Want<'_>; 5] = [
            (
                "source",
                "untestable",
                true,
                false,
                Some("connection refused"),
                &[],
            ),
            ("sink m", "memory", true, true, None, &[]),
            ("sink u", "untested", false, false, None, &[]),
            (
                "sink w",
                "warned",
                true,
                true,
                None,
                &["a column loses data"],
            ),
            ("dead_letter d", "stdout", true, true, None, &[]),
        ];
        assert_eq!(res.len(), 5, "{res:?}");
        for (g, (part, module, tested, ok, err, warnings)) in res.iter().zip(want) {
            assert!(
                g.part == part
                    && g.module == module
                    && g.tested == tested
                    && g.ok == ok
                    && err.is_none_or(|e| g.error.as_deref() == Some(e))
                    && (tested || g.error.is_some())
                    && g.warnings == warnings,
                "{g:?}"
            );
        }
        assert!(!passed(&res));
        let mut b = String::new();
        res[3].append_json(&mut b);
        assert!(
            b.starts_with(r#"{"part":"sink w","module":"warned","tested":true,"ok":true,"warnings":["a column loses data"],"took_ms":"#),
            "{b}"
        );
    };
    check(rt.test("p", &Ctx::new()).unwrap());
    let mut c = parse_pipeline(&p).unwrap();
    check(test_pipeline(&c, &ctl_registry(), &Ctx::new()).unwrap());
    let ok = parse_pipeline(&format!(
        r#"{{"name": "q", "source": {{"module": "generate"}}, "sinks": [{{"name": "m", "sink": {}}}]}}"#,
        mem(&sn)
    ))
    .unwrap();
    assert!(passed(
        &test_pipeline(&ok, &ctl_registry(), &Ctx::new()).unwrap()
    ));
    c.source = parse_pipeline(
        r#"{"name": "q", "source": {"module": "nope"}, "sinks": [{"name": "m", "sink": {"module": "untested"}}]}"#,
    )
    .unwrap()
    .source;
    assert!(matches!(
        test_pipeline(&c, &ctl_registry(), &Ctx::new()),
        Err(CtlError::Invalid(_))
    ));
    rt.close(T);
}

/// fit's `TestControlsOnABrokenCheckpoint`: a checkpoint that cannot be read fails the controls
/// that read it, and a reset that cannot remove it says so.
#[test]
fn controls_on_a_broken_checkpoint() {
    let dir = TempDir::new();
    let path = dir.path().join("p.json");
    std::fs::write(&path, "not JSON").unwrap();
    let (_s, sn) = mem_store("broken");
    let rt = ctl_runtime();
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "retry": {{"backoff": "1h"}},
            "source": {{"module": "generate", "params": {{"records": 5}}}},
            "sinks": [{{"name": "m", "sink": {}}}]}}"#,
            mem(&sn)
        ),
    );
    wait_state(&rt, "p", "retrying");
    assert!(matches!(rt.checkpoint("p"), Err(CtlError::Failed(_))));
    assert!(matches!(
        rt.set_checkpoint("p", r#"{"n": 1}"#, false),
        Err(CtlError::Failed(_))
    ));
    assert!(rt.set_checkpoint("p", r#"{"n": 1}"#, true).is_err());
    assert!(matches!(
        rt.reset_checkpoint("p", false),
        Err(CtlError::Failed(_))
    ));
    assert!(rt.dry_run("p", &DryRunOptions::default()).is_err());
    // A directory in the file's place: unreadable, and not removed.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir_all(path.join("x")).unwrap();
    assert!(rt.checkpoint("p").is_err());
    assert!(rt.reset_checkpoint("p", true).is_err());
    std::fs::remove_dir_all(&path).unwrap();
    rt.reset_checkpoint("p", true).unwrap();
    wait_state(&rt, "p", "finished");
    rt.close(T);
}
