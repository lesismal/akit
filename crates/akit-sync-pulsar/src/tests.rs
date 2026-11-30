//! fit's `sync/pulsar` connector tests (`pulsar_test.go`), ported, against the in-memory Pulsar
//! (`fake.rs`): the source and the sink as their config makes them.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{
    Codec, Ctx, Field, Kind as VKind, Op, Record, Registry, Run, Sink, Source, Time, Value,
};

use crate::fake::{Fake, FakeConsumer, err};
use crate::sink::{STORED_WINDOW, SinkProducer, java_string_hash};
use crate::source::{AckPart, MsgId, ack_part, marshal, unmarshal};
use crate::wire::{Compression, KeyValue, LATEST_ID, ProducerMessage};
use crate::{PulsarSink, PulsarSource, codec};

const TOPIC_T: &str = "persistent://public/default/t";
const TOPIC_P: &str = "persistent://public/default/p";
const PART0: &str = "persistent://public/default/p-partition-0";
const PART1: &str = "persistent://public/default/p-partition-1";

fn conf(source: &str, sink: &str) -> Result<akit_config::sync::Sync, String> {
    akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {source}, "sinks": [{{"name": "s", "sink": {sink}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())
    .map(|c| c.sync.unwrap())
}

fn source_conf(params: &str) -> akit_config::sync::PulsarSource {
    let c = conf(
        &format!(r#"{{"module": "pulsar", "params": {{"url": "pulsar://broker:6650"{params}}}}}"#),
        r#"{"module": "memory"}"#,
    )
    .unwrap();
    let SourceConf::Pulsar(k) = &c.pipelines[0].source else {
        panic!()
    };
    k.clone()
}

fn sink_conf(params: &str) -> akit_config::sync::PulsarSink {
    let c = conf(
        r#"{"module": "generate"}"#,
        &format!(r#"{{"module": "pulsar", "params": {{"url": "pulsar://broker:6650"{params}}}}}"#),
    )
    .unwrap();
    let SinkModule::Pulsar(k) = &c.pipelines[0].sinks[0].sink else {
        panic!()
    };
    k.clone()
}

fn source_with(f: &Arc<Fake>, params: &str, cd: Option<Arc<dyn Codec>>) -> PulsarSource {
    let k = source_conf(params);
    let cd = cd.unwrap_or_else(|| codec(k.codec.as_ref(), &Registry::standard()).unwrap());
    PulsarSource::new(k, f.dialer(), cd).unwrap()
}

fn source(f: &Arc<Fake>, params: &str) -> PulsarSource {
    source_with(f, params, None)
}

fn sink_with(f: &Arc<Fake>, params: &str, cd: Option<Arc<dyn Codec>>) -> PulsarSink {
    let k = sink_conf(params);
    let cd = cd.unwrap_or_else(|| codec(k.codec.as_ref(), &Registry::standard()).unwrap());
    PulsarSink::new(k, f.dialer(), cd).unwrap()
}

fn sink(f: &Arc<Fake>, params: &str) -> PulsarSink {
    sink_with(f, params, None)
}

fn pm(key: &str, value: &str) -> ProducerMessage {
    ProducerMessage {
        key: (!key.is_empty()).then(|| key.as_bytes().to_vec()),
        payload: value.as_bytes().to_vec(),
        ..ProducerMessage::default()
    }
}

/// Runs a source until it ends, or until it has `n` records (then stopped); the records.
fn collect(
    s: &dyn Source,
    from: Option<&str>,
    once: bool,
    n: usize,
) -> Result<Vec<Record>, String> {
    let got = Mutex::new(Vec::new());
    let emit = |r: Record| {
        let mut g = got.lock().unwrap();
        g.push(r);
        if n > 0 && g.len() >= n {
            Err(akit_sync::Stopped)
        } else {
            Ok(())
        }
    };
    let run = Run::new(from.map(str::to_owned), once, "p", &emit);
    let res = s.run(&Ctx::new(), &run);
    let got = got.into_inner().unwrap();
    if n > 0 && got.len() >= n {
        return Ok(got);
    }
    res.map(|()| got)
}

/// The position of the last record that has one.
fn last_position(recs: &[Record]) -> String {
    recs.iter()
        .filter_map(|r| r.position.clone())
        .next_back()
        .unwrap()
}

fn get<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    v.get(name)
}

fn id(ledger: i64, entry: i64, batch: i32) -> MsgId {
    MsgId {
        ledger,
        entry,
        batch,
    }
}

fn position(pairs: &[(&str, MsgId)]) -> String {
    marshal(&pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect())
}

/// fit's TestProvision, the parts the connector checks when it loads (the params' own checks
/// are akit-config's).
#[test]
fn provision() {
    let dir = std::env::temp_dir().join(format!("akit-pulsar-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ca = dir.join("ca.pem");
    std::fs::write(&ca, "not a certificate").unwrap();
    let ca = ca.display().to_string();
    let none = dir.join("none").display().to_string();
    let r = Registry::standard();
    let raw = |params: &str| {
        let c = conf(
            &format!(r#"{{"module": "pulsar", "params": {{{params}}}}}"#),
            r#"{"module": "memory"}"#,
        )
        .unwrap();
        let SourceConf::Pulsar(k) = &c.pipelines[0].source else {
            panic!()
        };
        k.clone()
    };
    for params in [
        r#""url": "pulsar://b", "topics": ["a"], "token_env": "AKIT_TEST_PULSAR_UNSET""#.to_owned(),
        format!(r#""url": "pulsar+ssl://b", "topics": ["a"], "ca_file": "{ca}""#),
        format!(r#""url": "pulsar+ssl://b", "topics": ["a"], "ca_file": "{none}""#),
        format!(
            r#""url": "pulsar+ssl://b", "topics": ["a"], "cert_file": "{ca}", "key_file": "{ca}""#
        ),
    ] {
        assert!(crate::source(&raw(&params), &r).is_err(), "{params} loaded");
    }
    // The token from its variable, the TLS settings, the topics in full.
    let k = raw(
        r#""url": "pulsar+ssl://b", "topics": ["a", "x/y/b", "non-persistent://x/y/c"], "token_env": "PATH", "server_name": "n", "timeout": "5s", "codec": {"module": "json"}"#,
    );
    let cfg = crate::config(&k.conn).unwrap();
    assert_eq!(cfg.token, std::env::var("PATH").unwrap());
    assert!(cfg.tls.is_some());
    assert_eq!(
        (cfg.server_name.as_str(), cfg.request_timeout),
        ("n", Duration::from_secs(5))
    );
    let s = crate::source(&k, &r).unwrap();
    assert_eq!(
        s.topics,
        [
            "persistent://public/default/a",
            "persistent://x/y/b",
            "non-persistent://x/y/c"
        ]
    );
    let k = sink_conf(
        r#", "compression": "zstd", "topic": "x-{namespace}", "max_batch_bytes": 10, "max_batch_messages": 2"#,
    );
    let s = crate::sink(&k, &r).unwrap();
    assert_eq!(s.compression, Compression::Zstd);
    assert_eq!((k.max_batch_bytes(), k.max_batch_messages()), (10, 2));
    let s = crate::sink(&sink_conf(""), &r).unwrap();
    assert_eq!(s.compression, Compression::Lz4);
    // The registry makes them of their config.
    let _ = crate::register(Registry::standard());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn source_reader() {
    let f = Fake::new();
    f.st().partitions.insert(TOPIC_P.into(), 2);
    f.add(PART0, "x", &[pm("k0", "a"), pm("k1", "b")]);
    f.add(PART1, "x", &[pm("", "c")]);
    f.add(
        PART0,
        "x",
        &[ProducerMessage {
            key: Some(b"gone".to_vec()),
            null: true,
            ..ProducerMessage::default()
        }],
    );
    // No key: nothing.
    f.add(
        PART0,
        "x",
        &[ProducerMessage {
            null: true,
            ..ProducerMessage::default()
        }],
    );
    f.add(
        TOPIC_T,
        "x",
        &[ProducerMessage {
            key: Some(vec![0xff]),
            payload: b"bin".to_vec(),
            properties: vec![KeyValue::new("h", "v")],
            event_time: 5000,
            ..ProducerMessage::default()
        }],
    );
    let s = source(&f, r#", "topics": ["p", "t"]"#);
    let recs = collect(&s, None, false, 5).unwrap();
    let (mut del, mut bin) = (0, 0);
    for r in &recs {
        assert_eq!(r.source, "pulsar", "{r:?}");
        if r.op == Some(Op::Delete) {
            del += 1;
            assert_eq!((r.key.text(), r.namespace.as_str()), ("gone", "p"), "{r:?}");
        }
        if r.key.kind() == VKind::Bytes {
            bin += 1;
            let props = get(&r.after, "properties").unwrap();
            assert_eq!(get(props, "h").unwrap().text(), "v");
            assert_eq!(r.namespace, "t");
            assert_eq!(r.commit_time, Some(Time::utc(5, 0)));
            assert!(get(&r.after, "event_time").is_some(), "no event_time");
        }
        if r.op == Some(Op::Message) {
            assert!(
                get(&r.after, "topic")
                    .unwrap()
                    .text()
                    .starts_with("persistent://"),
                "{r:?}"
            );
        }
    }
    assert_eq!((del, bin), (1, 1));
    let from = last_position(&recs);
    let pos = unmarshal(&from).unwrap();
    assert_eq!(pos[PART0], id(1, 2, -1), "{from}");
    assert_eq!(pos[PART1], id(1, 0, -1));
    assert_eq!(pos[TOPIC_T], id(1, 0, -1));
    // From the checkpoint: nothing more, then one added.
    f.add(PART1, "x", &[pm("n", "new")]);
    let recs = collect(&s, Some(&from), false, 1).unwrap();
    assert_eq!((recs.len(), recs[0].key.text()), (1, "n"));
    // From the middle of a batch: the rest of it.
    let mid = position(&[(PART0, id(1, 0, 0))]);
    let recs = collect(&s, Some(&mid), false, 1).unwrap();
    assert_eq!(recs[0].key.text(), "k1");
    // start latest: only what comes after, the start saved.
    let s = source(&f, r#", "topics": ["t"], "start": "latest""#);
    let f2 = Arc::clone(&f);
    let h = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        f2.add(TOPIC_T, "x", &[pm("late", "z")]);
    });
    let saved = Mutex::new(String::new());
    let start = |p: &str| {
        *saved.lock().unwrap() = p.to_owned();
        Ok(())
    };
    let got = Mutex::new(Vec::new());
    let emit = |r: Record| {
        got.lock().unwrap().push(r);
        Err(akit_sync::Stopped)
    };
    let run = Run::new(None, false, "p", &emit).with_start(&start);
    let _ = s.run(&Ctx::new(), &run);
    h.join().unwrap();
    assert_eq!(got.lock().unwrap()[0].key.text(), "late");
    assert_eq!(
        unmarshal(&saved.lock().unwrap()).unwrap()[TOPIC_T],
        id(1, 0, -1)
    );
}

#[test]
fn source_once() {
    let f = Fake::new();
    f.st().partitions.insert(TOPIC_P.into(), 2);
    f.add(PART0, "x", &[pm("a", "1"), pm("b", "2")]);
    f.add(PART0, "x", &[pm("c", "3")]);
    let s = source(&f, r#", "topics": ["p"]"#);
    let f2 = Arc::clone(&f);
    // Added once the job's end of part0 is read: not read.
    f.st().on_last = Some(Arc::new(move |part: &str| {
        if part == PART0 {
            f2.add(PART0, "x", &[pm("late", "4")]);
        }
    }));
    let recs = collect(&s, None, true, 0).unwrap();
    assert_eq!(recs.len(), 3);
    f.st().on_last = None;
    // A checkpoint at the end: done at once.
    let f2 = Fake::new();
    f2.add(TOPIC_T, "x", &[pm("a", "1")]);
    let s = source(&f2, r#", "topics": ["t"]"#);
    let at = position(&[(TOPIC_T, id(1, 0, -1))]);
    assert_eq!(collect(&s, Some(&at), true, 0).unwrap().len(), 0);
    // A batch whose end is in the job: read to its last message.
    let f3 = Fake::new();
    f3.add(TOPIC_T, "x", &[pm("a", "1"), pm("b", "2")]);
    let s = source(&f3, r#", "topics": ["t"]"#);
    assert_eq!(collect(&s, None, true, 0).unwrap().len(), 2);
    f3.st().last_err = Some(err("no last"));
    assert!(collect(&s, None, true, 0).is_err());
}

#[test]
fn source_subscription() {
    let f = Fake::new();
    f.add(TOPIC_T, "x", &[pm("a", "1"), pm("b", "2")]);
    f.add(TOPIC_T, "x", &[pm("c", "3")]);
    let s = Arc::new(source(
        &f,
        r#", "topics": ["t"], "mode": "subscription", "subscription": "sub", "subscription_type": "failover""#,
    ));
    let ctx = Ctx::new();
    let (tx, rx) = mpsc::channel::<Record>();
    let (s2, ctx2) = (Arc::clone(&s), ctx.clone());
    let h = std::thread::spawn(move || {
        let tx = Mutex::new(tx);
        let emit = |r: Record| {
            tx.lock().unwrap().send(r).unwrap();
            Ok(())
        };
        let run = Run::new(None, false, "p", &emit);
        s2.run(&ctx2, &run)
    });
    let recs: Vec<Record> = (0..3)
        .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
        .collect();
    let wait_acks = |n: usize| {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if f.st().acks.len() >= n {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("not {n} acks: {:?}", f.st().acks);
    };
    // Acknowledged in the middle of a batch: the entry before it, none here; then the whole of
    // the first entry, then the second.
    s.acknowledged(recs[0].position.as_deref().unwrap());
    s.acknowledged("not json");
    s.acknowledged(recs[1].position.as_deref().unwrap());
    wait_acks(1);
    // Again: nothing new.
    s.acknowledged(recs[1].position.as_deref().unwrap());
    s.acknowledged(recs[2].position.as_deref().unwrap());
    wait_acks(2);
    ctx.cancel();
    assert!(h.join().unwrap().is_err());
    {
        let st = f.st();
        assert_eq!(st.acks.len(), 2, "{:?}", st.acks);
        assert_eq!((st.acks[0].entry, st.acks[1].entry), (0, 1));
    }
    // A late acknowledgement, the run ended: sent on its consumers, once.
    f.add(TOPIC_T, "x", &[pm("late", "9")]);
    let late = position(&[(TOPIC_T, id(1, 2, -1))]);
    s.acknowledged(&late);
    s.acknowledged(&late);
    {
        let mut st = f.st();
        assert_eq!(st.acks.len(), 3, "{:?}", st.acks);
        assert_eq!(st.acks[2].entry, 2);
        // A restart: the checkpoint acknowledged again, and passed over.
        st.acked.clear();
        st.acks.clear();
    }
    let mid = position(&[(TOPIC_T, id(1, 1, -1))]);
    f.add(TOPIC_T, "x", &[pm("d", "4")]);
    let out = collect(s.as_ref(), Some(&mid), false, 1).unwrap();
    assert_eq!(out[0].key.text(), "late", "{out:?}");
    {
        let st = f.st();
        assert_eq!(st.acks.len(), 1, "{:?}", st.acks);
        assert_eq!(st.acks[0].entry, 1);
    }
    // An acknowledgement that fails stops the run.
    f.st().ack_err = Some(err("ack lost"));
    let at = position(&[(TOPIC_T, id(1, 3, -1))]);
    let e = collect(s.as_ref(), Some(&at), false, 0).unwrap_err();
    assert!(e.contains("ack lost"), "{e}");
    // A batch read in part: the entry before it.
    f.st().ack_err = None;
    let mut p = AckPart {
        name: "x".into(),
        cs: Arc::new(FakeConsumer::of(&f)),
        acked: None,
    };
    ack_part(&mut p, id(1, 5, 2)).unwrap();
    assert_eq!(p.acked.unwrap().entry, 4);
    // The first entry read in part: nothing yet.
    let mut p0 = AckPart {
        name: "x".into(),
        cs: Arc::new(FakeConsumer::of(&f)),
        acked: None,
    };
    ack_part(&mut p0, id(1, 0, 1)).unwrap();
    assert!(p0.acked.is_none());
    // Mode reader ignores acknowledgements.
    let r = source(&f, r#", "topics": ["t"]"#);
    collect(&r, None, true, 0).unwrap();
    let before = f.st().acks.len();
    r.acknowledged(&at);
    assert_eq!(f.st().acks.len(), before);
}

/// Decodes each value into two records, or fails on "bad".
struct TwoCodec;

impl Codec for TwoCodec {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        if data == b"bad" {
            return Err("bad value".into());
        }
        for _ in 0..2 {
            let mut r = Record::default();
            r.op = Some(Op::Insert);
            r.namespace = "db.t".into();
            r.after = Value::Map(vec![Field::new("v", Value::Bytes(data.to_vec()))]);
            emit(r);
        }
        Ok(())
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        for r in recs {
            if r.op == Some(Op::Update) {
                return Err("no updates".into());
            }
            match r.after.get("v") {
                Some(Value::Bytes(v)) => b.extend(v),
                Some(Value::String(v)) => b.extend(v.as_bytes()),
                _ => {}
            }
        }
        Ok(())
    }
}

#[test]
fn source_decode() {
    let f = Fake::new();
    f.add(
        TOPIC_T,
        "x",
        &[
            pm("k", "row"),
            pm("", "bad"),
            ProducerMessage {
                key: Some(b"d".to_vec()),
                null: true,
                ..ProducerMessage::default()
            },
        ],
    );
    let s = source_with(
        &f,
        r#", "topics": ["t"], "metadata_field": "_meta", "tombstones": "skip""#,
        Some(Arc::new(TwoCodec)),
    );
    let recs = collect(&s, None, false, 3).unwrap();
    assert_eq!(recs.len(), 3);
    assert!(recs[0].tx.first && recs[1].tx.last && !recs[0].tx.id.is_empty());
    assert_eq!(recs[0].namespace, "db.t");
    assert!(recs[0].position.is_none() && recs[1].position.is_some());
    assert_eq!(
        get(&recs[0].after, "_meta").map(Value::kind),
        Some(VKind::Map)
    );
    assert_eq!(get(&recs[2].after, "error").unwrap().text(), "bad value");
    assert!(recs[2].tx.id.is_empty());
    // Each record is named by its partition, message ID and place in its message, whatever
    // the position.
    let (o0, o1, o2) = (&recs[0].origin, &recs[1].origin, &recs[2].origin);
    assert!(!o0.stream.is_empty() && o0.stream == o1.stream);
    assert_eq!(o0.n[..3], o1.n[..3]);
    assert_eq!((o0.n[3], o1.n[3]), (0, 1));
    assert_ne!(o2.n[..3], o0.n[..3]);
    assert!(get(&recs[2].after, "message_id").is_some());
    let s = source(&f, r#", "topics": ["t"], "namespace": "ns""#);
    let recs = collect(&s, None, false, 3).unwrap();
    assert_eq!(recs[0].namespace, "ns");
    assert_eq!(recs[2].op, Some(Op::Delete));
}

#[test]
fn source_errors() {
    let f = Fake::new();
    f.add(TOPIC_T, "x", &[pm("a", "1")]);
    let s = source(&f, r#", "topics": ["t"]"#);
    for (name, set) in [
        (
            "dial",
            (|st: &mut crate::fake::FState| st.dial_err = Some(err("no route")))
                as fn(&mut crate::fake::FState),
        ),
        ("metadata", |st| st.meta_err = Some(err("no metadata"))),
        ("subscribe", |st| st.sub_err = Some(err("no subscription"))),
        ("receive", |st| st.recv_err = Some(err("connection lost"))),
    ] {
        {
            let mut st = f.st();
            st.dial_err = None;
            st.meta_err = None;
            st.sub_err = None;
            st.recv_err = None;
            set(&mut st);
        }
        s.drop_client();
        assert!(collect(&s, None, false, 0).is_err(), "{name}: no error");
    }
    let f = Fake::new();
    f.add(TOPIC_T, "x", &[pm("a", "1")]);
    let s = source(&f, r#", "topics": ["t"]"#);
    assert!(
        collect(&s, Some("{"), false, 0).is_err(),
        "a bad checkpoint"
    );
    assert!(collect(&s, Some(r#"{"ids": 3}"#), false, 0).is_err());
    assert!(collect(&s, Some(r#"{"ids": {"x": {"ledger": "a"}}}"#), false, 0).is_err());
    let emit = |_: Record| Err(akit_sync::Stopped);
    let e = s
        .run(&Ctx::new(), &Run::new(None, false, "p", &emit))
        .unwrap_err();
    assert_eq!(e, akit_sync::Stopped.to_string());
    s.test(&Ctx::new()).unwrap();
    f.st().meta_err = Some(err("denied"));
    assert!(s.test(&Ctx::new()).is_err(), "tested");
    f.st().dial_err = Some(err("no route"));
    assert!(s.test(&Ctx::new()).is_err(), "tested");
    // A stopped pipeline ends the run.
    f.st().dial_err = None;
    f.st().meta_err = None;
    let ctx = Ctx::new();
    ctx.cancel();
    let emit = |_: Record| Ok(());
    assert!(s.run(&ctx, &Run::new(None, false, "p", &emit)).is_err());
}

#[test]
fn source_partitions_added() {
    let f = Fake::new();
    f.st().partitions.insert(TOPIC_P.into(), 1);
    f.add(PART0, "x", &[pm("a", "1")]);
    let mut s = source(&f, r#", "topics": ["p", "t"]"#);
    s.partitions_every = Duration::from_millis(10);
    let f2 = Arc::clone(&f);
    let h = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        f2.st().partitions.insert(TOPIC_P.into(), 2);
        f2.add(PART1, "x", &[pm("b", "2")]);
    });
    let recs = collect(&s, None, false, 2).unwrap();
    h.join().unwrap();
    assert_eq!(recs[1].key.text(), "b");
    // The check failing stops the run.
    let f2 = Arc::clone(&f);
    let h = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        f2.st().meta_err = Some(err("gone"));
    });
    assert!(collect(&s, None, false, 0).is_err(), "no error");
    h.join().unwrap();
}

#[test]
fn source_lag() {
    let f = Fake::new();
    f.add(TOPIC_T, "x", &[pm("a", "1")]);
    f.add(TOPIC_T, "x", &[pm("b", "2")]);
    let s = source(
        &f,
        r#", "topics": ["t"], "mode": "subscription", "subscription": "sub""#,
    );
    // The backlog once the messages are taken: the run stopped once it is reported.
    let ctx = Ctx::new();
    let lags = Mutex::new(Vec::new());
    let lag = |l: akit_sync::SourceLag| {
        lags.lock().unwrap().push(l);
        ctx.cancel();
    };
    let emit = |_: Record| Ok(());
    assert!(
        s.run(&ctx, &Run::new(None, false, "p", &emit).with_lag(&lag))
            .is_err()
    );
    let lags = lags.into_inner().unwrap();
    assert_eq!(lags.len(), 1, "{lags:?}");
    assert_eq!(
        (lags[0].behind, lags[0].unit.as_str()),
        (0, akit_sync::LAG_MESSAGES)
    );
    assert_eq!(f.st().stats, 1);
}

#[test]
fn positions_of_nothing() {
    // A message that makes no records moves the position all the same.
    let f = Fake::new();
    f.add(
        TOPIC_T,
        "x",
        &[ProducerMessage {
            null: true,
            ..ProducerMessage::default()
        }],
    );
    f.add(TOPIC_T, "x", &[pm("a", "1")]);
    let s = source(&f, r#", "topics": ["t"]"#);
    let positions = Mutex::new(Vec::new());
    let pf = |p: &mut dyn FnMut() -> String| {
        positions.lock().unwrap().push(p());
        Ok(())
    };
    let emit = |_: Record| Err(akit_sync::Stopped);
    let _ = s.run(
        &Ctx::new(),
        &Run::new(None, false, "p", &emit).with_positions(&pf),
    );
    let positions = positions.into_inner().unwrap();
    assert_eq!(positions.len(), 1);
    assert_eq!(unmarshal(&positions[0]).unwrap()[TOPIC_T], id(1, 0, -1));
}

#[test]
fn java_hash() {
    let java_ref = |s: &str| {
        let mut h: i32 = 0;
        for c in s.bytes() {
            h = h.wrapping_mul(31).wrapping_add(i32::from(c));
        }
        h & 0x7fff_ffff
    };
    for (s, want) in [
        ("", 0),
        ("key", 106_079),
        ("hello", 99_162_322),
        ("ü", 252),
        ("𝄞", 1_772_394),
        (
            "a long key that overflows",
            java_ref("a long key that overflows"),
        ),
    ] {
        assert_eq!(java_string_hash(s), want, "{s:?}");
    }
}

fn rec(ns: &str, op: Op, key: Value, after: Value, pos: Option<&str>) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = ns.into();
    r.op = Some(op);
    r.key = key;
    r.after = after;
    r.position = pos.map(str::to_owned);
    Arc::new(r)
}

fn value(v: Value) -> Value {
    Value::Map(vec![Field::new("value", v)])
}

#[test]
fn sink_writes() {
    let f = Fake::new();
    f.st().partitions.insert(TOPIC_P.into(), 3);
    let s = sink(&f, r#", "topic": "{namespace}", "max_batch_messages": 2"#);
    let key = || Value::String("key".into());
    let mut t0 = Record::default();
    t0.namespace = "t".into();
    t0.op = Some(Op::Insert);
    t0.after = value(Value::Bytes(vec![1]));
    t0.commit_time = Some(Time::utc(0, 77_000_000));
    let mut t1 = Record::default();
    t1.namespace = "t".into();
    t1.op = Some(Op::Delete);
    t1.before = Value::Map(Vec::new());
    let batch = vec![
        rec(
            "p",
            Op::Insert,
            key(),
            value(Value::String("v1".into())),
            Some(r#"{"n":1}"#),
        ),
        rec(
            "p",
            Op::Insert,
            key(),
            value(Value::String("v2".into())),
            Some(r#"{"n":2}"#),
        ),
        rec(
            "p",
            Op::Insert,
            key(),
            value(Value::String("v3".into())),
            Some(r#"{"n":3}"#),
        ),
        rec(
            "p",
            Op::Delete,
            Value::Map(vec![Field::new("id", Value::Int(1))]),
            Value::Null,
            Some(r#"{"n":4}"#),
        ),
        Arc::new(t0),
        Arc::new(t1),
    ];
    let ctx = Ctx::new();
    s.write(&ctx, &batch).unwrap();
    // "key" hashes to 106079, partition 2 of 3: two batches, by max_batch_messages.
    let part2 = format!("{TOPIC_P}-partition-2");
    let base = f.count(&part2);
    {
        let st = f.st();
        let keyed = st.logs[&part2]
            .iter()
            .filter(|m| m.key.as_deref() == Some(&b"key"[..]))
            .count();
        assert!(keyed == 3 && st.entries[&part2] >= 2, "{:?}", st.entries);
        let m = &st.logs[&part2][0];
        assert_eq!(m.payload.as_deref(), Some(&b"v1"[..]));
        assert_eq!(m.producer_name, "fit-sync");
        assert_eq!(m.properties[0].key, "fit-id");
        assert_eq!(m.properties[0].value.len(), 32);
        // {"id":1} as JSON: a tombstone.
        let mut n = 0;
        for p in [PART0, PART1, part2.as_str()] {
            for m in st.logs.get(p).into_iter().flatten() {
                if m.key.as_deref() == Some(&br#"{"id":1}"#[..]) {
                    n += 1;
                    assert!(m.payload.is_none(), "{m:?}");
                }
            }
        }
        assert_eq!(n, 1);
        let t = &st.logs[TOPIC_T];
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].event_time, 77);
        assert!(t[1].payload.is_some());
    }
    // Written again: nothing more stored.
    s.write(&ctx, &batch).unwrap();
    assert_eq!(
        (f.count(&part2), f.count(TOPIC_T)),
        (base, 2),
        "stored twice"
    );
    // A sink made anew reads back what its producer stored last.
    let s2 = sink(&f, r#", "max_batch_messages": 2"#);
    s2.write(&ctx, &batch[1..]).unwrap();
    assert_eq!(f.count(&part2), base, "stored again");
    // But not what another producer stored, nor with dedup off.
    let s3 = sink(&f, r#", "producer_name": "other""#);
    s3.write(&ctx, &batch[2..3]).unwrap();
    let s4 = sink(
        &f,
        r#", "dedup": "off", "deletes": "encode", "topic": "fixed""#,
    );
    s4.write(&ctx, &batch[3..4]).unwrap();
    assert_eq!(f.count(&part2), base + 1);
    assert_eq!(f.count("persistent://public/default/fixed"), 1);
    s4.test(&ctx).unwrap();
    s.test(&ctx).unwrap();
    // The read-back of a topic the producer has nothing in yet, and of one whose last entry is
    // a single message.
    f.add(
        PART1,
        "fit-sync",
        &[ProducerMessage {
            payload: b"x".to_vec(),
            properties: vec![KeyValue::new("other", "1")],
            ..ProducerMessage::default()
        }],
    );
    let s5 = sink(&f, r#", "topic": "fresh""#);
    s5.write(&ctx, &batch[4..5]).unwrap();
    drop(s5);
}

#[test]
fn sink_errors() {
    let ctx = Ctx::new();
    let r = rec(
        "t",
        Op::Insert,
        Value::Null,
        Value::Map(vec![Field::new("v", Value::String("x".into()))]),
        None,
    );
    let f = Fake::new();
    let s = sink(&f, "");
    // A topic Pulsar does not take: permanent.
    let e = s
        .write(
            &ctx,
            &[rec("a b", Op::Insert, Value::Null, Value::Null, None)],
        )
        .unwrap_err();
    assert!(e.permanent && e.index.is_none(), "{e}");
    // A key JSON cannot write.
    let e = s
        .write(
            &ctx,
            &[rec(
                "t",
                Op::Insert,
                Value::Map(vec![Field::new("f", Value::Float(f64::NAN))]),
                Value::Null,
                None,
            )],
        )
        .unwrap_err();
    assert!(e.permanent, "{e}");
    let s = sink_with(&f, "", Some(Arc::new(TwoCodec)));
    let e = s
        .write(
            &ctx,
            &[
                Arc::clone(&r),
                rec("t", Op::Update, Value::Null, Value::Null, None),
            ],
        )
        .unwrap_err();
    assert!(e.permanent && e.index == Some(1), "{e}");
    type Set = Box<dyn Fn(&Arc<Fake>)>;
    let cases: Vec<(&str, Set)> = vec![
        (
            "dial",
            Box::new(|f| f.st().dial_err = Some(err("no route"))),
        ),
        (
            "metadata",
            Box::new(|f| f.st().meta_err = Some(err("no metadata"))),
        ),
        (
            "producer",
            Box::new(|f| f.st().producer_err = Some(err("busy"))),
        ),
        (
            "subscribe",
            Box::new(|f| f.st().sub_err = Some(err("denied"))),
        ),
        ("last", Box::new(|f| f.st().last_err = Some(err("no last")))),
        (
            "read back",
            Box::new(|f| {
                // The last entry never comes.
                let f2 = Arc::clone(f);
                f.st().on_subscribe = Some(Arc::new(move |_, o| {
                    if o.start.is_some_and(|s| s.ledger != LATEST_ID.ledger) {
                        f2.st().recv_err = Some(err("lost"));
                    }
                    None
                }));
            }),
        ),
        (
            "second subscribe",
            Box::new(|f| {
                f.st().on_subscribe = Some(Arc::new(|_, o| {
                    o.start
                        .is_some_and(|s| s.ledger != LATEST_ID.ledger)
                        .then(|| err("denied"))
                }));
            }),
        ),
        (
            "send now",
            Box::new(|f| f.st().send_err = Some(Arc::new(|_, _| Some(err("closed"))))),
        ),
        (
            "too large",
            Box::new(|f| {
                f.st().send_err = Some(Arc::new(|_, now| {
                    now.then(|| crate::wire::Error::new(crate::wire::Kind::TooLarge, "too large"))
                }));
            }),
        ),
        (
            "send result",
            Box::new(|f| {
                f.st().send_err = Some(Arc::new(|_, now| (!now).then(|| err("persistence"))));
            }),
        ),
    ];
    for (name, set) in cases {
        let f = Fake::new();
        f.add(TOPIC_T, "fit-sync", &[pm("", "old")]);
        set(&f);
        let s = sink(&f, "");
        let recs = if name == "too large" {
            vec![Arc::clone(&r)]
        } else {
            vec![Arc::clone(&r), Arc::clone(&r)]
        };
        let res = s.write(&ctx, &recs);
        let Err(e) = res else {
            panic!("{name}: no error");
        };
        if name == "too large" {
            assert!(e.permanent, "{name}: {e}");
        }
        if name == "send result" {
            assert_eq!(s.producer_count(), 0, "{name}: the producer kept");
        }
    }
    // A context that ends while the receipts are awaited: the producers dropped.
    let f = Fake::new();
    let s = sink(&f, r#", "dedup": "off""#);
    let done = Ctx::new();
    done.cancel();
    assert!(s.write(&done, &[Arc::clone(&r)]).is_err());
    assert_eq!(s.producer_count(), 0);
    // Tests failing.
    f.st().dial_err = Some(err("no route"));
    assert!(s.test(&ctx).is_err(), "tested");
    f.st().dial_err = None;
    f.st().meta_err = Some(err("denied"));
    let s = sink(&f, r#", "topic": "t""#);
    assert!(s.test(&ctx).is_err(), "tested");
    // A record of a batch failing after others: those before it written first.
    let f = Fake::new();
    let s = sink(&f, "");
    let e = s
        .write(
            &ctx,
            &[
                Arc::clone(&r),
                rec("a b", Op::Insert, Value::Null, Value::Null, None),
            ],
        )
        .unwrap_err();
    assert_eq!(e.index, Some(1));
    assert_eq!(f.count(TOPIC_T), 1);
    s.drop_client();
}

#[test]
fn stored_window() {
    let f = Fake::new();
    let p = crate::fake::FakeApi(Arc::clone(&f));
    let prod = crate::Api::create_producer(&p, &Ctx::new(), "t", "n", Compression::None).unwrap();
    let mut sp = SinkProducer::new_for_test(prod);
    for i in 0..STORED_WINDOW + 2 {
        sp.store(&i.to_string());
    }
    sp.store(&(STORED_WINDOW + 1).to_string());
    assert_eq!(sp.stored.len(), STORED_WINDOW);
    assert!(!sp.stored.contains("0"));
}

#[test]
fn small_parts() {
    // An acknowledgement that fails.
    let f = Fake::new();
    f.st().ack_err = Some(err("lost"));
    let mut p = AckPart {
        name: "x".into(),
        cs: Arc::new(FakeConsumer::of(&f)),
        acked: None,
    };
    assert!(ack_part(&mut p, id(1, 1, -1)).is_err(), "acknowledged");
    // Positions as Go writes and reads them.
    let p = position(&[("b", id(1, 2, -1)), ("a", id(3, 4, 5))]);
    assert_eq!(
        p,
        r#"{"ids":{"a":{"ledger":3,"entry":4,"batch":5},"b":{"ledger":1,"entry":2,"batch":-1}}}"#
    );
    let m = unmarshal(r#"{"IDS": {"a": {"Ledger": 3, "entry": 4, "batch": 5, "x": 1}}, "y": 2}"#)
        .unwrap();
    assert_eq!(m["a"], id(3, 4, 5));
    assert!(unmarshal(r#"{"ids": null}"#).unwrap().is_empty());
    assert!(unmarshal("[]").is_err());
    assert!(unmarshal(r#"{"ids": {"a": {"batch": 99999999999}}}"#).is_err());
}

/// The source and the sink on the real client, against the wire's fake broker: a partitioned
/// topic written twice is stored once (read back over the wire), read back by a reader, then
/// by a subscription acknowledged as the sinks go, and once its run has ended.
#[test]
fn over_the_wire() {
    use crate::wire::fake::{FakeBroker, eventually};
    let b = FakeBroker::new();
    b.state().partitions.insert(TOPIC_P.into(), 2);
    let r = Registry::standard();
    let url = b.url();
    let sink_doc = |extra: &str| {
        let c = conf(
            r#"{"module": "generate"}"#,
            &format!(
                r#"{{"module": "pulsar", "params": {{"url": "{url}", "topic": "p", "compression": "zstd", "timeout": "5s"{extra}}}}}"#
            ),
        )
        .unwrap();
        let SinkModule::Pulsar(k) = &c.pipelines[0].sinks[0].sink else {
            panic!()
        };
        crate::sink(k, &r).unwrap()
    };
    let source_doc = |extra: &str| {
        let c = conf(
            &format!(
                r#"{{"module": "pulsar", "params": {{"url": "{url}", "topics": ["p"], "timeout": "5s"{extra}}}}}"#
            ),
            r#"{"module": "memory"}"#,
        )
        .unwrap();
        let SourceConf::Pulsar(k) = &c.pipelines[0].source else {
            panic!()
        };
        crate::source(k, &r).unwrap()
    };
    let batch: Vec<Arc<Record>> = (1..=3)
        .map(|i| {
            rec(
                "x",
                Op::Insert,
                Value::String(format!("k{i}")),
                value(Value::String(format!("v{i}"))),
                Some(&format!(r#"{{"n":{i}}}"#)),
            )
        })
        .collect();
    let ctx = Ctx::new();
    let total = || {
        (0..2)
            .map(|i| b.entries(&format!("{TOPIC_P}-partition-{i}")))
            .sum::<usize>()
    };
    let s = sink_doc("");
    s.write(&ctx, &batch).unwrap();
    let stored = total();
    assert!(stored >= 1);
    s.write(&ctx, &batch).unwrap();
    assert_eq!(total(), stored, "stored twice");
    drop(s);
    // A sink made anew reads back what its producer stored.
    let s = sink_doc("");
    s.write(&ctx, &batch[1..]).unwrap();
    assert_eq!(total(), stored, "stored again");
    // A reader of every partition.
    let src = source_doc("");
    let recs = collect(&src, None, false, 3).unwrap();
    let mut keys: Vec<&str> = recs.iter().map(|r| r.key.text()).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["k1", "k2", "k3"]);
    assert!(
        recs.iter()
            .all(|r| get(&r.after, "value").is_some() && r.origin.is_set())
    );
    // A subscription, acknowledged as the sinks go, and after its run.
    let src = Arc::new(source_doc(
        r#", "mode": "subscription", "subscription": "sub""#,
    ));
    let (tx, rx) = mpsc::channel::<Record>();
    let (s2, ctx2) = (Arc::clone(&src), ctx.clone());
    let h = std::thread::spawn(move || {
        let tx = Mutex::new(tx);
        let emit = |r: Record| {
            tx.lock().unwrap().send(r).unwrap();
            Ok(())
        };
        s2.run(&ctx2, &Run::new(None, false, "p", &emit))
    });
    let recs: Vec<Record> = (0..3)
        .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
        .collect();
    src.acknowledged(&last_position(&recs));
    eventually("the acknowledgements", || !b.state().acks.is_empty());
    ctx.cancel();
    assert!(h.join().unwrap().is_err());
    let before = b.state().acks.len();
    // A later position acknowledged once the run has ended: its connection's reader sends it.
    let mut ids = unmarshal(&last_position(&recs)).unwrap();
    for v in ids.values_mut() {
        v.entry += 1;
    }
    src.acknowledged(&marshal(&ids));
    eventually("the late acknowledgement", || b.state().acks.len() > before);
    assert!(
        b.state().unexpected.is_empty(),
        "{:?}",
        b.state().unexpected
    );
}
