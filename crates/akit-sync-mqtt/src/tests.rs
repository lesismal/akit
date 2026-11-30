//! fit's `sync/mqtt` connector tests (`source_test.go`, `sink_test.go`, `more_test.go`,
//! `subid_test.go`), ported against the wire's fake broker over loopback TCP: the modules as the
//! config and the registry make them, on an engine of their own.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::panic,
    clippy::too_many_lines
)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{Codec, Ctx, Field, Op, Record, Registry, Run, Sink, Source, Stopped, Time, Value};

use crate::source::{POSITION_RETRY, Position, plain_row};
use crate::wire::fake::{Broker, wait_for};
use crate::wire::{Message, UserProperty, VERSION_311};
use crate::{MqttSink, MqttSource};

const ID: &str = "akit-test";

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids, so the secrets are
/// read from this instead of the process's.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "AKIT_MQTT_TEST_PW" => Some("secret".into()),
        "AKIT_MQTT_TEST_EMPTY" => Some(String::new()),
        other => std::env::var(other).ok(),
    }
}

fn conf(source: &str, sink: &str) -> Result<akit_config::sync::Sync, String> {
    akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {source}, "sinks": [{{"name": "s", "sink": {sink}}}]}}]}}}}"#
        ),
        None,
    )
    .map(|c| c.sync.unwrap())
    .map_err(|e| e.to_string())
}

fn source_conf(params: &str) -> akit_config::sync::MqttSource {
    let c = conf(
        &format!(r#"{{"module": "mqtt", "params": {params}}}"#),
        r#"{"module": "memory"}"#,
    )
    .unwrap();
    let SourceConf::Mqtt(s) = &c.pipelines[0].source else {
        panic!()
    };
    (**s).clone()
}

fn sink_conf(params: &str) -> akit_config::sync::MqttSink {
    let c = conf(
        r#"{"module": "generate"}"#,
        &format!(r#"{{"module": "mqtt", "params": {params}}}"#),
    )
    .unwrap();
    let SinkModule::Mqtt(s) = &c.pipelines[0].sinks[0].sink else {
        panic!()
    };
    (**s).clone()
}

/// The source of `params` (`servers`, `client_id` and `topics` added when left out), as the
/// registry makes it.
fn source(b: &Broker, params: &str) -> Arc<MqttSource> {
    let mut p = format!(r#"{{"servers": ["{}"], "timeout": "3s""#, b.addr());
    if !params.contains("\"client_id\"") {
        p.push_str(&format!(r#", "client_id": "{ID}""#));
    }
    if !params.contains("\"topics\"") {
        p.push_str(r#", "topics": ["t/#"]"#);
    }
    if !params.is_empty() {
        p.push_str(", ");
        p.push_str(params);
    }
    p.push('}');
    Arc::new(crate::source(&source_conf(&p), &Registry::standard()).unwrap())
}

/// The source of `params` with `codec` as its codec.
fn source_with(b: &Broker, params: &str, codec: Arc<dyn Codec>) -> Arc<MqttSource> {
    let p = format!(
        r#"{{"servers": ["{}"], "timeout": "3s", "client_id": "{ID}", "topics": ["t/#"]{params}}}"#,
        b.addr()
    );
    let c = source_conf(&p);
    let cfg = crate::wire_config(&c.conn).unwrap();
    let mut s = MqttSource::new(c, cfg, crate::wire::fake::net(), Some(codec));
    s.now = Some(Time::utc(9, 0));
    Arc::new(s)
}

fn sink(b: &Broker, params: &str) -> Arc<MqttSink> {
    let mut p = format!(r#"{{"servers": ["{}"], "timeout": "3s""#, b.addr());
    if !params.is_empty() {
        p.push_str(", ");
        p.push_str(params);
    }
    p.push('}');
    Arc::new(crate::sink(&sink_conf(&p), &Registry::standard()).unwrap())
}

type StartHook = Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>;
type PositionsHook = Box<dyn Fn(&mut dyn FnMut() -> String) -> Result<(), Stopped> + Send + Sync>;

/// How a run started by [`start`] behaves.
#[derive(Default)]
struct Opts {
    from: Option<String>,
    once: bool,
    /// Emit fails: the pipeline stops.
    stopping: bool,
    start: Option<StartHook>,
    positions: Option<PositionsHook>,
}

/// A run of `src` on a thread of its own: its context, its outcome, and its records.
struct Running {
    ctx: Ctx,
    h: Option<JoinHandle<Result<(), String>>>,
    rx: Receiver<Record>,
}

impl Running {
    fn next(&self) -> Record {
        self.rx
            .recv_timeout(Duration::from_secs(5))
            .expect("no record")
    }

    fn none(&self) {
        assert!(self.rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    fn cancel(&self) {
        self.ctx.cancel();
    }

    fn wait(&mut self) -> Result<(), String> {
        let h = self.h.take().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !h.is_finished() {
            assert!(
                std::time::Instant::now() < deadline,
                "the run did not return"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        h.join().unwrap()
    }

    fn finished(&self) -> bool {
        self.h.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.ctx.cancel();
        if let Some(h) = self.h.take() {
            let _ = h.join();
        }
    }
}

fn start(src: &Arc<MqttSource>, o: Opts) -> Running {
    let (tx, rx) = channel();
    let ctx = Ctx::new();
    let c = ctx.clone();
    let src = Arc::clone(src);
    let h = std::thread::spawn(move || {
        let tx = Mutex::new(tx);
        let stopping = o.stopping;
        let emit = move |r: Record| {
            if stopping {
                return Err(Stopped);
            }
            let _ = tx.lock().unwrap().send(r);
            Ok(())
        };
        let mut run = Run::new(o.from.clone(), o.once, "p", &emit);
        let start = o.start.as_deref();
        if let Some(s) = start {
            run = run.with_start(s);
        }
        let positions = o.positions.as_deref();
        if let Some(p) = positions {
            run = run.with_positions(p);
        }
        src.run(&c, &run)
    });
    Running {
        ctx,
        h: Some(h),
        rx,
    }
}

fn m(topic: &str, qos: u8, payload: &[u8]) -> Message {
    Message {
        topic: topic.to_owned(),
        qos,
        payload: payload.to_vec(),
        ..Message::default()
    }
}

fn wait_acks(b: &Broker, n: usize) -> Vec<String> {
    wait_for("acknowledgements", || b.acked(ID).len() >= n);
    b.acked(ID)
}

fn subscribed(b: &Broker, n: usize) -> Vec<(String, u8, u32)> {
    wait_for("subscriptions", || b.subscribes(ID).len() >= n);
    b.subscribes(ID)
}

fn position(r: &Record) -> Position {
    Position::unmarshal(r.position.as_deref().unwrap()).unwrap()
}

fn map(fields: Vec<(&str, Value)>) -> Value {
    Value::Map(fields.into_iter().map(|(k, v)| Field::new(k, v)).collect())
}

/// fit's `TestProvision`, what needs the environment or a file: the password, the TLS files,
/// the codec; the client's config of the params.
#[test]
fn provision() {
    let dir = std::env::temp_dir().join(format!("akit-mqtt-{}", crate::random_hex(6)));
    std::fs::create_dir_all(&dir).unwrap();
    let junk = dir.join("junk.pem");
    std::fs::write(&junk, b"not a certificate").unwrap();
    let (cert, key) = akio_x509::generate_simple_self_signed(["mqtt.test"]).unwrap();
    let certf = dir.join("cert.pem");
    let keyf = dir.join("key.pem");
    std::fs::write(&certf, cert.to_pem()).unwrap();
    std::fs::write(&keyf, key.to_pkcs8_pem()).unwrap();
    let (junk, certf, keyf) = (
        junk.to_string_lossy().into_owned(),
        certf.to_string_lossy().into_owned(),
        keyf.to_string_lossy().into_owned(),
    );
    let base = r#""servers": ["b:1883"], "client_id": "c", "topics": ["a/#"]"#;
    for p in [
        format!(r#"{base}, "password_env": "AKIT_MQTT_TEST_UNSET""#),
        format!(r#"{base}, "password_env": "AKIT_MQTT_TEST_EMPTY""#),
        format!(r#"{base}, "tls": true, "ca_file": "{junk}""#),
        format!(r#"{base}, "tls": true, "ca_file": "{junk}-none""#),
        format!(r#"{base}, "tls": true, "cert_file": "{junk}", "key_file": "{junk}""#),
        format!(r#"{base}, "codec": {{"module": "nope"}}"#),
    ] {
        let c = source_conf(&format!("{{{p}}}"));
        assert!(
            crate::source(&c, &Registry::standard()).is_err(),
            "{p} loaded"
        );
    }
    let c = source_conf(&format!(
        r#"{{{base}, "username": "u", "password_env": "AKIT_MQTT_TEST_PW", "tls": true, "ca_file": "{certf}",
        "cert_file": "{certf}", "key_file": "{keyf}", "server_name": "k", "timeout": "5s", "keep_alive": "10s",
        "qos": 0, "version": "3.1.1", "session_expiry": "1h", "receive_maximum": 10, "max_packet_size": 1000,
        "codec": {{"module": "json"}}}}"#
    ));
    let s = crate::source(&c, &Registry::standard()).unwrap();
    let w = s.wire_config();
    assert!(
        w.password == "secret"
            && w.username == "u"
            && w.server_name == "k"
            && w.tls.is_some()
            && w.timeout == Duration::from_secs(5)
            && w.keep_alive == Duration::from_secs(10)
            && w.version == VERSION_311
            && w.session_expiry == Duration::from_secs(3600)
            && w.receive_maximum == 10
            && w.max_packet_size == 1000
            && w.client_id == "c"
            && !w.clean_start,
        "{w:?}"
    );
    let s = crate::source(&source_conf(&format!("{{{base}}}")), &Registry::standard()).unwrap();
    let w = s.wire_config();
    assert!(
        w.version == crate::wire::VERSION_5
            && w.session_expiry == akit_config::sync::DEFAULT_MQTT_SESSION_EXPIRY
            && w.receive_maximum == akit_config::sync::DEFAULT_MQTT_RECEIVE_MAXIMUM
            && w.timeout == akit_config::sync::DEFAULT_MQTT_TIMEOUT
            && w.keep_alive == akit_config::sync::DEFAULT_MQTT_KEEP_ALIVE
            && w.tls.is_none(),
        "{w:?}"
    );
    // The registry makes both.
    let r = crate::register(Registry::standard());
    let c = conf(
        &format!(r#"{{"module": "mqtt", "params": {{{base}}}}}"#),
        r#"{"module": "mqtt", "params": {"servers": ["b:1"]}}"#,
    )
    .unwrap();
    let _ = r;
    assert_eq!(c.pipelines[0].source.name(), "mqtt");
    let _ = std::fs::remove_dir_all(dir);
}

/// fit's `TestSourceAcks`: messages are acknowledged only once the pipeline says the sinks have
/// them, in order, and positions of another run do nothing; the connection outlives the run's
/// context, for the acknowledgements that come late, until the next run.
#[test]
fn source_acks() {
    let b = Broker::new();
    let src = source(&b, r#""qos": 2"#);
    let mut run = start(&src, Opts::default());
    let conn = b.wait_conn();
    assert!(!conn.clean);
    assert_eq!(subscribed(&b, 1), [("t/#".to_owned(), 2 | 1 << 4, 1)]);
    let ms = [
        m("t/a", 1, b"1"),
        m("t/b", 0, b""),
        Message {
            retain: true,
            ..m("t/c", 2, b"")
        },
    ];
    for x in &ms {
        b.inject(ID, x.clone(), &[]);
    }
    let recs: Vec<Record> = (0..3).map(|_| run.next()).collect();
    let r = &recs[0];
    let want = map(vec![
        ("topic", Value::String("t/a".into())),
        ("payload", Value::Bytes(b"1".to_vec())),
        ("qos", Value::Int(1)),
        ("retain", Value::Bool(false)),
    ]);
    assert!(
        r.source == "mqtt"
            && r.namespace == "t/a"
            && r.op == Some(Op::Message)
            && r.key == Value::String("t/a".into())
            && r.after == want
            && r.commit_time.is_some()
            && r.tx.id.is_empty(),
        "{r:?}"
    );
    std::thread::sleep(Duration::from_millis(10));
    assert!(b.acked(ID).is_empty(), "acknowledged before the sinks");
    src.acknowledged(recs[1].position.as_deref().unwrap());
    // QoS 0's has nothing to answer.
    assert_eq!(wait_acks(&b, 1), ["t/a"]);
    // Another run's position, or not a position, does nothing.
    let mut p = position(&recs[2]);
    p.run = "other".into();
    src.acknowledged(&p.marshal());
    src.acknowledged("nope");
    std::thread::sleep(Duration::from_millis(10));
    assert_eq!(b.acked(ID).len(), 1);
    src.acknowledged(recs[2].position.as_deref().unwrap());
    assert_eq!(wait_acks(&b, 2), ["t/a", "t/c"]);
    // The context ending keeps the connection: what the sinks write then is acknowledged
    // still, until the next run.
    b.inject(ID, m("t/d", 1, b""), &[]);
    let last = run.next();
    run.cancel();
    assert_eq!(run.wait().unwrap_err(), Stopped.to_string());
    assert!(b.connected(ID));
    src.acknowledged(last.position.as_deref().unwrap());
    assert_eq!(wait_acks(&b, 3)[2], "t/d");
    // Never the same packet twice.
    src.acknowledged(last.position.as_deref().unwrap());
    let mut run = start(&src, Opts::default());
    assert_eq!(conn.disconnect(), Some(0), "not the old connection closed");
    let c2 = b.wait_conn();
    subscribed(&b, 2);
    assert_eq!(b.acked(ID).len(), 3);
    c2.cut();
    let e = run.wait().unwrap_err();
    assert!(e.contains("mqtt: the connection to"), "{e}");
}

/// fit's `TestSourceStopAnswers`: acknowledgements not yet sent when the connection is closed
/// are sent first.
#[test]
fn source_stop_answers() {
    let b = Broker::new();
    let src = source(&b, "");
    let mut run = start(&src, Opts::default());
    let conn = b.wait_conn();
    subscribed(&b, 1);
    b.inject(ID, m("t", 1, b""), &[]);
    let r = run.next();
    run.cancel();
    run.wait().unwrap_err();
    src.acknowledged(r.position.as_deref().unwrap());
    drop(src);
    assert_eq!(conn.disconnect(), Some(0));
    assert_eq!(b.acked(ID), ["t"]);
}

/// A codec of the tests: "none" makes no record, "bad" fails, "two" makes two records, the
/// second with a key and namespace of its own; anything else a record of the text.
#[derive(Debug)]
struct TestCodec;

impl Codec for TestCodec {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        match data {
            b"none" => {}
            b"bad" => return Err("bad payload".to_owned()),
            b"two" => {
                let mut a = Record::default();
                a.op = Some(Op::Insert);
                a.after = map(vec![("n", Value::Int(1))]);
                emit(a);
                let mut b = Record::default();
                b.op = Some(Op::Insert);
                b.namespace = "own".into();
                b.key = Value::Int(2);
                b.commit_time = Some(Time::utc(5, 0));
                b.after = map(vec![("n", Value::Int(2))]);
                emit(b);
            }
            _ => {
                let mut r = Record::default();
                r.op = Some(Op::Message);
                r.after = map(vec![(
                    "text",
                    Value::String(String::from_utf8_lossy(data).into_owned()),
                )]);
                emit(r);
            }
        }
        Ok(())
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        for r in recs {
            if r.namespace == "fail" {
                return Err("cannot encode".to_owned());
            }
            b.extend_from_slice(r.namespace.as_bytes());
            b.push(b'\n');
        }
        Ok(())
    }
}

/// fit's `TestSourceCodec`: a codec's records, a message of none acknowledged with the ones
/// around it, a payload it fails kept with its error.
#[test]
fn source_codec() {
    let b = Broker::new();
    let src = source_with(&b, r#", "namespace": "ns""#, Arc::new(TestCodec));
    let run = start(&src, Opts::default());
    subscribed(&b, 1);
    for p in ["none", "two", "none", "bad", "none"] {
        b.inject(ID, m("t/x", 1, p.as_bytes()), &[]);
    }
    let (a, two, bad) = (run.next(), run.next(), run.next());
    assert!(
        !a.tx.id.is_empty()
            && a.tx.id == two.tx.id
            && a.tx.first
            && !a.tx.last
            && two.tx.last
            && a.position.is_none()
            && two.position.is_some(),
        "{:?} {:?}",
        a.tx,
        two.tx
    );
    assert!(
        a.namespace == "ns"
            && two.namespace == "ns"
            && a.key == Value::String("t/x".into())
            && two.key == Value::Int(2)
            && a.commit_time == Some(Time::utc(9, 0))
            && two.commit_time == Some(Time::utc(5, 0)),
        "{a:?} {two:?}"
    );
    assert_eq!(
        bad.after.get("error"),
        Some(&Value::String("bad payload".into()))
    );
    // The first message, of no record, is acknowledged at once; the third with the second, the
    // fifth with the fourth.
    wait_acks(&b, 1);
    src.acknowledged(two.position.as_deref().unwrap());
    wait_acks(&b, 3);
    src.acknowledged(bad.position.as_deref().unwrap());
    wait_acks(&b, 5);
    drop(run);
    // Without namespace, the codec's namespace is kept.
    let b = Broker::new();
    let src = source_with(&b, "", Arc::new(TestCodec));
    let run = start(&src, Opts::default());
    subscribed(&b, 1);
    b.inject(ID, m("t/y", 1, b"two"), &[]);
    let (a, c) = (run.next(), run.next());
    assert_eq!((a.namespace.as_str(), c.namespace.as_str()), ("t/y", "own"));
}

/// fit's `TestSourceJob`: reads until idle, then ends once every record read is acknowledged.
#[test]
fn source_job() {
    let b = Broker::new();
    let src = source(&b, r#""idle": "20ms""#);
    let mut run = start(
        &src,
        Opts {
            once: true,
            ..Opts::default()
        },
    );
    let conn = b.wait_conn();
    subscribed(&b, 1);
    b.inject(ID, m("t", 1, b""), &[]);
    let r = run.next();
    std::thread::sleep(Duration::from_millis(60));
    assert!(!run.finished(), "ended before the acknowledgement");
    src.acknowledged(r.position.as_deref().unwrap());
    run.wait().unwrap();
    assert_eq!(b.acked(ID).len(), 1);
    assert_eq!(conn.disconnect(), Some(0));
    // The context ending, or the connection lost, while it waits.
    for lose in [false, true] {
        let mut run = start(
            &src,
            Opts {
                once: true,
                ..Opts::default()
            },
        );
        let conn = b.wait_conn();
        wait_for("subscribed", || b.connected(ID));
        b.inject(ID, m("t", 1, b""), &[]);
        run.next();
        std::thread::sleep(Duration::from_millis(40));
        if lose {
            conn.cut();
        } else {
            run.cancel();
        }
        assert!(run.wait().is_err());
    }
    // A job of nothing ends after idle; the session's messages left from before, not
    // acknowledged, are read first.
    let mut run = start(
        &src,
        Opts {
            once: true,
            ..Opts::default()
        },
    );
    run.next();
    let r = run.next();
    src.acknowledged(r.position.as_deref().unwrap());
    run.wait().unwrap();
    let mut run = start(
        &src,
        Opts {
            once: true,
            ..Opts::default()
        },
    );
    run.wait().unwrap();
}

/// fit's `TestSourceBeforeSuback`: the session's messages that come before the SUBACK are taken
/// while the source waits for it, and a job's idle starts only once subscribed.
#[test]
fn source_before_suback() {
    let b = Broker::new();
    b.set(|s| s.gate_subacks = true);
    let src = source(&b, r#""idle": "10ms""#);
    let mut run = start(
        &src,
        Opts {
            once: true,
            ..Opts::default()
        },
    );
    subscribed(&b, 1);
    for _ in 0..3 {
        b.inject(ID, m("t", 1, b""), &[]);
    }
    run.next();
    run.next();
    let last = run.next();
    std::thread::sleep(Duration::from_millis(30));
    assert!(!run.finished(), "ended before subscribing");
    b.release_subacks();
    src.acknowledged(last.position.as_deref().unwrap());
    run.wait().unwrap();
    assert_eq!(b.acked(ID).len(), 3);
}

/// fit's `TestSourceErrors`: no broker, a subscription refused, emit failing, a test of its own.
#[test]
fn source_errors() {
    let b = Broker::new();
    let src = {
        let p = format!(
            r#"{{"servers": ["127.0.0.1:1", "127.0.0.1:2"], "timeout": "3s", "client_id": "{ID}", "topics": ["t/#"]}}"#
        );
        Arc::new(crate::source(&source_conf(&p), &Registry::standard()).unwrap())
    };
    let e = start(&src, Opts::default()).wait().unwrap_err();
    assert!(
        e.contains("127.0.0.1:1") && e.contains("\n") && e.contains("127.0.0.1:2"),
        "{e}"
    );
    assert!(src.test(&Ctx::new()).is_err());
    // A subscription refused.
    b.set(|s| {
        s.deny.insert("t/#".to_owned());
    });
    let src = source(&b, "");
    let e = start(&src, Opts::default()).wait().unwrap_err();
    assert!(e.contains("SUBACK 0x87"), "{e}");
    assert!(src.test(&Ctx::new()).is_err());
    let conn = b.wait_conn();
    let conn = if conn.clean { conn } else { b.wait_conn() };
    assert!(conn.clean, "the test's connection");
    b.set(|s| s.deny.clear());
    src.test(&Ctx::new()).unwrap();
    // The pipeline stopping while it emits.
    let mut run = start(
        &src,
        Opts {
            stopping: true,
            ..Opts::default()
        },
    );
    subscribed(&b, 2);
    b.inject(ID, m("t", 0, b""), &[]);
    assert_eq!(run.wait().unwrap_err(), Stopped.to_string());
    // A dial that the context ends tries no other server.
    let ctx = Ctx::new();
    ctx.cancel();
    let cfg = src.wire_config().clone();
    let e = crate::connect(
        &crate::wire::fake::net(),
        &cfg,
        &["127.0.0.1:1".to_owned(), "127.0.0.1:2".to_owned()],
        &ctx,
    )
    .unwrap_err();
    assert!(!e.to_string().contains('\n'), "{e}");
    assert!(
        crate::test_id("x").starts_with("x-test-") && crate::test_id("").starts_with("akit-test-")
    );
}

/// fit's `TestPlainRow`: a message's MQTT 5 properties.
#[test]
fn plain_rows() {
    let v = plain_row(&Message {
        retain: true,
        content_type: "c".into(),
        response_topic: "r".into(),
        correlation_data: Some(vec![2]),
        user_properties: vec![
            UserProperty::new("a", "1"),
            UserProperty::new("b", "x"),
            UserProperty::new("a", "2"),
            UserProperty::new("a", "3"),
        ],
        ..m("t", 2, &[1])
    });
    let mut r = Record::default();
    r.after = v;
    let mut b = String::new();
    r.append_json(&mut b).unwrap();
    for want in [
        r#""content_type":"c""#,
        r#""response_topic":"r""#,
        r#""correlation_data":{"bytes":"Ag=="}"#,
        r#""user_properties":{"map":{"a":["1","2","3"],"b":"x"}}"#,
        r#""qos":{"int":2},"retain":true"#,
    ] {
        assert!(b.contains(want), "{b} lacks {want}");
    }
}

fn rec(ns: &str, op: Op, key: Value, after: Value) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = ns.to_owned();
    r.op = Some(op);
    r.key = key;
    r.after = after;
    Arc::new(r)
}

/// fit's `TestSinkProvision`: the client's config of the params.
#[test]
fn sink_provision() {
    let b = Broker::new();
    let s = sink(
        &b,
        r#""user_properties": {"b": "2", "a": "1"}, "max_inflight": 5, "qos": 2, "topic": "x/{namespace}/{key}""#,
    );
    let w = s.wire_config();
    assert!(
        w.client_id.starts_with("akit-sync-") && w.clean_start && w.max_inflight == 5,
        "{w:?}"
    );
    let s = sink(&b, r#""client_id": "me""#);
    let w = s.wire_config();
    assert!(
        w.client_id == "me" && w.max_inflight == akit_config::sync::DEFAULT_MQTT_MAX_INFLIGHT,
        "{w:?}"
    );
}

/// fit's `TestSinkWrite`: topics of the template, payloads of the plain form or the codec,
/// deletes retained as empty messages.
#[test]
fn sink_write() {
    let b = Broker::new();
    let s = sink(
        &b,
        r#""topic": "out/{namespace}/{key}", "retain": true, "qos": 2, "message_expiry": "90s",
        "content_type": "application/octet-stream", "user_properties": {"by": "akit"}"#,
    );
    let batch = vec![
        rec(
            "a",
            Op::Message,
            Value::String("k1".into()),
            map(vec![("payload", Value::Bytes(vec![1, 2]))]),
        ),
        rec(
            "a",
            Op::Insert,
            Value::Int(7),
            map(vec![
                ("payload", Value::String("text".into())),
                ("content_type", Value::String("ignored".into())),
                (
                    "user_properties",
                    map(vec![
                        (
                            "u",
                            Value::Array(vec![Value::String("1".into()), Value::Int(2)]),
                        ),
                        ("v", Value::String("x".into())),
                    ]),
                ),
            ]),
        ),
        rec(
            "b",
            Op::Update,
            Value::Null,
            map(vec![("payload", Value::Int(42))]),
        ),
        {
            let mut r = Record::default();
            r.namespace = "b".into();
            r.op = Some(Op::Delete);
            r.key = Value::String("gone".into());
            r.before = map(vec![("payload", Value::Int(1))]);
            Arc::new(r)
        },
        rec(
            "c",
            Op::Insert,
            Value::Null,
            map(vec![("x", Value::Int(1))]),
        ),
    ];
    s.write(&Ctx::new(), &batch).unwrap();
    let got = b.published();
    let want = [
        ("out/a/k1", &b"\x01\x02"[..]),
        ("out/a/7", b"text"),
        ("out/b/", b"42"),
        ("out/b/gone", b""),
        (
            "out/c/",
            br#"{"namespace":"c","op":"insert","after":{"map":{"x":{"int":1}}}}"#,
        ),
    ];
    for (i, (t, p)) in want.iter().enumerate() {
        let x = &got[i];
        assert!(
            x.topic == *t
                && x.payload == *p
                && x.qos == 2
                && x.retain
                && x.message_expiry == Duration::from_secs(90)
                && x.content_type == "application/octet-stream",
            "{i}: {x:?}"
        );
    }
    let ups = &got[1].user_properties;
    assert!(
        ups.len() == 4
            && ups[1] == UserProperty::new("u", "1")
            && ups[2].value == "2"
            && ups[3].key == "v",
        "{ups:?}"
    );
    assert_eq!(got[0].user_properties.len(), 1);
    // Not retained, a delete is encoded; the content type of the row is taken when the params
    // set none.
    let s = sink(&b, "");
    let mut r = Record::default();
    r.namespace = "d".into();
    r.op = Some(Op::Delete);
    r.before = map(vec![
        ("payload", Value::String("old".into())),
        ("content_type", Value::String("text/plain".into())),
    ]);
    s.write(&Ctx::new(), &[Arc::new(r)]).unwrap();
    let x = b.published().pop().unwrap();
    assert!(
        x.topic == "d"
            && x.payload == b"old"
            && !x.retain
            && x.qos == 1
            && x.content_type == "text/plain",
        "{x:?}"
    );
    // A codec makes the payload.
    let c = sink_conf(&format!(r#"{{"servers": ["{}"]}}"#, b.addr()));
    let cfg = crate::wire_config(&c.conn).unwrap();
    let s = MqttSink::new(c, cfg, crate::wire::fake::net(), Some(Arc::new(TestCodec)));
    s.write(
        &Ctx::new(),
        &[rec("e", Op::Insert, Value::Null, Value::Null)],
    )
    .unwrap();
    assert_eq!(b.published().pop().unwrap().payload, b"e");
    let e = s
        .write(
            &Ctx::new(),
            &[
                rec("e", Op::Insert, Value::Null, Value::Null),
                rec("fail", Op::Insert, Value::Null, Value::Null),
            ],
        )
        .unwrap_err();
    assert!(e.index == Some(1) && e.permanent, "{e:?}");
}

/// fit's `TestSinkErrors`: records that cannot be published, publishes refused, a connection lost
/// and made again.
#[test]
fn sink_errors() {
    let b = Broker::new();
    b.set(|s| {
        s.codes.insert("refused".into(), 0x90);
        s.codes.insert("quota".into(), 0x97);
        s.connack = Some(Arc::new(|w: &mut crate::wire::packet::PropsWriter| {
            w.u32(crate::wire::packet::PROP_MAXIMUM_PACKET_SIZE, 1000);
        }));
    });
    let s = sink(&b, "");
    let ok = rec(
        "ok",
        Op::Insert,
        Value::Null,
        map(vec![("payload", Value::String("p".into()))]),
    );
    let bare = |ns: &str| rec(ns, Op::Insert, Value::Null, Value::Null);
    let check = |batch: &[Arc<Record>], index: usize, perm: bool| {
        let e = s.write(&Ctx::new(), batch).unwrap_err();
        assert!(e.index == Some(index) && e.permanent == perm, "{e:?}");
    };
    check(&[ok.clone(), bare("a/+")], 1, true);
    check(&[ok.clone(), ok.clone(), bare("")], 2, true);
    check(
        &[rec(
            "j",
            Op::Insert,
            Value::Null,
            map(vec![("x", Value::Json("{bad".into()))]),
        )],
        0,
        true,
    );
    let big = rec(
        "big",
        Op::Insert,
        Value::Null,
        map(vec![("payload", Value::Bytes(vec![0; 2000]))]),
    );
    check(&[ok.clone(), big], 1, true);
    check(&[ok.clone(), bare("refused"), ok.clone()], 1, true);
    check(&[ok.clone(), bare("quota")], 1, false);
    // The first failure is the batch's: a wait before a record not made.
    check(&[ok.clone(), bare("quota"), bare("+")], 1, false);
    assert!(crate::permanent(&crate::wire::Error::NotSupported(
        String::new()
    )));
    assert!(!crate::permanent(&crate::wire::Error::other("x")));
    // A connection lost is made again at the next write.
    let n = b.published().len();
    b.cut_all();
    std::thread::sleep(Duration::from_millis(50));
    s.write(&Ctx::new(), std::slice::from_ref(&ok)).unwrap();
    assert_eq!(b.published().len(), n + 1);
    s.test(&Ctx::new()).unwrap();
    drop(b);
    std::thread::sleep(Duration::from_millis(50));
    let e = s.write(&Ctx::new(), &[ok]).unwrap_err();
    assert!(e.index.is_none() && !e.permanent, "{e:?}");
    assert!(s.test(&Ctx::new()).is_err());
}

/// fit's `TestSourceUnsubscribes`: the filters the checkpoint names and `topics` no longer does
/// are unsubscribed from, in a session resumed; their messages queued before are acknowledged
/// and not emitted, unless a filter still named matches them too. The positions carry the
/// filters subscribed.
#[test]
fn source_unsubscribes() {
    let b = Broker::new();
    b.set(|s| {
        s.connack = Some(Arc::new(|w: &mut crate::wire::packet::PropsWriter| {
            w.byte(crate::wire::packet::PROP_SUB_ID_AVAILABLE, 0);
        }));
    });
    b.preset(ID, &[("a/#", 0), ("c/+", 0), ("x/y", 0)]);
    let src = source(&b, r#""topics": ["a/#", "x/#"]"#);
    let from = Position {
        run: "old".into(),
        seq: 9,
        filters: vec!["a/#".into(), "c/+".into(), "x/y".into()],
        ..Position::default()
    }
    .marshal();
    let saved = Arc::new(AtomicU32::new(0));
    let s2 = Arc::clone(&saved);
    let run = start(
        &src,
        Opts {
            from: Some(from.clone()),
            start: Some(Box::new(move |_| {
                s2.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })),
            ..Opts::default()
        },
    );
    let subs = subscribed(&b, 2);
    assert_eq!(
        subs.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(),
        ["a/#", "x/#"]
    );
    assert_eq!(b.unsubscribed(ID), ["c/+", "x/y"]);
    b.inject(ID, m("c/1", 1, b""), &[]);
    b.inject(ID, m("x/y", 1, b""), &[]);
    let r = run.next();
    assert_eq!(r.namespace, "x/y");
    assert_eq!(position(&r).filters, ["a/#", "x/#"]);
    assert_eq!(wait_acks(&b, 1), ["c/1"]);
    src.acknowledged(r.position.as_deref().unwrap());
    wait_acks(&b, 2);
    drop(run);
    assert_eq!(
        saved.load(Ordering::SeqCst),
        0,
        "a start saved over a checkpoint"
    );

    // Not resumed: nothing to unsubscribe from.
    let b = Broker::new();
    let src = source(&b, r#""topics": ["a/#", "x/#"]"#);
    let run = start(
        &src,
        Opts {
            from: Some(from.clone()),
            ..Opts::default()
        },
    );
    subscribed(&b, 2);
    b.inject(ID, m("c/1", 0, b""), &[]);
    let r = run.next();
    assert_eq!(r.namespace, "c/1");
    assert_eq!(position(&r).filters, ["a/#", "x/#"]);
    assert!(b.unsubscribed(ID).is_empty());
    drop(run);

    // A refused UNSUBSCRIBE fails the run.
    let b = Broker::new();
    b.preset(ID, &[("c/+", 0)]);
    b.set(|s| {
        s.deny_unsub.insert("c/+".to_owned());
    });
    let src = source(&b, r#""topics": ["a/#", "x/#"]"#);
    let e = start(
        &src,
        Opts {
            from: Some(from),
            ..Opts::default()
        },
    )
    .wait()
    .unwrap_err();
    assert!(e.contains("UNSUBACK 0x87"), "{e}");
}

/// fit's `TestSourceSavesStart`: a run without a checkpoint saves its filters as one at once; a
/// start not saved fails the run.
#[test]
fn source_saves_start() {
    let b = Broker::new();
    let src = source(&b, r#""topics": ["a", "b/#"]"#);
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let run = start(
        &src,
        Opts {
            start: Some(Box::new(move |p| {
                let _ = tx.lock().unwrap().send(p.to_owned());
                Ok(())
            })),
            ..Opts::default()
        },
    );
    let p = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(Position::unmarshal(&p).unwrap().filters, ["a", "b/#"]);
    drop(run);
    let e = start(
        &src,
        Opts {
            start: Some(Box::new(|_| Err("disk full".to_owned()))),
            ..Opts::default()
        },
    )
    .wait()
    .unwrap_err();
    assert_eq!(e, "disk full");
    wait_for("closed", || !b.connected(ID));
}

/// fit's `TestWillAndAuthParams`: the will and enhanced authentication of both connectors.
#[test]
fn will_and_auth_params() {
    let base = r#""servers": ["b:1883"], "client_id": "c", "topics": ["a/#"]"#;
    let c = source_conf(&format!(
        r#"{{{base}, "will": {{"topic": "akit/gone", "payload": "bye", "qos": 1, "retain": true, "delay": "1500ms",
        "message_expiry": "1m", "content_type": "text/plain", "user_properties": {{"b": "2", "a": "1"}}}},
        "auth_method": "SCRAM-SHA-512", "username": "u", "password_env": "AKIT_MQTT_TEST_PW"}}"#
    ));
    let w = crate::wire_config(&c.conn).unwrap();
    let want = crate::wire::Will {
        message: Message {
            topic: "akit/gone".into(),
            payload: b"bye".to_vec(),
            qos: 1,
            retain: true,
            message_expiry: Duration::from_secs(60),
            content_type: "text/plain".into(),
            user_properties: vec![UserProperty::new("a", "1"), UserProperty::new("b", "2")],
            ..Message::default()
        },
        delay: Duration::from_millis(1500),
    };
    assert_eq!(w.will.as_ref(), Some(&want));
    assert!(
        w.auth
            .as_ref()
            .is_some_and(|a| a.method() == "SCRAM-SHA-512")
            && w.password.is_empty()
            && w.username == "u",
        "{w:?}"
    );
    let k =
        sink_conf(r#"{"servers": ["b:1883"], "version": "3.1.1", "will": {"topic": "akit/sink"}}"#);
    let w = crate::wire_config(&k.conn).unwrap();
    assert!(
        w.will
            .as_ref()
            .is_some_and(|x| x.message.topic == "akit/sink")
            && w.auth.is_none(),
        "{w:?}"
    );
    assert!(
        conf(
            r#"{"module": "generate"}"#,
            r#"{"module": "mqtt", "params": {"servers": ["b:1883"], "auth_method": "SCRAM-SHA-1"}}"#
        )
        .is_err()
    );
}

/// fit's `TestSourcePositionOnly`: a run whose filter set the checkpoint does not hold offers the
/// pipeline a position-only record of it until one is taken, though no message comes; the
/// pipeline's stopping ends the run.
#[test]
fn source_position_only() {
    let b = Broker::new();
    b.preset(ID, &[("a", 0), ("gone", 0)]);
    let src = source(&b, r#""topics": ["a"]"#);
    let from = Position {
        run: "old".into(),
        seq: 3,
        filters: vec!["a".into(), "gone".into()],
        ..Position::default()
    }
    .marshal();
    let calls = Arc::new(AtomicU32::new(0));
    let c2 = Arc::clone(&calls);
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let run = start(
        &src,
        Opts {
            from: Some(from.clone()),
            positions: Some(Box::new(move |pos| {
                if c2.fetch_add(1, Ordering::SeqCst) == 0 {
                    // Not taken yet: offered again.
                    return Ok(());
                }
                let _ = tx.lock().unwrap().send(pos());
                Ok(())
            })),
            ..Opts::default()
        },
    );
    let p = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(Position::unmarshal(&p).unwrap().filters, ["a"]);
    std::thread::sleep(POSITION_RETRY * 3);
    assert!(
        rx.try_recv().is_err() && calls.load(Ordering::SeqCst) == 2,
        "offered after it was taken"
    );
    drop(run);
    let e = start(
        &src,
        Opts {
            from: Some(from),
            positions: Some(Box::new(|_| Err(Stopped))),
            ..Opts::default()
        },
    )
    .wait()
    .unwrap_err();
    assert_eq!(e, Stopped.to_string());
}

/// fit's `TestSourceSubscriptionIDs`: in version 5, each filter of `topics` is subscribed with
/// an identifier, the checkpoint's or a new one, and a message is acknowledged and not emitted
/// when the identifiers it carries are all of filters dropped, whatever its topic. A message
/// without identifiers, or of one akit did not give, is told by its topic, as is every message
/// when the broker takes no identifiers.
#[test]
fn source_subscription_ids() {
    let b = Broker::new();
    b.preset(ID, &[("a/#", 3), ("c/+", 4), ("x/y", 0)]);
    let src = source(&b, r#""topics": ["a/#", "x/#"]"#);
    let from = Position {
        run: "old".into(),
        seq: 9,
        filters: vec!["a/#".into(), "c/+".into(), "x/y".into()],
        ids: [("a/#".to_owned(), 3), ("c/+".to_owned(), 4)].into(),
        next_id: 5,
    }
    .marshal();
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let run = start(
        &src,
        Opts {
            from: Some(from.clone()),
            positions: Some(Box::new(move |pos| {
                let _ = tx.lock().unwrap().send(pos());
                Ok(())
            })),
            ..Opts::default()
        },
    );
    let subs = subscribed(&b, 2);
    assert_eq!(
        subs,
        [
            ("a/#".to_owned(), 1 | 1 << 4, 3),
            ("x/#".to_owned(), 1 | 1 << 4, 5)
        ]
    );
    assert_eq!(b.unsubscribed(ID), ["c/+", "x/y"]);
    // What the checkpoint does not hold is offered as a position-only record: the dropped
    // filters gone with their UNSUBACK.
    let mut want = Position {
        filters: vec!["a/#".into(), "x/#".into()],
        ids: [("a/#".to_owned(), 3), ("x/#".to_owned(), 5)].into(),
        next_id: 6,
        ..Position::default()
    };
    let mut p = Position::unmarshal(&rx.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
    p.run.clear();
    assert_eq!(p, want);
    for (x, ids) in [
        (m("c/1", 1, b""), &[4u32][..]), // a dropped filter's
        (m("a/1", 1, b""), &[4, 3]),     // a/#'s too
        (m("q/1", 1, b""), &[5]),        // under a topic rewritten
        (m("a/2", 1, b""), &[2]),        // given before, dropped since
        (m("x/y", 1, b""), &[]),         // x/#'s too
        (m("c/2", 1, b""), &[]),         // none: c/+'s alone
        (m("c/3", 1, b""), &[9]),        // not akit's: c/+'s alone
        (m("q/2", 1, b""), &[9]),        // not akit's, no filter dropped's
    ] {
        b.inject(ID, x, ids);
    }
    let mut last = None;
    for ns in ["a/1", "q/1", "x/y", "q/2"] {
        let r = run.next();
        assert_eq!(r.namespace, ns);
        last = Some(r);
    }
    let last = last.unwrap();
    want.seq = 8;
    let mut p = position(&last);
    p.run.clear();
    assert_eq!(p, want);
    src.acknowledged(last.position.as_deref().unwrap());
    wait_acks(&b, 8);
    drop(run);

    // A broker that takes no identifiers: one SUBSCRIBE without them, every message told by its
    // topic, and the identifiers left out of the positions, though none given is given again.
    let b = Broker::new();
    b.set(|s| {
        s.connack = Some(Arc::new(|w: &mut crate::wire::packet::PropsWriter| {
            w.byte(crate::wire::packet::PROP_SUB_ID_AVAILABLE, 0);
        }));
    });
    b.preset(ID, &[("a/#", 3), ("c/+", 4), ("x/y", 0)]);
    let src = source(&b, r#""topics": ["a/#", "x/#"]"#);
    let run = start(
        &src,
        Opts {
            from: Some(from.clone()),
            ..Opts::default()
        },
    );
    let subs = subscribed(&b, 2);
    assert_eq!(
        subs,
        [
            ("a/#".to_owned(), 1 | 1 << 4, 0),
            ("x/#".to_owned(), 1 | 1 << 4, 0)
        ]
    );
    b.inject(ID, m("c/1", 1, b""), &[3]);
    b.inject(ID, m("a/1", 1, b""), &[4]);
    let r = run.next();
    let mut p = position(&r);
    p.run.clear();
    assert_eq!(r.namespace, "a/1");
    assert_eq!(
        p,
        Position {
            seq: 2,
            filters: vec!["a/#".into(), "x/#".into()],
            next_id: 5,
            ..Position::default()
        }
    );
    wait_acks(&b, 1);
    run.none();
    drop(run);

    // A subscription refused fails the run.
    let b = Broker::new();
    b.set(|s| {
        s.deny.insert("x/#".to_owned());
    });
    let src = source(&b, r#""topics": ["a/#", "x/#"]"#);
    let e = start(
        &src,
        Opts {
            from: Some(from),
            ..Opts::default()
        },
    )
    .wait()
    .unwrap_err();
    assert!(e.contains("SUBACK 0x87"), "{e}");
}
