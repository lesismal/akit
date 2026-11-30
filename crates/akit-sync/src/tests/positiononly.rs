//! fit's `sync/positiononly_test.go` and its `ReportLag` tests, ported: a source whose tables are
//! quiet behind a busy log moves the checkpoint with position-only records
//! (`Run::emit_position`), which no transform or sink sees and which count as no record read or
//! written; among a batch's records each is acknowledged in its place; without the pipeline's
//! hook `emit_position` does nothing. A source's lag (`Run::report_lag`) shows in the pipeline's
//! status. (fit's `TestPositionOnlyKeeper` and the checkpoint's `wrote` go with the checkpoint
//! a sink keeps, which akit has not yet.) Every wait has a deadline.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::*;
use crate::{Field, LAG_BYTES, LAG_OFFSETS, Op, SourceLag, Value};

fn quiet_pos(n: u64) -> String {
    format!(r#"{{"n":{n}}}"#)
}

fn param_bool(p: Option<&Params>, name: &str) -> bool {
    matches!(p.and_then(|p| p.get(name)), Some(Params::Bool(true)))
}

fn param_str(p: Option<&Params>, name: &str) -> String {
    match p.and_then(|p| p.get(name)) {
        Some(Params::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// A flag the quiet source sets once it emitted everything, and the dispatcher's hook waits on.
#[derive(Default)]
struct Flag {
    set: Mutex<bool>,
    cv: Condvar,
}

impl Flag {
    fn set(&self) {
        *self.set.lock().unwrap() = true;
        self.cv.notify_all();
    }

    fn wait(&self) {
        let until = Instant::now() + T;
        let mut set = self.set.lock().unwrap();
        while !*set {
            let left = until.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "the source did not emit everything");
            set = self.cv.wait_timeout(set, left).unwrap().0;
        }
    }
}

/// The flags by the `gate` param's name, as the tests run at once.
fn flags() -> &'static Mutex<BTreeMap<String, Arc<Flag>>> {
    static F: OnceLock<Mutex<BTreeMap<String, Arc<Flag>>>> = OnceLock::new();
    F.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn flag(name: &str) -> Arc<Flag> {
    Arc::clone(flags().lock().unwrap().entry(name.to_owned()).or_default())
}

/// The positions each quiet source was told of, by its `log` param.
fn told() -> &'static Mutex<BTreeMap<String, Vec<String>>> {
    static L: OnceLock<Mutex<BTreeMap<String, Vec<String>>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// fit's `quietSource`: emits `records` records, then waits for the pipeline to take
/// `positions` position-only records past them, as a source does reading a log of other
/// tables' changes, then emits `after` records more. `direct` emits the position-only records
/// itself, ungated, between its records; `hold` waits for the pipeline to stop at its end;
/// `gate` names the flag it sets once it emitted everything.
struct QuietSource {
    records: u64,
    positions: u64,
    after: u64,
    direct: bool,
    hold: bool,
    gate: String,
    log: String,
    lag: bool,
}

impl Source for QuietSource {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut n = pos_n(run.from.as_deref());
        if self.lag {
            run.report_lag(-5, LAG_BYTES);
            run.report_lag(42, LAG_OFFSETS);
        }
        let data = |n: &mut u64, k: u64| -> Result<(), String> {
            for _ in 0..k {
                *n += 1;
                run.emit(Record {
                    namespace: "t".into(),
                    op: Some(Op::Insert),
                    key: Value::Map(vec![Field::new("id", Value::Int(*n as i64 - 1))]),
                    position: Some(quiet_pos(*n)),
                    ..Record::default()
                })
                .map_err(|e| e.to_string())?;
            }
            Ok(())
        };
        data(&mut n, self.records)?;
        if self.direct {
            // One of no position moves nothing.
            run.emit(Record {
                pos_only: true,
                ..Record::default()
            })
            .map_err(|e| e.to_string())?;
        }
        let mut taken = 0;
        while taken < self.positions {
            if self.direct {
                n += 1;
                taken += 1;
                run.emit(Record {
                    position: Some(quiet_pos(n)),
                    pos_only: true,
                    ..Record::default()
                })
                .map_err(|e| e.to_string())?;
                data(&mut n, 1)?;
                continue;
            }
            run.emit_position(|| {
                n += 1;
                taken += 1;
                quiet_pos(n)
            })
            .map_err(|e| e.to_string())?;
            // A log of other tables' changes, read on.
            if !ctx.sleep(Duration::from_millis(1)) {
                return Err(crate::Stopped.to_string());
            }
        }
        data(&mut n, self.after)?;
        if !self.gate.is_empty() {
            flag(&self.gate).set();
        }
        if self.hold {
            while !ctx.wait(T) {}
            return Err(crate::Stopped.to_string());
        }
        Ok(())
    }

    fn acknowledged(&self, position: &str) {
        told()
            .lock()
            .unwrap()
            .entry(self.log.clone())
            .or_default()
            .push(position.to_owned());
    }
}

fn quiet_registry() -> Registry {
    registry().source("quiet", |p| {
        Ok(Arc::new(QuietSource {
            records: u64::try_from(param_i64(p, "records")).unwrap_or(0),
            positions: u64::try_from(param_i64(p, "positions")).unwrap_or(0),
            after: u64::try_from(param_i64(p, "after")).unwrap_or(0),
            direct: param_bool(p, "direct"),
            hold: param_bool(p, "hold"),
            gate: param_str(p, "gate"),
            log: param_str(p, "log"),
            lag: param_bool(p, "lag"),
        }) as Arc<dyn Source>)
    })
}

fn quiet_options(crash: Option<crate::runtime::CrashHook>) -> Options {
    Options {
        registry: quiet_registry(),
        log: Some(Arc::new(|_, _| {})),
        crash,
        ..Options::default()
    }
}

/// fit's `quietPipeline`.
fn quiet_pipeline(sn: &str, params: &str, extra: &str) -> String {
    format!(
        r#"{{"name": "p", "checkpoint_interval": "2ms"{extra},
		"source": {{"module": "quiet", "params": {params}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}}]}}"#
    )
}

fn quiet_config(dir: &str, pipeline: &str) -> akit_config::sync::Sync {
    let src = format!(r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{pipeline}]}}}}"#);
    let c = akit_config::from_json(&src, None).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let s = c.sync.unwrap();
    check(Some(&s), &quiet_registry()).unwrap();
    s
}

fn checkpoint_is(rt: &Runtime, want: &str) -> bool {
    rt.wait(T, |all| {
        all.iter()
            .any(|s| s.name == "p" && s.checkpoint.as_deref() == Some(want))
    })
}

/// fit's `TestPositionOnlyQuietTable`: a source whose tables are quiet behind a busy log moves
/// the checkpoint with position-only records, which no sink sees and which count as no record
/// read or written; the source is told of their positions as of a record's.
#[test]
fn position_only_quiet_table() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("posonly-quiet");
    let rt = Runtime::new(quiet_options(None));
    let params = format!(r#"{{"records": 3, "positions": 2, "hold": true, "log": {sn:?}}}"#);
    rt.apply(Some(&quiet_config(
        &dir.s(),
        &quiet_pipeline(&sn, &params, ""),
    )))
    .unwrap();
    assert!(checkpoint_is(&rt, r#"{"n":5}"#), "{:?}", state(&rt, "p"));
    let st = state(&rt, "p");
    assert_eq!(
        (st.queue.read, st.queue.acknowledged, st.queue.failed),
        (3, 3, 0),
        "{st:?}"
    );
    check_exactly_once(&s.records(), 3);
    assert_eq!(saved_n(dir.path(), "p"), 5);
    let told = told().lock().unwrap().get(&sn).cloned().unwrap_or_default();
    assert!(told.iter().any(|p| p == r#"{"n":5}"#), "{told:?}");

    // Restarted, it reads on from the position-only record's position, and a record moves the
    // checkpoint past it.
    let params = format!(r#"{{"after": 2, "log": {sn:?}}}"#);
    rt.apply(Some(&quiet_config(
        &dir.s(),
        &quiet_pipeline(&sn, &params, ""),
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    rt.close(T);
    assert_eq!(ids(&s.records()), vec![0, 1, 2, 5, 6]);
    assert_eq!(saved_n(dir.path(), "p"), 7);
}

/// fit's `TestPositionOnlyInBatch`: position-only records among a batch's records skip the
/// transforms and the sinks, and each is acknowledged in its place: a record split in two keeps
/// its numbering, and the checkpoint ends at the last record's position.
#[test]
fn position_only_in_batch() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("posonly-batch");
    let gate = flag(&sn);
    let once = std::sync::Once::new();
    let rt = Runtime::new(quiet_options(Some(Arc::new(move |_: &str, p: Point| {
        // The dispatcher, past its first batch, waits for the source to emit everything, so
        // that its records and position-only ones come in one batch.
        if p == Point::Dispatched {
            once.call_once(|| gate.wait());
        }
        false
    }))));
    let params =
        format!(r#"{{"records": 1, "positions": 3, "after": 1, "direct": true, "gate": {sn:?}}}"#);
    let extra = r#", "transforms": [{"module": "test", "params": {"split": 2}}]"#;
    rt.apply(Some(&quiet_config(
        &dir.s(),
        &quiet_pipeline(&sn, &params, extra),
    )))
    .unwrap();
    wait_state(&rt, "p", "finished");
    let recs = s.records();
    // ids 0, 2, 4, 6, 7 at positions 1, 3, 5, 7, 8, the others position-only; the even ones
    // split.
    assert_eq!(ids(&recs), vec![0, 0, 2, 2, 4, 4, 6, 6, 7]);
    for r in &recs {
        assert!(!r.pos_only && r.op == Some(Op::Insert), "a sink had {r:?}");
    }
    // A split record's copies keep IDs of their own: no position-only record took a place.
    let all = crate::record_ids(&recs);
    let unique: std::collections::HashSet<_> = all.iter().collect();
    assert_eq!(unique.len(), recs.len());
    let st = state(&rt, "p");
    assert_eq!(st.checkpoint.as_deref(), Some(r#"{"n":8}"#), "{st:?}");
    assert_eq!((st.queue.read, st.queue.acknowledged), (5, 5), "{st:?}");
    rt.close(T);
    assert_eq!(saved_n(dir.path(), "p"), 8);
}

/// fit's `TestEmitPositionGate`: `emit_position` does nothing without the pipeline's hook; with
/// one, it hands the position on.
#[test]
fn emit_position_gate() {
    let emit = |_: Record| Ok(());
    let r = Run::new(None, false, "p", &emit);
    let mut called = false;
    assert_eq!(
        r.emit_position(|| {
            called = true;
            quiet_pos(1)
        }),
        Ok(())
    );
    assert!(!called);

    let got = Mutex::new(Vec::new());
    let positions = |pos: &mut dyn FnMut() -> String| {
        got.lock().unwrap().push(pos());
        Ok(())
    };
    let r = Run::new(None, false, "p", &emit).with_positions(&positions);
    assert_eq!(r.emit_position(|| quiet_pos(2)), Ok(()));
    assert_eq!(*got.lock().unwrap(), vec![quiet_pos(2)]);
}

/// fit's `ReportLag`: below 0 counts as 0, the time is now; without the pipeline's hook it does
/// nothing.
#[test]
fn report_lag() {
    let emit = |_: Record| Ok(());
    Run::new(None, false, "p", &emit).report_lag(5, LAG_BYTES);
    let got = Mutex::new(Vec::new());
    let lag = |l: SourceLag| got.lock().unwrap().push(l);
    let r = Run::new(None, false, "p", &emit).with_lag(&lag);
    r.report_lag(-3, LAG_BYTES);
    r.report_lag(9, LAG_OFFSETS);
    let got = got.lock().unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!((got[0].behind, got[0].unit.as_str()), (0, LAG_BYTES));
    assert_eq!((got[1].behind, got[1].unit.as_str()), (9, LAG_OFFSETS));
    assert!(got[1].at.secs > 0);
}

/// A source's lag shows in its pipeline's status, the last it reported, and is kept once the
/// run ends; a source that reports none has none (fit's `SourceLag` in the status).
#[test]
fn source_lag_in_status() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("lag");
    let (_t, tn) = mem_store("lag-none");
    let rt = Runtime::new(quiet_options(None));
    let params = r#"{"records": 3, "lag": true}"#;
    let mut p = quiet_pipeline(&sn, params, "");
    p.push(',');
    p.push_str(&quiet_pipeline(&tn, r#"{"records": 1}"#, "").replacen(r#""p""#, r#""q""#, 1));
    rt.apply(Some(&quiet_config(&dir.s(), &p))).unwrap();
    wait_state(&rt, "p", "finished");
    wait_state(&rt, "q", "finished");
    let l = state(&rt, "p").source_lag.expect("no lag");
    assert_eq!((l.behind, l.unit.as_str()), (42, LAG_OFFSETS));
    assert!(l.at.secs > 0);
    assert_eq!(state(&rt, "q").source_lag, None);
    assert_eq!(s.len(), 3);
    rt.close(T);
}
