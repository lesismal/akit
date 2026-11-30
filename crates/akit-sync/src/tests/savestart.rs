//! fit's `sync/savestart_test.go`, ported: a source that saves its start (`Run::save_start`)
//! before its records, as a source of a snapshot then a stream does. Killed once it saved its
//! start, a run starts again from that start; a second start is not saved; killed while the start
//! is written, or before, nothing is saved; a start that cannot be saved fails the run; a job has
//! no start. And the case the start is for (decision row 163): a CDC-like source with an empty
//! snapshot, killed before its first record, gets the change made while it was down. Every wait
//! has a deadline.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::*;
use crate::{Stopped, Value};

/// What a test's sources saw: each run's `from`, whether it had a start to save, and what
/// `save_start` returned.
#[derive(Default, Clone)]
struct StartLog {
    from: Vec<Option<String>>,
    starts: Vec<bool>,
    errs: Vec<Result<(), String>>,
}

/// The tests' logs, by the name a pipeline's `log` param gives, as the tests run at once.
fn start_logs() -> &'static Mutex<BTreeMap<String, StartLog>> {
    static L: OnceLock<Mutex<BTreeMap<String, StartLog>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn start_log(name: &str) -> StartLog {
    start_logs()
        .lock()
        .unwrap()
        .get(name)
        .cloned()
        .unwrap_or_default()
}

fn param_str(p: Option<&Params>, name: &str) -> String {
    match p.and_then(|p| p.get(name)) {
        Some(Params::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn param_bool(p: Option<&Params>, name: &str) -> bool {
    matches!(p.and_then(|p| p.get(name)), Some(Params::Bool(true)))
}

/// fit's `startSource`: saves its start, `{"start": true}`, before its records; `emit_first`
/// emits a record before it, `twice` saves a second start.
struct StartSource {
    log: String,
    records: u64,
    twice: bool,
    emit_first: bool,
}

impl Source for StartSource {
    fn run(&self, _ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        {
            let mut logs = start_logs().lock().unwrap();
            let l = logs.entry(self.log.clone()).or_default();
            l.from.push(run.from.clone());
            l.starts.push(run.start.is_some());
        }
        if self.emit_first {
            // Killed by the crash hook here, the run's save_start says so.
            let _ = run.emit(Record {
                namespace: "t".into(),
                op: Some(crate::Op::Insert),
                key: Value::Map(vec![crate::Field::new("id", Value::Int(-1))]),
                ..Record::default()
            });
        }
        let mut res = run.save_start(r#"{"start":true}"#);
        if res.is_ok() && self.twice {
            res = run.save_start(r#"{"start":2}"#);
        }
        start_logs()
            .lock()
            .unwrap()
            .entry(self.log.clone())
            .or_default()
            .errs
            .push(res.clone());
        res?;
        for i in 0..self.records {
            let mut r = generate_record("t", i, 0, 1);
            r.position = Some(format!(r#"{{"n":{}}}"#, i + 1));
            run.emit(r).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// The CDC stand-in's servers, by name: the change log, each change the id of a row inserted.
fn cdc_logs() -> &'static Mutex<BTreeMap<String, Vec<i64>>> {
    static L: OnceLock<Mutex<BTreeMap<String, Vec<i64>>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// A stand-in for a CDC source (a change stream, a binlog, a replication slot): with no
/// checkpoint it reads a snapshot of its table, empty here, then streams its server's log from
/// where the log was when the snapshot began; with one, a new snapshot and the stream from the
/// checkpoint's position. Its position is `{"lsn": N}`, the changes read. It ends once it has
/// read the whole log.
struct CdcSource {
    server: String,
}

impl Source for CdcSource {
    fn run(&self, _ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let server_log = || {
            cdc_logs()
                .lock()
                .unwrap()
                .get(&self.server)
                .cloned()
                .unwrap_or_default()
        };
        let from = match run.from.as_deref() {
            Some(p) => p
                .strip_prefix(r#"{"lsn":"#)
                .and_then(|p| p.strip_suffix('}'))
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or_else(|| format!("a bad position {p}"))?,
            None => {
                // The stream's start, taken before the snapshot, which is empty: saved before
                // the first record.
                let start = server_log().len();
                run.save_start(&format!(r#"{{"lsn":{start}}}"#))?;
                start
            }
        };
        for (i, id) in server_log().iter().enumerate().skip(from) {
            let mut r = generate_record("t", u64::try_from(*id).unwrap(), 0, 1);
            r.position = Some(format!(r#"{{"lsn":{}}}"#, i + 1));
            run.emit(r).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

fn start_registry() -> Registry {
    registry()
        .source("starter", |p| {
            Ok(Arc::new(StartSource {
                log: param_str(p, "log"),
                records: u64::try_from(param_i64(p, "records")).unwrap_or(0),
                twice: param_bool(p, "twice"),
                emit_first: param_bool(p, "emit_first"),
            }) as Arc<dyn Source>)
        })
        .source("cdc", |p| {
            Ok(Arc::new(CdcSource {
                server: param_str(p, "server"),
            }) as Arc<dyn Source>)
        })
}

fn start_options(crash: Option<crate::runtime::CrashHook>) -> Options {
    Options {
        registry: start_registry(),
        log: Some(Arc::new(|_, _| {})),
        crash,
        ..Options::default()
    }
}

/// fit's `startPipeline`: the starter source, its `params`, and `extra` members.
fn start_pipeline(sn: &str, params: &str, extra: &str) -> String {
    format!(
        r#"{{"name": "p", "checkpoint_interval": "1ms", "retry": {{"backoff": "1ms"}}{extra},
		"source": {{"module": "starter", "params": {params}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]}}"#
    )
}

fn start_config(dir: &str, pipeline: &str) -> akit_config::sync::Sync {
    let src = format!(r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{pipeline}]}}}}"#);
    let c = akit_config::from_json(&src, None).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let s = c.sync.unwrap();
    check(Some(&s), &start_registry()).unwrap();
    s
}

/// The checkpoint's position; `None` when it has none, or there is no file (fit's `noPosition`
/// is `None` here: akit writes no lineage's checkpoint before the start).
fn read_position(dir: &Path) -> Option<String> {
    let path = dir.join("p.json");
    if !path.exists() {
        return None;
    }
    read_checkpoint(&path).unwrap().position
}

fn stopped() -> Result<(), String> {
    Err(Stopped.to_string())
}

/// fit's `TestSaveStartKilledBeforeFirstCheckpoint`: a run killed once it saved its start,
/// before any record, starts again from that start, which the source is given as `from`.
#[test]
fn save_start_killed_before_first_checkpoint() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("savestart-killed");
    let log = sn.clone();
    let saved = Arc::new(AtomicUsize::new(0));
    let saved2 = Arc::clone(&saved);
    let rt = Runtime::new(start_options(Some(Arc::new(move |_: &str, p: Point| {
        p == Point::CheckpointSaved && saved2.fetch_add(1, Ordering::AcqRel) == 0
    }))));
    let params = format!(r#"{{"records": 20, "log": {log:?}}}"#);
    let cfg = start_config(&dir.s(), &start_pipeline(&sn, &params, ""));
    rt.apply(Some(&cfg)).unwrap();
    wait_state(&rt, "p", "killed");
    rt.close(T);
    assert_eq!(
        read_position(dir.path()).as_deref(),
        Some(r#"{"start":true}"#)
    );
    // The checkpoint file's bytes, as fit writes them.
    let data = std::fs::read_to_string(dir.path().join("p.json")).unwrap();
    assert!(
        data.starts_with(
            "{\n  \"version\": 1,\n  \"pipeline\": \"p\",\n  \"position\": {\n    \"start\": true\n  },\n  \"saved\": \""
        ),
        "{data}"
    );
    assert!(s.is_empty(), "{} records written before the kill", s.len());

    let rt = Runtime::new(start_options(None));
    rt.apply(Some(&cfg)).unwrap();
    wait_state(&rt, "p", "finished");
    rt.close(T);
    let l = start_log(&log);
    assert_eq!(
        l.from,
        vec![None, Some(r#"{"start":true}"#.to_owned())],
        "the runs' from"
    );
    assert_eq!(l.starts, vec![true, true], "the runs' start");
    assert_eq!(read_position(dir.path()).as_deref(), Some(r#"{"n":20}"#));
    check_exactly_once(&s.records(), 20);
}

/// fit's `TestSaveStartOnce`: a second `save_start` in a run is not saved, the run has its
/// start.
#[test]
fn save_start_once() {
    let dir = TempDir::new();
    let (_s, sn) = mem_store("savestart-once");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (seen2, path) = (Arc::clone(&seen), dir.path().join("p.json"));
    let rt = Runtime::new(start_options(Some(Arc::new(move |_: &str, p: Point| {
        if p == Point::CheckpointSaved {
            let b = std::fs::read_to_string(&path).unwrap_or_default();
            seen2.lock().unwrap().push(b);
        }
        false
    }))));
    let params = format!(r#"{{"records": 0, "twice": true, "log": {sn:?}}}"#);
    rt.apply(Some(&start_config(
        &dir.s(),
        &start_pipeline(&sn, &params, ""),
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    assert_eq!(
        read_position(dir.path()).as_deref(),
        Some(r#"{"start":true}"#)
    );
    assert_eq!(
        state(&rt, "p").checkpoint.as_deref(),
        Some(r#"{"start":true}"#),
        "the status's checkpoint"
    );
    rt.close(T);
    let seen = seen.lock().unwrap();
    assert!(!seen.is_empty());
    for s in seen.iter() {
        assert!(
            !s.contains(r#""start": 2"#) && !s.contains(r#""start":2"#),
            "the second start was saved: {s}"
        );
    }
    assert_eq!(start_log(&sn).errs, vec![Ok(())]);
}

/// fit's `TestSaveStartKilledWriting`: killed while its start is written, the run saves
/// nothing: `save_start` returns `Stopped`'s error and the checkpoint has no position. (fit's
/// first write is its new lineage's, akit has none: the start's is the first.)
#[test]
fn save_start_killed_writing() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("savestart-writing");
    let written = Arc::new(AtomicUsize::new(0));
    let w2 = Arc::clone(&written);
    let rt = Runtime::new(start_options(Some(Arc::new(move |_: &str, p: Point| {
        p == Point::CheckpointWritten && w2.fetch_add(1, Ordering::AcqRel) == 0
    }))));
    let params = format!(r#"{{"records": 5, "log": {sn:?}}}"#);
    rt.apply(Some(&start_config(
        &dir.s(),
        &start_pipeline(&sn, &params, ""),
    )))
    .unwrap();
    wait_state(&rt, "p", "killed");
    rt.close(T);
    assert_eq!(read_position(dir.path()), None);
    assert_eq!(start_log(&sn).errs, vec![stopped()]);
    assert!(s.is_empty());
}

/// fit's `TestSaveStartAfterKill`: a run already killed saves no start.
#[test]
fn save_start_after_kill() {
    let dir = TempDir::new();
    let (_s, sn) = mem_store("savestart-after");
    let rt = Runtime::new(start_options(Some(Arc::new(|_: &str, p: Point| {
        p == Point::Emitted
    }))));
    let params = format!(r#"{{"records": 5, "emit_first": true, "log": {sn:?}}}"#);
    rt.apply(Some(&start_config(
        &dir.s(),
        &start_pipeline(&sn, &params, ""),
    )))
    .unwrap();
    wait_state(&rt, "p", "killed");
    rt.close(T);
    assert_eq!(read_position(dir.path()), None);
    assert_eq!(start_log(&sn).errs, vec![stopped()]);
}

/// fit's `TestSaveStartFails`: a start that cannot be saved fails the run, which is tried
/// again.
#[cfg(unix)]
#[test]
fn save_start_fails() {
    use std::os::unix::fs::PermissionsExt;
    let root = TempDir::new();
    let dir = root.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    // A checkpoint of a lineage and no position, as fit's start leaves.
    std::fs::write(
        dir.join("p.json"),
        r#"{"version": 1, "pipeline": "p", "lineage": "l"}"#,
    )
    .unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    struct Restore(PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
        }
    }
    let _restore = Restore(dir.clone());
    if std::fs::File::create(dir.join("probe")).is_ok() {
        // The directory is writable all the same (root).
        return;
    }
    let (s, sn) = mem_store("savestart-fails");
    let rt = Runtime::new(start_options(None));
    let params = format!(r#"{{"records": 5, "log": {sn:?}}}"#);
    rt.apply(Some(&start_config(
        &dir.to_string_lossy(),
        &start_pipeline(&sn, &params, ""),
    )))
    .unwrap();
    assert!(
        rt.wait(T, |all| all.iter().any(|st| st.state == "retrying"
            && st
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("saving the source's start"))),
        "{:?}",
        rt.status()
    );
    rt.close(T);
    assert!(s.is_empty());
}

/// fit's `TestSaveStartNotInJobs`: a job (mode `once`) has no start, and `save_start` does
/// nothing with a checkpoint, an empty position or no start.
#[test]
fn save_start_not_in_jobs() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("savestart-jobs");
    let rt = Runtime::new(start_options(None));
    let params = format!(r#"{{"records": 3, "log": {sn:?}}}"#);
    rt.apply(Some(&start_config(
        &dir.s(),
        &start_pipeline(&sn, &params, r#", "mode": "once""#),
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    rt.close(T);
    assert_eq!(start_log(&sn).starts, vec![false], "start given");
    assert_eq!(s.len(), 3);

    let emit = |_: Record| Ok(());
    assert_eq!(Run::new(None, false, "p", &emit).save_start("{}"), Ok(()));
    let called = Mutex::new(Vec::new());
    let start = |p: &str| {
        called.lock().unwrap().push(p.to_owned());
        Ok(())
    };
    let r = Run::new(Some("{}".into()), false, "p", &emit).with_start(&start);
    assert_eq!(r.save_start("{}"), Ok(()));
    assert!(
        called.lock().unwrap().is_empty(),
        "save_start with a checkpoint called the start"
    );
    let r = Run::new(None, false, "p", &emit).with_start(&start);
    assert_eq!(r.save_start(""), Ok(()));
    assert!(
        called.lock().unwrap().is_empty(),
        "save_start of nothing called the start"
    );
    assert_eq!(r.save_start(r#"{"start":true}"#), Ok(()));
    assert_eq!(
        *called.lock().unwrap(),
        vec![r#"{"start":true}"#.to_owned()]
    );
}

/// Decision row 163's case: a CDC source with an empty snapshot saves its stream's start and is
/// killed before its first record; a change made while it is down (its server's log gains a
/// record after the kill) arrives once it runs again, from the start it saved. Without the start
/// it would take a new snapshot, still empty, and stream from the log's end, missing it.
#[test]
fn save_start_cdc_change_in_the_gap() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("savestart-cdc");
    cdc_logs().lock().unwrap().insert(sn.clone(), Vec::new());
    let pipeline = format!(
        r#"{{"name": "p", "checkpoint_interval": "1ms", "retry": {{"backoff": "1ms"}},
		"source": {{"module": "cdc", "params": {{"server": {sn:?}}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]}}"#
    );
    let cfg = start_config(&dir.s(), &pipeline);
    let rt = Runtime::new(start_options(Some(Arc::new(|_: &str, p: Point| {
        p == Point::CheckpointSaved
    }))));
    rt.apply(Some(&cfg)).unwrap();
    wait_state(&rt, "p", "killed");
    rt.close(T);
    assert_eq!(read_position(dir.path()).as_deref(), Some(r#"{"lsn":0}"#));
    assert!(s.is_empty());

    // The change made while the pipeline is down.
    cdc_logs().lock().unwrap().get_mut(&sn).unwrap().push(7);

    let rt = Runtime::new(start_options(None));
    rt.apply(Some(&cfg)).unwrap();
    wait_state(&rt, "p", "finished");
    rt.close(T);
    assert_eq!(ids(&s.records()), vec![7], "the change made in the gap");
    assert_eq!(read_position(dir.path()).as_deref(), Some(r#"{"lsn":1}"#));
    cdc_logs().lock().unwrap().remove(&sn);
}
