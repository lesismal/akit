//! fit's `sync/metrics_test.go` and `sync/deadletters_test.go`'s runtime tests, ported (I196):
//! each metric of a pipeline and its sinks as `/metrics` writes them, the error lines limited; a
//! dead letter not written counted; a record a sink failed kept, listed, replayed once its cause
//! is fixed to that sink alone, and dropped; one a transform failed replayed through the
//! transforms to every sink; what the controls refuse. Every wait has a deadline.

use super::*;
use crate::{DeadLetterError, Record as Rec};

/// `generate`'s records, then a wait until the run is stopped: a stream caught up (fit's
/// `holdSource`); `lag` told as the source's lag in offsets.
struct Hold {
    records: u64,
    lag: i64,
}

impl Source for Hold {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        if self.lag > 0 {
            run.report_lag(self.lag, crate::LAG_OFFSETS);
        }
        let start = run.from.as_deref().map_or(0, |p| pos_n(Some(p)));
        for n in start..self.records {
            run.emit(generate_record("", n, 0, 1))
                .map_err(|e| e.to_string())?;
        }
        while !ctx.wait(T) {}
        Ok(())
    }
}

fn dl_registry() -> Registry {
    registry().source("hold", |p| {
        Ok(Arc::new(Hold {
            records: u64::try_from(param_i64(p, "records")).unwrap(),
            lag: param_i64(p, "lag"),
        }) as Arc<dyn Source>)
    })
}

fn dl_runtime(log: Option<crate::LogFn>) -> Runtime {
    Runtime::new(Options {
        registry: dl_registry(),
        log: Some(log.unwrap_or_else(|| Arc::new(|_, _| {}))),
        ..Options::default()
    })
}

fn apply_one(rt: &Runtime, dir: &str, pipeline: &str) {
    let src = format!(r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{pipeline}]}}}}"#);
    let c = akit_config::from_json(&src, None).unwrap_or_else(|e| panic!("{e}\n{src}"));
    rt.apply(c.sync.as_ref()).unwrap();
}

/// Waits until `cond`, `T` at most.
fn wait_for(rt: &Runtime, what: &str, mut cond: impl FnMut() -> bool) {
    let until = Instant::now() + T;
    while !cond() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        let _ = rt.wait(Duration::from_millis(5), |_| false);
    }
}

fn count_id(recs: &[Arc<Rec>], id: i64) -> usize {
    recs.iter().filter(|r| key_id(r) == id).count()
}

/// A memory hook failing the record of `id` for good while `on` is true (fit's `failID`).
fn fail_id(id: i64, on: Arc<AtomicI32>) -> crate::testconn::MemHook {
    Arc::new(move |_: &Ctx, batch: &[Arc<Rec>]| {
        if on.load(Ordering::Acquire) == 0 {
            return Ok(());
        }
        match batch.iter().position(|r| key_id(r) == id) {
            Some(i) => Err(WriteError::at(i, "a bad row").permanent()),
            None => Ok(()),
        }
    })
}

fn metrics_text(rt: &Runtime) -> String {
    let mut w = akit_observe::metrics::TextWriter::new(Vec::new());
    rt.write_metrics(&mut w);
    String::from_utf8(w.out).unwrap()
}

/// fit's `TestMetrics`: each metric of a pipeline and its sinks, as `/metrics` writes them; the
/// error lines limited.
#[test]
fn metrics() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("metrics");
    let (_o, on) = mem_store("metrics-o");
    let calls = Arc::new(AtomicI32::new(0));
    let c2 = Arc::clone(&calls);
    s.set_hook(Some(Arc::new(move |_: &Ctx, batch: &[Arc<Rec>]| {
        if c2.fetch_add(1, Ordering::AcqRel) == 0 {
            return Err(WriteError::whole("once")); // tried again
        }
        match batch.iter().position(|r| key_id(r) == 3) {
            Some(i) => Err(WriteError::at(i, "a bad row").permanent()),
            None => Ok(()),
        }
    })));
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let l2 = Arc::clone(&lines);
    let rt = dl_runtime(Some(Arc::new(move |_, line: &str| {
        l2.lock().unwrap().push(line.to_owned());
    })));
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "on_error": "dead_letter", "retry": {{"max_attempts": 3, "backoff": "1ms"}},
		"source": {{"module": "hold", "params": {{"records": 10, "lag": 42}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_records": 100, "max_wait": "50ms"}}}},
		          {{"name": "o", "sink": {{"module": "memory", "params": {{"store": {on:?}}}}}, "batch": {{"max_wait": "1ms"}}}}],
		"dead_letter": {{"name": "dl", "sink": {{"module": "dead_letters"}}}}}}"#
        ),
    );
    wait_for(&rt, "the records", || state(&rt, "p").acknowledged == 10);
    let st = state(&rt, "p");
    let m = &st.sinks[0];
    // Once failed, then 3 written before the bad row, then 6 after it: in three writes, or more
    // if the records came in several batches.
    assert!(
        m.name == "m"
            && m.records == 9
            && m.batches >= 3
            && m.errors == 2
            && m.retries == 1
            && m.failed == 1
            && m.bytes > 0,
        "{m:?}"
    );
    assert_eq!(st.sinks[1].records, 10);
    let lag = st.source_lag.clone().unwrap();
    assert!(st.read_bytes > 0 && lag.behind == 42 && lag.unit == crate::LAG_OFFSETS);
    let dl = st.dead_letters.clone().unwrap();
    assert_eq!((dl.written, dl.not_written, dl.replayed), (1, 0, 0));
    assert_eq!(dl.store.as_ref().map(|s| s.kept), Some(1));
    // The status's JSON, as fit's.
    let mut j = String::new();
    st.append_json(&mut j);
    assert!(
        j.contains(&format!(
            r#","sinks":[{{"name":"m","records":9,"bytes":{},"batches":{},"errors":2,"retries":1,"failed":1}},{{"name":"o","records":10,"#,
            m.bytes, m.batches
        )) && j.contains(r#","dead_letters":{"written":1,"not_written":0,"replayed":0,"store":{"path":"#),
        "{j}"
    );

    let out = metrics_text(&rt);
    for want in [
        r#"akit_sync_pipeline_state{pipeline="p",state="running"} 1"#.to_owned(),
        r#"akit_sync_pipeline_state{pipeline="p",state="stopped"} 0"#.to_owned(),
        r#"akit_sync_records_read_total{pipeline="p"} 10"#.to_owned(),
        format!(
            r#"akit_sync_read_bytes_total{{pipeline="p"}} {}"#,
            st.read_bytes
        ),
        r#"akit_sync_records_acknowledged_total{pipeline="p"} 10"#.to_owned(),
        r#"akit_sync_records_failed_total{pipeline="p"} 1"#.to_owned(),
        r#"akit_sync_errors_total{pipeline="p"} 2"#.to_owned(),
        r#"akit_sync_queue_records{pipeline="p"} 0"#.to_owned(),
        r#"akit_sync_queue_bytes{pipeline="p"} 0"#.to_owned(),
        r#"akit_sync_queue_max_records{pipeline="p"} 10000"#.to_owned(),
        r#"akit_sync_queue_max_bytes{pipeline="p"} "#.to_owned(),
        r#"akit_sync_source_lag{pipeline="p",unit="offsets"} 42"#.to_owned(),
        r#"akit_sync_sink_records_total{pipeline="p",sink="m"} 9"#.to_owned(),
        r#"akit_sync_sink_records_total{pipeline="p",sink="o"} 10"#.to_owned(),
        format!(
            r#"akit_sync_sink_bytes_total{{pipeline="p",sink="m"}} {}"#,
            m.bytes
        ),
        format!(
            r#"akit_sync_sink_batches_total{{pipeline="p",sink="m"}} {}"#,
            m.batches
        ),
        r#"akit_sync_sink_errors_total{pipeline="p",sink="m"} 2"#.to_owned(),
        r#"akit_sync_sink_retries_total{pipeline="p",sink="m"} 1"#.to_owned(),
        r#"akit_sync_sink_failed_total{pipeline="p",sink="m"} 1"#.to_owned(),
        r#"akit_sync_dead_letters_total{pipeline="p",result="written"} 1"#.to_owned(),
        r#"akit_sync_dead_letters_total{pipeline="p",result="failed"} 0"#.to_owned(),
        r#"akit_sync_dead_letters_replayed_total{pipeline="p"} 0"#.to_owned(),
        r#"akit_sync_dead_letters_kept{pipeline="p"} 1"#.to_owned(),
        r#"akit_sync_dead_letters_kept_bytes{pipeline="p"} "#.to_owned(),
        r#"akit_sync_dead_letters_dropped_total{pipeline="p"} 0"#.to_owned(),
        "# TYPE akit_sync_sink_records_total counter".to_owned(),
        "# TYPE akit_sync_queue_records gauge".to_owned(),
    ] {
        assert!(out.contains(&want), "no {want} in\n{out}");
    }
    // The error lines are limited: one in the interval, of the three (two attempts of the
    // sink's, the dead letter written).
    let warned = lines
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.contains("attempt") || l.contains("dead letter"))
        .count();
    assert_eq!(warned, 1, "{:?}", lines.lock().unwrap());
    rt.close(T);

    // No pipeline, no metrics.
    assert!(metrics_text(&dl_runtime(None)).is_empty());
}

/// fit's `TestDeadLetterNotWrittenCounted`: a dead letter the dead_letter sink could not take
/// is counted.
#[test]
fn dead_letter_not_written_counted() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("dl-not");
    s.set_hook(Some(Arc::new(|_: &Ctx, _: &[Arc<Rec>]| {
        Err(WriteError::whole("bad").permanent())
    })));
    let rt = dl_runtime(None);
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "on_error": "dead_letter", "retry": {{"max_attempts": 1}},
		"source": {{"module": "hold", "params": {{"records": 1}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}}}],
		"dead_letter": {{"name": "dl", "sink": {{"module": "dead_letters", "params": {{"max_bytes": 10}}}}}}}}"#
        ),
    );
    wait_state(&rt, "p", "stopped");
    let d = state(&rt, "p").dead_letters.unwrap();
    assert_eq!((d.not_written, d.written), (1, 0));
    assert!(
        metrics_text(&rt)
            .contains(r#"akit_sync_dead_letters_total{pipeline="p",result="failed"} 1"#)
    );
    rt.close(T);
}

/// fit's `TestDeadLetterReplay`: a record a sink fails is kept as a dead letter, listed, and
/// once the cause is fixed, replayed to that sink once, and dropped; the other sink does not
/// get it again.
#[test]
fn dead_letter_replay() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("replay");
    let (o, on) = mem_store("replay-o");
    let failing = Arc::new(AtomicI32::new(1));
    s.set_hook(Some(fail_id(7, Arc::clone(&failing))));
    let rt = dl_runtime(None);
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "on_error": "dead_letter", "retry": {{"max_attempts": 2, "backoff": "1ms"}},
		"source": {{"module": "hold", "params": {{"records": 20}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}},
		          {{"name": "o", "sink": {{"module": "memory", "params": {{"store": {on:?}}}}}, "batch": {{"max_wait": "1ms"}}}}],
		"dead_letter": {{"name": "dl", "sink": {{"module": "dead_letters"}}}}}}"#
        ),
    );
    wait_for(&rt, "the records", || state(&rt, "p").acknowledged == 20);
    let page = rt.dead_letters("p", 0, 0).unwrap();
    assert_eq!(page.letters.len(), 1);
    let l = page.letters[0].clone();
    assert_eq!(key_id(&Rec::from_json(&l.record).unwrap()), 7);
    assert_eq!((l.at.as_str(), l.attempts), ("sink m", 1));
    assert_eq!(
        (count_id(&s.records(), 7), count_id(&o.records(), 7)),
        (0, 1)
    );

    // Still failing: kept.
    let r = rt.replay_dead_letters(&Ctx::new(), "p", None).unwrap();
    assert!(
        r.replayed.is_empty() && r.failed.len() == 1 && r.failed[0].error.contains("a bad row"),
        "{r:?}"
    );
    failing.store(0, Ordering::Release);
    let r = rt
        .replay_dead_letters(&Ctx::new(), "p", Some(&[l.id, 99]))
        .unwrap();
    assert_eq!(r.replayed, [l.id]);
    assert_eq!(r.failed.len(), 1);
    assert_eq!(
        (r.failed[0].id, r.failed[0].error.as_str()),
        (99, "no such dead letter")
    );
    assert_eq!(
        (count_id(&s.records(), 7), count_id(&o.records(), 7)),
        (1, 1)
    );
    let mut j = String::new();
    r.append_json(&mut j);
    assert!(
        j.starts_with(&format!(
            r#"{{"replayed":[{}],"failed":[{{"id":99,"error":"no such dead letter"}}],"status":{{"name":"p""#,
            l.id
        )),
        "{j}"
    );
    wait_for(&rt, "the restart", || state(&rt, "p").state == "running");
    let d = state(&rt, "p").dead_letters.unwrap();
    assert_eq!((d.replayed, d.store.map(|s| s.kept)), (1, Some(0)));
    // Nothing left: no restart, nothing written.
    let r = rt.replay_dead_letters(&Ctx::new(), "p", None).unwrap();
    assert!(r.replayed.is_empty() && r.failed.is_empty());
    assert_eq!(count_id(&s.records(), 7), 1, "written twice");
    let data = std::fs::read_to_string(dir.path().join("p.dead_letters.jsonl")).unwrap();
    assert!(data.contains(r#"{"removed":[1]}"#), "{data}");
    rt.close(T);
}

/// fit's `TestDeadLetterReplayThroughTransforms`: a record a transform failed goes through the
/// transforms again, once they are fixed, to every sink; the dead letters stay across a reload
/// that changes the pipeline.
#[test]
fn dead_letter_replay_through_transforms() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("replay-t");
    let (o, on) = mem_store("replay-t-o");
    let rt = dl_runtime(None);
    let pipeline = |fail: i64| {
        format!(
            r#"{{"name": "p", "on_error": "dead_letter",
		"source": {{"module": "hold", "params": {{"records": 10}}}},
		"transforms": [{{"module": "test", "params": {{"fail": {fail}, "split": 3}}}}],
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_wait": "1ms"}}}},
		          {{"name": "o", "sink": {{"module": "memory", "params": {{"store": {on:?}}}}}, "batch": {{"max_wait": "1ms"}}}}],
		"dead_letter": {{"name": "dl", "sink": {{"module": "dead_letters", "params": {{"path": "letters.jsonl", "max_records": 5}}}}}}}}"#
        )
    };
    apply_one(&rt, &dir.s(), &pipeline(6));
    wait_for(&rt, "the records", || state(&rt, "p").acknowledged == 10);
    assert_eq!(count_id(&s.records(), 6), 0, "6 written");
    apply_one(&rt, &dir.s(), &pipeline(0));
    let page = rt.dead_letters("p", 0, 10).unwrap();
    assert!(
        page.letters.len() == 1
            && page.letters[0].at.starts_with("transform 0 (test)")
            && page.store.max_records == 5,
        "{page:?}"
    );
    let r = rt.replay_dead_letters(&Ctx::new(), "p", None).unwrap();
    assert_eq!(r.replayed.len(), 1, "{r:?}");
    // 6 splits in two.
    assert_eq!(
        (count_id(&s.records(), 6), count_id(&o.records(), 6)),
        (2, 2)
    );
    assert!(dir.path().join("letters.jsonl").exists());
    rt.close(T);
}

/// fit's `TestDeadLetterControls`' replay: letters of every kind, written to the file as a sink
/// would; those that hold no record, whose sink is gone or that failed elsewhere are kept and
/// said why; a page of them; a replay of a pipeline whose dead_letter sink is another refused.
#[test]
fn dead_letter_controls() {
    let dir = TempDir::new();
    let (_s, sn) = mem_store("dl-ctl");
    let (_d, dn) = mem_store("dl-ctl-d");
    let rt = dl_runtime(None);
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "mem", "on_error": "dead_letter", "source": {{"module": "hold", "params": {{"records": 0}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}}}],
		"dead_letter": {{"name": "dl", "sink": {{"module": "memory", "params": {{"store": {dn:?}}}}}}}}},
		{{"name": "p", "on_error": "dead_letter", "source": {{"module": "hold", "params": {{"records": 0}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}}}],
		"dead_letter": {{"name": "dl", "sink": {{"module": "dead_letters"}}}}}}]}}}}"#,
        dir.s()
    );
    rt.apply(akit_config::from_json(&src, None).unwrap().sync.as_ref())
        .unwrap();
    assert!(matches!(
        rt.replay_dead_letters(&Ctx::new(), "mem", None),
        Err(DeadLetterError::NoDeadLetters(_))
    ));
    let st = state(&rt, "mem").dead_letters.unwrap();
    assert!(st.store.is_none());

    let letter = |at: &str, rec: Option<&str>| {
        let mut f = vec![
            crate::Field::new("error", crate::Value::String("e".into())),
            crate::Field::new("at", crate::Value::String(at.into())),
            crate::Field::new("attempts", crate::Value::Int(3)),
        ];
        if let Some(r) = rec {
            f.push(crate::Field::new("record", crate::Value::Json(r.into())));
        }
        Rec {
            op: Some(crate::Op::Message),
            after: crate::Value::Map(f),
            ..Rec::default()
        }
        .to_json()
        .unwrap()
    };
    let good = r#"{"namespace":"n","op":"insert","key":{"int":1}}"#;
    let (_, st) = crate::deadletters::store_of(&rt, "p").unwrap();
    st.add(&[
        r#"{"op":"message","after":"not a letter"}"#.to_owned(),
        letter("sink gone", Some(good)),
        letter("somewhere", Some(good)),
        letter("sink m", Some("[1, 2]")),
        letter("sink m", Some(good)),
    ])
    .unwrap();
    let page = rt.dead_letters("p", 1, 2).unwrap();
    assert!(
        page.letters.len() == 2 && page.letters[0].id == 2 && page.more && page.store.kept == 5,
        "{page:?}"
    );
    let mut j = String::new();
    page.append_json(&mut j);
    assert!(
        j.starts_with(r#"{"letters":[{"id":2,"saved":""#) && j.contains(r#","more":true}"#),
        "{j}"
    );
    let r = rt.replay_dead_letters(&Ctx::new(), "p", None).unwrap();
    assert_eq!(r.replayed, [5], "{r:?}");
    let why: Vec<&str> = r.failed.iter().map(|f| f.error.as_str()).collect();
    for (i, want) in [
        "holds no record",
        "no sink gone",
        "not a sink or a transform",
        "holds no record",
    ]
    .iter()
    .enumerate()
    {
        assert!(why[i].contains(want), "{i}: {why:?}");
    }
    assert_eq!(rt.drop_dead_letters("p", Some(&[1, 42])).unwrap(), 1);
    assert_eq!(rt.drop_dead_letters("p", None).unwrap(), 3);
    assert_eq!(rt.drop_dead_letters("p", None).unwrap(), 0);
    rt.close(T);
}

/// fit's `TestReplayToRetries`: a replay's write is tried again as `retry` says, from the record
/// that failed, and a replay interrupted keeps what it did not write.
#[test]
fn replay_to_retries() {
    let dir = TempDir::new();
    let (s, sn) = mem_store("replay-retries");
    let rt = dl_runtime(None);
    apply_one(
        &rt,
        &dir.s(),
        &format!(
            r#"{{"name": "p", "on_error": "dead_letter", "retry": {{"max_attempts": 3, "backoff": "1ms"}},
		"source": {{"module": "hold", "params": {{"records": 0}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {sn:?}}}}}, "batch": {{"max_records": 2}}}}],
		"dead_letter": {{"name": "dl", "sink": {{"module": "dead_letters"}}}}}}"#
        ),
    );
    let p = rt.pipe_named("p").unwrap();
    let recs = |n: u64| -> Vec<(Arc<Rec>, usize)> {
        (0..n)
            .map(|i| {
                (
                    Arc::new(generate_record("", i, 0, 1)),
                    usize::try_from(i).unwrap(),
                )
            })
            .collect()
    };
    let calls = Arc::new(AtomicI32::new(0));
    let c2 = Arc::clone(&calls);
    s.set_hook(Some(Arc::new(move |_: &Ctx, _: &[Arc<Rec>]| {
        match c2.fetch_add(1, Ordering::AcqRel) + 1 {
            1 => Err(WriteError::whole("once")),
            2 => Err(WriteError::at(1, "the second")),
            _ => Ok(()),
        }
    })));
    let mut why = vec![None; 5];
    p.replay_to(&Ctx::new(), 0, &recs(5), &mut why);
    assert!(why.iter().all(Option::is_none), "{why:?}");
    assert_eq!(s.records().len(), 5);
    let m = state(&rt, "p").sinks[0].clone();
    assert_eq!((m.retries, m.errors, m.records), (2, 2, 5), "{m:?}");
    s.set_hook(Some(Arc::new(|_: &Ctx, _: &[Arc<Rec>]| {
        Err(WriteError::whole("down"))
    })));
    let mut why = vec![None; 2];
    p.replay_to(&Ctx::new(), 0, &recs(2), &mut why);
    assert!(
        why[0]
            .as_deref()
            .is_some_and(|w| w.contains("sink m: down"))
            && why[1].as_deref().is_some_and(|w| w.contains("down")),
        "{why:?}"
    );
    let done = Ctx::new();
    done.cancel();
    let mut why = vec![None; 2];
    p.replay_to(&done, 0, &recs(2), &mut why);
    assert!(
        why[1].as_deref().is_some_and(|w| w.contains("interrupted")),
        "{why:?}"
    );
    drop(p);
    rt.close(T);
}
