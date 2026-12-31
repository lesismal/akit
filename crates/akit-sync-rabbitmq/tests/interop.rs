//! Interop with real servers (fit's `test/sync/rabbitmq_test.go`): RabbitMQ 3.13 and 4.1 in Docker
//! on the benchmark host, started by `rabbitmq.sh` next to this file. Each test runs when the
//! variables `rabbitmq.sh up` prints are set, and is skipped otherwise, as in CI. The connectors
//! read the password from `AKIT_SYNC_RABBITMQ_PASSWORD`, which the script prints.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic
)]

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akit_sync::{
    Ctx, LAG_MESSAGES, Options, Point, Record, Registry, Run, Runtime, Sink, Source, SourceLag,
    run_pipeline,
};
use akit_sync_net::{Net, TlsFiles, tls_config};
use akit_sync_rabbitmq::wire::{Config, Conn, FieldValue, Properties, Table};

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

struct Server {
    name: String,
    addr: String,
    tls_addr: Option<String>,
}

fn servers() -> Vec<Server> {
    let Some(addrs) = env("AKIT_SYNC_RABBITMQ_ADDRS") else {
        return Vec::new();
    };
    let tls = env("AKIT_SYNC_RABBITMQ_TLS_ADDRS").unwrap_or_default();
    addrs
        .split(',')
        .filter_map(|kv| {
            let (name, addr) = kv.split_once('=')?;
            let tls_addr = tls
                .split(',')
                .filter_map(|t| t.split_once('='))
                .find(|(n, _)| *n == name)
                .map(|(_, a)| a.to_owned());
            Some(Server {
                name: name.to_owned(),
                addr: addr.to_owned(),
                tls_addr,
            })
        })
        .collect()
}

fn user() -> String {
    env("AKIT_SYNC_RABBITMQ_USER").unwrap()
}

/// A connection of the test's own, in confirm mode.
fn conn(s: &Server, net: &Net) -> Conn {
    let ctx = Ctx::new();
    let mut c = Conn::dial(
        net,
        &Config {
            addrs: vec![s.addr.clone()],
            username: user(),
            password: env("AKIT_SYNC_RABBITMQ_PASSWORD").unwrap(),
            ..Config::default()
        },
        &ctx,
    )
    .unwrap();
    c.confirm_select(&ctx).unwrap();
    c
}

fn unique(kind: &str) -> String {
    let t = akit_sync::Time::now();
    format!("akit-{kind}-{}{:09}", t.secs, t.nanos)
}

/// Declares a queue of a new name and kind (classic, quorum, stream).
fn queue(c: &mut Conn, kind: &str) -> String {
    let name = unique(kind);
    let mut args = Table::new();
    args.insert("x-queue-type".to_owned(), FieldValue::Str(kind.to_owned()));
    c.queue_declare(&Ctx::new(), &name, false, true, &args)
        .unwrap();
    name
}

/// Sends `bodies` to `queue`, each confirmed.
fn publish(c: &mut Conn, queue: &str, bodies: &[String]) {
    let ctx = Ctx::new();
    let p = Properties {
        delivery_mode: 2,
        ..Properties::default()
    };
    let mut seqs = Vec::new();
    for b in bodies {
        seqs.push(c.publish(&ctx, "", queue, false, &p, b.as_bytes()).unwrap());
    }
    let nacked = c
        .wait_confirms(&ctx, seqs[0], *seqs.last().unwrap())
        .unwrap();
    assert!(nacked.is_empty(), "{nacked:?}");
}

/// Consumes `queue` until at least `n` messages came and the queue stays quiet for 500 ms
/// (so replays that leave more than `n` messages in the destination are drained completely),
/// acknowledging each, and returns their bodies.
fn drain(s: &Server, net: &Net, queue: &str, n: usize) -> Vec<String> {
    let mut c = conn(s, net);
    let ctx = Ctx::new();
    c.qos(&ctx, 500).unwrap();
    c.consume(&ctx, queue, "", &Table::new()).unwrap();
    c.set_tick(Some(Duration::from_millis(100)));
    let until = Instant::now() + Duration::from_secs(60);
    let mut out = Vec::new();
    let mut quiet = 0u32;
    while Instant::now() < until {
        if let Some(d) = c.next_delivery(&ctx).unwrap() {
            out.push(String::from_utf8_lossy(&d.body).into_owned());
            c.ack(&ctx, d.delivery_tag, false).unwrap();
            quiet = 0;
        } else if out.len() >= n {
            quiet += 1;
            if quiet >= 5 {
                break;
            }
        }
    }
    c.close();
    out
}

fn numbers(n: usize, from: usize) -> Vec<String> {
    (from..from + n).map(|i| i.to_string()).collect()
}

fn params(s: &Server, extra: &str) -> String {
    format!(
        r#"{{"addresses": ["{}"], "username": "{}", "password_env": "AKIT_SYNC_RABBITMQ_PASSWORD"{extra}}}"#,
        s.addr,
        user()
    )
}

fn sync_conf(dir: &std::path::Path, pipeline: &str) -> akit_config::sync::Sync {
    akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{pipeline}]}}}}"#,
            dir.display().to_string()
        ),
        None,
    )
    .unwrap()
    .sync
    .unwrap()
}

fn options(crash: Option<akit_sync::CrashHook>) -> Options {
    Options {
        registry: akit_sync_rabbitmq::register(Registry::standard()),
        crash,
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    }
}

fn temp_dir() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(unique("state"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A quorum queue drained into another by the rabbitmq source and sink, killed at its crash
/// points in turn and started again: every message reaches the copy (a replay may copy some
/// twice), and the source queue ends empty, each message acknowledged only once the copy had
/// it (fit's `TestRabbitMQQueueAcrossKills`).
#[test]
fn queue_across_kills() {
    for s in servers() {
        let net = Net::own().unwrap();
        let mut c = conn(&s, &net);
        let (src, dst) = (queue(&mut c, "quorum"), queue(&mut c, "quorum"));
        const N: usize = 3000;
        publish(&mut c, &src, &numbers(N, 0));
        let dir = temp_dir();
        let cfg = sync_conf(
            &dir,
            &format!(
                r#"{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
                "queue": {{"max_records": 97}},
                "source": {{"module": "rabbitmq", "params": {}}},
                "sinks": [{{"name": "r", "batch": {{"max_records": 31, "max_wait": "1ms"}},
                    "sink": {{"module": "rabbitmq", "params": {}}}}}]}}"#,
                params(
                    &s,
                    &format!(r#", "queues": ["{src}"], "prefetch": 211, "idle_end": "2s""#)
                ),
                params(&s, &format!(r#", "routing_key": "{dst}""#)),
            ),
        );
        let mut kills = 0;
        for round in 0..8usize {
            let at = Point::ALL[round % Point::ALL.len()];
            let nth = u32::try_from(1 + round * 53).unwrap();
            let seen = Arc::new(AtomicU32::new(0));
            let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
                p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
            }))));
            rt.apply(Some(&cfg)).unwrap();
            let ended = rt.wait(Duration::from_secs(180), |st| {
                st.iter()
                    .all(|s| matches!(s.state, "killed" | "finished" | "stopped"))
            });
            let st = rt.pipeline("p").unwrap();
            assert!(
                ended && st.state != "stopped",
                "{}: the pipeline is {}: {:?}",
                s.name,
                st.state,
                st.error
            );
            rt.close(Duration::from_secs(10));
            if st.state == "finished" {
                break;
            }
            kills += 1;
        }
        let st = run_pipeline(&cfg, "p", options(None), &Ctx::new()).unwrap();
        assert_eq!(st.state, "finished", "{:?}", st.error);
        let got = drain(&s, &net, &dst, N);
        let seen: HashSet<&String> = got.iter().collect();
        for b in numbers(N, 0) {
            assert!(
                seen.contains(&b),
                "{}: message {b} lost: {} copied",
                s.name,
                got.len()
            );
        }
        let left = c
            .queue_declare(&Ctx::new(), &src, true, false, &Table::new())
            .unwrap();
        assert_eq!(left.messages, 0, "{}: the source queue", s.name);
        eprintln!(
            "{}: {N} messages copied as {} across {kills} kills",
            s.name,
            got.len()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A stream queue read in two jobs, each copying to a classic queue: the second reads only what
/// came after the first, from the offset in the checkpoint (fit's `TestRabbitMQStreamResumes`).
#[test]
fn stream_resumes() {
    for s in servers() {
        let net = Net::own().unwrap();
        let mut c = conn(&s, &net);
        let st = queue(&mut c, "stream");
        let out = queue(&mut c, "classic");
        publish(&mut c, &st, &numbers(200, 0));
        let dir = temp_dir();
        let cfg = sync_conf(
            &dir,
            &format!(
                r#"{{"name": "p", "mode": "once", "checkpoint_interval": "1ms",
                "source": {{"module": "rabbitmq", "params": {}}},
                "sinks": [{{"name": "r", "sink": {{"module": "rabbitmq", "params": {}}}}}]}}"#,
                params(
                    &s,
                    &format!(r#", "streams": ["{st}"], "prefetch": 50, "idle_end": "2s""#)
                ),
                params(&s, &format!(r#", "routing_key": "{out}""#)),
            ),
        );
        let run = || {
            let res = run_pipeline(&cfg, "p", options(None), &Ctx::new()).unwrap();
            assert_eq!(res.state, "finished", "{:?}", res.error);
        };
        run();
        publish(&mut c, &st, &numbers(100, 200));
        run();
        let got = drain(&s, &net, &out, 300);
        assert_eq!(got, numbers(300, 0), "{}", s.name);
        eprintln!("{}: a stream resumed from its offset", s.name);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

fn sink_of(json: &str) -> Arc<dyn Sink> {
    let c = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}},
                "sinks": [{{"name": "r", "sink": {{"module": "rabbitmq", "params": {json}}}}}]}}]}}}}"#
        ),
        None,
    )
    .unwrap();
    let akit_config::sync::SinkModule::Rabbitmq(k) = &c.sync.unwrap().pipelines[0].sinks[0].sink
    else {
        panic!()
    };
    Arc::new(akit_sync_rabbitmq::sink(k, &Registry::standard()).unwrap())
}

fn batch(n: usize) -> Vec<Arc<Record>> {
    (0..n)
        .map(|i| {
            let mut r = Record::default();
            r.namespace = "ns".to_owned();
            r.op = Some(akit_sync::Op::Insert);
            r.key = akit_sync::Value::Int(i64::try_from(i).unwrap());
            r.after = akit_sync::Value::Map(vec![akit_sync::Field::new(
                "value",
                akit_sync::Value::String(i.to_string()),
            )]);
            r.position = Some(format!(r#"{{"n":{i}}}"#));
            Arc::new(r)
        })
        .collect()
}

/// A batch written over TLS: once `write` returns, the queue holds all of it; a record no queue
/// takes fails for good; a connection without the CA fails (fit's `TestRabbitMQConfirms`).
#[test]
fn confirms_over_tls() {
    let Some(ca) = env("AKIT_SYNC_RABBITMQ_CA") else {
        return;
    };
    for s in servers() {
        let Some(tls_addr) = s.tls_addr.clone() else {
            continue;
        };
        let net = Net::own().unwrap();
        let mut c = conn(&s, &net);
        let q = queue(&mut c, "classic");
        let sink = sink_of(&format!(
            r#"{{"addresses": ["{tls_addr}"], "username": "{}", "password_env": "AKIT_SYNC_RABBITMQ_PASSWORD", "tls": true, "ca_file": "{ca}", "routing_key": "{q}"}}"#,
            user()
        ));
        sink.write(&Ctx::new(), &batch(500)).unwrap();
        let info = c
            .queue_declare(&Ctx::new(), &q, true, false, &Table::new())
            .unwrap();
        assert_eq!(info.messages, 500, "{}", s.name);
        let nowhere = sink_of(&params(
            &s,
            r#", "routing_key": "akit-nowhere-{namespace}""#,
        ));
        let e = nowhere.write(&Ctx::new(), &batch(3)).unwrap_err();
        assert!(e.index == Some(0) && e.permanent, "{}: {e:?}", s.name);
        // The CA checked: a connection without it fails.
        let e = Conn::dial(
            &net,
            &Config {
                addrs: vec![tls_addr.clone()],
                username: user(),
                password: env("AKIT_SYNC_RABBITMQ_PASSWORD").unwrap(),
                tls: Some(tls_config(&TlsFiles::default()).unwrap()),
                timeout: Duration::from_secs(5),
                ..Config::default()
            },
            &Ctx::new(),
        )
        .unwrap_err();
        assert!(e.to_string().contains("not trusted"), "{}: {e}", s.name);
        assert_eq!(drain(&s, &net, &q, 500).len(), 500);
        eprintln!(
            "{}: 500 confirmed over TLS; unroutable refused; the CA checked",
            s.name
        );
    }
}

/// EXTERNAL, the TLS client certificate as the credential: the sink's batch over it, then the
/// source reading it back over it, its lag the queue's ready messages (fit's
/// `TestRabbitMQExternal`).
#[test]
fn external() {
    let (Some(ca), Some(cert), Some(key)) = (
        env("AKIT_SYNC_RABBITMQ_CA"),
        env("AKIT_SYNC_RABBITMQ_CERT"),
        env("AKIT_SYNC_RABBITMQ_KEY"),
    ) else {
        return;
    };
    for s in servers() {
        let Some(tls_addr) = s.tls_addr.clone() else {
            continue;
        };
        let net = Net::own().unwrap();
        let mut c = conn(&s, &net);
        let q = queue(&mut c, "quorum");
        let ext = format!(
            r#""addresses": ["{tls_addr}"], "tls": true, "ca_file": "{ca}", "auth": "EXTERNAL", "cert_file": "{cert}", "key_file": "{key}""#
        );
        let sink = sink_of(&format!(r#"{{{ext}, "routing_key": "{q}"}}"#));
        sink.write(&Ctx::new(), &batch(100)).unwrap();
        let cfg = akit_config::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "rabbitmq", "params": {{{ext}, "queues": ["{q}"], "prefetch": 10}}}},
                    "sinks": [{{"name": "n", "sink": {{"module": "stdout"}}}}]}}]}}}}"#
            ),
            None,
        )
        .unwrap();
        let akit_config::sync::Source::Rabbitmq(sc) = &cfg.sync.unwrap().pipelines[0].source else {
            panic!()
        };
        let src = akit_sync_rabbitmq::source(sc, &Registry::standard()).unwrap();
        let got = Mutex::new(Vec::new());
        let lags = Mutex::new(Vec::new());
        let ctx = Ctx::new();
        let emit = |r: Record| {
            if let Some(p) = &r.position {
                src.acknowledged(p);
            }
            let mut g = got.lock().unwrap();
            g.push(r);
            if g.len() == 100 {
                ctx.cancel();
            }
            Ok(())
        };
        let report = |l: SourceLag| {
            assert_eq!(l.unit, LAG_MESSAGES);
            lags.lock().unwrap().push(l.behind);
        };
        let run = Run::new(None, false, "p", &emit).with_lag(&report);
        let _ = src.run(&ctx, &run);
        assert_eq!(got.lock().unwrap().len(), 100, "{}", s.name);
        assert!(!lags.lock().unwrap().is_empty(), "{}: no lag", s.name);
        eprintln!(
            "{}: EXTERNAL: 100 written and read back, lag {:?}",
            s.name,
            lags.lock().unwrap().first()
        );
    }
}
