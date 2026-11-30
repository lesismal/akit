//! fit's `sync/rabbitmq` connector tests, ported, against the wire's in-process broker over
//! loopback TCP.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic
)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{
    Ctx, Field, LAG_MESSAGES, Op, Record, Registry, Run, Sink, Source, SourceLag, Time, Value,
    record_ids,
};

use crate::wire::codec::{BASIC_CONSUME, BASIC_CONSUME_OK, BASIC_DELIVER, Enc};
use crate::wire::fake::{Broker, FakeConn, eventually};
use crate::wire::{FieldValue, Properties, Table};
use crate::{Engine, RabbitSink, RabbitSource};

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

const CONN: &str =
    r#""addresses": ["127.0.0.1:5672"], "username": "u", "password_env": "AKIT_TEST_RABBIT""#;

fn source_of(b: &Broker, params: &str) -> Arc<RabbitSource> {
    let c = conf(
        &format!(r#"{{"module": "rabbitmq", "params": {{{CONN}{params}}}}}"#),
        r#"{"module": "memory"}"#,
    );
    let SourceConf::Rabbitmq(s) = &c.pipelines[0].source else {
        panic!()
    };
    let reg = Registry::standard();
    let codec = match &s.codec {
        None => Arc::new(akit_sync::RawCodec::default()) as Arc<dyn akit_sync::Codec>,
        Some(c) => reg.codec_of(Some(c)).unwrap(),
    };
    Arc::new(RabbitSource::new(
        (**s).clone(),
        b.cfg(),
        Engine::of(&reg),
        codec,
    ))
}

fn sink_of(b: &Broker, params: &str) -> RabbitSink {
    let c = conf(
        r#"{"module": "generate"}"#,
        &format!(r#"{{"module": "rabbitmq", "params": {{{CONN}{params}}}}}"#),
    );
    let SinkModule::Rabbitmq(s) = &c.pipelines[0].sinks[0].sink else {
        panic!()
    };
    let reg = Registry::standard();
    let codec = match &s.codec {
        None => Arc::new(akit_sync::RawCodec::default()) as Arc<dyn akit_sync::Codec>,
        Some(c) => reg.codec_of(Some(c)).unwrap(),
    };
    RabbitSink::new((**s).clone(), b.cfg(), Engine::of(&reg), codec)
}

/// The consumers the broker started: their queue, their tag and their arguments; each gets the
/// tag `ctag-<queue>`.
fn record_consumes(b: &Broker) -> Arc<Mutex<Vec<(String, Table)>>> {
    let seen: Arc<Mutex<Vec<(String, Table)>>> = Arc::default();
    let s2 = Arc::clone(&seen);
    b.set_hook(move |fc, ch, id, d| {
        if id != BASIC_CONSUME {
            return false;
        }
        d.u16();
        let q = d.short();
        d.short();
        d.u8();
        let args = d.table(0);
        s2.lock().unwrap().push((q.clone(), args));
        fc.send(
            ch,
            &Enc::method(BASIC_CONSUME_OK).short(&format!("ctag-{q}")),
        );
        true
    });
    seen
}

fn deliver(fc: &FakeConn, queue: &str, tag: u64, body: &[u8], headers: Option<Table>) {
    let head = Enc::method(BASIC_DELIVER)
        .short(&format!("ctag-{queue}"))
        .u64(tag)
        .bits(&[false])
        .short("ex")
        .short("rk");
    let p = Properties {
        message_id: "m".to_owned(),
        timestamp: Some(1_700_000_000),
        headers,
        ..Properties::default()
    };
    fc.deliver(1, &head, &p, body, 4096);
}

fn table(kv: &[(&str, FieldValue)]) -> Table {
    kv.iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

type Got = Arc<Mutex<Vec<Record>>>;

/// Runs `src` on a thread of its own, its records in the result's first; the second stops it,
/// the third its result.
fn start(
    src: &Arc<RabbitSource>,
    from: Option<&str>,
    once: bool,
) -> (Got, Ctx, std::thread::JoinHandle<Result<(), String>>) {
    let got: Got = Arc::default();
    let ctx = Ctx::new();
    let (g, c, s) = (Arc::clone(&got), ctx.clone(), Arc::clone(src));
    let from = from.map(str::to_owned);
    let h = std::thread::spawn(move || {
        let emit = |r: Record| {
            g.lock().unwrap().push(r);
            Ok(())
        };
        let run = Run::new(from, once, "p", &emit);
        s.run(&c, &run)
    });
    (got, ctx, h)
}

#[test]
fn source() {
    let b = Broker::new();
    let consumes = record_consumes(&b);
    let src = source_of(&b, r#", "queues": ["q"]"#);
    let (got, ctx, h) = start(&src, None, false);
    eventually("consuming", || consumes.lock().unwrap().len() == 1);
    let fc = b.conn();
    deliver(
        &fc,
        "q",
        1,
        b"one",
        Some(table(&[
            ("fit-key", FieldValue::Str("k1".to_owned())),
            ("n", FieldValue::I32(3)),
        ])),
    );
    deliver(
        &fc,
        "q",
        2,
        b"two",
        Some(table(&[("fit-key", FieldValue::Bytes(vec![0xff]))])),
    );
    deliver(&fc, "q", 3, b"three", None);
    eventually("records", || got.lock().unwrap().len() == 3);
    let recs = got.lock().unwrap().clone();
    let r = &recs[0];
    assert!(
        r.source == "rabbitmq"
            && r.namespace == "q"
            && r.op == Some(Op::Message)
            && r.key == Value::String("k1".to_owned())
            && r.commit_time == Some(Time::utc(1_700_000_000, 0)),
        "{r:?}"
    );
    for (name, want) in [
        ("value", Value::Bytes(b"one".to_vec())),
        ("exchange", Value::String("ex".to_owned())),
        ("routing_key", Value::String("rk".to_owned())),
        ("queue", Value::String("q".to_owned())),
        ("message_id", Value::String("m".to_owned())),
    ] {
        assert_eq!(r.after.get(name), Some(&want), "{name}");
    }
    let Some(Value::Map(h1)) = r.after.get("headers") else {
        panic!("{:?}", r.after)
    };
    assert_eq!(h1[1].value, Value::Int(3));
    assert_eq!(recs[1].key, Value::Bytes(vec![0xff]));
    assert_eq!(recs[2].key, Value::Null);
    // Acknowledged acknowledges up to the tag, every one before it with it; old and stale
    // positions do nothing.
    src.acknowledged(recs[1].position.as_deref().unwrap());
    eventually("ack", || b.snapshot().1.len() == 1);
    src.acknowledged(recs[0].position.as_deref().unwrap());
    src.acknowledged(r#"{"run":"other","tag":9}"#);
    src.acknowledged("not json");
    src.acknowledged(recs[2].position.as_deref().unwrap());
    eventually("acks", || b.snapshot().1.len() == 2);
    let acks: Vec<(u64, bool)> = b.snapshot().1.iter().map(|a| (a.tag, a.multiple)).collect();
    assert_eq!(acks, [(2, true), (3, true)]);
    // A delivery the sinks have only after the run: acknowledged on its connection still.
    deliver(&fc, "q", 4, b"four", None);
    eventually("record 4", || got.lock().unwrap().len() == 4);
    ctx.cancel();
    assert!(h.join().unwrap().is_err());
    let pos = got.lock().unwrap()[3].position.clone().unwrap();
    src.acknowledged(&pos);
    src.acknowledged(&pos);
    eventually("a late ack", || b.snapshot().1.len() == 3);
    assert_eq!(b.snapshot().1[2].tag, 4);
    drop(src);
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(b.snapshot().1.len(), 3, "acknowledged once");
}

#[test]
fn source_lost() {
    let b = Broker::new();
    let consumes = record_consumes(&b);
    let src = source_of(&b, r#", "queues": ["q"]"#);
    let (_, _, h) = start(&src, None, false);
    eventually("consuming", || consumes.lock().unwrap().len() == 1);
    b.conn().close();
    assert!(h.join().unwrap().unwrap_err().contains("rabbitmq"));
    // Emit's error stops the run.
    let s2 = Arc::clone(&src);
    let h = std::thread::spawn(move || {
        let emit = |_: Record| Err(akit_sync::Stopped);
        let run = Run::new(None, false, "p", &emit);
        s2.run(&Ctx::new(), &run)
    });
    eventually("consuming again", || consumes.lock().unwrap().len() == 2);
    deliver(&b.conn(), "q", 1, b"x", None);
    assert!(h.join().unwrap().is_err());
}

#[test]
fn source_lag() {
    let b = Broker::new();
    let consumes = record_consumes(&b);
    let src = source_of(&b, r#", "queues": ["q"]"#);
    let lags: Arc<Mutex<Vec<SourceLag>>> = Arc::default();
    let ctx = Ctx::new();
    let (l2, c2, s2) = (Arc::clone(&lags), ctx.clone(), Arc::clone(&src));
    let h = std::thread::spawn(move || {
        let emit = |_: Record| Ok(());
        let report = |l: SourceLag| l2.lock().unwrap().push(l);
        let run = Run::new(None, false, "p", &emit).with_lag(&report);
        s2.run(&c2, &run)
    });
    eventually("the lag", || !lags.lock().unwrap().is_empty());
    ctx.cancel();
    let _ = h.join();
    let l = &lags.lock().unwrap()[0];
    assert!(l.behind == 3 && l.unit == LAG_MESSAGES, "{l:?}");
    assert_eq!(consumes.lock().unwrap().len(), 1);
}

#[test]
fn stream() {
    let b = Broker::new();
    let consumes = record_consumes(&b);
    let src = source_of(
        &b,
        r#", "streams": ["s"], "stream_start": "next", "metadata_field": "_meta", "codec": {"module": "json"}, "namespace": "ns""#,
    );
    let from = r#"{"run":"old","tag":7,"streams":{"s":10}}"#;
    let (got, ctx, h) = start(&src, Some(from), false);
    eventually("consuming", || consumes.lock().unwrap().len() == 1);
    let fc = b.conn();
    let off = |o: i64| Some(table(&[("x-stream-offset", FieldValue::I64(o))]));
    // Before the offset asked: acknowledged, not emitted.
    deliver(&fc, "s", 1, br#"{"id":9}"#, off(9));
    deliver(&fc, "s", 2, br#"{"id":10}"#, off(10));
    deliver(&fc, "s", 3, b"not json", off(11));
    eventually("records", || got.lock().unwrap().len() == 2);
    ctx.cancel();
    let _ = h.join();
    assert_eq!(
        consumes.lock().unwrap()[0].1.get("x-stream-offset"),
        Some(&FieldValue::I64(10))
    );
    let acks: Vec<(u64, bool)> = b.snapshot().1.iter().map(|a| (a.tag, a.multiple)).collect();
    assert_eq!(acks, [(1, false)]);
    let recs = got.lock().unwrap().clone();
    assert_eq!(recs[0].namespace, "ns");
    assert!(
        matches!(recs[0].after.get("_meta"), Some(Value::Map(m)) if m.len() >= 4),
        "{:?}",
        recs[0].after
    );
    assert_eq!(recs[0].origin.stream, "s");
    assert_eq!(recs[0].origin.n[0], 10);
    assert_eq!(
        recs[1].position.as_deref(),
        Some(crate::source::position_of(&position_run(&recs[1]), 3, &[("s", 12)]).as_str())
    );
    assert!(recs[1].after.get("error").is_some(), "{:?}", recs[1].after);
    // Without a checkpoint, stream_start.
    let (_, ctx, h) = start(&src, None, false);
    eventually("consuming", || consumes.lock().unwrap().len() == 2);
    ctx.cancel();
    let _ = h.join();
    assert_eq!(
        consumes.lock().unwrap()[1].1.get("x-stream-offset"),
        Some(&FieldValue::Str("next".to_owned()))
    );
}

/// The run's ID in a record's position.
fn position_run(r: &Record) -> String {
    let p = r.position.as_deref().unwrap();
    let start = p.find("\"run\":\"").unwrap() + 7;
    let end = p[start..].find('"').unwrap();
    p[start..start + end].to_owned()
}

#[test]
fn job() {
    let b = Broker::new();
    let consumes = record_consumes(&b);
    let src = source_of(&b, r#", "queues": ["q"], "idle_end": "50ms""#);
    let s2 = Arc::clone(&src);
    let fc_ready = Arc::clone(&consumes);
    let b2 = b.clone();
    std::thread::spawn(move || {
        eventually("consuming", || fc_ready.lock().unwrap().len() == 1);
        let fc = b2.conn();
        deliver(&fc, "q", 1, b"one", None);
        deliver(&fc, "q", 2, b"two", None);
    });
    let got: Got = Arc::default();
    let g = Arc::clone(&got);
    let emit = |r: Record| {
        // The sinks have it at once.
        if let Some(p) = &r.position {
            s2.acknowledged(p);
        }
        g.lock().unwrap().push(r);
        Ok(())
    };
    let run = Run::new(None, true, "p", &emit);
    src.run(&Ctx::new(), &run).unwrap();
    assert_eq!(got.lock().unwrap().len(), 2);
    let acks = b.snapshot().1;
    assert_eq!(acks.last().map(|a| (a.tag, a.multiple)), Some((2, true)));
    // A job whose acknowledgements never come ends with the pipeline.
    let consumes2 = Arc::clone(&consumes);
    let b3 = b.clone();
    std::thread::spawn(move || {
        eventually("consuming", || consumes2.lock().unwrap().len() == 2);
        deliver(&b3.conn(), "q", 1, b"one", None);
    });
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    let emit = |_: Record| {
        c2.cancel();
        Ok(())
    };
    let run = Run::new(None, true, "p", &emit);
    assert!(src.run(&ctx, &run).is_err());
}

#[test]
fn sink() {
    let b = Broker::new();
    let s = sink_of(
        &b,
        r#", "exchange": "ex", "routing_key": "r.{namespace}.{key}", "content_type": "application/json""#,
    );
    let ctx = Ctx::new();
    s.write(&ctx, &[]).unwrap();
    let rec = |ns: &str, op: Op, key: Value, after: Value, pos: Option<&str>| {
        let mut r = Record::default();
        r.namespace = ns.to_owned();
        r.op = Some(op);
        r.key = key;
        r.after = after;
        r.position = pos.map(str::to_owned);
        Arc::new(r)
    };
    let mut first = Record::default();
    first.namespace = "a".to_owned();
    first.op = Some(Op::Insert);
    first.key = Value::String("k".to_owned());
    first.after = Value::Map(vec![Field::new("value", Value::String("v1".to_owned()))]);
    first.position = Some(r#"{"n":1}"#.to_owned());
    first.commit_time = Some(Time::utc(5, 0));
    let batch = vec![
        Arc::new(first),
        rec(
            "b",
            Op::Delete,
            Value::Map(vec![Field::new("id", Value::Int(2))]),
            Value::Null,
            Some(r#"{"n":2}"#),
        ),
        rec(
            "c",
            Op::Message,
            Value::Null,
            Value::Map(vec![Field::new("value", Value::Bytes(vec![1]))]),
            None,
        ),
    ];
    s.write(&ctx, &batch).unwrap();
    let pubs = b.snapshot().0;
    assert_eq!(pubs.len(), 3);
    let ids = record_ids(&batch);
    let p = &pubs[0];
    let h = p.props.headers.clone().unwrap();
    assert!(
        p.exchange == "ex"
            && p.key == "r.a.k"
            && p.mandatory
            && p.body == b"v1"
            && p.props.message_id == ids[0]
            && p.props.delivery_mode == 2
            && h.get("fit-key") == Some(&FieldValue::Str("k".to_owned()))
            && h.get("fit-op") == Some(&FieldValue::Str("insert".to_owned()))
            && p.props.content_type == "application/json"
            && p.props.timestamp == Some(5),
        "{p:?}"
    );
    assert_eq!(pubs[1].key, r#"r.b.{"id":2}"#);
    assert_eq!(
        pubs[1].props.headers.as_ref().unwrap().get("fit-key"),
        Some(&FieldValue::Str(r#"{"id":2}"#.to_owned()))
    );
    assert!(
        pubs[2]
            .props
            .headers
            .as_ref()
            .unwrap()
            .get("fit-key")
            .is_none()
            && pubs[2].key == "r.c."
    );
    // A nack fails from its record; a return fails its record for good.
    let s = sink_of(&b, r#", "routing_key": "{key}""#);
    let recs = |keys: &[&str]| -> Vec<Arc<Record>> {
        keys.iter()
            .map(|k| {
                rec(
                    "n",
                    Op::Insert,
                    Value::String((*k).to_owned()),
                    Value::Null,
                    None,
                )
            })
            .collect()
    };
    let e = s
        .write(&ctx, &recs(&["c", "nack", "unroutable"]))
        .unwrap_err();
    assert!(e.index == Some(1) && !e.permanent, "{e:?}");
    let e = s
        .write(&ctx, &recs(&["c", "unroutable", "nack"]))
        .unwrap_err();
    assert!(
        e.index == Some(1) && e.permanent && e.error.contains("no queue"),
        "{e:?}"
    );
    // A routing key too long: the record, for good.
    let e = s.write(&ctx, &recs(&["c", &"n".repeat(300)])).unwrap_err();
    assert!(e.index == Some(1) && e.permanent, "{e:?}");
    // A connection lost is made again.
    b.conn().close();
    std::thread::sleep(Duration::from_millis(20));
    let _ = s.write(&ctx, &recs(&["c"]));
    s.write(&ctx, &recs(&["c"])).unwrap();
}

#[test]
fn sink_options() {
    let b = Broker::new();
    let s = sink_of(&b, r#", "transient": true, "unroutable": "drop""#);
    let mut r = Record::default();
    r.namespace = "q".to_owned();
    r.op = Some(Op::Insert);
    s.write(&Ctx::new(), &[Arc::new(r)]).unwrap();
    let p = &b.snapshot().0[0];
    assert!(
        p.key == "q" && p.exchange.is_empty() && !p.mandatory && p.props.delivery_mode == 1,
        "{p:?}"
    );
}

#[test]
fn provision() {
    let mem = r#"{"module": "memory"}"#;
    let gen_src = r#"{"module": "generate"}"#;
    for (src, snk, want) in [
        (
            r#"{"module": "rabbitmq", "params": {"queues": ["q"]}}"#,
            mem,
            "addresses",
        ),
        (
            r#"{"module": "rabbitmq", "params": {"addresses": ["h"], "username": "u", "password_env": "P", "queues": ["q"]}}"#,
            mem,
            "not a host and port",
        ),
        (
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "queues": ["q"]}}"#,
            mem,
            "PLAIN needs username",
        ),
        (
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "username": "u", "password_env": "1x", "queues": ["q"]}}"#,
            mem,
            "environment variable",
        ),
        (
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "auth": "EXTERNAL", "queues": ["q"]}}"#,
            mem,
            "EXTERNAL needs tls",
        ),
        (
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "auth": "NTLM", "queues": ["q"]}}"#,
            mem,
            "not PLAIN or EXTERNAL",
        ),
        (
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "username": "u", "password_env": "P", "ca_file": "x", "queues": ["q"]}}"#,
            mem,
            "needs tls",
        ),
        (
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "username": "u", "password_env": "P"}}"#,
            mem,
            "no queues or streams",
        ),
        (
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "username": "u", "password_env": "P", "queues": ["q"], "streams": ["q"]}}"#,
            mem,
            "named twice",
        ),
        (
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "username": "u", "password_env": "P", "queues": ["q"], "prefetch": 70000}}"#,
            mem,
            "prefetch",
        ),
        (
            gen_src,
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "username": "u", "password_env": "P", "routing_key": "{other}"}}"#,
            "{namespace} and {key}",
        ),
        (
            gen_src,
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "username": "u", "password_env": "P", "unroutable": "keep"}}"#,
            "is not one of",
        ),
        (
            gen_src,
            r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "username": "u", "password_env": "P", "bogus": 1}}"#,
            "bogus",
        ),
    ] {
        let got = config_error(src, snk);
        assert!(got.contains(want), "{src} {snk}: {got:?}, want {want:?}");
    }
    // The password's variable unset: refused when the module loads.
    let c = conf(
        r#"{"module": "rabbitmq", "params": {"addresses": ["h:1"], "username": "u", "password_env": "AKIT_TEST_RABBIT_UNSET", "queues": ["q"]}}"#,
        mem,
    );
    let SourceConf::Rabbitmq(s) = &c.pipelines[0].source else {
        panic!()
    };
    let e = crate::source(s, &Registry::standard()).unwrap_err();
    assert!(e.contains("not set"), "{e}");
}

#[test]
fn values() {
    let t = table(&[
        ("b", FieldValue::Bool(true)),
        ("i8", FieldValue::I8(-1)),
        ("u32", FieldValue::U32(5)),
        ("f32", FieldValue::F32(1.5)),
        (
            "d",
            FieldValue::Decimal {
                scale: 2,
                value: -5,
            },
        ),
        ("s", FieldValue::Str("x".to_owned())),
        ("t", FieldValue::Timestamp(1)),
        (
            "a",
            FieldValue::Array(vec![FieldValue::Str("y".to_owned()), FieldValue::Void]),
        ),
        (
            "m",
            FieldValue::Table(table(&[("k", FieldValue::Str("v".to_owned()))])),
        ),
    ]);
    let v = crate::table(&t);
    assert_eq!(v.get("b"), Some(&Value::Bool(true)));
    assert_eq!(v.get("i8"), Some(&Value::Int(-1)));
    assert_eq!(v.get("u32"), Some(&Value::Int(5)));
    assert_eq!(v.get("f32"), Some(&Value::Float(1.5)));
    assert_eq!(v.get("d"), Some(&Value::Decimal("-0.05".to_owned())));
    assert_eq!(v.get("t"), Some(&Value::Time(Time::utc(1, 0))));
    assert!(matches!(v.get("a"), Some(Value::Array(a)) if a.len() == 2 && a[1] == Value::Null));
    assert!(matches!(v.get("m"), Some(Value::Map(_))));
    assert_eq!(crate::decimal(0, 12), "12");
    assert_eq!(crate::decimal(3, 12345), "12.345");
}
