//! fit's `sync/nats` connector tests (`nats_test.go`), ported, against the wire's in-process
//! server over loopback TCP. fit's `TestTLS` and the TLS half of `TestTest` are the interop's
//! (`tests/interop.rs`): the in-process server speaks no TLS.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{
    Codec, Ctx, Field, LAG_MESSAGES, Op, Record, Registry, Run, Sink, Source, SourceLag, Stopped,
    Tx, Value, WriteError,
};
use akit_sync_net::Net;

use crate::source::position_of;
use crate::wire::fake::{Action, Options, Server, eventually};
use crate::wire::{self, Client, ConsumerConfig, FetchRequest, Header, KeyPair, seed_of};
use crate::{NatsSink, NatsSource};

/// A codec for the tests (fit's `split`): two records of a message, an error for `bad`, none
/// for `none`, inserts of rows for `row`, a scalar for `scalar`; it encodes a record's key.
struct Split;

impl Codec for Split {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        let rec = |op, after: Value| {
            let mut r = Record::default();
            r.op = Some(op);
            r.after = after;
            r
        };
        match data {
            b"bad" => return Err("bad data".to_owned()),
            b"none" => {}
            b"row" => {
                emit(rec(
                    Op::Insert,
                    Value::Map(vec![Field::new("a", Value::Int(1))]),
                ));
                let mut d = rec(Op::Delete, Value::Null);
                "own".clone_into(&mut d.namespace);
                d.key = Value::Int(2);
                d.tx = Tx {
                    id: "mine".to_owned(),
                    ..Tx::default()
                };
                emit(d);
            }
            b"scalar" => emit(rec(Op::Message, Value::String("s".to_owned()))),
            _ => {
                emit(rec(
                    Op::Message,
                    Value::Map(vec![Field::new("value", Value::Bytes(data.to_vec()))]),
                ));
                emit(rec(
                    Op::Message,
                    Value::Map(vec![Field::new(
                        "subject",
                        Value::String("mine".to_owned()),
                    )]),
                ));
            }
        }
        Ok(())
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        if recs[0].namespace == "fail.codec" {
            return Err("cannot".to_owned());
        }
        b.extend_from_slice(crate::key_text(&recs[0]).unwrap_or_default().as_bytes());
        Ok(())
    }
}

fn registry() -> Registry {
    Registry::standard().codec("nats_test_split", |_| Ok(Arc::new(Split) as Arc<dyn Codec>))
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

/// A params object of `kv`, members given as JSON, with `servers` set to `srv`'s, and, for a
/// source of JetStream, `stream` S and `consumer` C unless given.
fn params(srv: &str, kv: &[(&str, &str)], source: bool) -> String {
    let mut m: Vec<(String, String)> = kv
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    let has = |m: &Vec<(String, String)>, k: &str| m.iter().any(|(n, _)| n == k);
    if !has(&m, "servers") {
        m.push(("servers".to_owned(), format!(r#"["{srv}"]"#)));
    }
    if source && !has(&m, "mode") {
        if !has(&m, "stream") {
            m.push(("stream".to_owned(), r#""S""#.to_owned()));
        }
        if !has(&m, "consumer") {
            m.push(("consumer".to_owned(), r#""C""#.to_owned()));
        }
    }
    let body: Vec<String> = m.iter().map(|(k, v)| format!(r#""{k}": {v}"#)).collect();
    format!("{{{}}}", body.join(", "))
}

/// Loads the source of `p`, as `akit validate` would.
fn load_source(p: &str) -> Result<NatsSource, String> {
    let c = conf(
        &format!(r#"{{"module": "nats", "params": {p}}}"#),
        r#"{"module": "memory"}"#,
    )?;
    let SourceConf::Nats(s) = &c.pipelines[0].source else {
        panic!("{:?}", c.pipelines[0].source)
    };
    crate::source(s, &registry())
}

fn load_sink(p: &str) -> Result<NatsSink, String> {
    let c = conf(
        r#"{"module": "generate"}"#,
        &format!(r#"{{"module": "nats", "params": {p}}}"#),
    )?;
    let SinkModule::Nats(s) = &c.pipelines[0].sinks[0].sink else {
        panic!()
    };
    crate::sink(s, &registry())
}

fn source(srv: &Server, kv: &[(&str, &str)]) -> Arc<NatsSource> {
    Arc::new(load_source(&params(&srv.addr(), kv, true)).unwrap())
}

fn sink(srv: &Server, kv: &[(&str, &str)]) -> NatsSink {
    load_sink(&params(&srv.addr(), kv, false)).unwrap()
}

fn net() -> Net {
    Net::own().unwrap()
}

fn client(srv: &Server) -> Client {
    Client::dial(
        &net(),
        wire::Config {
            servers: vec![srv.addr()],
            ..wire::Config::default()
        },
        &Ctx::new(),
    )
    .unwrap()
}

/// Publishes `data` to `subject`'s stream, each acknowledged.
fn publish(srv: &Server, subject: &str, hdr: &Header, data: &[&str]) {
    let mut c = client(srv);
    let ctx = Ctx::new();
    for d in data {
        let tok = c.publish_js(&ctx, subject, hdr, d.as_bytes()).unwrap();
        c.wait_js(&ctx, &tok, subject, Duration::from_secs(5))
            .unwrap();
    }
}

fn seq_of(p: Option<&String>) -> u64 {
    let p = p.expect("a position");
    let v = akit_config::value::parse(p).unwrap();
    let akit_config::value::Value::Object(m) = v else {
        panic!("{p}")
    };
    m.iter()
        .find(|(k, _)| k == "seq")
        .and_then(|(_, v)| match v {
            akit_config::value::Value::Number(n) => n.parse().ok(),
            _ => None,
        })
        .unwrap()
}

/// A context done after `d`: a hang guard.
fn guard(d: Duration) -> Ctx {
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    std::thread::spawn(move || {
        let _ = c2.sleep(d);
        c2.cancel();
    });
    ctx
}

type Recs = Arc<Mutex<Vec<Record>>>;

/// Runs `s` until it ends, or until it has `n` records and then is stopped; each record emitted
/// is acknowledged when `ack` says (fit's `collect`).
fn collect(
    s: &Arc<NatsSource>,
    from: Option<String>,
    once: bool,
    n: usize,
    ack: bool,
) -> (Vec<Record>, Result<(), String>) {
    let ctx = guard(Duration::from_secs(20));
    let out: Recs = Arc::default();
    let (o2, s2, c2) = (Arc::clone(&out), Arc::clone(s), ctx.clone());
    let emit = move |r: Record| -> Result<(), Stopped> {
        let mut o = o2.lock().unwrap();
        if ack && let Some(p) = &r.position {
            s2.acknowledged(p);
        }
        o.push(r);
        if n > 0 && o.len() >= n {
            c2.cancel();
        }
        Ok(())
    };
    let run = Run::new(from, once, "p", &emit);
    let mut res = s.run(&ctx, &run);
    let out = std::mem::take(&mut *out.lock().unwrap());
    if res.is_err() && n > 0 && out.len() >= n {
        res = Ok(());
    }
    ctx.cancel();
    (out, res)
}

fn stopped(r: &Result<(), String>) -> bool {
    r.as_ref().err().is_some_and(|e| e == &Stopped.to_string())
}

fn err_of(r: Result<(), String>) -> String {
    r.err().unwrap_or_default()
}

#[test]
fn provision() {
    let dir = std::env::temp_dir().join(format!("akit-nats-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |n: &str| dir.join(n).to_string_lossy().into_owned();
    std::fs::write(path("bad"), "not a certificate").unwrap();
    let seed = seed_of(&[0; 32]);
    std::fs::write(path("nkey"), format!("{seed}\n")).unwrap();
    std::fs::write(
        path("creds"),
        format!("-----BEGIN NATS USER JWT-----\na.b.c\n------END NATS USER JWT------\n-----BEGIN USER NKEY SEED-----\n{seed}\n------END USER NKEY SEED------\n"),
    )
    .unwrap();
    std::fs::write(
        path("badcreds"),
        "-----BEGIN NATS USER JWT-----\na.b.c\n------END\n-----BEGIN USER NKEY SEED-----\nSUXX\n",
    )
    .unwrap();
    // A variable every process has: the tests set none (that would take unsafe).
    let secret = path_var();
    let q = |s: &str| format!("{s:?}");
    let js = |kv: &[(&str, &str)]| {
        let mut v: Vec<(&str, &str)> = kv.to_vec();
        if !kv.iter().any(|(k, _)| *k == "servers") {
            v.push(("servers", r#"["n:4222"]"#));
        }
        params("", &v, true)
    };
    let (none, bad, badcreds) = (q(&path("none")), q(&path("bad")), q(&path("badcreds")));
    for p in [
        js(&[("servers", r#"["nohost"]"#)]),
        js(&[("servers", "[]")]),
        js(&[("token_env", r#""1bad""#)]),
        js(&[("token_env", r#""AKIT_NATS_TEST_UNSET""#)]),
        js(&[
            ("token_env", r#""PATH""#),
            ("username", r#""u""#),
            ("password_env", r#""PATH""#),
        ]),
        js(&[("username", r#""u""#)]),
        js(&[("password_env", r#""PATH""#)]),
        js(&[("nkey_file", &none)]),
        js(&[("nkey_file", &bad)]),
        js(&[("creds_file", &none)]),
        js(&[("creds_file", &badcreds)]),
        js(&[("creds_file", &bad)]),
        js(&[("ca_file", &bad)]),
        js(&[("tls", "true"), ("ca_file", &bad)]),
        js(&[("tls", "true"), ("ca_file", &none)]),
        js(&[("tls", "true"), ("cert_file", &bad)]),
        js(&[("tls", "true"), ("cert_file", &bad), ("key_file", &bad)]),
        js(&[("subjects", r#"["a.>.b"]"#)]),
        js(&[("subjects", r#"["a..b"]"#)]),
        js(&[("subjects", r#"["a.b*"]"#)]),
        js(&[("queue", r#""q""#)]),
        js(&[("mode", r#""other""#)]),
        js(&[("start", r#""later""#)]),
        js(&[("batch", "10001")]),
        js(&[("codec", r#"{"module": "nope"}"#)]),
        js(&[("nope", "1")]),
        r#"{"servers": ["n:4222"]}"#.to_owned(),
        r#"{"servers": ["n:4222"], "stream": "S", "consumer": "a.b"}"#.to_owned(),
        r#"{"servers": ["n:4222"], "mode": "core"}"#.to_owned(),
        r#"{"servers": ["n:4222"], "mode": "core", "subjects": ["a"], "queue": "q q"}"#.to_owned(),
        r#"{"servers": ["n:4222"], "mode": "core", "subjects": [" "]}"#.to_owned(),
        r#"{"servers": ["n:4222"], "mode": "core", "subjects": ["a"], "buffer": 1000001}"#
            .to_owned(),
    ] {
        assert!(load_source(&p).is_err(), "{p} loaded");
    }
    let s = load_source(&js(&[
        ("username", r#""u""#),
        ("password_env", r#""PATH""#),
        ("server_name", r#""n""#),
        ("timeout", r#""5s""#),
        ("name", r#""me""#),
        ("subjects", r#"["a.*", "b.>"]"#),
        ("tls", "true"),
    ]))
    .unwrap();
    let c = crate::wire_config(&s.conf().conn).unwrap();
    assert!(
        c.password == secret
            && c.server_name == "n"
            && c.dial_timeout == Duration::from_secs(5)
            && c.name == "me"
            && c.tls.is_some(),
        "{c:?}"
    );
    let s = load_source(&js(&[("nkey_file", &q(&path("nkey")))])).unwrap();
    let c = crate::wire_config(&s.conf().conn).unwrap();
    assert!(
        c.nkey.is_some() && c.name == "akit-sync" && c.dial_timeout == Duration::from_secs(10),
        "{c:?}"
    );
    let s = load_source(&js(&[("creds_file", &q(&path("creds")))])).unwrap();
    let c = crate::wire_config(&s.conf().conn).unwrap();
    assert!(c.nkey.is_some() && c.jwt == "a.b.c");
    let s = load_source(&js(&[("token_env", r#""PATH""#)])).unwrap();
    assert_eq!(crate::wire_config(&s.conf().conn).unwrap().token, secret);
    for p in [
        r#"{"servers": ["n:4222"], "subject": "{other}"}"#,
        r#"{"servers": ["n:4222"], "subject": "a b"}"#,
        r#"{"servers": ["n:4222"], "subject": "a.*"}"#,
        r#"{"servers": ["n:4222"], "subject": "a..{namespace}"}"#,
        r#"{"servers": ["n:4222"], "codec": {"module": "nope"}}"#,
        r#"{"servers": ["n:4222"], "max_in_flight": 100001}"#,
        r#"{"servers": []}"#,
    ] {
        assert!(load_sink(p).is_err(), "{p} loaded");
    }
    load_sink(r#"{"servers": ["n:4222"], "subject": "out.{namespace}"}"#).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

fn path_var() -> String {
    let v = std::env::var("PATH").unwrap_or_default();
    assert!(!v.is_empty(), "the tests need PATH set");
    v
}

#[test]
fn source_stream() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    let h: Header = vec![
        ("K".to_owned(), "1".to_owned()),
        ("K".to_owned(), "2".to_owned()),
        ("J".to_owned(), "x".to_owned()),
    ];
    publish(&srv, "s.a", &h, &["m1"]);
    publish(&srv, "s.b", &Vec::new(), &["m2", "m3"]);
    let s = source(
        &srv,
        &[
            ("create_consumer", "true"),
            ("subjects", r#"["s.>"]"#),
            ("batch", "2"),
            ("max_wait", r#""50ms""#),
        ],
    );
    let lags: Arc<Mutex<Vec<SourceLag>>> = Arc::default();
    let ctx = guard(Duration::from_secs(10));
    let recs: Recs = Arc::default();
    let (r2, c2) = (Arc::clone(&recs), ctx.clone());
    let emit = move |r: Record| -> Result<(), Stopped> {
        let mut v = r2.lock().unwrap();
        v.push(r);
        if v.len() == 3 {
            c2.cancel();
        }
        Ok(())
    };
    let l2 = Arc::clone(&lags);
    let lag = move |l: SourceLag| l2.lock().unwrap().push(l);
    let run = Run::new(None, false, "p", &emit).with_lag(&lag);
    let res = s.run(&ctx, &run);
    let recs = std::mem::take(&mut *recs.lock().unwrap());
    assert!(stopped(&res) && recs.len() == 3, "{res:?} {recs:?}");
    let r = &recs[0];
    assert!(
        r.source == "nats"
            && r.namespace == "s.a"
            && r.op == Some(Op::Message)
            && seq_of(r.position.as_ref()) == 1
            && r.commit_time.is_some(),
        "{r:?}"
    );
    assert_eq!(r.after.get("value"), Some(&Value::Bytes(b"m1".to_vec())));
    assert_eq!(r.after.get("subject").unwrap().text(), "s.a");
    let hs = r.after.get("headers").unwrap();
    assert_eq!(hs.get("K").unwrap().elems().len(), 2, "{hs:?}");
    assert_eq!(hs.get("J").unwrap().text(), "x");
    assert_eq!(r.after.get("sequence"), Some(&Value::Uint(1)));
    let lags = lags.lock().unwrap().clone();
    assert!(lags.len() == 3 && lags[2].unit == LAG_MESSAGES, "{lags:?}");
    // Nothing acknowledged: the consumer, found with messages pending, is made again from the
    // checkpoint.
    assert_eq!(srv.pending("S", "C").unwrap().0, 3);
    let (recs, res) = collect(&s, recs[1].position.clone(), false, 1, true);
    assert!(
        res.is_ok() && recs.len() == 1 && seq_of(recs[0].position.as_ref()) == 3,
        "{res:?} {recs:?}"
    );
    eventually("acknowledged", || srv.pending("S", "C") == Some((0, 3)));
    // Acknowledged ignores what is not its stream's.
    s.acknowledged(r#"{"stream":"T","seq":9}"#);
    s.acknowledged("nope");
    assert_eq!(s.acked(), 3);
}

#[test]
fn source_explicit_and_redelivery() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    publish(&srv, "s.a", &Vec::new(), &["1", "2", "3", "4"]);
    let mut c = client(&srv);
    c.create_consumer(
        &Ctx::new(),
        "S",
        &ConsumerConfig {
            durable: "C".to_owned(),
            ack_policy: "explicit".to_owned(),
            ack_wait: 30_000_000,
            ..ConsumerConfig::default()
        },
    )
    .unwrap();
    let s = source(&srv, &[("max_wait", r#""20ms""#), ("batch", "1")]);
    // A consumer of the user's own is read from its acknowledgement floor, whatever the
    // checkpoint says. Nothing is acknowledged while the four are emitted; the server delivers
    // them again, and they are kept, not emitted twice, then acknowledged each.
    let ctx = guard(Duration::from_secs(10));
    let recs: Recs = Arc::default();
    let (r2, s2, c2, srv2) = (Arc::clone(&recs), Arc::clone(&s), ctx.clone(), srv.clone());
    let emit = move |r: Record| -> Result<(), Stopped> {
        let mut v = r2.lock().unwrap();
        v.push(r);
        if v.len() == 4 {
            let last = v[3].position.clone().unwrap();
            std::thread::sleep(Duration::from_millis(100)); // ack_wait passes for all
            let (s3, c3, srv3) = (Arc::clone(&s2), c2.clone(), srv2.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100)); // they come again
                s3.acknowledged(&last);
                let until = Instant::now() + Duration::from_secs(5);
                while srv3.pending("S", "C").unwrap().0 != 0 && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
                c3.cancel();
            });
        }
        Ok(())
    };
    let run = Run::new(Some(position_of("S", 3)), false, "p", &emit);
    let res = s.run(&ctx, &run);
    let recs = recs.lock().unwrap().clone();
    assert!(
        stopped(&res) && recs.len() == 4 && seq_of(recs[0].position.as_ref()) == 1,
        "{res:?} {recs:?}"
    );
    assert_eq!(srv.pending("S", "C"), Some((0, 4)));
    // Ack policy all is refused on a consumer of the user's own.
    c.create_consumer(
        &Ctx::new(),
        "S",
        &ConsumerConfig {
            durable: "ALL".to_owned(),
            ack_policy: "all".to_owned(),
            ..ConsumerConfig::default()
        },
    )
    .unwrap();
    let (_, res) = collect(
        &source(&srv, &[("consumer", r#""ALL""#)]),
        None,
        false,
        0,
        false,
    );
    assert!(err_of(res).contains("ack policy all"));
}

/// A consumer the source makes, found with nothing pending and behind the checkpoint: what it
/// delivers up to the checkpoint is acknowledged, not emitted.
#[test]
fn source_behind_checkpoint() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    publish(&srv, "s.a", &Vec::new(), &["1", "2", "3"]);
    client(&srv)
        .create_consumer(
            &Ctx::new(),
            "S",
            &ConsumerConfig {
                durable: "C".to_owned(),
                ack_policy: "all".to_owned(),
                ..ConsumerConfig::default()
            },
        )
        .unwrap();
    let s = source(&srv, &[("create_consumer", "true")]);
    let (recs, res) = collect(&s, Some(position_of("S", 2)), true, 0, true);
    assert!(
        res.is_ok() && recs.len() == 1 && seq_of(recs[0].position.as_ref()) == 3,
        "{res:?} {recs:?}"
    );
    eventually("acknowledged", || srv.pending("S", "C") == Some((0, 3)));
}

#[test]
fn source_job() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    let s = source(
        &srv,
        &[("create_consumer", "true"), ("max_wait", r#""20ms""#)],
    );
    // An empty stream: done at once.
    let (recs, res) = collect(&s, None, true, 0, false);
    assert!(res.is_ok() && recs.is_empty(), "{res:?}");
    publish(&srv, "s.a", &Vec::new(), &["1", "2"]);
    publish(&srv, "s.b", &Vec::new(), &["3"]);
    let (recs, res) = collect(&s, None, true, 0, true);
    assert!(res.is_ok() && recs.len() == 3, "{res:?} {recs:?}");
    // A filter that the last message is not of: done when nothing is left.
    let f = source(
        &srv,
        &[
            ("consumer", r#""F""#),
            ("create_consumer", "true"),
            ("max_wait", r#""20ms""#),
            ("subjects", r#"["s.a"]"#),
            ("start", r#""all""#),
        ],
    );
    let (recs, res) = collect(&f, None, true, 0, true);
    assert!(res.is_ok() && recs.len() == 2, "{res:?} {recs:?}");
    // The checkpoint at the end: done.
    let (recs, res) = collect(&s, Some(position_of("S", 3)), true, 0, false);
    assert!(res.is_ok() && recs.is_empty(), "{res:?}");
    // A consumer gone when the job looks whether it is finished.
    let g = source(
        &srv,
        &[
            ("consumer", r#""G""#),
            ("create_consumer", "true"),
            ("max_wait", r#""20ms""#),
            ("subjects", r#"["s.a"]"#),
        ],
    );
    let ctx = guard(Duration::from_secs(10));
    let srv2 = srv.clone();
    let emit = move |r: Record| -> Result<(), Stopped> {
        if seq_of(r.position.as_ref()) == 2 {
            srv2.set_hook(Some(Arc::new(|_, subject| {
                if subject.starts_with("$JS.API.CONSUMER.INFO") {
                    Action::Fatal
                } else {
                    Action::Normal
                }
            })));
        }
        Ok(())
    };
    let res = g.run(&ctx, &Run::new(None, true, "p", &emit));
    srv.set_hook(None);
    assert!(res.is_err() && !stopped(&res), "{res:?}");
}

/// A delivery of a consumer the source makes that the run never reads shows as a gap in the
/// consumer sequence: the consumer is made again from what the sinks have (fit's decision 13).
#[test]
fn source_lost_delivery() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    publish(&srv, "s.a", &Vec::new(), &["1", "2", "3"]);
    let other = Arc::new(Mutex::new(client(&srv)));
    let steal = |o: &Arc<Mutex<Client>>| {
        let (msgs, res) = o.lock().unwrap().fetch(
            &Ctx::new(),
            "S",
            "C",
            FetchRequest {
                batch: 1,
                no_wait: true,
                ..FetchRequest::default()
            },
            Duration::from_secs(2),
            &mut |_| {},
        );
        (msgs.len(), res)
    };
    let s = source(
        &srv,
        &[
            ("create_consumer", "true"),
            ("batch", "1"),
            ("max_wait", r#""20ms""#),
        ],
    );
    let ctx = guard(Duration::from_secs(10));
    let seqs: Arc<Mutex<Vec<u64>>> = Arc::default();
    let (q2, s2, c2, o2) = (
        Arc::clone(&seqs),
        Arc::clone(&s),
        ctx.clone(),
        Arc::clone(&other),
    );
    let emit = move |r: Record| -> Result<(), Stopped> {
        let mut q = q2.lock().unwrap();
        q.push(seq_of(r.position.as_ref()));
        s2.acknowledged(r.position.as_ref().unwrap());
        if q.len() == 1 {
            // Delivered to someone else: lost to this run.
            let (n, res) = steal(&o2);
            assert!(n == 1 && res.is_ok(), "{res:?}");
        }
        if q.len() == 3 {
            c2.cancel();
        }
        Ok(())
    };
    let res = s.run(&ctx, &Run::new(None, false, "p", &emit));
    assert!(
        stopped(&res) && *seqs.lock().unwrap() == [1, 2, 3],
        "{res:?} {seqs:?}"
    );
    // A pull answered 409 by a leader's move, the consumer kept, after it delivered to someone
    // else: the consumer is made again too.
    publish(&srv, "s.a", &Vec::new(), &["4", "5"]);
    let s = source(
        &srv,
        &[
            ("create_consumer", "true"),
            ("batch", "1"),
            ("max_wait", r#""5s""#),
        ],
    );
    let ctx = guard(Duration::from_secs(10));
    seqs.lock().unwrap().clear();
    let (q2, s2, c2, o2, srv2) = (
        Arc::clone(&seqs),
        Arc::clone(&s),
        ctx.clone(),
        Arc::clone(&other),
        srv.clone(),
    );
    let emit = move |r: Record| -> Result<(), Stopped> {
        let mut q = q2.lock().unwrap();
        q.push(seq_of(r.position.as_ref()));
        s2.acknowledged(r.position.as_ref().unwrap());
        match q.len() {
            1 => {
                let _ = steal(&o2);
                let srv3 = srv2.clone();
                std::thread::spawn(move || {
                    let until = Instant::now() + Duration::from_secs(5);
                    while srv3.move_leader("S", "C") == 0 && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    publish(&srv3, "s.a", &Vec::new(), &["6"]);
                });
            }
            3 => c2.cancel(),
            _ => {}
        }
        Ok(())
    };
    let res = s.run(
        &ctx,
        &Run::new(Some(position_of("S", 3)), false, "p", &emit),
    );
    assert!(
        stopped(&res) && *seqs.lock().unwrap() == [4, 5, 6],
        "{res:?} {seqs:?}"
    );
    // The consumer cannot be made again: the run ends with the error.
    publish(&srv, "s.a", &Vec::new(), &["7", "8"]);
    let s = source(
        &srv,
        &[
            ("create_consumer", "true"),
            ("batch", "1"),
            ("max_wait", r#""20ms""#),
            ("timeout", r#""300ms""#),
        ],
    );
    let ctx = guard(Duration::from_secs(10));
    let n = Arc::new(AtomicUsize::new(0));
    let (n2, o2, srv2) = (Arc::clone(&n), Arc::clone(&other), srv.clone());
    let emit = move |_: Record| -> Result<(), Stopped> {
        if n2.fetch_add(1, Ordering::SeqCst) == 0 {
            let _ = steal(&o2);
            publish(&srv2, "s.a", &Vec::new(), &["9"]);
            srv2.set_hook(Some(Arc::new(|_, subject| {
                if subject.starts_with("$JS.API.CONSUMER.DELETE") {
                    Action::Fatal
                } else {
                    Action::Normal
                }
            })));
        }
        Ok(())
    };
    let res = s.run(
        &ctx,
        &Run::new(Some(position_of("S", 6)), false, "p", &emit),
    );
    srv.set_hook(None);
    let e = err_of(res);
    assert!(
        e.contains("consumer C of S") && n.load(Ordering::SeqCst) == 1,
        "{e} {n:?}"
    );
}

#[test]
fn source_consumer_lost() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    publish(&srv, "s.a", &Vec::new(), &["1", "2"]);
    let s = source(
        &srv,
        &[
            ("create_consumer", "true"),
            ("max_wait", r#""2s""#),
            ("start", r#""new""#),
        ],
    );
    let srv2 = srv.clone();
    std::thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(5);
        while srv2.pending("S", "C").is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(50));
        srv2.remove_consumer("S", "C"); // under the waiting pull: 409
        while srv2.pending("S", "C").is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut c = client(&srv2);
        c.publish(&Ctx::new(), "s.a", "", None, b"3").unwrap();
        c.flush(&Ctx::new()).unwrap();
    });
    let (recs, res) = collect(&s, None, false, 1, false);
    // start new skipped 1 and 2; the consumer made again after what is acknowledged (0, so
    // new again) delivers 3 only.
    assert!(
        res.is_ok() && recs.len() == 1 && seq_of(recs[0].position.as_ref()) == 3,
        "{res:?} {recs:?}"
    );
}

#[test]
fn consumer_config() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    let s = source(
        &srv,
        &[
            ("create_consumer", "true"),
            ("ack_wait", r#""2m""#),
            ("max_ack_pending", "5"),
            ("subjects", r#"["s.a", "s.b"]"#),
        ],
    );
    let (_, res) = collect(&s, None, true, 0, false);
    res.unwrap();
    let cc = s.consumer_config_of(0);
    assert!(
        cc.ack_wait == 120_000_000_000
            && cc.max_ack_pending == 5
            && cc.filter_subjects.len() == 2
            && cc.ack_policy == "all"
            && cc.deliver_policy == "all",
        "{cc:?}"
    );
    let cc = s.consumer_config_of(7);
    assert!(cc.deliver_policy == "by_start_sequence" && cc.opt_start_seq == 8);
    let ci = client(&srv).consumer_info(&Ctx::new(), "S", "C").unwrap();
    assert_eq!(ci.ack_policy, "all");
}

#[test]
fn source_errors() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    let s = source(&srv, &[]);
    let (_, res) = collect(&s, None, false, 0, false);
    assert!(err_of(res).contains("create_consumer is not set"));
    let (_, res) = collect(
        &s,
        Some(r#"{"stream":"T","seq":1}"#.to_owned()),
        false,
        0,
        false,
    );
    assert!(err_of(res).contains("stream T"));
    let (_, res) = collect(&s, Some("nope".to_owned()), false, 0, false);
    assert!(res.is_err());
    let nostream = source(&srv, &[("stream", r#""X""#), ("create_consumer", "true")]);
    let (_, res) = collect(&nostream, None, false, 0, false);
    assert!(err_of(res).contains("not found"));
    // A job whose stream info fails.
    let job = source(&srv, &[("create_consumer", "true")]);
    srv.set_hook(Some(Arc::new(|_, subject| {
        if subject.starts_with("$JS.API.STREAM.INFO") {
            Action::Fatal
        } else {
            Action::Normal
        }
    })));
    let (_, res) = collect(&job, None, true, 0, false);
    assert!(res.is_err());
    // A pull whose connection is lost: the run fails.
    let pull = source(&srv, &[("consumer", r#""P""#), ("create_consumer", "true")]);
    srv.set_hook(Some(Arc::new(|_, subject| {
        if subject.starts_with("$JS.API.CONSUMER.MSG.NEXT") {
            Action::Close
        } else {
            Action::Normal
        }
    })));
    let (_, res) = collect(&pull, None, false, 0, false);
    let e = err_of(res);
    assert!(e.contains("pull from P"), "{e}");
    srv.set_hook(None);
    // A consumer deleted under a pull, not to be made again.
    srv.add_stream("Q", &["q.>"]);
    client(&srv)
        .create_consumer(
            &Ctx::new(),
            "Q",
            &ConsumerConfig {
                durable: "C".to_owned(),
                ack_policy: "explicit".to_owned(),
                ..ConsumerConfig::default()
            },
        )
        .unwrap();
    let lost = source(&srv, &[("stream", r#""Q""#), ("max_wait", r#""2s""#)]);
    let srv2 = srv.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        srv2.remove_consumer("Q", "C");
    });
    let (_, res) = collect(&lost, None, false, 0, false);
    assert!(err_of(res).contains("create_consumer is not set"));
    // A message whose reply is not JetStream's.
    assert!(wire::parse_meta("x").is_err());
    // The server is down.
    srv.close();
    let down = source(&srv, &[("timeout", r#""200ms""#)]);
    let (_, res) = collect(&down, None, false, 0, false);
    assert!(res.is_err());
    assert!(down.test(&Ctx::new()).is_err());
}

#[test]
fn source_emit_fails() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    publish(&srv, "s.a", &Vec::new(), &["1"]);
    let s = source(&srv, &[("create_consumer", "true")]);
    let ctx = guard(Duration::from_secs(10));
    let emit = |_: Record| -> Result<(), Stopped> { Err(Stopped) };
    let res = s.run(&ctx, &Run::new(None, false, "p", &emit));
    assert!(stopped(&res), "{res:?}");
    let c = source(&srv, &[("mode", r#""core""#), ("subjects", r#"["c.>"]"#)]);
    let srv2 = srv.clone();
    std::thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(5);
        while srv2.subscribed("c.x") == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut p = client(&srv2);
        p.publish(&Ctx::new(), "c.x", "", None, b"v").unwrap();
        p.flush(&Ctx::new()).unwrap();
    });
    let res = c.run(&ctx, &Run::new(None, false, "p", &emit));
    assert!(stopped(&res), "{res:?}");
}

#[test]
fn source_codecs() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    publish(
        &srv,
        "s.a",
        &Vec::new(),
        &["two", "bad", "none", "row", "scalar"],
    );
    let split = r#"{"module": "nats_test_split"}"#;
    let s = source(&srv, &[("create_consumer", "true"), ("codec", split)]);
    let (recs, res) = collect(&s, None, true, 0, false);
    assert!(res.is_ok() && recs.len() == 7, "{res:?} {}", recs.len());
    // two: a transaction of two message records, the second's own subject kept.
    assert!(
        recs[0].tx.id == "S@1"
            && recs[0].tx.first
            && recs[0].position.is_none()
            && recs[1].tx.last
            && seq_of(recs[1].position.as_ref()) == 1,
        "{:?} {:?}",
        recs[0],
        recs[1]
    );
    assert_eq!(recs[1].after.get("subject").unwrap().text(), "mine");
    for (i, why) in ["bad data", "the codec made no record of it"]
        .iter()
        .enumerate()
    {
        assert_eq!(recs[2 + i].after.get("error").unwrap().text(), *why);
    }
    // row: no metadata in rows without metadata_field; the codec's own transaction and
    // namespace kept.
    assert!(
        recs[4].after.get("subject").is_none()
            && recs[5].tx.id == "mine"
            && recs[5].namespace == "own"
            && recs[4].tx.id == "S@4",
        "{:?} {:?}",
        recs[4],
        recs[5]
    );
    assert_eq!(recs[6].after, Value::String("s".to_owned()));
    // Origins: the stream, the sequence and the record's place in its message.
    assert!(recs[1].origin.stream == "S" && recs[1].origin.n[..2] == [1, 1]);
    let m = source(
        &srv,
        &[
            ("consumer", r#""M""#),
            ("create_consumer", "true"),
            ("codec", split),
            ("metadata_field", r#""_nats""#),
            ("namespace", r#""ns""#),
        ],
    );
    let (recs, res) = collect(&m, None, true, 0, false);
    assert!(res.is_ok() && recs.len() == 7, "{res:?}");
    let md = recs[4].after.get("_nats").unwrap();
    assert!(
        recs[4].namespace == "ns" && recs[5].namespace == "ns",
        "{:?}",
        recs[4]
    );
    assert_eq!(md.get("stream").unwrap().text(), "S");
}

#[test]
fn source_core() {
    let srv = Server::start(Options::default());
    let s = source(
        &srv,
        &[
            ("mode", r#""core""#),
            ("subjects", r#"["t.>", "u"]"#),
            ("queue", r#""q""#),
        ],
    );
    let (_, res) = collect(&s, None, true, 0, false);
    assert!(err_of(res).contains("core"));
    let srv2 = srv.clone();
    std::thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(5);
        while (srv2.subscribed("t.a") == 0 || srv2.subscribed("u") == 0) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut c = client(&srv2);
        let h: Header = vec![("H".to_owned(), "v".to_owned())];
        c.publish(&Ctx::new(), "t.a", "", Some(&h), b"1").unwrap();
        c.publish(&Ctx::new(), "u", "", None, b"2").unwrap();
        c.flush(&Ctx::new()).unwrap();
    });
    let (recs, res) = collect(&s, None, false, 2, false);
    assert!(
        res.is_ok() && recs.len() == 2 && recs[0].position.is_none(),
        "{res:?} {recs:?}"
    );
    let mut ns: Vec<&str> = recs.iter().map(|r| r.namespace.as_str()).collect();
    ns.sort_unstable();
    assert_eq!(ns, ["t.a", "u"]);
    assert!(recs[0].after.get("stream").is_none() && !recs[0].origin.is_set());
    // The subscriptions end with the run.
    eventually("unsubscribed", || srv.subscribed("u") == 0);
}

#[test]
fn test_() {
    let srv = Server::start(Options {
        user: "u".to_owned(),
        pass: path_var(),
        ..Options::default()
    });
    srv.add_stream("S", &["s.>"]);
    let auth = |kv: &[(&'static str, &'static str)]| {
        let mut v = kv.to_vec();
        v.push(("username", r#""u""#));
        v.push(("password_env", r#""PATH""#));
        v
    };
    let ctx = Ctx::new();
    let e = source(&srv, &auth(&[])).test(&ctx).unwrap_err();
    assert!(e.contains("consumer C"), "{e}");
    source(&srv, &auth(&[("create_consumer", "true")]))
        .test(&ctx)
        .unwrap();
    let e = source(&srv, &auth(&[("stream", r#""X""#)]))
        .test(&ctx)
        .unwrap_err();
    assert!(e.contains("stream X"), "{e}");
    source(
        &srv,
        &auth(&[("mode", r#""core""#), ("subjects", r#"["a"]"#)]),
    )
    .test(&ctx)
    .unwrap();
    sink(&srv, &auth(&[])).test(&ctx).unwrap();
    assert!(sink(&srv, &[("timeout", r#""200ms""#)]).test(&ctx).is_err());
}

#[test]
fn auth_modes() {
    let mut seed = [0u8; 32];
    seed[3] = 9;
    let kp = KeyPair::parse_seed(&seed_of(&seed)).unwrap();
    let public = kp.public().to_owned();
    let dir = std::env::temp_dir().join(format!("akit-nats-auth-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let nkey = dir.join("nkey").to_string_lossy().into_owned();
    std::fs::write(&nkey, seed_of(&seed)).unwrap();
    use akio_crypto::base64::URL_SAFE_NO_PAD;
    let jwt = format!(
        "{}.{}.x",
        URL_SAFE_NO_PAD.encode(b"{}"),
        URL_SAFE_NO_PAD.encode(format!(r#"{{"sub":"{public}"}}"#).as_bytes())
    );
    let creds = dir.join("creds").to_string_lossy().into_owned();
    std::fs::write(
        &creds,
        format!(
            "-----BEGIN NATS USER JWT-----\n{jwt}\n------END NATS USER JWT------\n-----BEGIN USER NKEY SEED-----\n{}\n------END USER NKEY SEED------\n",
            seed_of(&seed)
        ),
    )
    .unwrap();
    let (qn, qc) = (format!("{nkey:?}"), format!("{creds:?}"));
    for (o, kv) in [
        (
            Options {
                token: path_var(),
                ..Options::default()
            },
            vec![("token_env", r#""PATH""#)],
        ),
        (
            Options {
                nkey: public.clone(),
                ..Options::default()
            },
            vec![("nkey_file", qn.as_str())],
        ),
        (
            Options {
                jwt: true,
                ..Options::default()
            },
            vec![("creds_file", qc.as_str())],
        ),
    ] {
        let srv = Server::start(o);
        sink(&srv, &kv).test(&Ctx::new()).unwrap();
        srv.close();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn batch_of(n: u64) -> Vec<Arc<Record>> {
    (0..n)
        .map(|i| Arc::new(akit_sync::testconn::generate_record("s.gen", i, n, 1)))
        .collect()
}

fn gen_owned(n: u64) -> Vec<Record> {
    (0..n)
        .map(|i| akit_sync::testconn::generate_record("s.gen", i, n, 1))
        .collect()
}

fn arcs(v: Vec<Record>) -> Vec<Arc<Record>> {
    v.into_iter().map(Arc::new).collect()
}

fn failed(r: Result<(), WriteError>) -> WriteError {
    r.expect_err("an error")
}

#[test]
fn sink_() {
    let srv = Server::start(Options {
        max_payload: 4096,
        ..Options::default()
    });
    srv.add_stream("S", &["s.>"]);
    let k = sink(&srv, &[("max_in_flight", "2")]);
    let ctx = Ctx::new();
    let batch = batch_of(5);
    k.write(&ctx, &batch).unwrap();
    k.write(&ctx, &batch[2..]).unwrap();
    let msgs = srv.messages("S");
    assert!(
        msgs.len() == 5
            && msgs[0].subject == "s.gen"
            && String::from_utf8_lossy(&msgs[0].header).contains("Nats-Msg-Id"),
        "{}",
        msgs.len()
    );
    // Records the codec cannot make, or of a bad subject, fail at once.
    let mut bad = gen_owned(3);
    "a b".clone_into(&mut bad[1].namespace);
    let e = failed(k.write(&ctx, &arcs(bad)));
    assert!(e.index == Some(1) && e.permanent, "{e:?}");
    let c = sink(
        &srv,
        &[
            ("codec", r#"{"module": "nats_test_split"}"#),
            ("subject", r#""s.{namespace}""#),
        ],
    );
    let mut bad = gen_owned(2);
    bad[0].position = Some(r#"{"n":100}"#.to_owned()); // not the record written above
    "fail.codec".clone_into(&mut bad[1].namespace);
    let e = failed(c.write(&ctx, &arcs(bad)));
    assert!(e.index == Some(1) && e.permanent, "{e:?}");
    assert_eq!(srv.messages("S").last().unwrap().subject, "s.s.gen");
    // Too large for the server.
    let mut big = gen_owned(2);
    big[1].after = Value::Map(vec![Field::new("value", Value::Bytes(vec![0; 5000]))]);
    let e = failed(k.write(&ctx, &arcs(big)));
    assert!(e.index == Some(1) && e.permanent, "{e:?}");
    // No stream takes the subject: the record fails, not permanently.
    let mut none = gen_owned(2);
    "nostream".clone_into(&mut none[0].namespace);
    let e = failed(k.write(&ctx, &arcs(none)));
    assert!(e.index == Some(0) && !e.permanent, "{e:?}");
    // A record that fails after one whose acknowledgement fails: the first's error.
    let mut none = gen_owned(2);
    "nostream".clone_into(&mut none[0].namespace);
    "a b".clone_into(&mut none[1].namespace);
    let e = failed(k.write(&ctx, &arcs(none)));
    assert!(e.index == Some(0) && !e.permanent, "{e:?}");
    // An acknowledgement that never comes.
    srv.set_hook(Some(Arc::new(|_, subject| {
        if subject == "s.gen" {
            Action::Drop
        } else {
            Action::Normal
        }
    })));
    let short = sink(&srv, &[("timeout", r#""100ms""#)]);
    let e = failed(short.write(&ctx, &batch_of(1)));
    assert_eq!(e.index, Some(0));
    // The connection lost after a publish: that record fails, and the next batch goes on
    // another connection.
    srv.set_hook(Some(Arc::new(|_, subject| {
        if subject == "s.gen" {
            Action::Close
        } else {
            Action::Normal
        }
    })));
    let e = failed(k.write(&ctx, &batch_of(3)));
    assert_eq!(e.index, Some(0), "{e:?}");
    srv.set_hook(None);
    let _ = k.write(&ctx, &batch_of(3));
    k.write(&ctx, &batch_of(3)).unwrap();
    srv.close();
    assert!(
        sink(&srv, &[("timeout", r#""100ms""#)])
            .write(&ctx, &batch_of(1))
            .is_err()
    );
}

#[test]
fn sink_core() {
    let srv = Server::start(Options {
        max_payload: 4096,
        ..Options::default()
    });
    let k = sink(
        &srv,
        &[("mode", r#""core""#), ("subject", r#""c.{namespace}""#)],
    );
    let ctx = Ctx::new();
    let mut c = client(&srv);
    c.subscribe(&ctx, "c.>", "").unwrap();
    c.flush(&ctx).unwrap();
    k.write(&ctx, &batch_of(2)).unwrap();
    let wire::Event::Msg(_, m) = c.next(&guard(Duration::from_secs(5))).unwrap() else {
        panic!()
    };
    assert_eq!(m.subject, "c.s.gen");
    let mut big = gen_owned(2);
    big[1].after = Value::Map(vec![Field::new("value", Value::Bytes(vec![0; 5000]))]);
    let e = failed(k.write(&ctx, &arcs(big)));
    assert!(e.index == Some(1) && e.permanent, "{e:?}");
    srv.close();
    assert!(
        k.write(&guard(Duration::from_millis(300)), &batch_of(1))
            .is_err()
    );
}

/// The acknowledgements under ack policy none: let go of, nothing sent.
#[test]
fn acker() {
    let srv = Server::start(Options::default());
    let s = source(&srv, &[]);
    s.acknowledged(r#"{"stream":"S","seq":1}"#); // no run, no client
    s.add_pending_of(2, "$JS.ACK.S.C.1.2.2.0.0");
    s.add_pending_of(1, "$JS.ACK.S.C.1.1.1.0.0");
    assert_eq!(s.pending_seqs(), [1, 2]);
    s.set_policy("none");
    let mut c = client(&srv);
    s.acknowledged(r#"{"stream":"S","seq":2}"#);
    s.send_acks_with(&mut c);
    assert!(s.pending_seqs().is_empty());
}

/// Keys go as Fit-Key, with Fit-Op and Fit-Namespace, and come back as the records' keys
/// (fit's decision 6): strings as they are, anything else as plain JSON; a value a header line
/// cannot hold is left out.
#[test]
fn key_headers() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    let k = sink(&srv, &[]);
    let mut recs = gen_owned(6);
    recs[0].key = Value::String("k0".to_owned());
    recs[1].key = Value::Map(vec![Field::new("id", Value::Int(7))]);
    recs[2].key = Value::Bytes(b"bx".to_vec());
    recs[3].key = Value::Null;
    recs[4].key = Value::String("a\r\nb".to_owned());
    recs[5].key = Value::String(String::new());
    k.write(&Ctx::new(), &arcs(recs)).unwrap();
    let h = String::from_utf8_lossy(&srv.messages("S")[1].header).into_owned();
    assert!(
        h.contains("Fit-Op: insert")
            && h.contains("Fit-Namespace: s.gen")
            && h.contains(r#"Fit-Key: {"id":7}"#),
        "{h}"
    );
    assert!(!String::from_utf8_lossy(&srv.messages("S")[4].header).contains("Fit-Key"));
    let (got, res) = collect(
        &source(
            &srv,
            &[("create_consumer", "true"), ("max_wait", r#""50ms""#)],
        ),
        None,
        true,
        0,
        true,
    );
    assert!(res.is_ok() && got.len() == 6, "{res:?}");
    let want = [
        Value::String("k0".to_owned()),
        Value::String(r#"{"id":7}"#.to_owned()),
        Value::String("bx".to_owned()),
        Value::Null,
        Value::Null,
        Value::String(String::new()),
    ];
    for (i, r) in got.iter().enumerate() {
        assert_eq!(r.key, want[i], "{i}");
    }
    // The header's name is matched without regard to case.
    let s = source(&srv, &[("mode", r#""core""#), ("subjects", r#"["x.>"]"#)]);
    let m = wire::Msg {
        subject: "x.a".to_owned(),
        header: vec![("fit-key".to_owned(), "h".to_owned())],
        data: b"v".to_vec(),
        ..wire::Msg::default()
    };
    assert_eq!(s.records_of(&m)[0].key, Value::String("h".to_owned()));
    // Core publishes carry them too; a namespace with a line break is left out.
    let c = sink(&srv, &[("mode", r#""core""#), ("subject", r#""c.x""#)]);
    let mut sub = client(&srv);
    sub.subscribe(&Ctx::new(), "c.x", "").unwrap();
    sub.flush(&Ctx::new()).unwrap();
    let mut one = gen_owned(1);
    one[0].key = Value::Int(3);
    "n\n".clone_into(&mut one[0].namespace);
    c.write(&Ctx::new(), &arcs(one)).unwrap();
    let wire::Event::Msg(_, m) = sub.next(&guard(Duration::from_secs(5))).unwrap() else {
        panic!()
    };
    let get = |n: &str| wire::header_get(&m.header, n).map(str::to_owned);
    assert!(
        get("Fit-Key").as_deref() == Some("3")
            && get("Fit-Op").is_some()
            && get("Fit-Namespace").is_none(),
        "{:?}",
        m.header
    );
}

/// An acknowledgement that comes once the run has ended goes on the client kept.
#[test]
fn late_acknowledgement() {
    let srv = Server::start(Options::default());
    srv.add_stream("S", &["s.>"]);
    publish(&srv, "s.a", &Vec::new(), &["1", "2"]);
    let s = source(
        &srv,
        &[("create_consumer", "true"), ("max_wait", r#""20ms""#)],
    );
    let (recs, res) = collect(&s, None, false, 2, false);
    assert!(res.is_ok() && recs.len() == 2, "{res:?}");
    assert_eq!(srv.pending("S", "C").unwrap().0, 2);
    s.acknowledged(recs[1].position.as_ref().unwrap());
    eventually("acknowledged", || srv.pending("S", "C") == Some((0, 2)));
}
