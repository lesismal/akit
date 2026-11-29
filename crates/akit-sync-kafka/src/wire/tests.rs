//! fit's `sync/kafka/wire` client tests, ported, against [`super::fake`]'s brokers over loopback
//! TCP through akio.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::type_complexity
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use akit_sync::Ctx;
use akit_sync_net::Net;

use super::batch::{AbortedTxn, append_batch};
use super::conn::{
    API_API_VERSIONS, API_CREATE_TOPICS, API_DELETE_TOPICS, API_FETCH, API_LIST_OFFSETS,
    API_METADATA, API_PRODUCE, API_SASL_AUTHENTICATE, API_SASL_HANDSHAKE,
};
use super::encoding::Encoder;
use super::fake::{Action, Cluster, Hook};
use super::*;

fn client(fc: &Cluster, f: impl FnOnce(&mut Config)) -> Client {
    let mut cfg = Config {
        brokers: fc.addrs()[..1].to_vec(),
        retry_for: Duration::from_secs(3),
        retry_backoff: Duration::from_millis(5),
        request_timeout: Duration::from_secs(5),
        ..Config::default()
    };
    f(&mut cfg);
    Client::new(cfg, Net::own().unwrap()).unwrap()
}

fn records(n: usize) -> Vec<KRecord> {
    (0..n)
        .map(|i| KRecord {
            key: Some(format!("k{i}").into_bytes()),
            value: Some(format!("value {i} ").repeat(20).into_bytes()),
            headers: vec![Header {
                key: "h".into(),
                value: Some(b"v".to_vec()),
            }],
            timestamp: Some(1_700_000_000_000 + i as i64),
            offset: 0,
        })
        .collect()
}

fn one(
    c: &Client,
    opts: ProduceOptions,
    topic: &str,
    p: i32,
    recs: Vec<KRecord>,
) -> Result<i64, Error> {
    let r = c.produce(
        &Ctx::new(),
        opts,
        &[ProduceBatch {
            topic: topic.into(),
            partition: p,
            records: recs,
        }],
    )?;
    match &r[0].err {
        Some(e) => Err(e.clone()),
        None => Ok(r[0].base_offset),
    }
}

fn fetch_one(
    c: &Client,
    opts: FetchOptions,
    topic: &str,
    p: i32,
    off: i64,
) -> Result<FetchResult, Error> {
    let mut r = c.fetch(
        &Ctx::new(),
        opts,
        &[FetchPartition {
            topic: topic.into(),
            partition: p,
            offset: off,
        }],
    )?;
    let r = r.remove(0);
    match &r.err {
        Some(e) => Err(e.clone()),
        None => Ok(r),
    }
}

fn hook(
    f: impl Fn(i32, i16, i16, &[u8]) -> (Action, Vec<u8>) + Send + Sync + 'static,
) -> Option<Hook> {
    Some(Arc::new(f))
}

fn is_code(e: &Error, c: Code) -> bool {
    e.code() == Some(c) || matches!(e, Error::Topics(es) if es.iter().any(|e| e.code() == Some(c)))
}

/// Metadata, produce and fetch in each codec akit has, offsets (fit's
/// `TestProduceFetchEveryCodec`).
#[test]
fn produce_fetch_every_codec() {
    let fc = Cluster::new(3);
    fc.add_topic("t", 3);
    let c = client(&fc, |_| {});
    let ctx = Ctx::new();
    let m = c.metadata(&ctx, &[]).unwrap();
    assert_eq!(m.brokers.len(), 3);
    assert_eq!(m.cluster_id, "fake");
    assert_eq!(m.controller_id, 1);
    assert_eq!(m.brokers[0].rack, "r1");
    let tm = m.topic("t").unwrap();
    assert_eq!(tm.partitions.len(), 3);
    assert_eq!(tm.partitions[0].partition, 0);
    assert_eq!(tm.partitions[2].leader, 3);
    assert!(m.topic("none").is_none());
    let codecs = [
        Compression::None,
        Compression::Gzip,
        Compression::Zstd,
        Compression::None,
        Compression::Gzip,
    ];
    for (round, codec) in codecs.iter().enumerate() {
        let batches: Vec<ProduceBatch> = (0..3)
            .map(|p| ProduceBatch {
                topic: "t".into(),
                partition: p,
                records: records(20),
            })
            .collect();
        let res = c
            .produce(
                &ctx,
                ProduceOptions {
                    compression: *codec,
                    ..ProduceOptions::default()
                },
                &batches,
            )
            .unwrap();
        for r in res {
            assert!(r.err.is_none(), "{r:?}");
            assert_eq!(r.base_offset, round as i64 * 20);
        }
    }
    let fps: Vec<FetchPartition> = (0..3)
        .map(|p| FetchPartition {
            topic: "t".into(),
            partition: p,
            offset: 10,
        })
        .collect();
    for r in c.fetch(&ctx, FetchOptions::default(), &fps).unwrap() {
        assert!(r.err.is_none(), "{:?}", r.err);
        assert_eq!(r.records.len(), 90);
        assert_eq!(r.next_offset, 100);
        assert_eq!(r.records[0].offset, 10);
        assert_eq!(r.high_watermark, 100);
        assert_eq!(r.records[0].value, records(20)[10].value);
        assert_eq!(r.records[0].headers[0].key, "h");
    }
    // At the end: the broker waits, then nothing.
    let r = fetch_one(
        &c,
        FetchOptions {
            max_wait: Duration::from_millis(20),
            ..FetchOptions::default()
        },
        "t",
        1,
        100,
    )
    .unwrap();
    assert!(r.records.is_empty());
    assert_eq!(r.next_offset, 100);
    // Past it: OFFSET_OUT_OF_RANGE, not retried.
    let e = fetch_one(&c, FetchOptions::default(), "t", 1, 1000).unwrap_err();
    assert!(is_code(&e, Code::OFFSET_OUT_OF_RANGE), "{e}");
    let or = c
        .list_offsets(
            &ctx,
            true,
            &[
                ("t".into(), 0, OFFSET_EARLIEST),
                ("t".into(), 1, OFFSET_LATEST),
            ],
        )
        .unwrap();
    assert_eq!(or[0].as_ref().unwrap().0, 0);
    assert_eq!(or[1].as_ref().unwrap().0, 100);
    assert_eq!(c.offset(&ctx, "t", 2, 1_700_000_000_000).unwrap(), 50);
    assert_eq!(c.partitions(&ctx, "t").unwrap(), 3);
    let off = one(
        &c,
        ProduceOptions {
            acks: Acks::Leader,
            ..ProduceOptions::default()
        },
        "t",
        0,
        vec![KRecord {
            value: Some(b"one".to_vec()),
            ..KRecord::default()
        }],
    )
    .unwrap();
    assert_eq!(off, 100);
}

/// No acknowledgements: no offset, the record written all the same.
#[test]
fn acks_none() {
    let fc = Cluster::new(1);
    fc.add_topic("t", 1);
    let c = client(&fc, |_| {});
    let off = one(
        &c,
        ProduceOptions {
            acks: Acks::None,
            ..ProduceOptions::default()
        },
        "t",
        0,
        records(1),
    )
    .unwrap();
    assert_eq!(off, -1);
    let r = fetch_one(
        &c,
        FetchOptions {
            max_wait: Duration::from_secs(1),
            ..FetchOptions::default()
        },
        "t",
        0,
        0,
    )
    .unwrap();
    assert_eq!(r.records.len(), 1);
}

/// A leader that moves is followed; no leader for a while, then one; a leader no broker is; a
/// partition's error; a partition or topic that is not there (fit's `TestLeaderMoves`).
#[test]
fn leader_moves() {
    let fc = Cluster::new(3);
    fc.add_topic("t", 1);
    let c = client(&fc, |_| {});
    let ctx = Ctx::new();
    for i in 0..6 {
        let v = KRecord {
            value: Some(i.to_string().into_bytes()),
            ..KRecord::default()
        };
        one(&c, ProduceOptions::default(), "t", 0, vec![v]).unwrap();
        let r = fetch_one(&c, FetchOptions::default(), "t", 0, i).unwrap();
        assert_eq!(r.records.len(), 1);
        assert_eq!(
            r.records[0].value.as_deref(),
            Some(i.to_string().as_bytes())
        );
        assert_eq!(c.offset(&ctx, "t", 0, OFFSET_LATEST).unwrap(), i + 1);
        fc.set_leader("t", 0, (i % 3 + 1) as i32);
    }
    fc.set_leader("t", 0, -1);
    let fc2 = fc.clone();
    let h = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        fc2.set_leader("t", 0, 2);
    });
    one(&c, ProduceOptions::default(), "t", 0, records(1)).unwrap();
    h.join().unwrap();
    fc.set_leader("t", 0, 9);
    let short = client(&fc, |c| c.retry_for = Duration::from_millis(50));
    let e = one(&short, ProduceOptions::default(), "t", 0, records(1)).unwrap_err();
    assert!(is_code(&e, Code::LEADER_NOT_AVAILABLE), "{e}");
    {
        let mut st = fc.st.lock().unwrap();
        let p = &mut st.topics.get_mut("t").unwrap()[0];
        p.leader = -1;
        p.err = Code::REPLICA_NOT_AVAILABLE.0;
    }
    let e = short.offset(&ctx, "t", 0, OFFSET_LATEST).unwrap_err();
    assert!(is_code(&e, Code::REPLICA_NOT_AVAILABLE), "{e}");
    let e = short.offset(&ctx, "t", 5, OFFSET_LATEST).unwrap_err();
    assert!(is_code(&e, Code::UNKNOWN_TOPIC_OR_PARTITION), "{e}");
    let e = short.partitions(&ctx, "nope").unwrap_err();
    assert!(is_code(&e, Code::UNKNOWN_TOPIC_OR_PARTITION), "{e}");
}

/// Connections lost, answers lost, late or unreadable, partitions left out, a broker's message,
/// a response past the limit, brokers down (fit's `TestBrokerFailures`).
#[test]
fn broker_failures() {
    let fc = Cluster::new(2);
    fc.add_topic("t", 2);
    let c = client(&fc, |c| c.brokers = fc.addrs());
    let ctx = Ctx::new();
    let n = Arc::new(AtomicI32::new(0));
    let n2 = Arc::clone(&n);
    fc.set_hook(hook(move |id, api, _, _| {
        if api != API_PRODUCE || id != 1 {
            return (Action::Normal, Vec::new());
        }
        match n2.fetch_add(1, Ordering::SeqCst) + 1 {
            1 => (Action::Close, Vec::new()),
            2 => (Action::BadCorr, Vec::new()),
            _ => (Action::Normal, Vec::new()),
        }
    }));
    one(&c, ProduceOptions::default(), "t", 0, records(1)).unwrap();
    assert_eq!(n.load(Ordering::SeqCst), 3);
    // No answer at all: the request timeout fails the connection.
    fc.set_hook(hook(|_, api, _, _| {
        if api == API_LIST_OFFSETS {
            (Action::Drop, Vec::new())
        } else {
            (Action::Normal, Vec::new())
        }
    }));
    let short = client(&fc, |c| {
        c.request_timeout = Duration::from_millis(50);
        c.retry_for = Duration::from_millis(100);
    });
    let e = short.offset(&ctx, "t", 0, OFFSET_LATEST).unwrap_err();
    assert!(
        matches!(e, Error::Conn { .. }) && e.to_string().contains("no answer"),
        "{e}"
    );
    // A context cancelled abandons the call.
    let cctx = Ctx::new();
    let c2 = cctx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        c2.cancel();
    });
    let e = c.offset(&cctx, "t", 0, OFFSET_LATEST).unwrap_err();
    assert_eq!(e, Error::Stopped);
    // Answers the client cannot read.
    fc.set_hook(hook(|_, api, _, _| match api {
        API_PRODUCE | API_FETCH | API_LIST_OFFSETS => (Action::Reply, vec![0, 0, 0, 1]),
        _ => (Action::Normal, Vec::new()),
    }));
    assert!(matches!(
        one(&short, ProduceOptions::default(), "t", 1, records(1)),
        Err(Error::Conn { .. })
    ));
    assert!(matches!(
        fetch_one(&short, FetchOptions::default(), "t", 1, 0),
        Err(Error::Conn { .. })
    ));
    assert!(matches!(
        short.offset(&ctx, "t", 1, OFFSET_LATEST),
        Err(Error::Conn { .. })
    ));
    // Answers that leave the partition out.
    fc.set_hook(hook(|_, api, _, _| {
        let mut e = Encoder::default();
        match api {
            API_PRODUCE => {
                e.int32(0);
                e.int32(0);
            }
            API_FETCH => {
                e.int32(0);
                e.int16(0);
                e.int32(0);
                e.int32(0);
            }
            API_LIST_OFFSETS => {
                e.int32(0);
                e.int32(0);
            }
            _ => return (Action::Normal, Vec::new()),
        }
        (Action::Reply, e.b)
    }));
    let e = one(&short, ProduceOptions::default(), "t", 1, records(1)).unwrap_err();
    assert!(e.to_string().contains("missing"), "{e}");
    assert!(matches!(
        fetch_one(&short, FetchOptions::default(), "t", 1, 0),
        Err(Error::Conn { .. })
    ));
    assert!(matches!(
        short.offset(&ctx, "t", 1, OFFSET_LATEST),
        Err(Error::Conn { .. })
    ));
    // A fetch session's error for the whole answer.
    fc.set_hook(hook(|_, api, _, _| {
        if api != API_FETCH {
            return (Action::Normal, Vec::new());
        }
        let mut e = Encoder::default();
        e.int32(0);
        e.int16(Code::UNKNOWN_SERVER_ERROR.0);
        e.int32(0);
        e.int32(0);
        (Action::Reply, e.b)
    }));
    let e = fetch_one(&short, FetchOptions::default(), "t", 1, 0).unwrap_err();
    assert!(is_code(&e, Code::UNKNOWN_SERVER_ERROR), "{e}");
    // A produce error with the broker's message.
    fc.set_hook(hook(|_, api, _, _| {
        if api != API_PRODUCE {
            return (Action::Normal, Vec::new());
        }
        let mut e = Encoder::default();
        e.int32(1);
        e.string("t");
        e.int32(1);
        e.int32(1);
        e.int16(Code::MESSAGE_TOO_LARGE.0);
        e.int64(-1);
        e.int64(-1);
        e.int64(-1);
        e.int32(1);
        e.int32(0);
        e.nullable_string(None);
        e.nullable_string(Some("too big"));
        e.int32(0);
        (Action::Reply, e.b)
    }));
    let e = one(&short, ProduceOptions::default(), "t", 1, records(1)).unwrap_err();
    assert!(
        is_code(&e, Code::MESSAGE_TOO_LARGE) && e.to_string().contains("too big"),
        "{e}"
    );
    // Cut responses.
    for a in [Action::CutHeader, Action::CutBody] {
        fc.set_hook(hook(move |_, api, _, _| {
            if api == API_LIST_OFFSETS {
                (a, Vec::new())
            } else {
                (Action::Normal, Vec::new())
            }
        }));
        let e = short.offset(&ctx, "t", 1, OFFSET_LATEST).unwrap_err();
        assert!(matches!(e, Error::Conn { .. }), "{a:?}: {e}");
    }
    fc.set_hook(None);
    // A response larger than the client takes.
    let tiny = client(&fc, |c| {
        c.max_response_bytes = 16;
        c.retry_for = Duration::from_millis(1);
    });
    let e = tiny.metadata(&ctx, &[]).unwrap_err();
    assert!(
        matches!(e, Error::Conn { .. }) && e.to_string().contains("limit"),
        "{e}"
    );
    // Brokers that are down: the next one is tried.
    fc.st.lock().unwrap().down.push(1);
    for _ in 0..5 {
        let two = client(&fc, |c| c.brokers = fc.addrs());
        two.metadata(&ctx, &["t"]).unwrap();
        two.close();
    }
    let none = client(&fc, |c| {
        c.brokers = vec!["127.0.0.1:1".into()];
        c.dial_timeout = Duration::from_secs(1);
    });
    assert!(matches!(none.metadata(&ctx, &[]), Err(Error::Conn { .. })));
}

/// PLAIN and SCRAM, wrong passwords, a broker without SASL, a session's lifetime, unreadable
/// answers (fit's `TestSASL`).
#[test]
fn sasl() {
    let fc = Cluster::new(1);
    fc.add_topic("t", 1);
    let users: std::collections::HashMap<String, String> = [("akit", "secret"), ("a=b,c", "pw")]
        .iter()
        .map(|(a, b)| ((*a).into(), (*b).into()))
        .collect();
    fc.st.lock().unwrap().users = Some(users.clone());
    let ctx = Ctx::new();
    let with = |mech: &str, user: &str, pw: &str| {
        let s = Sasl {
            mechanism: mech.into(),
            username: user.into(),
            password: pw.into(),
        };
        client(&fc, |c| c.sasl = Some(s))
    };
    for mech in [SASL_PLAIN, SASL_SCRAM_SHA256, SASL_SCRAM_SHA512] {
        for user in ["akit", "a=b,c"] {
            with(mech, user, &users[user])
                .metadata(&ctx, &["t"])
                .unwrap();
        }
        let e = with(mech, "akit", "wrong")
            .metadata(&ctx, &["t"])
            .unwrap_err();
        assert!(
            is_code(&e, Code::SASL_AUTHENTICATION_FAILED)
                && e.to_string().contains("Authentication failed"),
            "{mech}: {e}"
        );
    }
    fc.st.lock().unwrap().users = None;
    let e = with(SASL_PLAIN, "akit", "x")
        .metadata(&ctx, &[])
        .unwrap_err();
    assert!(is_code(&e, Code::UNSUPPORTED_SASL_MECHANISM), "{e}");
    let cfg = Config {
        brokers: vec!["a:1".into()],
        sasl: Some(Sasl {
            mechanism: "GSSAPI".into(),
            username: String::new(),
            password: String::new(),
        }),
        ..Config::default()
    };
    assert!(Client::new(cfg, Net::own().unwrap()).is_err());
    // A session with a lifetime: the connection is made again before its end.
    {
        let mut st = fc.st.lock().unwrap();
        st.users = Some(users.clone());
        st.lifetime = 100;
    }
    let c = with(SASL_SCRAM_SHA256, "akit", "secret");
    for _ in 0..3 {
        c.metadata(&ctx, &["t"]).unwrap();
        std::thread::sleep(Duration::from_millis(120));
    }
    assert!(fc.count(API_SASL_HANDSHAKE) >= 3);
    fc.set_hook(hook(|_, api, _, _| {
        if api == API_SASL_AUTHENTICATE || api == API_SASL_HANDSHAKE {
            (Action::Reply, vec![0])
        } else {
            (Action::Normal, Vec::new())
        }
    }));
    assert!(matches!(
        with(SASL_PLAIN, "akit", "secret").metadata(&ctx, &[]),
        Err(Error::Conn { .. })
    ));
    fc.set_hook(None);
    fc.st
        .lock()
        .unwrap()
        .versions
        .insert(API_SASL_AUTHENTICATE, (2, 2));
    let e = with(SASL_PLAIN, "akit", "secret")
        .metadata(&ctx, &[])
        .unwrap_err();
    assert!(is_code(&e, Code::UNSUPPORTED_VERSION), "{e}");
}

/// The oldest versions the client speaks, versions it does not, `ApiVersions` and `Metadata`
/// refused or unreadable (fit's `TestVersions`).
#[test]
fn versions() {
    let fc = Cluster::new(1);
    fc.add_topic("t", 1);
    let ctx = Ctx::new();
    let set = |v: &[(i16, (i16, i16))]| {
        fc.st.lock().unwrap().versions = v.iter().copied().collect();
    };
    set(&[
        (API_PRODUCE, (0, 3)),
        (API_FETCH, (0, 4)),
        (API_LIST_OFFSETS, (0, 1)),
        (API_METADATA, (0, 1)),
    ]);
    let c = client(&fc, |_| {});
    let gzip = ProduceOptions {
        compression: Compression::Gzip,
        ..ProduceOptions::default()
    };
    one(&c, gzip, "t", 0, records(5)).unwrap();
    let zstd = ProduceOptions {
        compression: Compression::Zstd,
        ..ProduceOptions::default()
    };
    let e = one(&c, zstd, "t", 0, records(5)).unwrap_err();
    assert!(is_code(&e, Code::UNSUPPORTED_COMPRESSION_TYPE), "{e}");
    assert_eq!(
        fetch_one(&c, FetchOptions::default(), "t", 0, 0)
            .unwrap()
            .records
            .len(),
        5
    );
    assert_eq!(c.offset(&ctx, "t", 0, OFFSET_LATEST).unwrap(), 5);
    set(&[
        (API_PRODUCE, (9, 12)),
        (API_FETCH, (12, 17)),
        (API_LIST_OFFSETS, (6, 9)),
        (API_METADATA, (9, 12)),
        (API_CREATE_TOPICS, (5, 7)),
    ]);
    let c = client(&fc, |c| c.retry_for = Duration::from_millis(1));
    assert!(is_code(
        &c.metadata(&ctx, &[]).unwrap_err(),
        Code::UNSUPPORTED_VERSION
    ));
    set(&[
        (API_PRODUCE, (9, 12)),
        (API_FETCH, (12, 17)),
        (API_LIST_OFFSETS, (6, 9)),
        (API_CREATE_TOPICS, (5, 7)),
    ]);
    let c = client(&fc, |c| c.retry_for = Duration::from_millis(1));
    for e in [
        one(&c, ProduceOptions::default(), "t", 0, records(1)).unwrap_err(),
        fetch_one(&c, FetchOptions::default(), "t", 0, 0).unwrap_err(),
        c.offset(&ctx, "t", 0, OFFSET_LATEST).unwrap_err(),
        c.create_topics(
            &ctx,
            Duration::from_secs(1),
            &[TopicSpec {
                name: "x".into(),
                ..TopicSpec::default()
            }],
        )
        .unwrap_err(),
    ] {
        assert!(is_code(&e, Code::UNSUPPORTED_VERSION), "{e}");
    }
    set(&[]);
    let fresh = || client(&fc, |c| c.retry_for = Duration::from_millis(1));
    fc.set_hook(hook(|_, api, _, _| {
        if api == API_API_VERSIONS {
            (
                Action::Reply,
                vec![0, Code::UNSUPPORTED_VERSION.0 as u8, 0, 0, 0, 0],
            )
        } else {
            (Action::Normal, Vec::new())
        }
    }));
    assert!(is_code(
        &fresh().metadata(&ctx, &[]).unwrap_err(),
        Code::UNSUPPORTED_VERSION
    ));
    fc.set_hook(hook(|_, api, _, _| {
        if api == API_API_VERSIONS {
            (Action::Reply, vec![0, 0, 0, 0, 0, 9])
        } else {
            (Action::Normal, Vec::new())
        }
    }));
    assert!(matches!(
        fresh().metadata(&ctx, &[]),
        Err(Error::Conn { .. })
    ));
    fc.set_hook(hook(|_, api, _, _| {
        if api == API_METADATA {
            (Action::Reply, vec![0, 0, 0, 0, 0, 9])
        } else {
            (Action::Normal, Vec::new())
        }
    }));
    assert!(matches!(
        fresh().metadata(&ctx, &[]),
        Err(Error::Conn { .. })
    ));
}

/// Read committed drops an aborted transaction's records; a corrupt batch fails the fetch (fit's
/// `TestReadCommittedFetch`).
#[test]
fn read_committed_fetch() {
    let fc = Cluster::new(1);
    fc.add_topic("t", 1);
    let add = |pid: i64, transactional: bool, v: &str| {
        let mut b = Vec::new();
        let r = KRecord {
            value: Some(v.as_bytes().to_vec()),
            ..KRecord::default()
        };
        append_batch(&mut b, &[r], Compression::None, 0).unwrap();
        b[43..51].copy_from_slice(&pid.to_be_bytes());
        if transactional {
            b[21] = 0;
            b[22] = 0x10;
        }
        let crc = akio_crypto::crc::crc32c(&b[21..]);
        b[17..21].copy_from_slice(&crc.to_be_bytes());
        let mut st = fc.st.lock().unwrap();
        Cluster::append_raw(&mut st, "t", 0, &b)
    };
    let first = add(7, true, "aborted");
    add(8, true, "committed");
    add(-1, false, "plain");
    fc.st.lock().unwrap().topics.get_mut("t").unwrap()[0].aborted = Some(vec![AbortedTxn {
        producer_id: 7,
        first_offset: first,
    }]);
    let c = client(&fc, |_| {});
    for rc in [true, false] {
        let r = fetch_one(
            &c,
            FetchOptions {
                read_committed: rc,
                ..FetchOptions::default()
            },
            "t",
            0,
            0,
        )
        .unwrap();
        let vs: Vec<String> = r
            .records
            .iter()
            .map(|r| String::from_utf8_lossy(r.value.as_deref().unwrap()).into_owned())
            .collect();
        let want = if rc {
            "committed,plain"
        } else {
            "aborted,committed,plain"
        };
        assert_eq!(vs.join(","), want);
    }
    let mut b = Vec::new();
    append_batch(&mut b, &records(1), Compression::None, 0).unwrap();
    let last = b.len() - 1;
    b[last] ^= 1;
    Cluster::append_raw(&mut fc.st.lock().unwrap(), "t", 0, &b);
    let e = fetch_one(&c, FetchOptions::default(), "t", 0, 3).unwrap_err();
    assert!(e.to_string().contains("CRC"), "{e}");
}

/// Topics created and deleted, one that exists, the controller moving, an unreadable answer, a
/// controller in no broker list (fit's `TestAdmin`).
#[test]
fn admin() {
    let fc = Cluster::new(2);
    fc.st.lock().unwrap().controller = 2;
    let c = client(&fc, |_| {});
    let ctx = Ctx::new();
    let spec = |n: &str, p: i32| TopicSpec {
        name: n.into(),
        partitions: p,
        replication_factor: if p > 0 { 2 } else { 0 },
        configs: [
            ("x".to_owned(), "1".to_owned()),
            ("a".to_owned(), "2".to_owned()),
        ]
        .into_iter()
        .collect(),
    };
    c.create_topics(&ctx, Duration::from_secs(1), &[spec("a", 4), spec("b", 0)])
        .unwrap();
    assert_eq!(c.partitions(&ctx, "a").unwrap(), 4);
    let e = c
        .create_topics(&ctx, Duration::from_secs(1), &[spec("a", 0)])
        .unwrap_err();
    assert!(
        is_code(&e, Code::TOPIC_ALREADY_EXISTS) && e.to_string().contains("already exists"),
        "{e}"
    );
    c.delete_topics(&ctx, Duration::from_secs(1), &["a", "b"])
        .unwrap();
    let e = c
        .delete_topics(&ctx, Duration::from_secs(1), &["a"])
        .unwrap_err();
    assert!(is_code(&e, Code::UNKNOWN_TOPIC_OR_PARTITION), "{e}");
    let moved = Arc::new(AtomicBool::new(false));
    let (m2, fc2) = (Arc::clone(&moved), fc.clone());
    fc.set_hook(hook(move |_, api, _, _| {
        if api == API_CREATE_TOPICS && !m2.swap(true, Ordering::SeqCst) {
            fc2.st.lock().unwrap().controller = 1;
        }
        (Action::Normal, Vec::new())
    }));
    c.create_topics(&ctx, Duration::from_secs(1), &[spec("c", 0)])
        .unwrap();
    fc.set_hook(hook(|_, api, _, _| {
        if api == API_DELETE_TOPICS {
            (Action::Reply, vec![0, 0, 0, 0, 0, 0, 0, 5])
        } else {
            (Action::Normal, Vec::new())
        }
    }));
    let short = client(&fc, |c| c.retry_for = Duration::from_millis(1));
    assert!(matches!(
        short.delete_topics(&ctx, Duration::from_secs(1), &["c"]),
        Err(Error::Conn { .. })
    ));
    fc.set_hook(None);
    fc.st.lock().unwrap().controller = 9;
    short
        .delete_topics(&ctx, Duration::from_secs(1), &["c"])
        .unwrap();
}

/// What a call refuses before it sends anything (fit's `TestArguments`).
#[test]
fn arguments() {
    assert!(Client::new(Config::default(), Net::own().unwrap()).is_err());
    let cfg = Config {
        brokers: vec!["nohost".into()],
        ..Config::default()
    };
    assert!(Client::new(cfg, Net::own().unwrap()).is_err());
    let fc = Cluster::new(1);
    fc.add_topic("t", 1);
    let c = client(&fc, |_| {});
    let ctx = Ctx::new();
    let b = || ProduceBatch {
        topic: "t".into(),
        partition: 0,
        records: records(1),
    };
    assert!(
        c.produce(&ctx, ProduceOptions::default(), &[b(), b()])
            .is_err()
    );
    let empty = ProduceBatch {
        topic: "t".into(),
        ..ProduceBatch::default()
    };
    assert!(
        c.produce(&ctx, ProduceOptions::default(), &[empty])
            .is_err()
    );
    let fp = || FetchPartition {
        topic: "t".into(),
        partition: 0,
        offset: 0,
    };
    assert!(
        c.fetch(&ctx, FetchOptions::default(), &[fp(), fp()])
            .is_err()
    );
    assert!(
        c.list_offsets(&ctx, false, &[("t".into(), 0, 0), ("t".into(), 0, 0)])
            .is_err()
    );
    let broker = Broker {
        node_id: 1,
        host: "::1".into(),
        port: 9,
        rack: String::new(),
    };
    assert_eq!(broker.addr(), "[::1]:9");
}

/// Metadata older than its age is read again, every topic asked about kept (fit's
/// `TestMetadataAge`).
#[test]
fn metadata_age() {
    let fc = Cluster::new(1);
    fc.add_topic("t", 1);
    fc.add_topic("u", 1);
    let c = client(&fc, |c| c.metadata_max_age = Duration::from_millis(30));
    let ctx = Ctx::new();
    for topic in ["t", "u", "t"] {
        c.offset(&ctx, topic, 0, OFFSET_LATEST).unwrap();
    }
    let n = fc.count(API_METADATA);
    std::thread::sleep(Duration::from_millis(40));
    c.offset(&ctx, "t", 0, OFFSET_LATEST).unwrap();
    assert_eq!(fc.count(API_METADATA), n + 1);
    // Both topics are asked about again, and kept: "u" needs no new request.
    c.offset(&ctx, "u", 0, OFFSET_LATEST).unwrap();
    assert_eq!(fc.count(API_METADATA), n + 1);
}
