//! fit's `sync/kafka` connector tests, ported, against the wire's fake cluster over loopback TCP:
//! the module as the registry makes it, on an engine of its own.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::panic
)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{
    Ctx, Field, Op, Options, Point, Record, Registry, Run, Runtime, Sink, Source, Time, Value,
};

use crate::wire::fake::{Action, Cluster};
use crate::wire::{Code, KRecord, partition_for};

fn conf(source: &str, sink: &str) -> akit_config::sync::Sync {
    akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {source}, "sinks": [{{"name": "s", "sink": {sink}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())
    .unwrap()
    .sync
    .unwrap()
}

fn config_error(source: &str, sink: &str) -> String {
    match akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {source}, "sinks": [{{"name": "s", "sink": {sink}}}]}}]}}}}"#
        ),
        None,
    ) {
        Ok(_) => String::new(),
        Err(e) => e.to_string(),
    }
}

fn brokers(fc: &Cluster) -> String {
    format!("{:?}", fc.addrs())
}

fn sink_of(fc: &Cluster, params: &str) -> Arc<dyn Sink> {
    let p = format!(r#"{{"brokers": {}, "timeout": "3s"{params}}}"#, brokers(fc));
    let c = conf(
        r#"{"module": "generate"}"#,
        &format!(r#"{{"module": "kafka", "params": {p}}}"#),
    );
    let SinkModule::Kafka(k) = &c.pipelines[0].sinks[0].sink else {
        panic!()
    };
    Arc::new(crate::sink(k, &Registry::standard()).unwrap())
}

fn source_of(fc: &Cluster, params: &str) -> Arc<dyn Source> {
    let p = format!(
        r#"{{"brokers": {}, "timeout": "3s", "max_wait": "20ms"{params}}}"#,
        brokers(fc)
    );
    let c = conf(
        &format!(r#"{{"module": "kafka", "params": {p}}}"#),
        r#"{"module": "memory"}"#,
    );
    let SourceConf::Kafka(k) = &c.pipelines[0].source else {
        panic!()
    };
    Arc::new(crate::source(k, &Registry::standard()).unwrap())
}

fn run_once(src: &dyn Source, from: Option<&str>) -> Result<Vec<Record>, String> {
    let got = Mutex::new(Vec::new());
    let emit = |r: Record| {
        got.lock().unwrap().push(r);
        Ok(())
    };
    let run = Run::new(from.map(str::to_owned), true, "p", &emit);
    src.run(&Ctx::new(), &run)?;
    Ok(got.into_inner().unwrap())
}

/// A stream run (not a job) that ends once `n` records came, or with the source's error.
fn run_until(src: &dyn Source, from: Option<&str>, n: usize) -> Result<Vec<Record>, String> {
    let got = Mutex::new(Vec::new());
    let emit = |r: Record| {
        let mut g = got.lock().unwrap();
        g.push(r);
        if g.len() >= n {
            Err(akit_sync::Stopped)
        } else {
            Ok(())
        }
    };
    let run = Run::new(from.map(str::to_owned), false, "p", &emit);
    let res = src.run(&Ctx::new(), &run);
    let got = got.into_inner().unwrap();
    if got.len() >= n {
        return Ok(got);
    }
    res.map(|()| got)
}

fn rec(ns: &str, op: Op, key: Value, after: Value) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = ns.to_owned();
    r.op = Some(op);
    r.key = key;
    r.after = after;
    r.commit_time = Some(Time::utc(1_700_000_000, 0));
    Arc::new(r)
}

fn value(v: &[u8]) -> Value {
    Value::Map(vec![Field::new("value", Value::Bytes(v.to_vec()))])
}

/// Records through the sink and back through the source, `raw` both ways: bytes as they were,
/// keys where the Java client puts them, deletes as tombstones read back as deletes, the
/// position on each message (fit's `TestSinkAndSource`).
#[test]
fn sink_and_source() {
    let fc = Cluster::new(3);
    fc.add_topic("t", 3);
    let s = sink_of(&fc, "");
    let mut batch = Vec::new();
    for i in 0..30 {
        batch.push(rec(
            "t",
            Op::Insert,
            Value::String(format!("k{i}")),
            value(format!("v{i}").as_bytes()),
        ));
    }
    batch.push(rec(
        "t",
        Op::Delete,
        Value::String("k3".into()),
        Value::Null,
    ));
    batch.push(rec("t", Op::Insert, Value::Int(7), value(b"int key")));
    s.write(&Ctx::new(), &batch).unwrap();
    // Each key in the Java client's partition.
    {
        let st = fc.st.lock().unwrap();
        let mut total = 0;
        for (p, part) in st.topics["t"].iter().enumerate() {
            total += part.next;
            for b in &part.batches {
                let mut out = Vec::new();
                let mut br = crate::wire::batch::BatchReader {
                    max_batch_bytes: 1 << 20,
                    ..Default::default()
                };
                br.read(b, 0, &mut out).unwrap();
                for r in out {
                    assert_eq!(partition_for(r.key.as_deref().unwrap(), 3), p as i32);
                }
            }
        }
        assert_eq!(total, 32);
    }
    let src = source_of(&fc, r#", "topics": ["t"]"#);
    let got = run_once(src.as_ref(), None).unwrap();
    assert_eq!(got.len(), 32);
    let k5 = got
        .iter()
        .find(|r| r.key == Value::String("k5".into()))
        .unwrap();
    assert_eq!(k5.after, value(b"v5"));
    assert_eq!(k5.namespace, "t");
    assert_eq!(k5.source, "kafka");
    assert_eq!(k5.commit_time.map(|t| t.secs), Some(1_700_000_000));
    let del = got.iter().find(|r| r.op == Some(Op::Delete)).unwrap();
    assert_eq!(del.key, Value::String("k3".into()));
    let int = got
        .iter()
        .find(|r| r.key == Value::String("7".into()))
        .unwrap();
    assert_eq!(int.after, value(b"int key"));
    let pos = got.last().unwrap().position.clone().unwrap();
    assert!(pos.starts_with(r#"{"offsets":{"t":{"0":"#), "{pos}");
    // A run from the checkpoint reads nothing more; one from an earlier offset reads again.
    assert!(run_once(src.as_ref(), Some(&pos)).unwrap().is_empty());
    let again = run_once(
        src.as_ref(),
        Some(r#"{"offsets":{"t":{"0":0,"1":0,"2":0}}}"#),
    )
    .unwrap();
    assert_eq!(again.len(), 32);
}

/// `start`, `offset_reset`, `tombstones`, a codec's error, `namespace` (fit's
/// `TestSourceOptions`).
#[test]
fn source_options() {
    let fc = Cluster::new(1);
    fc.add_topic("t", 1);
    let s = sink_of(&fc, "");
    s.write(
        &Ctx::new(),
        &[
            rec(
                "t",
                Op::Insert,
                Value::String("a".into()),
                value(b"{\"x\":1}"),
            ),
            rec("t", Op::Delete, Value::String("a".into()), Value::Null),
            rec(
                "t",
                Op::Insert,
                Value::String("b".into()),
                value(b"not json"),
            ),
        ],
    )
    .unwrap();
    // latest: nothing of what is there.
    let src = source_of(&fc, r#", "topics": ["t"], "start": "latest""#);
    assert!(run_once(src.as_ref(), None).unwrap().is_empty());
    // skip tombstones; json codec, its error a message record of the value and the error.
    let src = source_of(
        &fc,
        r#", "topics": ["t"], "tombstones": "skip", "codec": {"module": "json"}, "namespace": "ns""#,
    );
    let got = run_once(src.as_ref(), None).unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].namespace, "ns");
    assert_eq!(got[0].key, Value::String("a".into()));
    assert!(got[1].after.get("error").is_some(), "{:?}", got[1]);
    // An offset gone: an error, or a reset.
    let gone = r#"{"offsets":{"t":{"0":999}}}"#;
    let e = run_until(
        source_of(&fc, r#", "topics": ["t"]"#).as_ref(),
        Some(gone),
        1,
    )
    .unwrap_err();
    assert!(e.contains("offset_reset"), "{e}");
    let got = run_until(
        source_of(&fc, r#", "topics": ["t"], "offset_reset": "earliest""#).as_ref(),
        Some(gone),
        3,
    )
    .unwrap();
    assert_eq!(got.len(), 3);
    // A bad checkpoint.
    let e = run_once(source_of(&fc, r#", "topics": ["t"]"#).as_ref(), Some("{")).unwrap_err();
    assert!(e.contains("the checkpoint"), "{e}");
    // A topic that is not there.
    let src = source_of(&fc, r#", "topics": ["missing"]"#);
    assert!(run_once(src.as_ref(), None).is_err());
}

/// A missing topic fails or is created; deletes encoded; a message too large split then failed
/// for good; batches of `max_batch_bytes`; a bad topic name (fit's `TestSinkOptions`).
#[test]
fn sink_options() {
    let fc = Cluster::new(2);
    let ctx = Ctx::new();
    let r = |ns: &str, k: &str| rec(ns, Op::Insert, Value::String(k.into()), value(b"x"));
    let e = sink_of(&fc, "").write(&ctx, &[r("new", "a")]).unwrap_err();
    assert!(e.error.contains("create_topics is not set"), "{e:?}");
    let s = sink_of(&fc, r#", "create_topics": {"partitions": 4}"#);
    s.write(&ctx, &[r("new", "a")]).unwrap();
    assert_eq!(fc.st.lock().unwrap().topics["new"].len(), 4);
    // deletes: encode writes the codec's value, not a tombstone.
    let s = sink_of(&fc, r#", "topic": "new", "deletes": "encode""#);
    s.write(
        &ctx,
        &[rec("x", Op::Delete, Value::String("k".into()), Value::Null)],
    )
    .unwrap();
    // A topic template; a name Kafka refuses.
    let e = sink_of(&fc, r#", "topic": "a-{namespace}""#)
        .write(&ctx, &[r("b c", "k")])
        .unwrap_err();
    assert!(
        e.permanent && e.error.contains("not a topic's name"),
        "{e:?}"
    );
    // max_batch_bytes: a partition's messages in several batches, in order.
    fc.add_topic("one", 1);
    let n0 = fc.count(crate::wire::conn::API_PRODUCE);
    let s = sink_of(
        &fc,
        r#", "topic": "one", "max_batch_bytes": 100, "compression": "none""#,
    );
    let batch: Vec<_> = (0..10).map(|i| r("x", &format!("k{i}"))).collect();
    s.write(&ctx, &batch).unwrap();
    assert!(fc.count(crate::wire::conn::API_PRODUCE) - n0 >= 3);
    assert_eq!(fc.st.lock().unwrap().topics["one"][0].next, 10);
    // MESSAGE_TOO_LARGE: a batch sent again a message at a time, the large one failed for good.
    fc.set_hook(Some(Arc::new(|_, api, _, body: &[u8]| {
        if api != crate::wire::conn::API_PRODUCE || !body.windows(5).any(|w| w == b"large") {
            return (Action::Normal, Vec::new());
        }
        let mut e = crate::wire::encoding::Encoder::default();
        e.int32(1);
        e.string("one");
        e.int32(1);
        e.int32(0);
        e.int16(Code::MESSAGE_TOO_LARGE.0);
        e.int64(-1);
        e.int64(-1);
        e.int64(-1);
        e.int32(0);
        e.nullable_string(None);
        e.int32(0);
        (Action::Reply, e.b)
    })));
    let big = rec(
        "x",
        Op::Insert,
        Value::String("big".into()),
        value(b"large"),
    );
    let e = s
        .write(&ctx, &[r("x", "ok1"), big, r("x", "ok2")])
        .unwrap_err();
    assert_eq!(e.index, Some(1), "{e:?}");
    assert!(e.permanent, "{e:?}");
    fc.set_hook(None);
}

/// What the config refuses, and what the module refuses when it loads.
#[test]
fn provision() {
    let gsrc = r#"{"module": "generate"}"#;
    let mem = r#"{"module": "memory"}"#;
    for (src, snk, want) in [
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": ["a:1"]}}"#,
            "",
        ),
        (gsrc, r#"{"module": "kafka", "params": {}}"#, "brokers"),
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": []}}"#,
            "no brokers",
        ),
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": ["nohost"]}}"#,
            "not a host and port",
        ),
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "sasl": "GSSAPI"}}"#,
            "is not PLAIN",
        ),
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "username": "u"}}"#,
            "need sasl",
        ),
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "sasl": "plain"}}"#,
            "sasl needs username",
        ),
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "ca_file": "x"}}"#,
            "ca_file needs tls",
        ),
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "topic": "a b"}}"#,
            "not a topic's name",
        ),
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "compression": "brotli"}}"#,
            "is not one of",
        ),
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "compression_level": 23}}"#,
            "maximum",
        ),
        (
            gsrc,
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "create_topics": {"replication_factor": -1}}}"#,
            "below 0",
        ),
        (
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "topics": ["t", "t"]}}"#,
            mem,
            "named twice",
        ),
        (
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "topics": []}}"#,
            mem,
            "no topics",
        ),
        (
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "topics": ["t"], "start": "middle"}}"#,
            mem,
            "is not one of",
        ),
    ] {
        let got = config_error(src, snk);
        if want.is_empty() {
            assert!(got.is_empty(), "{snk}: {got}");
        } else {
            assert!(got.contains(want), "{src} {snk}: {got:?}, want {want:?}");
        }
    }
    for (snk, want) in [
        (
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "sasl": "PLAIN", "username": "u", "password_env": "AKIT_TEST_KAFKA_UNSET"}}"#,
            "not set",
        ),
        (
            r#"{"module": "kafka", "params": {"brokers": ["a:1"], "tls": true, "ca_file": "/nonexistent/ca.pem"}}"#,
            "ca.pem",
        ),
    ] {
        let c = conf(gsrc, snk);
        let SinkModule::Kafka(k) = &c.pipelines[0].sinks[0].sink else {
            panic!()
        };
        let e = crate::sink(k, &Registry::standard()).unwrap_err();
        assert!(e.contains(want), "{snk}: {e}");
    }
}

/// A topic copied into another through a pipeline killed at its crash points in turn, keyed:
/// every message arrives, each key's in order (fit's `TestCopyAcrossKills`, on the fake).
#[test]
fn copy_across_kills() {
    const TOTAL: usize = 600;
    let fc = Cluster::new(2);
    fc.add_topic("src", 3);
    fc.add_topic("dst", 3);
    let s = sink_of(&fc, r#", "topic": "src""#);
    let batch: Vec<_> = (0..TOTAL)
        .map(|i| {
            rec(
                "x",
                Op::Insert,
                Value::String(format!("k{}", i % 17)),
                value(i.to_string().as_bytes()),
            )
        })
        .collect();
    s.write(&Ctx::new(), &batch).unwrap();
    let dir = std::env::temp_dir().join(format!(
        "akit-sync-kafka-kills-{}-{}",
        std::process::id(),
        Time::now().nanos
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let b = brokers(&fc);
    let cfg = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{{"name": "p", "checkpoint_interval": "1ms",
                "queue": {{"max_records": 30}},
                "source": {{"module": "kafka", "params": {{"brokers": {b}, "topics": ["src"], "max_wait": "5ms", "timeout": "3s"}}}},
                "sinks": [{{"name": "k", "batch": {{"max_records": 9, "max_wait": "1ms"}},
                    "sink": {{"module": "kafka", "params": {{"brokers": {b}, "topic": "dst", "timeout": "3s"}}}}}}]}}]}}}}"#,
            dir = dir.display().to_string()
        ),
        None,
    )
    .unwrap()
    .sync
    .unwrap();
    let options = |crash| Options {
        registry: crate::register(Registry::standard()),
        crash,
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    };
    let total = |t: &str| -> i64 { fc.st.lock().unwrap().topics[t].iter().map(|p| p.next).sum() };
    for round in 0..12usize {
        if total("dst") >= TOTAL as i64 {
            break;
        }
        let at = Point::ALL[round % Point::ALL.len()];
        let nth = u32::try_from(1 + round * 7).unwrap();
        let seen = Arc::new(AtomicU32::new(0));
        let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
            p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
        }))));
        rt.apply(Some(&cfg)).unwrap();
        std::thread::sleep(Duration::from_millis(60));
        rt.close(Duration::from_secs(10));
    }
    let rt = Runtime::new(options(None));
    rt.apply(Some(&cfg)).unwrap();
    let until = Instant::now() + Duration::from_secs(60);
    let read = |t: &str| -> Vec<KRecord> {
        let st = fc.st.lock().unwrap();
        let mut out = Vec::new();
        for p in &st.topics[t] {
            for b in &p.batches {
                let mut br = crate::wire::batch::BatchReader {
                    max_batch_bytes: 1 << 20,
                    ..Default::default()
                };
                br.read(b, 0, &mut out).unwrap();
            }
        }
        out
    };
    loop {
        let dst = read("dst");
        let mut seen = std::collections::HashSet::new();
        for r in &dst {
            seen.insert(r.value.clone());
        }
        if seen.len() >= TOTAL || Instant::now() > until {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    rt.close(Duration::from_secs(10));
    let _ = std::fs::remove_dir_all(&dir);
    let dst = read("dst");
    let values: std::collections::HashSet<_> = dst.iter().map(|r| r.value.clone()).collect();
    assert_eq!(values.len(), TOTAL, "every message, at least once");
    // Each key's messages, first copies, in the order they were written.
    let mut by_key: std::collections::HashMap<Vec<u8>, Vec<usize>> =
        std::collections::HashMap::new();
    for r in &dst {
        let n: usize = String::from_utf8_lossy(r.value.as_deref().unwrap())
            .parse()
            .unwrap();
        let v = by_key.entry(r.key.clone().unwrap()).or_default();
        if !v.contains(&n) {
            v.push(n);
        }
    }
    for (k, v) in by_key {
        let mut sorted = v.clone();
        sorted.sort_unstable();
        assert_eq!(v, sorted, "key {}", String::from_utf8_lossy(&k));
    }
}

/// The source reports how many offsets it is behind the high watermarks (fit's `ReportLag` in
/// offsets): none once it has read every message.
#[test]
fn lag() {
    let fc = Cluster::new(1);
    fc.add_topic("t", 2);
    let s = sink_of(&fc, r#", "topic": "t""#);
    let batch: Vec<_> = (0..20)
        .map(|i| {
            rec(
                "x",
                Op::Insert,
                Value::String(format!("k{i}")),
                value(i.to_string().as_bytes()),
            )
        })
        .collect();
    s.write(&Ctx::new(), &batch).unwrap();
    let src = source_of(&fc, r#", "topics": ["t"]"#);
    let ctx = Ctx::new();
    let got = Mutex::new(0usize);
    let lags = Mutex::new(Vec::new());
    // The run ends once every message came and the lag said none is left.
    let report = |l: akit_sync::SourceLag| {
        assert_eq!(l.unit, akit_sync::LAG_OFFSETS);
        lags.lock().unwrap().push(l.behind);
        if l.behind == 0 && *got.lock().unwrap() == 20 {
            ctx.cancel();
        }
    };
    let emit = |r: Record| {
        // Each record named by its message: the topic, partition and offset (fit's `Origin`).
        assert_eq!(r.origin.stream, "t");
        assert!(r.origin.n[0] < 2 && r.origin.n[2] == 0, "{:?}", r.origin);
        *got.lock().unwrap() += 1;
        Ok(())
    };
    let run = Run::new(None, false, "p", &emit).with_lag(&report);
    let _ = src.run(&ctx, &run);
    assert_eq!(*got.lock().unwrap(), 20);
    assert_eq!(lags.lock().unwrap().last(), Some(&0));
}

/// I192b: records through the sink and back through the source in each change format that
/// encodes (fit's `TestKafkaSourceSinkCodecs`, against the fake cluster): the same rows and
/// operations; Debezium's key events read as the record's key (fit's `KeyDecoder`); a message of
/// one record keeps its codec's transaction only with `keep_single_tx`.
#[test]
fn change_codecs() {
    let fc = Cluster::new(1);
    for codec in [r#"{"module": "canal_json"}"#, r#"{"module": "debezium"}"#] {
        let topic = if codec.contains("canal") { "c" } else { "d" };
        fc.add_topic(topic, 1);
        let s = sink_of(
            &fc,
            &format!(r#", "topic": "{topic}", "codec": {codec}, "deletes": "encode""#),
        );
        let row = |i: i64| {
            Value::Map(vec![
                Field::new("id", Value::Int(i)),
                Field::new("v", Value::String(format!("v{i}"))),
            ])
        };
        let mut batch = Vec::new();
        for i in 0..10 {
            let mut r = Record::default();
            r.namespace = "d.t".into();
            r.op = Some(if i % 3 == 2 { Op::Delete } else { Op::Insert });
            r.key = Value::Map(vec![Field::new("id", Value::Int(i))]);
            if r.op == Some(Op::Delete) {
                r.before = row(i);
            } else {
                r.after = row(i);
            }
            r.commit_time = Some(Time::utc(1_700_000_000, 0));
            batch.push(Arc::new(r));
        }
        s.write(&Ctx::new(), &batch).unwrap();
        let src = source_of(
            &fc,
            &format!(r#", "topics": ["{topic}"], "codec": {codec}"#),
        );
        let got = run_once(src.as_ref(), None).unwrap();
        assert_eq!(got.len(), 10, "{codec}");
        for (r, w) in got.iter().zip(&batch) {
            assert_eq!(r.namespace, "d.t");
            assert_eq!(r.op, w.op);
            assert_eq!(r.after, w.after, "{codec}");
            assert_eq!(r.before, w.before, "{codec}");
            assert!(r.tx.id.is_empty());
            // canal_json names the key by pkNames; debezium reads the message's key, the key
            // as plain JSON, as a key event without a schema.
            assert_eq!(r.key, w.key, "{codec}");
        }
    }
    // A Debezium key event, and a TiCDC canal-json message with its commit TS.
    fc.add_topic("k", 1);
    let raw = sink_of(&fc, r#", "topic": "k""#);
    let key_event = r#"{"schema":{"type":"struct","fields":[{"field":"id","type":"int64"}]},"payload":{"id":42}}"#;
    let ev =
        r#"{"payload":{"op":"c","after":{"id":42},"source":{"db":"d","table":"t","commit_ts":7}}}"#;
    let canal = r#"{"database":"d","table":"t","pkNames":["id"],"type":"INSERT","mysqlType":{"id":"bigint"},"data":[{"id":"1"}],"_tidb":{"commitTs":470326864360767496}}"#;
    raw.write(
        &Ctx::new(),
        &[
            rec(
                "k",
                Op::Insert,
                Value::String(key_event.into()),
                value(ev.as_bytes()),
            ),
            rec(
                "k",
                Op::Insert,
                Value::String("x".into()),
                value(canal.as_bytes()),
            ),
        ],
    )
    .unwrap();
    let got = run_once(
        source_of(&fc, r#", "topics": ["k"], "codec": {"module": "debezium"}"#).as_ref(),
        None,
    )
    .unwrap();
    assert_eq!(
        got[0].key.to_json().unwrap(),
        r#"{"map":{"id":{"int":42}}}"#
    );
    assert_eq!(got[0].namespace, "d.t");
    let c = conf(
        &format!(
            r#"{{"module": "kafka", "params": {{"brokers": {}, "timeout": "3s", "max_wait": "20ms", "topics": ["k"]}}}}"#,
            brokers(&fc)
        ),
        r#"{"module": "memory"}"#,
    );
    let SourceConf::Kafka(k) = &c.pipelines[0].source else {
        panic!()
    };
    let canal_codec: Arc<dyn akit_sync::Codec> =
        Arc::new(akit_sync::cdc::CanalJsonCodec::default());
    let plain = crate::source_with_codec(k, &Registry::standard(), canal_codec.clone()).unwrap();
    let got = run_once(&plain, Some(r#"{"offsets":{"k":{"0":1}}}"#)).unwrap();
    assert!(
        got[0].tx.id.is_empty(),
        "fit's: a record alone has no transaction"
    );
    let kept = crate::source_with_codec(k, &Registry::standard(), canal_codec)
        .unwrap()
        .keep_single_tx();
    let got = run_once(&kept, Some(r#"{"offsets":{"k":{"0":1}}}"#)).unwrap();
    assert_eq!(got[0].tx.id, "470326864360767496");
    assert!(got[0].tx.first && got[0].tx.last);
}
