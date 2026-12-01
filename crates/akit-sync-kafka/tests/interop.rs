//! Interop with real servers (fit's `test/sync/kafka_test.go` and `kafka_sync_test.go`): Kafka 3.9
//! (three KRaft brokers) and Redpanda in Docker on the benchmark host, started by `kafka.sh` next
//! to this file. Each test runs when the variables `kafka.sh up` prints are set, and is skipped
//! otherwise, as in CI.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::panic,
    clippy::needless_range_loop,
    clippy::type_complexity
)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

use akit_sync::{Ctx, Options, Point, Registry, Runtime, run_pipeline};
use akit_sync_kafka::wire::{
    Client, Code, Compression, Config, FetchOptions, FetchPartition, Header, KRecord,
    OFFSET_EARLIEST, OFFSET_LATEST, ProduceBatch, ProduceOptions, SASL_PLAIN, SASL_SCRAM_SHA256,
    SASL_SCRAM_SHA512, Sasl, TopicSpec, partition_for,
};
use akit_sync_net::{Net, TlsFiles, tls_config};

/// The cluster's brokers: `leader_change` stops them one at a time, holding this exclusively, while
/// the other tests, which create topics of three replicas, hold it shared (a topic made while a
/// broker is down is refused: "only 2 broker(s) are registered").
static BROKERS: RwLock<()> = RwLock::new(());

fn brokers_shared() -> RwLockReadGuard<'static, ()> {
    BROKERS.read().unwrap_or_else(|e| e.into_inner())
}

fn brokers_exclusive() -> RwLockWriteGuard<'static, ()> {
    BROKERS.write().unwrap_or_else(|e| e.into_inner())
}

/// Nanoseconds since 1970, for names and seeds.
fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn split(s: &str) -> Vec<String> {
    s.split(',').map(str::to_owned).collect()
}

fn client(cfg: Config) -> Client {
    Client::new(cfg, Net::own().unwrap()).unwrap()
}

fn config(brokers: &str) -> Config {
    Config {
        brokers: split(brokers),
        ..Config::default()
    }
}

/// A topic of the test's own, deleted when the guard goes.
struct Topic<'a> {
    c: &'a Client,
    name: String,
}

impl Drop for Topic<'_> {
    fn drop(&mut self) {
        let _ = self.c.delete_topics(
            &Ctx::new(),
            Duration::from_secs(30),
            &[&self.name, &format!("{}-copy", self.name)],
        );
    }
}

fn topic<'a>(
    c: &'a Client,
    what: &str,
    partitions: i32,
    rf: i16,
    configs: &[(&str, &str)],
) -> Topic<'a> {
    let name = format!("akit-{what}-{}", now_nanos());
    c.create_topics(
        &Ctx::new(),
        Duration::from_secs(30),
        &[TopicSpec {
            name: name.clone(),
            partitions,
            replication_factor: rf,
            configs: configs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>(),
        }],
    )
    .unwrap();
    Topic { c, name }
}

/// A partition fetched from `offset` until it has `n` records.
fn read_all(c: &Client, topic: &str, partition: i32, mut offset: i64, n: usize) -> Vec<KRecord> {
    let until = Instant::now() + Duration::from_secs(120);
    let mut out = Vec::new();
    while out.len() < n {
        assert!(
            Instant::now() < until,
            "{topic}/{partition}: {} of {n} records",
            out.len()
        );
        let mut res = c
            .fetch(
                &Ctx::new(),
                FetchOptions {
                    max_wait: Duration::from_millis(200),
                    partition_max_bytes: 64 << 10,
                    ..FetchOptions::default()
                },
                &[FetchPartition {
                    topic: topic.to_owned(),
                    partition,
                    offset,
                }],
            )
            .unwrap();
        let r = res.remove(0);
        assert!(r.err.is_none(), "{:?}", r.err);
        out.extend(r.records);
        offset = r.next_offset;
    }
    out
}

struct Server {
    name: &'static str,
    brokers: String,
    rf: i16,
    /// The broker writes a topic's `compression.type`.
    recompress: bool,
}

fn servers() -> Vec<Server> {
    let mut s = Vec::new();
    if let Some(b) = env("AKIT_SYNC_KAFKA_BROKERS") {
        s.push(Server {
            name: "kafka",
            brokers: b,
            rf: 3,
            recompress: true,
        });
    }
    if let Some(b) = env("AKIT_SYNC_REDPANDA_BROKERS") {
        s.push(Server {
            name: "redpanda",
            brokers: b,
            rf: 1,
            recompress: false,
        });
    }
    s
}

const CODECS: [Compression; 5] = [
    Compression::None,
    Compression::Gzip,
    Compression::Snappy,
    Compression::Lz4,
    Compression::Zstd,
];

fn codec_name(c: Compression) -> &'static str {
    match c {
        Compression::None => "none",
        Compression::Gzip => "gzip",
        Compression::Zstd => "zstd",
        Compression::Lz4 => "lz4",
        Compression::Snappy => "snappy",
    }
}

/// Every codec written and read on Kafka and Redpanda: batches of each to three partitions, read
/// back whole, with the offsets ListOffsets gives. On Kafka each codec is also a topic's
/// `compression.type`, so the broker recompresses batches of another codec and the client reads
/// what the broker wrote (fit's `TestKafkaProduceFetch`).
#[test]
fn produce_fetch() {
    let _brokers = brokers_shared();
    for srv in servers() {
        let c = client(config(&srv.brokers));
        let ctx = Ctx::new();
        let m = c.metadata(&ctx, &[]).unwrap();
        assert_eq!(m.brokers.len(), srv.rf as usize, "{}", srv.name);
        for topic_codec in CODECS {
            let mut cfg = Vec::new();
            if srv.recompress && topic_codec != Compression::None {
                cfg.push(("compression.type", codec_name(topic_codec)));
            }
            let t = topic(&c, "produce-fetch", 3, srv.rf, &cfg);
            assert_eq!(c.partitions(&ctx, &t.name).unwrap(), 3);
            let mut want: [Vec<String>; 3] = Default::default();
            for (round, codec) in CODECS.into_iter().enumerate() {
                let mut batches = Vec::new();
                for p in 0..3i32 {
                    let mut recs = Vec::new();
                    for i in 0..200usize {
                        let v = format!(
                            "{}/{}/{p}/{i} {}",
                            codec_name(topic_codec),
                            codec_name(codec),
                            "x".repeat(i % 50)
                        );
                        recs.push(KRecord {
                            key: Some(i.to_string().into_bytes()),
                            value: Some(v.clone().into_bytes()),
                            headers: vec![Header {
                                key: "round".to_owned(),
                                value: Some(round.to_string().into_bytes()),
                            }],
                            ..KRecord::default()
                        });
                        want[p as usize].push(v);
                    }
                    batches.push(ProduceBatch {
                        topic: t.name.clone(),
                        partition: p,
                        records: recs,
                    });
                }
                let res = c
                    .produce(
                        &ctx,
                        ProduceOptions {
                            compression: codec,
                            ..ProduceOptions::default()
                        },
                        &batches,
                    )
                    .unwrap();
                for (p, r) in res.iter().enumerate() {
                    assert!(r.err.is_none(), "{} {p}: {:?}", srv.name, r.err);
                    assert_eq!(r.base_offset, (round * 200) as i64, "partition {p}");
                }
            }
            for p in 0..3i32 {
                let w = &want[p as usize];
                let got = read_all(&c, &t.name, p, 0, w.len());
                assert_eq!(got.len(), w.len());
                for (i, r) in got.iter().enumerate() {
                    let ok = r.value.as_deref() == Some(w[i].as_bytes())
                        && r.offset == i as i64
                        && r.key.as_deref() == Some((i % 200).to_string().as_bytes())
                        && r.headers.len() == 1
                        && r.headers[0].value.as_deref() == Some((i / 200).to_string().as_bytes());
                    assert!(
                        ok,
                        "{} {} topic, partition {p}, record {i}: {r:?}",
                        srv.name,
                        codec_name(topic_codec)
                    );
                }
                assert_eq!(c.offset(&ctx, &t.name, p, OFFSET_EARLIEST).unwrap(), 0);
                assert_eq!(
                    c.offset(&ctx, &t.name, p, OFFSET_LATEST).unwrap(),
                    w.len() as i64
                );
                let hour_ago = (now_nanos() / 1_000_000) as i64 - 3_600_000;
                assert_eq!(c.offset(&ctx, &t.name, p, hour_ago).unwrap(), 0);
            }
            // Past the end: OFFSET_OUT_OF_RANGE, for the caller.
            let res = c
                .fetch(
                    &ctx,
                    FetchOptions::default(),
                    &[FetchPartition {
                        topic: t.name.clone(),
                        partition: 0,
                        offset: 1 << 40,
                    }],
                )
                .unwrap();
            assert_eq!(
                res[0]
                    .err
                    .as_ref()
                    .and_then(akit_sync_kafka::wire::Error::code),
                Some(Code::OFFSET_OUT_OF_RANGE),
                "{:?}",
                res[0].err
            );
        }
        // A topic that does not exist: retried, then refused.
        let short = client(Config {
            retry_for: Duration::from_secs(1),
            ..config(&srv.brokers)
        });
        let res = short
            .produce(
                &ctx,
                ProduceOptions::default(),
                &[ProduceBatch {
                    topic: "akit-no-such-topic".to_owned(),
                    partition: 0,
                    records: vec![KRecord {
                        value: Some(b"x".to_vec()),
                        ..KRecord::default()
                    }],
                }],
            )
            .unwrap();
        assert_eq!(
            res[0]
                .err
                .as_ref()
                .and_then(akit_sync_kafka::wire::Error::code),
            Some(Code::UNKNOWN_TOPIC_OR_PARTITION),
            "{:?}",
            res[0].err
        );
        eprintln!("{}: every codec written and read", srv.name);
    }
}

/// Each mechanism over SASL_PLAINTEXT, and over SASL_SSL with the CA; a wrong password refused;
/// TLS without the CA refused (fit's `TestKafkaSASLAndTLS`).
#[test]
fn sasl_and_tls() {
    let _brokers = brokers_shared();
    let (Some(sasl), Some(tls), Some(user), Some(password), Some(ca)) = (
        env("AKIT_SYNC_KAFKA_SASL_BROKERS"),
        env("AKIT_SYNC_KAFKA_TLS_BROKERS"),
        env("AKIT_SYNC_KAFKA_USER"),
        env("AKIT_SYNC_KAFKA_PASSWORD"),
        env("AKIT_SYNC_KAFKA_CA"),
    ) else {
        return;
    };
    let with_ca = || {
        tls_config(&TlsFiles {
            ca_file: ca.clone(),
            ..TlsFiles::default()
        })
        .unwrap()
    };
    let mut cases = vec![
        ("plain", sasl.clone(), SASL_PLAIN, false, 3),
        ("scram256", sasl.clone(), SASL_SCRAM_SHA256, false, 3),
        ("scram512", sasl.clone(), SASL_SCRAM_SHA512, false, 3),
        ("tls-scram512", tls.clone(), SASL_SCRAM_SHA512, true, 3),
        ("tls-plain", tls.clone(), SASL_PLAIN, true, 3),
    ];
    if let Some(rp) = env("AKIT_SYNC_REDPANDA_SASL_BROKERS") {
        cases.push(("redpanda-scram256", rp.clone(), SASL_SCRAM_SHA256, false, 1));
        cases.push(("redpanda-plain", rp, SASL_PLAIN, false, 1));
    }
    let ctx = Ctx::new();
    for (name, brokers, mech, tls_on, rf) in cases {
        let cfg = |password: &str| Config {
            sasl: Some(Sasl {
                mechanism: mech.to_owned(),
                username: user.clone(),
                password: password.to_owned(),
            }),
            tls: tls_on.then(with_ca),
            server_name: if tls_on {
                "localhost".to_owned()
            } else {
                String::new()
            },
            ..config(&brokers)
        };
        let c = client(cfg(&password));
        let t = topic(&c, name, 1, rf, &[]);
        let res = c
            .produce(
                &ctx,
                ProduceOptions {
                    compression: Compression::Zstd,
                    ..ProduceOptions::default()
                },
                &[ProduceBatch {
                    topic: t.name.clone(),
                    partition: 0,
                    records: vec![KRecord {
                        key: Some(b"k".to_vec()),
                        value: Some(name.as_bytes().to_vec()),
                        ..KRecord::default()
                    }],
                }],
            )
            .unwrap();
        assert!(
            res[0].err.is_none() && res[0].base_offset == 0,
            "{name}: {res:?}"
        );
        let got = read_all(&c, &t.name, 0, 0, 1);
        assert_eq!(got[0].value.as_deref(), Some(name.as_bytes()), "{name}");
        let bad = client(cfg("wrong"));
        let e = bad.metadata(&ctx, &[]).unwrap_err();
        assert!(
            e.code() == Some(Code::SASL_AUTHENTICATION_FAILED)
                || e.to_string().contains("SASL_AUTHENTICATION_FAILED"),
            "{name}: a wrong password: {e}"
        );
        eprintln!("{name}: authenticated; a wrong password refused");
    }
    // TLS checks the certificate: the system's roots do not hold the test's CA.
    let c = client(Config {
        tls: Some(tls_config(&TlsFiles::default()).unwrap()),
        server_name: "localhost".to_owned(),
        sasl: Some(Sasl {
            mechanism: SASL_PLAIN.to_owned(),
            username: user,
            password,
        }),
        retry_for: Duration::from_secs(2),
        ..config(&tls)
    });
    let e = c.metadata(&ctx, &[]).unwrap_err();
    assert!(e.to_string().contains("not trusted"), "an unknown CA: {e}");
    eprintln!("an unknown CA: {e}");
}

/// Produces and fetches without a pause while the partitions' leaders are stopped and started
/// again: every record acknowledged is read, the first copies in order per partition, the reader
/// following each new leader (fit's `TestKafkaLeaderChange`; a produce retried after a lost answer
/// may write its records twice).
#[test]
fn leader_change() {
    let _brokers = brokers_exclusive();
    let (Some(brokers), Some(containers)) = (
        env("AKIT_SYNC_KAFKA_BROKERS"),
        env("AKIT_SYNC_KAFKA_CONTAINERS"),
    ) else {
        return;
    };
    let containers: HashMap<i32, String> = containers
        .split(',')
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            Some((k.parse().ok()?, v.to_owned()))
        })
        .collect();
    let cfg = || Config {
        retry_for: Duration::from_secs(120),
        request_timeout: Duration::from_secs(15),
        ..config(&brokers)
    };
    let c = client(cfg());
    const PARTS: usize = 2;
    let t = topic(
        &c,
        "leader",
        PARTS as i32,
        3,
        &[("min.insync.replicas", "2")],
    );
    let ctx = Ctx::new();
    let acked: Arc<Mutex<[Vec<i64>; PARTS]>> = Arc::default();
    let stop = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let produced = Arc::new(AtomicI64::new(0));
    let errors: Arc<Mutex<Vec<String>>> = Arc::default();
    let read: Arc<Mutex<([Vec<i64>; PARTS], [i64; PARTS])>> = Arc::default();
    std::thread::scope(|s| {
        s.spawn(|| {
            let p = client(cfg());
            let mut seq = 0i64;
            let mut i = 0usize;
            while !stop.load(Ordering::SeqCst) {
                let mut batches = Vec::new();
                let mut seqs: [Vec<i64>; PARTS] = Default::default();
                for part in 0..PARTS {
                    let mut recs = Vec::new();
                    for _ in 0..50 {
                        recs.push(KRecord {
                            value: Some(seq.to_string().into_bytes()),
                            ..KRecord::default()
                        });
                        seqs[part].push(seq);
                        seq += 1;
                    }
                    batches.push(ProduceBatch {
                        topic: t.name.clone(),
                        partition: part as i32,
                        records: recs,
                    });
                }
                let codec = CODECS[i % CODECS.len()];
                i += 1;
                let res = p.produce(
                    &ctx,
                    ProduceOptions {
                        compression: codec,
                        ..ProduceOptions::default()
                    },
                    &batches,
                );
                match res {
                    Ok(res) => {
                        let mut a = acked.lock().unwrap();
                        let mut err = None;
                        for (part, r) in res.iter().enumerate() {
                            match &r.err {
                                None => a[part].extend_from_slice(&seqs[part]),
                                Some(e) => err = Some(e.to_string()),
                            }
                        }
                        if let Some(e) = err {
                            errors.lock().unwrap().push(format!("produce: {e}"));
                            failed.store(true, Ordering::SeqCst);
                            return;
                        }
                    }
                    Err(e) => {
                        errors.lock().unwrap().push(format!("produce: {e}"));
                        failed.store(true, Ordering::SeqCst);
                        return;
                    }
                }
                produced.fetch_add(1, Ordering::SeqCst);
            }
        });
        s.spawn(|| {
            let f = client(cfg());
            while !stop.load(Ordering::SeqCst) {
                let offsets = read.lock().unwrap().1;
                let fp: Vec<FetchPartition> = (0..PARTS)
                    .map(|part| FetchPartition {
                        topic: t.name.clone(),
                        partition: part as i32,
                        offset: offsets[part],
                    })
                    .collect();
                let res = f.fetch(
                    &ctx,
                    FetchOptions {
                        max_wait: Duration::from_millis(100),
                        ..FetchOptions::default()
                    },
                    &fp,
                );
                let res = match res {
                    Ok(r) => r,
                    Err(e) => {
                        errors.lock().unwrap().push(format!("fetch: {e}"));
                        failed.store(true, Ordering::SeqCst);
                        return;
                    }
                };
                let mut g = read.lock().unwrap();
                for (part, r) in res.into_iter().enumerate() {
                    if let Some(e) = r.err {
                        // A leader moving is retried within the fetch; anything else is a
                        // failure.
                        errors.lock().unwrap().push(format!("fetch {part}: {e}"));
                        failed.store(true, Ordering::SeqCst);
                        return;
                    }
                    for rec in r.records {
                        let n: i64 = String::from_utf8_lossy(rec.value.as_deref().unwrap_or(b""))
                            .parse()
                            .unwrap();
                        g.0[part].push(n);
                    }
                    g.1[part] = r.next_offset;
                }
            }
        });
        let wait_produced = |n: i64| {
            let target = produced.load(Ordering::SeqCst) + n;
            while produced.load(Ordering::SeqCst) < target && !failed.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        wait_produced(5);
        for (round, how) in ["stop", "kill"].into_iter().enumerate() {
            let part = round % PARTS;
            let m = c.metadata(&ctx, &[&t.name]).unwrap();
            let leader = m.topic(&t.name).unwrap().partitions[part].leader;
            let name = &containers[&leader];
            eprintln!("{how} the leader of partition {part}, broker {leader} ({name})");
            let out = std::process::Command::new("docker")
                .args([how, name])
                .output()
                .unwrap();
            assert!(out.status.success(), "docker {how} {name}: {out:?}");
            wait_produced(20);
            let out = std::process::Command::new("docker")
                .args(["start", name])
                .output()
                .unwrap();
            assert!(out.status.success(), "docker start {name}: {out:?}");
            let until = Instant::now() + Duration::from_secs(300);
            loop {
                let in_sync = c.metadata(&ctx, &[&t.name]).ok().is_some_and(|m| {
                    m.topic(&t.name)
                        .is_some_and(|tm| tm.partitions.get(part).is_some_and(|p| p.isr.len() == 3))
                });
                if in_sync {
                    break;
                }
                assert!(
                    Instant::now() < until,
                    "the broker did not come back in sync"
                );
                std::thread::sleep(Duration::from_secs(1));
            }
            wait_produced(10);
        }
        stop.store(true, Ordering::SeqCst);
    });
    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "{errs:?}");
    let (mut read, offsets) = std::mem::take(&mut *read.lock().unwrap());
    let acked = acked.lock().unwrap();
    for part in 0..PARTS {
        let end = c.offset(&ctx, &t.name, part as i32, OFFSET_LATEST).unwrap();
        let n = (end - offsets[part]).max(0) as usize;
        if n > 0 {
            for r in read_all(&c, &t.name, part as i32, offsets[part], n) {
                read[part].push(
                    String::from_utf8_lossy(r.value.as_deref().unwrap())
                        .parse()
                        .unwrap(),
                );
            }
        }
        let mut seen = HashSet::new();
        let firsts: Vec<i64> = read[part]
            .iter()
            .copied()
            .filter(|v| seen.insert(*v))
            .collect();
        for v in &acked[part] {
            assert!(
                seen.contains(v),
                "partition {part}: record {v} acknowledged and lost"
            );
        }
        assert!(
            firsts.windows(2).all(|w| w[0] < w[1]),
            "partition {part}: out of order"
        );
        eprintln!(
            "partition {part}: {} acknowledged, {} read ({} duplicates)",
            acked[part].len(),
            read[part].len(),
            read[part].len() - firsts.len()
        );
    }
}

/// A small generator of the test's own, seeded from the clock and printed.
struct Rnd(u64);

impl Rnd {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// A topic of keyed messages, each key's numbered in order, copied to another topic through the
/// kafka source and sink, killed at random crash points and started again from the checkpoint:
/// every message reaches the copy, each key's first copies in their order, on Kafka and Redpanda
/// (fit's `TestKafkaToKafkaAcrossKills`).
#[test]
fn copy_across_kills() {
    let _brokers = brokers_shared();
    for srv in servers() {
        let seed = (now_nanos() as u64) | 1;
        eprintln!("{}: seed {seed}", srv.name);
        let mut rnd = Rnd(seed);
        let c = client(config(&srv.brokers));
        let t = topic(&c, "copy", 4, srv.rf, &[]);
        let dst = format!("{}-copy", t.name);
        const KEYS: usize = 50;
        const PER: usize = 60;
        let ctx = Ctx::new();
        let mut next = [0usize; KEYS];
        let mut sent = 0;
        while sent < KEYS * PER {
            let mut by_part: BTreeMap<i32, Vec<KRecord>> = BTreeMap::new();
            for _ in 0..100 {
                let k = rnd.n(KEYS);
                if next[k] == PER {
                    continue;
                }
                let key = format!("k{k}").into_bytes();
                let p = partition_for(&key, 4);
                by_part.entry(p).or_default().push(KRecord {
                    key: Some(key),
                    value: Some(next[k].to_string().into_bytes()),
                    ..KRecord::default()
                });
                next[k] += 1;
                sent += 1;
            }
            let batches: Vec<ProduceBatch> = by_part
                .into_iter()
                .map(|(partition, records)| ProduceBatch {
                    topic: t.name.clone(),
                    partition,
                    records,
                })
                .collect();
            for r in c
                .produce(&ctx, ProduceOptions::default(), &batches)
                .unwrap()
            {
                assert!(r.err.is_none(), "{:?}", r.err);
            }
        }
        let codec = ["none", "gzip", "snappy", "lz4", "zstd"][rnd.n(5)];
        let dir = std::env::temp_dir().join(format!("akit-kafka-kills-{}", now_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let b = format!("{:?}", split(&srv.brokers));
        let cfg = akit_config::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
                    "queue": {{"max_records": {q}}},
                    "source": {{"module": "kafka", "params": {{"brokers": {b}, "topics": ["{src}"]}}}},
                    "sinks": [{{"name": "k", "batch": {{"max_records": {mr}, "max_wait": "1ms"}},
                        "sink": {{"module": "kafka", "params": {{"brokers": {b}, "topic": "{dst}", "compression": "{codec}",
                            "create_topics": {{"partitions": 3, "replication_factor": {rf}}}}}}}}}]}}]}}}}"#,
                dir = dir.display().to_string(),
                q = 20 + rnd.n(300),
                mr = 1 + rnd.n(100),
                src = t.name,
                rf = srv.rf,
            ),
            None,
        )
        .unwrap()
        .sync
        .unwrap();
        let options = |crash| Options {
            registry: akit_sync_kafka::register(Registry::standard()),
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
            let nth = u32::try_from(1 + rnd.n(300)).unwrap();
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
        let st = run_pipeline(&cfg, "p", options(None), &Ctx::new()).unwrap();
        assert_eq!(st.state, "finished", "{:?}", st.error);

        let mut got: HashMap<Vec<u8>, Vec<usize>> = HashMap::new();
        let mut total = 0;
        for p in 0..3i32 {
            let end = c.offset(&ctx, &dst, p, OFFSET_LATEST).unwrap();
            if end == 0 {
                continue;
            }
            for m in read_all(&c, &dst, p, 0, end as usize) {
                let key = m.key.clone().unwrap();
                assert_eq!(partition_for(&key, 3), p, "a key in partition {p}");
                let n = String::from_utf8_lossy(m.value.as_deref().unwrap())
                    .parse()
                    .unwrap();
                got.entry(key).or_default().push(n);
                total += 1;
            }
        }
        for k in 0..KEYS {
            let seq = got
                .get(format!("k{k}").as_bytes())
                .cloned()
                .unwrap_or_default();
            let mut want = 0;
            for &n in &seq {
                if n == want {
                    want += 1;
                } else {
                    assert!(n < want, "key k{k}: {n} came before {want}: {seq:?}");
                }
            }
            assert_eq!(want, PER, "key k{k}: {want} of {PER}: {seq:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
        eprintln!(
            "{}: {} messages copied as {total} across {kills} kills ({codec})",
            srv.name,
            KEYS * PER
        );
    }
}

/// I192b: `generate`'s records of every value type written to a topic by the kafka sink in each
/// codec that encodes, and read back by the kafka source: the same records, their operations,
/// namespaces and keys, on Kafka and Redpanda (fit's `TestKafkaSourceSinkCodecs`).
#[test]
fn source_sink_codecs() {
    let _brokers = brokers_shared();
    for srv in servers() {
        let c = client(config(&srv.brokers));
        for codec in [
            r#"{"module": "json", "params": {"form": "record"}}"#,
            r#"{"module": "canal_json"}"#,
            r#"{"module": "canal_json", "params": {"time_zone": "Asia/Shanghai"}}"#,
            r#"{"module": "debezium"}"#,
        ] {
            let t = topic(&c, "codec", 2, srv.rf, &[]);
            let dir = std::env::temp_dir().join(format!("akit-kafka-codec-{}", now_nanos()));
            std::fs::create_dir_all(&dir).unwrap();
            let b = format!("{:?}", split(&srv.brokers));
            let store = format!("codec-{}", now_nanos());
            let cfg = |source: &str, sink: &str| {
                akit_config::from_json(
                    &format!(
                        r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{{"name": "p", "mode": "once", "on_error": "stop",
                            "source": {source}, "sinks": [{{"name": "s", "sink": {sink}}}]}}]}}}}"#,
                        dir = dir.display().to_string()
                    ),
                    None,
                )
                .unwrap()
                .sync
                .unwrap()
            };
            let write = cfg(
                r#"{"module": "generate", "params": {"records": 200}}"#,
                &format!(
                    r#"{{"module": "kafka", "params": {{"brokers": {b}, "topic": "{}", "codec": {codec}, "deletes": "encode"}}}}"#,
                    t.name
                ),
            );
            let options = || Options {
                registry: akit_sync_kafka::register(Registry::standard()),
                log: Some(Arc::new(|_, _| {})),
                ..Options::default()
            };
            let st = run_pipeline(&write, "p", options(), &Ctx::new()).unwrap();
            assert_eq!(st.state, "finished", "{codec}: {:?}", st.error);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let read = cfg(
                &format!(
                    r#"{{"module": "kafka", "params": {{"brokers": {b}, "topics": ["{}"], "codec": {codec}}}}}"#,
                    t.name
                ),
                &format!(r#"{{"module": "memory", "params": {{"store": "{store}"}}}}"#),
            );
            let st = run_pipeline(&read, "p", options(), &Ctx::new()).unwrap();
            assert_eq!(st.state, "finished", "{codec}: {:?}", st.error);
            let got = akit_sync::testconn::memory_store(&store).records();
            assert_eq!(got.len(), 200, "{codec}");
            let mut want: HashMap<String, (Option<akit_sync::Op>, String)> = HashMap::new();
            for n in 0..200 {
                let r = akit_sync::testconn::generate_record("", n, 200, 1);
                want.insert(r.key.to_json().unwrap(), (r.op, r.namespace));
            }
            for r in &got {
                if codec.contains("record") {
                    let k = r.key.to_json().unwrap();
                    assert_eq!(want.get(&k).map(|w| w.0), Some(r.op), "{codec}: {k}");
                } else {
                    let k = r.key.to_json().unwrap();
                    let w = want
                        .get(&k)
                        .unwrap_or_else(|| panic!("{codec}: a key not written: {k}"));
                    assert_eq!((r.op, &r.namespace), (w.0, &w.1), "{codec}: {k}");
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
            eprintln!(
                "{}: {codec}: 200 records, the first {}",
                srv.name,
                got[0].to_json().unwrap()
            );
        }
    }
}
