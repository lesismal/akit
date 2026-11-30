//! fit's Pulsar interop tests (`test/sync/pulsar_test.go`), ported: the client, the source and
//! the sink against Pulsar 3.0 and 4.0 standalones with broker deduplication on, and a 4.0 that
//! takes only TLS clients with a token, started by `tests/pulsar.sh` on the benchmark host.
//!
//! The servers are named by `AKIT_SYNC_PULSAR_3_URL` and `_3_ADMIN`, `AKIT_SYNC_PULSAR_4_URL`
//! and `_4_ADMIN` (the service URL and the admin API's); the authenticating one by
//! `AKIT_SYNC_PULSAR_AUTH_URL`, `_AUTH_ADMIN`, `_AUTH_CA` and `AKIT_SYNC_PULSAR_TOKEN`, which
//! the connectors read through `token_env` (a test cannot set a variable: `set_var` is unsafe).
//! Without them each test passes at once, saying why; with `AKIT_SYNC_INTEROP=required` it fails
//! instead.
//!
//! The tests run one at a time, each within a hang guard, on topics of their own
//! (`akit-sync-<pid>-<nanos>`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::testconn::generate_record;
use akit_sync::{Ctx, Options, Point, Record, Registry, Run, Sink, Source, run_pipeline};
use akit_sync_net::{Net, TlsFiles, tls_config};
use akit_sync_pulsar::wire::{
    Client, Compression, Config, EARLIEST_ID, InitialPosition, KeyValue, Message, Producer,
    ProducerMessage, SubscribeOptions,
};

const TOKEN_ENV: &str = "AKIT_SYNC_PULSAR_TOKEN";

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn required() -> bool {
    std::env::var("AKIT_SYNC_INTEROP").is_ok_and(|v| v == "required")
}

/// Passes the test, saying why, or fails it when the interop tests are required.
fn skip(test: &str, why: &str) {
    assert!(!required(), "{test}: {why}");
    eprintln!("{test}: skipped: {why}");
}

/// The tests run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

/// A standalone under test: `pulsar3`, its service URL and its admin URL.
#[derive(Debug, Clone)]
struct Server {
    name: String,
    url: String,
    admin: String,
}

/// The servers of `AKIT_SYNC_PULSAR_3_*` and `_4_*`, and the lock the test holds; none, and the
/// test is skipped.
fn servers(test: &str) -> (MutexGuard<'static, ()>, Vec<Server>) {
    let lock = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let out: Vec<Server> = ["3", "4"]
        .iter()
        .filter_map(|v| {
            Some(Server {
                name: format!("pulsar{v}"),
                url: env(&format!("AKIT_SYNC_PULSAR_{v}_URL"))?,
                admin: env(&format!("AKIT_SYNC_PULSAR_{v}_ADMIN"))?,
            })
        })
        .collect();
    if out.is_empty() {
        skip(
            test,
            "no Pulsar: AKIT_SYNC_PULSAR_3_URL and AKIT_SYNC_PULSAR_4_URL are not set (eval \"$(crates/akit-sync-pulsar/tests/pulsar.sh up)\" sets them)",
        );
    }
    (lock, out)
}

/// A context cancelled after `d`: a hang guard.
fn guard(d: Duration) -> Ctx {
    let ctx = Ctx::new();
    let c = ctx.clone();
    std::thread::spawn(move || {
        if !c.wait(d) {
            eprintln!("the hang guard of {d:?} cancels the test's calls");
            c.cancel();
        }
    });
    ctx
}

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

/// A topic name of the test's own.
fn unique(prefix: &str) -> String {
    format!("{prefix}-{}-{}", std::process::id(), nanos())
}

/// `PUT`s `path` on the admin API at `admin` (`http://host:port`), with `body`; the status.
fn admin_put(admin: &str, path: &str, body: &str, token: Option<&str>) -> u16 {
    let host = admin.trim_start_matches("http://").trim_end_matches('/');
    let mut s = TcpStream::connect(host).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let auth = token.map_or_else(String::new, |t| format!("Authorization: Bearer {t}\r\n"));
    write!(
        s,
        "PUT {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n{auth}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut resp = String::new();
    let _ = s.read_to_string(&mut resp);
    resp.split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("PUT {path}: {resp}"))
}

/// Makes a topic of `public/default` with `n` partitions (none when 0), named for the test, and
/// returns its full name.
fn make_topic(srv: &Server, n: u32) -> String {
    let name = unique("akit-sync");
    let mut path = format!("/admin/v2/persistent/public/default/{name}");
    let mut body = String::new();
    if n > 0 {
        path.push_str("/partitions");
        body = n.to_string();
    }
    let st = admin_put(&srv.admin, &path, &body, None);
    assert!((200..300).contains(&st), "PUT {path}: {st}");
    format!("persistent://public/default/{name}")
}

fn client(cfg: Config) -> Client {
    Client::new(cfg, Net::own().unwrap()).unwrap()
}

fn plain_client(srv: &Server) -> Client {
    client(Config {
        url: srv.url.clone(),
        request_timeout: Duration::from_secs(60),
        ..Config::default()
    })
}

fn soon() -> Option<Instant> {
    Some(Instant::now() + Duration::from_secs(60))
}

/// Every message of a partition (or of a topic that is not partitioned), as it is now.
fn read_all(ctx: &Ctx, c: &Client, topic: &str) -> Vec<Message> {
    let cs = c
        .subscribe(
            ctx,
            topic,
            &SubscribeOptions {
                subscription: unique("check"),
                start: Some(EARLIEST_ID),
                ..SubscribeOptions::default()
            },
        )
        .unwrap();
    let last = cs.last_message_id(ctx).unwrap();
    let mut out = Vec::new();
    while last.entry >= 0 && !ctx.is_done() {
        let m = cs.receive(ctx, soon()).unwrap();
        let end = m.id.ledger == last.ledger
            && m.id.entry == last.entry
            && (m.id.batch_size == 0 || m.id.batch_index == m.id.batch_size - 1);
        out.push(m);
        if end {
            break;
        }
    }
    let _ = cs.close(ctx);
    out
}

fn send(ctx: &Ctx, p: &mut Producer, msgs: &[ProducerMessage]) {
    let seq = p.send(msgs).unwrap();
    p.receipt(ctx, seq).unwrap();
}

/// The registry of the pipelines: the standard modules and `pulsar`'s.
fn registry() -> Registry {
    akit_sync_pulsar::register(Registry::standard())
}

/// A config of the JSON pipelines `p`, its state in `dir`.
fn sync_config(dir: &std::path::Path, p: &str) -> akit_config::sync::Sync {
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{p}]}}}}"#,
        dir.to_string_lossy()
    );
    akit_config::from_json(&src, None)
        .unwrap_or_else(|e| panic!("{e:?}\n{src}"))
        .sync
        .unwrap()
}

/// The sink `pulsar` of the JSON `params`.
fn sink_of(params: &str) -> Arc<dyn Sink> {
    let c = sync_config(
        &std::env::temp_dir(),
        &format!(
            r#"{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "pulsar", "params": {params}}}}}]}}"#
        ),
    );
    let SinkModule::Pulsar(k) = &c.pipelines[0].sinks[0].sink else {
        panic!()
    };
    Arc::new(akit_sync_pulsar::sink(k, &registry()).unwrap())
}

/// The source `pulsar` of the JSON `params`.
fn source_of(params: &str) -> akit_sync_pulsar::PulsarSource {
    let c = sync_config(
        &std::env::temp_dir(),
        &format!(
            r#"{{"name": "p", "source": {{"module": "pulsar", "params": {params}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}"#
        ),
    );
    let SourceConf::Pulsar(k) = &c.pipelines[0].source else {
        panic!()
    };
    akit_sync_pulsar::source(k, &registry()).unwrap()
}

/// SplitMix64: the tests' random numbers, from a seed they print.
struct Rand(u64);

impl Rand {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// A context of `parent`'s, cancelled after `d` too.
fn cancel_after(parent: &Ctx, d: Duration) -> Ctx {
    let ctx = parent.child();
    let c = ctx.clone();
    std::thread::spawn(move || {
        if !c.wait(d) {
            c.cancel();
        }
    });
    ctx
}

/// Runs the pipeline `p` of `cfg` again and again, killed at random points by the crash hook,
/// then once to its end; the kills (fit's `runKilled`).
fn run_killed(cfg: &akit_config::sync::Sync, rnd: &mut Rand, rounds: usize, ctx: &Ctx) -> usize {
    let mut kills = 0;
    for round in 0..rounds {
        let mut at = Point::ALL[rnd.below(Point::ALL.len() as u64) as usize];
        if round == 0 {
            at = Point::Emitted; // the first run is killed for sure
        }
        let nth = if matches!(at, Point::CheckpointWritten | Point::CheckpointSaved) {
            1 + rnd.below(3) as i32
        } else {
            1 + rnd.below(300) as i32
        };
        let seen = Arc::new(AtomicI32::new(0));
        let st = run_pipeline(
            cfg,
            "p",
            Options {
                registry: registry(),
                crash: Some(Arc::new(move |_, p| {
                    p == at && seen.fetch_add(1, Ordering::AcqRel) + 1 == nth
                })),
                ..Options::default()
            },
            &cancel_after(ctx, Duration::from_secs(3 * 60)),
        )
        .unwrap();
        match st.state {
            "killed" => kills += 1,
            "finished" => break,
            _ => panic!("the pipeline is {}: {st:?}", st.state),
        }
    }
    let st = run_pipeline(
        cfg,
        "p",
        Options {
            registry: registry(),
            ..Options::default()
        },
        &cancel_after(ctx, Duration::from_secs(5 * 60)),
    )
    .unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    kills
}

/// fit's `TestPulsarProduceConsume`: batches in each compression, read back as a reader and
/// through a durable subscription acknowledged cumulatively.
#[test]
fn pulsar_produce_consume() {
    let (_serial, servers) = servers("pulsar_produce_consume");
    for srv in servers {
        eprintln!("{}", srv.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = plain_client(&srv);
        let topic = make_topic(&srv, 0);
        let mut want = Vec::new();
        for comp in [
            Compression::None,
            Compression::Lz4,
            Compression::Zlib,
            Compression::Zstd,
            Compression::Snappy,
        ] {
            let mut p = c.create_producer(&ctx, &topic, "", comp).unwrap();
            let msgs: Vec<ProducerMessage> = (0..50u8)
                .map(|i| {
                    let v = format!("{comp}-{i}-{}", "x".repeat(usize::from(i) * 10));
                    want.push(v.clone());
                    ProducerMessage {
                        key: Some(vec![i, 0xff]),
                        payload: v.into_bytes(),
                        properties: vec![KeyValue::new("i", &i.to_string())],
                        ..ProducerMessage::default()
                    }
                })
                .collect();
            send(&ctx, &mut p, &msgs);
            p.close(&ctx).unwrap();
        }
        let got = read_all(&ctx, &c, &topic);
        assert_eq!(got.len(), want.len(), "{}", srv.name);
        for (i, m) in got.iter().enumerate() {
            let k = m.key.as_deref().unwrap();
            assert!(
                m.payload.as_deref() == Some(want[i].as_bytes())
                    && k.len() == 2
                    && k[1] == 0xff
                    && m.properties[0].value == (i % 50).to_string(),
                "{i}: {m:?}"
            );
        }
        let durable = |initial| SubscribeOptions {
            subscription: "durable".into(),
            durable: true,
            initial,
            ..SubscribeOptions::default()
        };
        let cs = c
            .subscribe(&ctx, &topic, &durable(InitialPosition::Earliest))
            .unwrap();
        for _ in 0..75 {
            let m = cs.receive(&ctx, soon()).unwrap();
            if m.id.batch_index == m.id.batch_size - 1 {
                cs.ack_cumulative(&m.id).unwrap();
            }
        }
        // The close is written after the acknowledgements queued before it.
        cs.close(&ctx).unwrap();
        let cs = c
            .subscribe(&ctx, &topic, &durable(InitialPosition::Latest))
            .unwrap();
        let m = cs.receive(&ctx, soon()).unwrap();
        assert_eq!(
            m.payload.as_deref(),
            Some(want[50].as_bytes()),
            "{}",
            srv.name
        );
    }
}

/// fit's `TestPulsarAcrossKills`: a partitioned topic of keyed messages, each key's numbered in
/// order, copied to another through the source and the sink `pulsar`, killed at random points
/// and started again from the checkpoint, as a reader and through a subscription: every message
/// reaches the copy, and each key's first copies come in their order (a replay may add copies
/// after them).
#[test]
fn pulsar_across_kills() {
    let (_serial, servers) = servers("pulsar_across_kills");
    for srv in servers {
        for mode in ["reader", "subscription"] {
            let seed = (nanos() as u64) ^ u64::from(std::process::id());
            eprintln!("{}/{mode}: seed {seed}", srv.name);
            let mut rnd = Rand(seed);
            let ctx = guard(Duration::from_secs(15 * 60));
            let c = plain_client(&srv);
            let (src, dst) = (make_topic(&srv, 4), make_topic(&srv, 3));
            const KEYS: usize = 40;
            const PER: usize = 50;
            let mut producers: Vec<Producer> = (0..4)
                .map(|i| {
                    c.create_producer(&ctx, &format!("{src}-partition-{i}"), "", Compression::Lz4)
                        .unwrap()
                })
                .collect();
            let mut next = [0usize; KEYS];
            let mut sent = 0;
            while sent < KEYS * PER {
                let mut by_part: HashMap<usize, Vec<ProducerMessage>> = HashMap::new();
                for _ in 0..100 {
                    let k = rnd.below(KEYS as u64) as usize;
                    if next[k] == PER {
                        continue;
                    }
                    by_part.entry(k % 4).or_default().push(ProducerMessage {
                        key: Some(format!("k{k}").into_bytes()),
                        payload: next[k].to_string().into_bytes(),
                        ..ProducerMessage::default()
                    });
                    next[k] += 1;
                    sent += 1;
                }
                for (p, msgs) in by_part {
                    send(&ctx, &mut producers[p], &msgs);
                }
            }
            let sub = if mode == "subscription" {
                r#", "subscription": "akit-copy""#
            } else {
                ""
            };
            let codec = ["none", "lz4", "zlib", "zstd", "snappy"][rnd.below(5) as usize];
            let dir = std::env::temp_dir().join(unique("akit-pulsar-kills"));
            std::fs::create_dir_all(&dir).unwrap();
            let cfg = sync_config(
                &dir,
                &format!(
                    r#"{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
                    "queue": {{"max_records": {}}},
                    "source": {{"module": "pulsar", "params": {{"url": {:?}, "topics": [{src:?}], "mode": "{mode}"{sub}}}}},
                    "sinks": [{{"name": "k", "batch": {{"max_records": {}, "max_wait": "1ms"}},
                        "sink": {{"module": "pulsar", "params": {{"url": {:?}, "topic": {dst:?}, "producer_name": "akit-{}",
                        "compression": "{codec}", "max_batch_messages": {}}}}}}}]}}"#,
                    20 + rnd.below(300),
                    srv.url,
                    1 + rnd.below(100),
                    srv.url,
                    rnd.next(),
                    1 + rnd.below(50)
                ),
            );
            let kills = run_killed(&cfg, &mut rnd, 10, &ctx);
            let _ = std::fs::remove_dir_all(&dir);
            let mut got: HashMap<String, Vec<usize>> = HashMap::new();
            let mut total = 0;
            for p in 0..3 {
                for m in read_all(&ctx, &c, &format!("{dst}-partition-{p}")) {
                    let n: usize = std::str::from_utf8(m.payload.as_deref().unwrap())
                        .unwrap()
                        .parse()
                        .unwrap();
                    got.entry(String::from_utf8(m.key.unwrap()).unwrap())
                        .or_default()
                        .push(n);
                    total += 1;
                }
            }
            for k in 0..KEYS {
                let seq = got.get(&format!("k{k}")).cloned().unwrap_or_default();
                let mut want = 0;
                for &n in &seq {
                    if n == want {
                        want += 1;
                    } else {
                        assert!(n < want, "key k{k}: {n} came before {want}: {seq:?}");
                    }
                }
                assert_eq!(want, PER, "key k{k}: {want} of {PER} messages: {seq:?}");
            }
            eprintln!(
                "{}/{mode}: {} messages copied as {total} across {kills} kills ({codec})",
                srv.name,
                KEYS * PER
            );
        }
    }
}

/// `generate`'s first `n` records, in transactions of `tx`.
fn generated(n: u64, tx: u64) -> Vec<Arc<Record>> {
    (0..n)
        .map(|i| Arc::new(generate_record("g", i, n, tx)))
        .collect()
}

/// fit's `TestPulsarBatchTwice`: a batch written with the sink, then again with a sink made
/// anew, as after a crash, is stored once; with dedup off, twice.
#[test]
fn pulsar_batch_twice() {
    let (_serial, servers) = servers("pulsar_batch_twice");
    for srv in servers {
        eprintln!("{}", srv.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = plain_client(&srv);
        let topic = make_topic(&srv, 2);
        let batch = generated(300, 3);
        let write = |extra: &str| {
            let s = sink_of(&format!(
                r#"{{"url": {:?}, "topic": {topic:?}, "codec": {{"module": "json"}}, "max_batch_messages": 40{extra}}}"#,
                srv.url
            ));
            s.write(&ctx, &batch).unwrap();
        };
        let count = || {
            (0..2)
                .map(|p| read_all(&ctx, &c, &format!("{topic}-partition-{p}")).len())
                .sum::<usize>()
        };
        write("");
        write("");
        assert_eq!(count(), batch.len(), "{}", srv.name);
        write(r#", "dedup": "off", "producer_name": "other""#);
        assert_eq!(count(), 2 * batch.len(), "{}", srv.name);
    }
}

/// fit's `TestPulsarTokenTLS`: pulsar-auth takes only TLS clients with a token. A client without
/// the token, or without the CA, is refused; the sink's connection test and a batch (its
/// producer reading back over the same connection), and the source reading the batch back as a
/// job, work with both.
#[test]
fn pulsar_token_tls() {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let test = "pulsar_token_tls";
    let (Some(url), Some(ca), Some(token)) = (
        env("AKIT_SYNC_PULSAR_AUTH_URL"),
        env("AKIT_SYNC_PULSAR_AUTH_CA"),
        env(TOKEN_ENV),
    ) else {
        if required() && env("AKIT_SYNC_PULSAR_4_URL").is_some() {
            panic!(
                "{test}: AKIT_SYNC_PULSAR_AUTH_URL, _AUTH_CA or AKIT_SYNC_PULSAR_TOKEN is not set"
            );
        }
        eprintln!(
            "{test}: skipped: no Pulsar with authentication: AKIT_SYNC_PULSAR_AUTH_URL is not set (eval \"$(crates/akit-sync-pulsar/tests/pulsar.sh up)\" sets it)"
        );
        return;
    };
    let ctx = guard(Duration::from_secs(5 * 60));
    let topic = format!("persistent://public/default/{}", unique("akit-sync-auth"));
    let roots = tls_config(&TlsFiles {
        ca_file: ca.clone(),
        ..TlsFiles::default()
    })
    .unwrap();
    for (name, cfg) in [
        (
            "no token",
            Config {
                url: url.clone(),
                tls: Some(roots),
                request_timeout: Duration::from_secs(10),
                ..Config::default()
            },
        ),
        (
            "no CA",
            Config {
                url: url.clone(),
                token: token.clone(),
                request_timeout: Duration::from_secs(10),
                ..Config::default()
            },
        ),
    ] {
        let c = client(cfg);
        match c.partitioned_metadata(&ctx, &topic) {
            Ok(_) => panic!("{name}: a client was let in"),
            Err(e) => eprintln!("{name}: {e}"),
        }
        c.close();
    }
    let conn = format!(r#""url": {url:?}, "ca_file": {ca:?}, "token_env": "{TOKEN_ENV}""#);
    let sk = sink_of(&format!(
        r#"{{{conn}, "topic": {topic:?}, "codec": {{"module": "json"}}}}"#
    ));
    let c = sync_config(
        &std::env::temp_dir(),
        &format!(
            r#"{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "pulsar", "params": {{{conn}, "topic": {topic:?}}}}}}}]}}"#
        ),
    );
    let SinkModule::Pulsar(k) = &c.pipelines[0].sinks[0].sink else {
        panic!()
    };
    akit_sync_pulsar::sink(k, &registry())
        .unwrap()
        .test(&ctx)
        .unwrap();
    let batch = generated(100, 1);
    sk.write(&ctx, &batch).unwrap();
    let src = source_of(&format!(r#"{{{conn}, "topics": [{topic:?}]}}"#));
    let n = Mutex::new(0usize);
    let emit = |_: Record| {
        *n.lock().unwrap() += 1;
        Ok(())
    };
    src.run(&ctx, &Run::new(None, true, "p", &emit)).unwrap();
    assert_eq!(*n.lock().unwrap(), batch.len());
}
