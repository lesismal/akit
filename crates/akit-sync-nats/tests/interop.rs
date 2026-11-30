//! Interop with real servers (fit's `test/sync/nats_test.go`): nats-server 2.10 and 2.11, each a
//! cluster of three JetStream nodes, and a node of each with TLS, in Docker on the benchmark
//! host, started by `tests/sync/nats.sh`. Each test runs when the variables the script sets are
//! there, and is skipped otherwise, as in CI; with `AKIT_SYNC_INTEROP=required`, a missing
//! cluster fails the test.
//!
//!   AKIT_SYNC_NATS_210, AKIT_SYNC_NATS_211                    a cluster's servers, host:port,
//!                                                              comma separated
//!   AKIT_SYNC_NATS_CONTAINERS_210, _211                       its nodes' containers
//!   AKIT_SYNC_NATS_TLS_210, _211                              the TLS node, host:port
//!   AKIT_SYNC_NATS_CA                                          the CA the TLS nodes' chain to
//!   AKIT_SYNC_NATS_USER, AKIT_SYNC_NATS_PASSWORD              the user every node takes
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::panic
)]

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{
    Ctx, Field, Options, Point, Record, Registry, Run, Runtime, Sink, Source, Stopped, Value,
    run_pipeline,
};
use akit_sync_nats::wire::{
    self, API_PREFIX, Client, ConsumerConfig, FetchRequest, StreamConfig, header_get,
};
use akit_sync_net::{Net, TlsFiles, tls_config};

/// The variable the connectors read the password from: the script's own.
const PASSWORD_ENV: &str = "AKIT_SYNC_NATS_PASSWORD";

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

/// A cluster of `nats.sh`'s.
struct Cluster {
    name: String,
    servers: Vec<String>,
    containers: Vec<String>,
    tls: Option<String>,
    user: String,
    password: String,
}

fn clusters() -> Vec<Cluster> {
    let mut out = Vec::new();
    for v in ["210", "211"] {
        let Some(s) = env(&format!("AKIT_SYNC_NATS_{v}")) else {
            continue;
        };
        out.push(Cluster {
            name: format!("nats-{v}"),
            servers: s.split(',').map(str::to_owned).collect(),
            containers: env(&format!("AKIT_SYNC_NATS_CONTAINERS_{v}"))
                .unwrap_or_default()
                .split(',')
                .filter(|c| !c.is_empty())
                .map(str::to_owned)
                .collect(),
            tls: env(&format!("AKIT_SYNC_NATS_TLS_{v}")),
            user: env("AKIT_SYNC_NATS_USER").unwrap_or_default(),
            password: env(PASSWORD_ENV).unwrap_or_default(),
        });
    }
    if out.is_empty() {
        assert!(
            env("AKIT_SYNC_INTEROP").as_deref() != Some("required"),
            "neither AKIT_SYNC_NATS_210 nor AKIT_SYNC_NATS_211 is set"
        );
        eprintln!(
            "no NATS: AKIT_SYNC_NATS_210 and _211 are not set (tests/sync/nats.sh sets them)"
        );
    }
    out
}

impl Cluster {
    fn client(&self) -> Client {
        Client::dial(
            &Net::own().unwrap(),
            wire::Config {
                servers: self.servers.clone(),
                user: self.user.clone(),
                password: self.password.clone(),
                reconnect_wait: Duration::from_millis(100),
                dial_timeout: Duration::from_secs(10),
                ..wire::Config::default()
            },
            &guard(Duration::from_secs(30)),
        )
        .unwrap()
    }

    /// A connector's connection params, with `extra`, as JSON members.
    fn params(&self, extra: &str) -> String {
        format!(
            r#"{{"servers": {:?}, "username": {:?}, "password_env": "{PASSWORD_ENV}"{extra}}}"#,
            self.servers, self.user
        )
    }
}

/// A context done after `d`: a hang guard (rule 31).
fn guard(d: Duration) -> Ctx {
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    std::thread::spawn(move || {
        let _ = c2.sleep(d);
        c2.cancel();
    });
    ctx
}

/// A stream of `replicas` taking `name.>`, a new one each run, deleted when the guard goes;
/// made again while the cluster elects its leaders.
struct Stream<'a> {
    c: &'a Mutex<Client>,
    name: String,
}

impl Drop for Stream<'_> {
    fn drop(&mut self) {
        let mut c = self
            .c
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = c.request(
            &Ctx::new(),
            &format!("{API_PREFIX}STREAM.DELETE.{}", self.name),
            None,
            &[],
            Duration::from_secs(10),
        );
    }
}

fn stream<'a>(c: &'a Mutex<Client>, prefix: &str, replicas: u32) -> Stream<'a> {
    let name = format!("{}_{}", prefix.to_ascii_uppercase(), now_nanos());
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let r = c.lock().unwrap().create_stream(
            &Ctx::new(),
            &StreamConfig {
                name: name.clone(),
                subjects: vec![format!("{name}.>")],
                storage: "file".to_owned(),
                replicas,
                duplicates: 5 * 60 * 1_000_000_000,
            },
        );
        match r {
            Ok(_) => break,
            Err(e) => {
                assert!(Instant::now() < until, "stream {name}: {e}");
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
    Stream { c, name }
}

/// A stream read whole, through a consumer of its own of ack policy none: the messages, in
/// order.
fn read_all(c: &Mutex<Client>, stream: &str) -> Vec<wire::Msg> {
    let mut c = c.lock().unwrap();
    let ctx = guard(Duration::from_secs(300));
    let cons = format!("read{}", now_nanos());
    c.create_consumer(
        &ctx,
        stream,
        &ConsumerConfig {
            durable: cons.clone(),
            ack_policy: "none".to_owned(),
            deliver_policy: "all".to_owned(),
            ..ConsumerConfig::default()
        },
    )
    .unwrap();
    let total = c.stream_info(&ctx, stream).unwrap().state.msgs;
    let mut out = Vec::new();
    while (out.len() as u64) < total {
        assert!(!ctx.is_done(), "{} of {total} read", out.len());
        let (msgs, res) = c.fetch(
            &ctx,
            stream,
            &cons,
            FetchRequest {
                batch: 500,
                expires: Duration::from_secs(1),
                no_wait: false,
            },
            Duration::from_secs(11),
            &mut |_| {},
        );
        if let Err(e) = res {
            assert!(matches!(e, wire::Error::Timeout(_)), "{e}");
        }
        out.extend(msgs);
    }
    let _ = c.delete_consumer(&ctx, stream, &cons);
    out
}

fn sync_conf(dir: &str, pipeline: &str) -> akit_config::sync::Sync {
    akit_config::from_json(
        &format!(r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{pipeline}]}}}}"#),
        None,
    )
    .map_err(|e| e.to_string())
    .unwrap()
    .sync
    .unwrap()
}

fn registry() -> Registry {
    akit_sync_nats::register(Registry::standard())
}

fn sink_of(params: &str) -> Arc<dyn Sink> {
    let c = sync_conf(
        "x",
        &format!(
            r#"{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "n", "sink": {{"module": "nats", "params": {params}}}}}]}}"#
        ),
    );
    let SinkModule::Nats(s) = &c.pipelines[0].sinks[0].sink else {
        panic!()
    };
    Arc::new(akit_sync_nats::sink(s, &registry()).unwrap())
}

fn source_of(params: &str) -> Arc<dyn Source> {
    let c = sync_conf(
        "x",
        &format!(
            r#"{{"name": "p", "source": {{"module": "nats", "params": {params}}}, "sinks": [{{"name": "n", "sink": {{"module": "memory"}}}}]}}"#
        ),
    );
    let SourceConf::Nats(s) = &c.pipelines[0].source else {
        panic!()
    };
    Arc::new(akit_sync_nats::source(s, &registry()).unwrap())
}

/// Runs a source until it ends (a job), or until it has `n` records then stops it, each record
/// acknowledged.
fn collect(s: &Arc<dyn Source>, once: bool, n: usize) -> (Vec<Record>, Result<(), String>) {
    let ctx = guard(Duration::from_secs(60));
    let out: Arc<Mutex<Vec<Record>>> = Arc::default();
    let (o2, s2, c2) = (Arc::clone(&out), Arc::clone(s), ctx.clone());
    let emit = move |r: Record| -> Result<(), Stopped> {
        let mut o = o2.lock().unwrap();
        if let Some(p) = &r.position {
            s2.acknowledged(p);
        }
        o.push(r);
        if n > 0 && o.len() >= n {
            c2.cancel();
        }
        Ok(())
    };
    let mut res = s.run(&ctx, &Run::new(None, once, "p", &emit));
    let out = std::mem::take(&mut *out.lock().unwrap());
    if n > 0 && out.len() >= n {
        res = Ok(());
    }
    ctx.cancel();
    (out, res)
}

fn generated(n: u64, tx: u64) -> Vec<Record> {
    (0..n)
        .map(|i| akit_sync::testconn::generate_record("gen", i, n, tx))
        .collect()
}

fn arcs(v: Vec<Record>) -> Vec<Arc<Record>> {
    v.into_iter().map(Arc::new).collect()
}

struct Rnd(u64);

impl Rnd {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// A stream copied to another through the nats source and sink, killed at random crash points
/// and started again from the checkpoint, while a node of the cluster restarts: the copy holds
/// each message once, the duplicate window dropping what a replay sends again (fit's
/// `TestNATSStreamAcrossKills`).
#[test]
fn stream_across_kills() {
    for n in clusters() {
        let seed = env("AKIT_SYNC_SEED")
            .and_then(|s| s.parse().ok())
            .unwrap_or((now_nanos() as u64) | 1);
        eprintln!("{}: seed {seed}", n.name);
        let mut rnd = Rnd(seed);
        let c = Mutex::new(n.client());
        let src = stream(&c, "src", 3);
        let dst = stream(&c, "dst", 3);
        const TOTAL: usize = 20_000;
        {
            let mut cl = c.lock().unwrap();
            let ctx = guard(Duration::from_secs(300));
            for i in 0..TOTAL {
                let subj = format!("{}.k{}", src.name, i % 7);
                let tok = cl
                    .publish_js(&ctx, &subj, &Vec::new(), format!("m{i}").as_bytes())
                    .unwrap();
                if i % 100 == 99 || i == TOTAL - 1 {
                    cl.wait_js(&ctx, &tok, &subj, Duration::from_secs(30))
                        .unwrap();
                } else {
                    cl.cancel_js(&tok);
                }
            }
            let si = cl.stream_info(&ctx, &src.name).unwrap();
            assert_eq!(si.state.msgs, TOTAL as u64, "{si:?}");
        }
        let dir = std::env::temp_dir().join(format!("akit-nats-kills-{}", now_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = n.params(&format!(
            r#", "stream": "{}", "consumer": "akit", "create_consumer": true, "ack_wait": "2s", "batch": {}, "max_wait": "200ms""#,
            src.name,
            1 + rnd.n(300)
        ));
        let sink = n.params(&format!(
            r#", "subject": "{}.{{namespace}}", "max_in_flight": {}"#,
            dst.name,
            1 + rnd.n(200)
        ));
        let cfg = sync_conf(
            &dir.display().to_string(),
            &format!(
                r#"{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
                    "queue": {{"max_records": {q}}},
                    "source": {{"module": "nats", "params": {source}}},
                    "sinks": [{{"name": "n", "batch": {{"max_records": {mr}, "max_wait": "1ms"}},
                        "sink": {{"module": "nats", "params": {sink}}}}}]}}"#,
                q = 20 + rnd.n(300),
                mr = 1 + rnd.n(100),
            ),
        );
        // A node restarts while the pipeline runs.
        let after = Duration::from_millis(200 + rnd.n(800) as u64);
        let node = n.containers.get(rnd.n(n.containers.len().max(1))).cloned();
        let restart = std::thread::spawn(move || {
            std::thread::sleep(after);
            node.map(|node| {
                std::process::Command::new("docker")
                    .args(["restart", "-t", "1", &node])
                    .status()
                    .map(|s| s.success())
            })
        });
        let options = |crash| Options {
            registry: registry(),
            crash,
            log: Some(Arc::new(|_, _| {})),
            ..Options::default()
        };
        let mut kills = 0;
        for round in 0..12usize {
            let at = if round == 0 {
                Point::ALL[0]
            } else {
                Point::ALL[rnd.n(Point::ALL.len())]
            };
            let nth = u32::try_from(1 + rnd.n(2000)).unwrap();
            let seen = Arc::new(AtomicU32::new(0));
            let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
                p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
            }))));
            rt.apply(Some(&cfg)).unwrap();
            let ended = rt.wait(Duration::from_secs(300), |st| {
                st.iter()
                    .all(|s| matches!(s.state, "killed" | "finished" | "stopped"))
            });
            let st = rt.pipeline("p").unwrap();
            assert!(
                ended && st.state != "stopped",
                "the pipeline is {}: {:?}",
                st.state,
                st.error
            );
            rt.close(Duration::from_secs(10));
            if st.state == "finished" {
                break;
            }
            kills += 1;
        }
        let st = run_pipeline(&cfg, "p", options(None), &guard(Duration::from_secs(300))).unwrap();
        assert_eq!(st.state, "finished", "{:?}", st.error);
        match restart.join().unwrap() {
            Some(Ok(true)) | None => {}
            other => panic!("docker restart: {other:?}"),
        }
        let got = read_all(&c, &dst.name);
        let seen: HashSet<Vec<u8>> = got.iter().map(|m| m.data.clone()).collect();
        let missing: Vec<usize> = (0..TOTAL)
            .filter(|i| !seen.contains(format!("m{i}").as_bytes()))
            .take(40)
            .collect();
        assert!(
            got.len() == TOTAL && missing.is_empty(),
            "{}: {} messages in the copy, not {TOTAL}; missing {missing:?}",
            n.name,
            got.len()
        );
        let _ = std::fs::remove_dir_all(&dir);
        eprintln!(
            "{}: {TOTAL} messages copied once across {kills} kills",
            n.name
        );
    }
}

/// A batch written twice with the nats sink, and its tail a third time: the stream stores it once
/// (fit's `TestNATSBatchSentTwice`).
#[test]
fn batch_sent_twice() {
    for n in clusters() {
        let c = Mutex::new(n.client());
        let dst = stream(&c, "twice", 3);
        let s = sink_of(&n.params(&format!(r#", "subject": "{}.{{namespace}}""#, dst.name)));
        let batch = arcs(generated(50, 5));
        let ctx = guard(Duration::from_secs(120));
        for _ in 0..2 {
            s.write(&ctx, &batch).unwrap();
        }
        s.write(&ctx, &batch[10..]).unwrap();
        let si = c.lock().unwrap().stream_info(&ctx, &dst.name).unwrap();
        assert_eq!(si.state.msgs, 50, "{}: {si:?}", n.name);
    }
}

/// Keyed records copied NATS to NATS: the sink's Fit-Key header, read back by the source, keeps
/// their keys, written again by the second sink (fit's `TestNATSKeys`).
#[test]
fn keys() {
    for n in clusters() {
        let c = Mutex::new(n.client());
        let src = stream(&c, "ksrc", 3);
        let dst = stream(&c, "kdst", 3);
        let keys = [
            Value::String("a".to_owned()),
            Value::Map(vec![Field::new("id", Value::Int(7))]),
            Value::Null,
        ];
        let mut batch = generated(3, 1);
        for (r, k) in batch.iter_mut().zip(&keys) {
            r.key = k.clone();
        }
        let ctx = guard(Duration::from_secs(120));
        sink_of(&n.params(&format!(r#", "subject": "{}.{{namespace}}""#, src.name)))
            .write(&ctx, &arcs(batch))
            .unwrap();
        let s = source_of(&n.params(&format!(
            r#", "stream": "{}", "consumer": "akit", "create_consumer": true, "max_wait": "200ms""#,
            src.name
        )));
        let (mut got, res) = collect(&s, true, 0);
        res.unwrap();
        assert_eq!(got.len(), 3, "{got:?}");
        let want = [Some("a"), Some(r#"{"id":7}"#), None];
        for (i, r) in got.iter_mut().enumerate() {
            match want[i] {
                Some(k) => assert_eq!(r.key, Value::String(k.to_owned()), "{i}"),
                None => assert!(r.key.is_null(), "{i}: {:?}", r.key),
            }
            "copy".clone_into(&mut r.namespace);
        }
        sink_of(&n.params(&format!(r#", "subject": "{}.{{namespace}}""#, dst.name)))
            .write(&ctx, &arcs(got))
            .unwrap();
        let msgs = read_all(&c, &dst.name);
        assert_eq!(msgs.len(), 3);
        for (i, m) in msgs.iter().enumerate() {
            assert!(
                header_get(&m.header, "Fit-Key") == want[i]
                    && header_get(&m.header, "Fit-Namespace") == Some("copy")
                    && header_get(&m.header, "Fit-Op").is_some(),
                "{i}: {:?}",
                m.header
            );
        }
    }
}

/// Core subjects: the core sink's messages reach the core source's subscription, at most once,
/// without positions.
#[test]
fn core_subjects() {
    for n in clusters() {
        let subject = format!("core{}", now_nanos());
        let s = source_of(&n.params(&format!(
            r#", "mode": "core", "subjects": ["{subject}.>"], "queue": "akit""#
        )));
        let k = sink_of(&n.params(&format!(
            r#", "mode": "core", "subject": "{subject}.{{namespace}}""#
        )));
        let run = std::thread::spawn(move || collect(&s, false, 10));
        // The subscription is made as the run starts: publish until it has them.
        let until = Instant::now() + Duration::from_secs(30);
        while !run.is_finished() {
            assert!(Instant::now() < until, "{}: nothing came", n.name);
            k.write(&Ctx::new(), &arcs(generated(10, 1))).unwrap();
            std::thread::sleep(Duration::from_millis(100));
        }
        let (got, res) = run.join().unwrap();
        res.unwrap();
        assert!(got.len() >= 10, "{}", got.len());
        for r in &got {
            assert!(
                r.namespace == format!("{subject}.gen") && r.position.is_none(),
                "{r:?}"
            );
        }
    }
}

/// TLS after INFO, as nats-server offers it, on the TLS node: a stream written and read back
/// over TLS, the node's certificate checked against the script's CA; with the system's roots, it
/// is refused.
#[test]
fn tls() {
    for n in clusters() {
        let (Some(addr), Some(ca)) = (n.tls.clone(), env("AKIT_SYNC_NATS_CA")) else {
            assert!(
                env("AKIT_SYNC_INTEROP").as_deref() != Some("required"),
                "{}: AKIT_SYNC_NATS_TLS_* or AKIT_SYNC_NATS_CA is not set",
                n.name
            );
            continue;
        };
        let tc = tls_config(&TlsFiles {
            ca_file: ca.clone(),
            ..TlsFiles::default()
        })
        .unwrap();
        let c = Mutex::new(
            Client::dial(
                &Net::own().unwrap(),
                wire::Config {
                    servers: vec![addr.clone()],
                    user: n.user.clone(),
                    password: n.password.clone(),
                    tls: Some(tc),
                    ..wire::Config::default()
                },
                &guard(Duration::from_secs(30)),
            )
            .unwrap(),
        );
        let st = stream(&c, "tls", 1);
        let params = |extra: &str| {
            format!(
                r#"{{"servers": ["{addr}"], "username": {:?}, "password_env": "{PASSWORD_ENV}", "tls": true, "ca_file": {ca:?}{extra}}}"#,
                n.user
            )
        };
        let ctx = guard(Duration::from_secs(120));
        sink_of(&params(&format!(
            r#", "subject": "{}.{{namespace}}""#,
            st.name
        )))
        .write(&ctx, &arcs(generated(20, 1)))
        .unwrap();
        let s = source_of(&params(&format!(
            r#", "stream": "{}", "consumer": "akit", "create_consumer": true, "max_wait": "200ms""#,
            st.name
        )));
        let (got, res) = collect(&s, true, 0);
        res.unwrap();
        assert_eq!(got.len(), 20, "{}", n.name);
        // The system's roots do not know the script's CA.
        let refused = sink_of(&format!(
            r#"{{"servers": ["{addr}"], "username": {:?}, "password_env": "{PASSWORD_ENV}", "tls": true, "timeout": "5s"}}"#,
            n.user
        ))
        .write(&ctx, &arcs(generated(1, 1)));
        assert!(refused.is_err(), "{}: an unknown CA taken", n.name);
    }
}
