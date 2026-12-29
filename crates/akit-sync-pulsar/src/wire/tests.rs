//! fit's `sync/pulsar/wire` tests (`client_test.go`), ported, against the fake broker over
//! loopback TCP and TLS.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::type_complexity
)]

use std::cmp::Ordering as Cmp;
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use akio::tls::{ClientConfig, RootCerts};
use akit_sync::Ctx;
use akit_sync_net::Net;

use super::commands::*;
use super::conn::Conn;
use super::fake::{FAKE_LEDGER, FConn, FakeBroker, Fields, eventually, test_cert};
use super::frame::{
    DEFAULT_MAX_MESSAGE, Metadata, build_batch, compress, decompress, frame, payload_frame,
};
use super::proto::{Pb, PbReader, WIRE_32, WIRE_64};
use super::*;

fn client(cfg: Config) -> Client {
    Client::new(cfg, Net::own().unwrap()).unwrap()
}

fn url(b: &FakeBroker) -> Config {
    Config {
        url: b.url(),
        ..Config::default()
    }
}

fn send(p: &mut Producer, payloads: &[&str]) -> MessageId {
    let msgs: Vec<ProducerMessage> = payloads
        .iter()
        .map(|s| ProducerMessage {
            payload: s.as_bytes().to_vec(),
            ..ProducerMessage::default()
        })
        .collect();
    let seq = p.send(&msgs).unwrap();
    p.receipt(&Ctx::new(), seq).unwrap()
}

/// A context cancelled after `d`.
fn ctx_after(d: Duration) -> Ctx {
    let ctx = Ctx::new();
    let c = ctx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(d);
        c.cancel();
    });
    ctx
}

fn soon() -> Option<Instant> {
    Some(Instant::now() + Duration::from_secs(5))
}

#[test]
fn round_trip() {
    for comp in [
        Compression::None,
        Compression::Lz4,
        Compression::Zlib,
        Compression::Zstd,
        Compression::Snappy,
    ] {
        let b = FakeBroker::new();
        let cl = client(url(&b));
        let ctx = Ctx::new();
        let topic = "persistent://public/default/t";
        let mut p = cl.create_producer(&ctx, topic, "", comp).unwrap();
        assert_eq!(
            (p.name(), p.last_sequence_id(), p.max_message_size()),
            ("fake-producer", -1, DEFAULT_MAX_MESSAGE),
            "{comp}"
        );
        let body = b"abc".repeat(1000);
        let at = 1_700_000_000_000u64;
        let msgs = vec![
            ProducerMessage {
                key: Some(b"k1".to_vec()),
                payload: body.clone(),
                properties: vec![KeyValue::new("a", "1"), KeyValue::new("b", "2")],
                event_time: at,
                ..ProducerMessage::default()
            },
            ProducerMessage {
                key: Some(vec![0xff, 0x00]),
                payload: b"bin".to_vec(),
                ..ProducerMessage::default()
            },
            ProducerMessage {
                key: Some(b"gone".to_vec()),
                null: true,
                ..ProducerMessage::default()
            },
            ProducerMessage::default(),
        ];
        let seq = p.send(&msgs).unwrap();
        let r = p.receipt(&ctx, seq).unwrap();
        assert_eq!((r.entry, r.ledger), (0, FAKE_LEDGER), "{comp}");
        let cs = cl
            .subscribe(
                &ctx,
                topic,
                &SubscribeOptions {
                    subscription: "r".into(),
                    start: Some(EARLIEST_ID),
                    ..SubscribeOptions::default()
                },
            )
            .unwrap();
        assert_eq!(cs.topic(), topic);
        let got: Vec<Message> = (0..4).map(|_| cs.receive(&ctx, soon()).unwrap()).collect();
        let g = &got[0];
        assert_eq!(g.key.as_deref(), Some(&b"k1"[..]), "{comp}");
        assert_eq!(g.payload.as_deref(), Some(&body[..]));
        assert_eq!(g.properties.len(), 2);
        assert_eq!(g.properties[1], KeyValue::new("b", "2"));
        assert_eq!(g.event_time, at);
        assert_eq!(g.producer_name, "fake-producer");
        assert!(g.publish_time > 0 && g.sequence_id == 0);
        assert_eq!(got[1].key.as_deref(), Some(&[0xff, 0][..]));
        assert_eq!(got[1].payload.as_deref(), Some(&b"bin"[..]));
        assert_eq!(got[1].sequence_id, 1);
        assert!(got[2].payload.is_none() && got[2].key.as_deref() == Some(&b"gone"[..]));
        assert!(got[3].payload.is_some() && got[3].key.is_none() && got[3].event_time == 0);
        for (i, m) in got.iter().enumerate() {
            assert_eq!(
                (m.id.batch_index, m.id.batch_size, m.id.entry),
                (i as i32, 4, 0),
                "{comp} {i}"
            );
        }
        cs.close(&ctx).unwrap();
        assert_eq!(cs.try_receive().unwrap_err().kind(), Kind::Closed);
        p.close(&ctx).unwrap();
        assert_eq!(p.send(&msgs).unwrap_err().kind(), Kind::Closed);
    }
}

#[test]
fn reader_starts() {
    let b = FakeBroker::new();
    let cl = client(url(&b));
    let ctx = Ctx::new();
    let mut p = cl
        .create_producer(&ctx, "t", "me", Compression::None)
        .unwrap();
    send(&mut p, &["a", "b"]);
    send(&mut p, &["c"]);
    assert!(p.send(&[]).is_err(), "an empty send");
    let read = |start: MessageId, n: usize| -> String {
        let cs = cl
            .subscribe(
                &ctx,
                "t",
                &SubscribeOptions {
                    subscription: "r".into(),
                    start: Some(start),
                    receiver_queue: 1,
                    ..SubscribeOptions::default()
                },
            )
            .unwrap();
        let mut out = String::new();
        for _ in 0..n {
            let m = cs.receive(&ctx, soon()).unwrap();
            out.push_str(std::str::from_utf8(m.payload.as_deref().unwrap()).unwrap());
        }
        assert!(cs.try_receive().unwrap().is_none(), "more");
        assert_eq!(cs.last_message_id(&ctx).unwrap().entry, 1);
        cs.close(&ctx).unwrap();
        out
    };
    let mid = MessageId {
        ledger: FAKE_LEDGER,
        entry: 0,
        batch_index: 0,
        ..MessageId::default()
    };
    assert_eq!(read(mid, 3), "abc");
    assert_eq!(read(MessageId::entry(FAKE_LEDGER, 0), 1), "c");
    assert_eq!(read(LATEST_ID, 0), "");
    // A durable subscription resumes after what it acknowledged.
    let cs = cl
        .subscribe(
            &ctx,
            "t",
            &SubscribeOptions {
                subscription: "d".into(),
                durable: true,
                sub_type: SubType::Failover,
                initial: InitialPosition::Earliest,
                consumer_name: "c1".into(),
                ..SubscribeOptions::default()
            },
        )
        .unwrap();
    let m = cs.receive(&ctx, soon()).unwrap();
    cs.ack_cumulative(&MessageId::entry(FAKE_LEDGER, m.id.entry))
        .unwrap();
    eventually("the ack", || b.count(T_ACK) == 1);
    cs.close(&ctx).unwrap();
    let cs = cl
        .subscribe(
            &ctx,
            "t",
            &SubscribeOptions {
                subscription: "d".into(),
                durable: true,
                ..SubscribeOptions::default()
            },
        )
        .unwrap();
    assert_eq!(
        cs.receive(&ctx, soon()).unwrap().payload.as_deref(),
        Some(&b"c"[..])
    );
    let cs2 = cl
        .subscribe(
            &ctx,
            "t",
            &SubscribeOptions {
                subscription: "new".into(),
                durable: true,
                initial: InitialPosition::Latest,
                ..SubscribeOptions::default()
            },
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(20));
    assert!(
        cs2.try_receive().unwrap().is_none(),
        "latest read something"
    );
    // The subscription's backlog: what it has not read of the topic.
    assert_eq!(cs2.backlog(&ctx).unwrap(), 0);
}

#[test]
fn partitions_and_lookups() {
    let b = FakeBroker::new();
    let other = FakeBroker::new();
    b.state().partitions.insert("p".into(), 3);
    let cl = client(Config {
        url: format!("pulsar://127.0.0.1:1,{}", b.addr),
        dial_timeout: Duration::from_secs(1),
        ..Config::default()
    });
    let ctx = Ctx::new();
    assert_eq!(cl.partitioned_metadata(&ctx, "p").unwrap(), 3);
    // A redirect to the other broker, which answers with a connect.
    let other_url = other.url();
    let self_url = b.url();
    b.set_lookup(move |c: &Arc<FConn>, topic: &str, req: u64, _fs: &Fields| {
        match topic {
            "redirect" => c.cmd(
                T_LOOKUP_RESPONSE,
                &Pb::new()
                    .str(1, &other_url)
                    .uint(3, LOOKUP_REDIRECT)
                    .uint(4, req)
                    .bool(5, true),
            ),
            "proxy" => c.cmd(
                T_LOOKUP_RESPONSE,
                &Pb::new()
                    .str(1, "pulsar://broker-7:6650")
                    .uint(3, LOOKUP_CONNECT)
                    .uint(4, req)
                    .bool(8, true),
            ),
            "fail" => c.cmd(
                T_LOOKUP_RESPONSE,
                &Pb::new()
                    .uint(3, LOOKUP_FAILED)
                    .uint(4, req)
                    .int(6, 11)
                    .str(7, "no such topic"),
            ),
            "bad" => c.cmd(
                T_LOOKUP_RESPONSE,
                &Pb::new()
                    .str(1, "http://x")
                    .uint(3, LOOKUP_CONNECT)
                    .uint(4, req),
            ),
            "loop" => c.cmd(
                T_LOOKUP_RESPONSE,
                &Pb::new()
                    .str(1, &self_url)
                    .uint(3, LOOKUP_REDIRECT)
                    .uint(4, req),
            ),
            _ => return false,
        }
        true
    });
    let not_authoritative = Arc::new(AtomicBool::new(false));
    let na = Arc::clone(&not_authoritative);
    other.set_lookup(
        move |_c: &Arc<FConn>, _topic: &str, _req: u64, fs: &Fields| {
            if fs.u(3) != 1 {
                na.store(true, Ordering::Release);
            }
            false
        },
    );
    let mut p = cl
        .create_producer(&ctx, "redirect", "", Compression::None)
        .unwrap();
    send(&mut p, &["x"]);
    assert_eq!(other.entries("redirect"), 1, "not on the other broker");
    assert!(
        !not_authoritative.load(Ordering::Acquire),
        "not authoritative"
    );
    let mut p = cl
        .create_producer(&ctx, "proxy", "", Compression::None)
        .unwrap();
    send(&mut p, &["y"]);
    assert!(
        b.conns()
            .iter()
            .any(|c| *c.proxy_to.lock().unwrap() == "broker-7:6650"),
        "no CONNECT to the proxy with the broker"
    );
    let e = cl
        .create_producer(&ctx, "fail", "", Compression::None)
        .unwrap_err();
    assert_eq!(e.code(), Some(code::TOPIC_NOT_FOUND), "{e}");
    assert!(
        e.to_string().contains("TopicNotFound: no such topic"),
        "{e}"
    );
    assert!(
        cl.subscribe(&ctx, "bad", &SubscribeOptions::default())
            .is_err(),
        "a bad broker URL"
    );
    let e = cl
        .create_producer(&ctx, "loop", "", Compression::None)
        .unwrap_err();
    assert!(e.to_string().contains("redirects"), "{e}");
    b.state().partitions.insert("x".into(), 0);
    b.set_hook(|c: &Arc<FConn>, typ: u32, fs: &Fields, _: &[u8]| {
        if typ == T_PARTITIONED_METADATA {
            c.cmd(
                T_PARTITIONED_METADATA_RESPONSE,
                &Pb::new()
                    .uint(2, fs.u(2))
                    .uint(3, 1)
                    .int(4, 4)
                    .str(5, "denied"),
            );
            return true;
        }
        false
    });
    assert_eq!(
        cl.partitioned_metadata(&ctx, "x").unwrap_err().code(),
        Some(code::AUTHORIZATION)
    );
    cl.close();
    assert_eq!(
        cl.partitioned_metadata(&ctx, "x").unwrap_err().kind(),
        Kind::Closed
    );
    let dead = client(Config {
        url: "pulsar://127.0.0.1:1".into(),
        dial_timeout: Duration::from_secs(1),
        ..Config::default()
    });
    assert!(
        dead.create_producer(&ctx, "t", "", Compression::None)
            .is_err()
    );
    assert!(
        dead.subscribe(&ctx, "t", &SubscribeOptions::default())
            .is_err()
    );
}

fn roots(pem: &str) -> ClientConfig {
    let mut r = RootCerts::empty();
    r.add_pem(pem.as_bytes()).unwrap();
    ClientConfig::builder().roots(r).build().unwrap()
}

#[test]
fn auth_and_tls() {
    let (pem, scfg) = test_cert();
    let b = FakeBroker::tls(scfg);
    b.state().token = "secret".into();
    // The broker challenges once in the handshake, and again later.
    let challenges = Arc::new(AtomicUsize::new(0));
    let bad_version = Arc::new(AtomicBool::new(false));
    let (ch, bv) = (Arc::clone(&challenges), Arc::clone(&bad_version));
    b.set_hook(
        move |c: &Arc<FConn>, typ: u32, fs: &Fields, _: &[u8]| match typ {
            T_CONNECT if ch.load(Ordering::Acquire) == 0 => {
                ch.store(1, Ordering::Release);
                c.cmd(
                    T_AUTH_CHALLENGE,
                    &Pb::new()
                        .str(1, "fake")
                        .msg(2, &Pb::new().str(1, "token").bytes(2, b"x"))
                        .int(3, 19),
                );
                true
            }
            T_AUTH_RESPONSE => {
                if fs.s(1) != CLIENT_VERSION {
                    bv.store(true, Ordering::Release);
                }
                if ch.load(Ordering::Acquire) == 1 {
                    ch.store(2, Ordering::Release);
                    let mut f = Fields::default();
                    f.0.insert(3, vec![(0, b"secret".to_vec())]);
                    f.0.insert(5, vec![(0, b"token".to_vec())]);
                    c.handle(T_CONNECT, &f, &[]);
                }
                true
            }
            _ => false,
        },
    );
    let cl = client(Config {
        url: format!("pulsar+ssl://{}", b.addr),
        tls: Some(roots(&pem)),
        token: "secret".into(),
        ..Config::default()
    });
    let ctx = Ctx::new();
    cl.partitioned_metadata(&ctx, "t").unwrap();
    let c = b.conns()[0].clone();
    c.cmd(
        T_AUTH_CHALLENGE,
        &Pb::new().msg(2, &Pb::new().str(1, "token")),
    );
    eventually("the second answer", || b.count(T_AUTH_RESPONSE) == 2);
    assert!(!bad_version.load(Ordering::Acquire));
    let bad = client(Config {
        url: format!("pulsar+ssl://{}", b.addr),
        tls: Some(roots(&pem)),
        token: "wrong".into(),
        ..Config::default()
    });
    assert_eq!(
        bad.partitioned_metadata(&ctx, "t").unwrap_err().code(),
        Some(code::AUTHENTICATION)
    );
    let untrusted = client(Config {
        url: format!("pulsar+ssl://{}", b.addr),
        ..Config::default()
    });
    let e = untrusted.partitioned_metadata(&ctx, "t").unwrap_err();
    assert!(e.to_string().contains("TLS"), "{e}");
}

#[test]
fn handshake_failures() {
    let ctx = Ctx::new();
    let answers: Vec<(&str, fn(&Arc<FConn>))> = vec![
        ("close", |c| c.close()),
        ("junk", |c| c.send(&frame(&[0xff]))),
        ("other", |c| c.cmd(T_PONG, &Pb::new())),
        ("big", |c| c.send(&[0x7f, 0, 0, 0])),
        ("bad auth", |c| {
            c.cmd(T_AUTH_CHALLENGE, &Pb::new().bytes(2, &[0xff]));
        }),
    ];
    for (name, answer) in answers {
        let b = FakeBroker::new();
        b.set_hook(move |c: &Arc<FConn>, typ: u32, _: &Fields, _: &[u8]| {
            if typ == T_CONNECT {
                answer(c);
                return true;
            }
            false
        });
        let cl = client(url(&b));
        assert!(
            cl.partitioned_metadata(&ctx, "t").is_err(),
            "{name}: connected"
        );
    }
    // A challenge whose answer cannot be written.
    let b = FakeBroker::new();
    b.set_hook(|c: &Arc<FConn>, typ: u32, _: &Fields, _: &[u8]| {
        if typ == T_CONNECT {
            c.cmd(
                T_AUTH_CHALLENGE,
                &Pb::new().msg(2, &Pb::new().str(1, "token")),
            );
            std::thread::sleep(Duration::from_millis(10));
            c.close();
            return true;
        }
        false
    });
    let cl = client(url(&b));
    assert!(cl.partitioned_metadata(&ctx, "t").is_err(), "connected");
    // A listener that never answers CONNECT: the dial timeout.
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let cl = client(Config {
        url: format!("pulsar://{}", ln.local_addr().unwrap()),
        dial_timeout: Duration::from_millis(100),
        ..Config::default()
    });
    assert!(cl.partitioned_metadata(&ctx, "t").is_err(), "connected");
}

#[test]
fn producer_failures() {
    let b = FakeBroker::new();
    b.state().max_message = 2000;
    let cl = client(Config {
        url: b.url(),
        request_timeout: Duration::from_millis(300),
        ..Config::default()
    });
    let ctx = Ctx::new();
    let mut p = cl
        .create_producer(&ctx, "t", "me", Compression::None)
        .unwrap();
    let big = ProducerMessage {
        payload: vec![0; 3000],
        ..ProducerMessage::default()
    };
    assert_eq!(p.send(&[big]).unwrap_err().kind(), Kind::TooLarge);
    // Deduplication: a second producer of the name carries on.
    send(&mut p, &["a", "b"]);
    let p2 = cl
        .create_producer(&ctx, "t", "me", Compression::None)
        .unwrap();
    assert_eq!(p2.last_sequence_id(), 1);
    // A producer the broker says is busy, one that waits, one that is never answered.
    b.set_hook(|c: &Arc<FConn>, typ: u32, fs: &Fields, _: &[u8]| {
        match typ {
            T_PRODUCER => match fs.s(4).as_str() {
                "busy" => {
                    c.fail(fs.u(3), 16, "");
                    true
                }
                "wait" => {
                    // Not ready, then ready.
                    c.cmd(
                        T_PRODUCER_SUCCESS,
                        &Pb::new().uint(1, fs.u(3)).str(2, "wait").bool(6, false),
                    );
                    c.cmd(
                        T_PRODUCER_SUCCESS,
                        &Pb::new().uint(1, fs.u(3)).str(2, "wait").int(3, -1),
                    );
                    true
                }
                "slow" => true,
                _ => false,
            },
            T_SEND => match c.producer_topic(fs.u(1)).as_str() {
                "err" => {
                    c.cmd(
                        T_SEND_ERROR,
                        &Pb::new()
                            .uint(1, fs.u(1))
                            .uint(2, fs.u(2))
                            .int(3, 2)
                            .str(4, "disk"),
                    );
                    true
                }
                "closed" => {
                    c.cmd(T_CLOSE_PRODUCER, &Pb::new().uint(1, fs.u(1)).uint(2, 1));
                    true
                }
                _ => false,
            },
            _ => false,
        }
    });
    let e = cl
        .create_producer(&ctx, "t", "busy", Compression::None)
        .unwrap_err();
    assert_eq!(e.code(), Some(code::PRODUCER_BUSY));
    assert!(!e.to_string().is_empty());
    let w = cl
        .create_producer(&ctx, "t", "wait", Compression::None)
        .unwrap();
    assert_eq!(w.name(), "wait");
    let e = cl
        .create_producer(&ctx, "t", "slow", Compression::None)
        .unwrap_err();
    assert!(e.to_string().contains("no answer"), "{e}");
    let short = ctx_after(Duration::from_millis(50));
    let e = cl
        .create_producer(&short, "t", "slow", Compression::None)
        .unwrap_err();
    assert_eq!(e.kind(), Kind::Stopped, "{e}");
    let x = ProducerMessage {
        payload: b"x".to_vec(),
        ..ProducerMessage::default()
    };
    for topic in ["err", "closed"] {
        let mut p = cl
            .create_producer(&ctx, topic, "", Compression::None)
            .unwrap();
        let seq = p.send(std::slice::from_ref(&x)).unwrap();
        assert!(p.receipt(&ctx, seq).is_err(), "{topic}: no error");
        assert!(
            p.send(std::slice::from_ref(&x)).is_err(),
            "{topic}: sent after"
        );
    }
    // The connection lost: a send in flight fails, and so does closing.
    let mut p3 = cl
        .create_producer(&ctx, "lost", "", Compression::None)
        .unwrap();
    b.set_hook(|_: &Arc<FConn>, typ: u32, _: &Fields, _: &[u8]| typ == T_SEND);
    let seq = p3.send(std::slice::from_ref(&x)).unwrap();
    b.close_conns();
    assert!(p3.receipt(&ctx, seq).is_err(), "no error");
    p3.close(&ctx).unwrap();
    assert!(p3.send(std::slice::from_ref(&x)).is_err(), "sent");
    // A receipt that never comes: the request timeout.
    b.clear_hook();
    let mut p4 = cl
        .create_producer(&ctx, "quiet", "", Compression::None)
        .unwrap();
    b.set_hook(|_: &Arc<FConn>, typ: u32, _: &Fields, _: &[u8]| typ == T_SEND);
    let seq = p4.send(std::slice::from_ref(&x)).unwrap();
    let e = p4.receipt(&ctx, seq).unwrap_err();
    assert_eq!(e.kind(), Kind::Timeout, "{e}");
    assert!(p4.send(std::slice::from_ref(&x)).is_err());
}

fn msg_cmd(id: u64, entry: i64) -> Vec<u8> {
    let mid = MessageId {
        ledger: 1,
        entry,
        ..MessageId::default()
    };
    base(
        T_MESSAGE,
        &Pb::new().uint(1, id).msg(2, &mid.pb()).uint(3, 2),
    )
}

fn be32(b: &[u8]) -> usize {
    u32::from_be_bytes(b[..4].try_into().unwrap()) as usize
}

fn set_size(f: &mut [u8]) {
    let n = (f.len() - 4) as u32;
    f[..4].copy_from_slice(&n.to_be_bytes());
}

#[test]
fn consumer_failures() {
    let b = FakeBroker::new();
    let cl = client(Config {
        url: b.url(),
        request_timeout: Duration::from_secs(1),
        ..Config::default()
    });
    let ctx = Ctx::new();
    let sub = |topic: &str| {
        cl.subscribe(
            &ctx,
            topic,
            &SubscribeOptions {
                subscription: "s".into(),
                start: Some(EARLIEST_ID),
                ..SubscribeOptions::default()
            },
        )
        .unwrap()
    };
    let cs = sub("t");
    let m = Metadata {
        producer_name: "p".into(),
        num_messages: 1,
        ..Metadata::default()
    };
    // A marker: nothing received, its permit given back.
    let mut marker = m.encode();
    marker.extend(Pb::new().uint(20, 1).0);
    b.last_conn()
        .send(&payload_frame(&msg_cmd(cs.id(), 2), &marker, &[]));
    // A message that is not a batch.
    let plain = Pb::new()
        .str(1, "p")
        .uint(2, 5)
        .uint(3, 1000)
        .str(6, "key")
        .0;
    b.last_conn()
        .send(&payload_frame(&msg_cmd(cs.id(), 3), &plain, b"single"));
    let got = cs.receive(&ctx, soon()).unwrap();
    assert_eq!(got.payload.as_deref(), Some(&b"single"[..]));
    assert_eq!(got.key.as_deref(), Some(&b"key"[..]));
    assert_eq!(
        (got.id.batch_index, got.redelivery, got.sequence_id),
        (-1, 2, 5)
    );
    // A batch with its first message compacted out, and the broker's entry metadata in front.
    let x = |p: &[u8]| ProducerMessage {
        payload: p.to_vec(),
        ..ProducerMessage::default()
    };
    let payload = build_batch(&[x(b"x"), x(b"y")], 0);
    let first = be32(&payload);
    let mut sm = payload[4..4 + first].to_vec();
    sm.extend(Pb::new().bool(4, true).0);
    let mut np = (sm.len() as u32).to_be_bytes().to_vec();
    np.extend(&sm);
    np.extend(&payload[4 + first..]);
    let meta2 = Metadata {
        producer_name: "p".into(),
        num_messages: 2,
        ..Metadata::default()
    }
    .encode();
    let fr = payload_frame(&msg_cmd(cs.id(), 4), &meta2, &np);
    let at = 8 + be32(&fr[4..]);
    let mut f2 = fr[..at].to_vec();
    f2.extend([0x0e, 0x02, 0, 0, 0, 2, 0x08, 0x01]);
    f2.extend(&fr[at..]);
    set_size(&mut f2);
    b.last_conn().send(&f2);
    let got = cs.receive(&ctx, soon()).unwrap();
    assert_eq!(got.payload.as_deref(), Some(&b"y"[..]));
    assert_eq!((got.id.batch_index, got.id.batch_size), (1, 2));
    // What the client cannot read fails the consumer; a frame that breaks the protocol, the
    // connection and every consumer on it.
    let tail = |id: u64, rest: &[u8]| {
        let mut f = frame(&msg_cmd(id, 9));
        f.extend(rest);
        set_size(&mut f);
        f
    };
    let with = |extra: Pb| {
        let mut v = m.encode();
        v.extend(extra.0);
        v
    };
    let cases: Vec<(&str, Box<dyn Fn(u64) -> Vec<u8>>)> = vec![
        (
            "encrypted",
            Box::new(|id| payload_frame(&msg_cmd(id, 9), &with(Pb::new().bytes(13, &[])), &[])),
        ),
        (
            "chunked",
            Box::new(|id| payload_frame(&msg_cmd(id, 9), &with(Pb::new().uint(27, 3)), &[])),
        ),
        (
            "zlib",
            Box::new(|id| {
                let meta = Metadata {
                    compression: Compression::Zlib,
                    uncompressed_size: 5,
                    ..Metadata::default()
                };
                payload_frame(&msg_cmd(id, 9), &meta.encode(), b"junk")
            }),
        ),
        (
            "cmd size",
            Box::new(|_| vec![0, 0, 0, 8, 0, 0, 0, 9, 0, 0, 0, 0]),
        ),
        (
            "checksum",
            Box::new(|id| tail(id, &[0x0e, 0x01, 0, 0, 0, 0, 0, 0, 0, 0])),
        ),
        ("cut crc", Box::new(|id| tail(id, &[0x0e, 0x01, 0]))),
        ("no meta", Box::new(|id| tail(id, &[0]))),
        ("meta size", Box::new(|id| tail(id, &[0, 0, 0, 9]))),
        ("entry", Box::new(|id| tail(id, &[0x0e, 0x02, 0, 0, 0, 9]))),
        ("bad meta", Box::new(|id| tail(id, &[0, 0, 0, 1, 0xff]))),
        (
            "batch",
            Box::new(|id| {
                let meta = Metadata {
                    num_messages: 5,
                    ..Metadata::default()
                };
                payload_frame(&msg_cmd(id, 9), &meta.encode(), b"ab")
            }),
        ),
        ("command", Box::new(|_| frame(&[0x08]))),
    ];
    for (name, mk) in cases {
        let cs = sub("t");
        b.last_conn().send(&mk(cs.id()));
        assert!(cs.receive(&ctx, soon()).is_err(), "{name}: received");
    }
    // The broker closes a consumer; a topic ends.
    let cs = sub("t");
    b.last_conn()
        .cmd(T_CLOSE_CONSUMER, &Pb::new().uint(1, cs.id()).uint(2, 0));
    assert_eq!(cs.receive(&ctx, soon()).unwrap_err().kind(), Kind::Closed);
    let cs = sub("t");
    b.last_conn()
        .cmd(T_REACHED_END_OF_TOPIC, &Pb::new().uint(1, cs.id()));
    assert_eq!(
        cs.receive(&ctx, soon()).unwrap_err().kind(),
        Kind::EndOfTopic
    );
    let cs = sub("t");
    let short = ctx_after(Duration::from_millis(20));
    assert_eq!(
        cs.receive(&short, soon()).unwrap_err().kind(),
        Kind::Stopped
    );
    // A subscription refused.
    b.set_hook(|c: &Arc<FConn>, typ: u32, fs: &Fields, _: &[u8]| {
        if typ == T_SUBSCRIBE {
            c.fail(fs.u(5), 5, "busy");
            return true;
        }
        false
    });
    assert!(
        cl.subscribe(&ctx, "t", &SubscribeOptions::default())
            .is_err(),
        "subscribed"
    );
}

#[test]
fn over_permits() {
    let b = FakeBroker::new();
    let cl = client(url(&b));
    let ctx = Ctx::new();
    let cs = cl
        .subscribe(
            &ctx,
            "t",
            &SubscribeOptions {
                subscription: "s".into(),
                receiver_queue: 1,
                ..SubscribeOptions::default()
            },
        )
        .unwrap();
    let c = b.conns()[0].clone();
    let meta = Metadata {
        producer_name: "p".into(),
        ..Metadata::default()
    }
    .encode();
    let f = payload_frame(&base(T_MESSAGE, &Pb::new().uint(1, cs.id())), &meta, b"x");
    for _ in 0..10_010 {
        c.send(&f);
    }
    eventually("the consumer fails", || cs.err().is_some());
}

#[test]
fn keep_alive() {
    let b = FakeBroker::new();
    let cl = client(Config {
        url: b.url(),
        keep_alive: Duration::from_millis(100),
        ..Config::default()
    });
    let ctx = Ctx::new();
    cl.partitioned_metadata(&ctx, "t").unwrap();
    eventually("a ping", || b.count(T_PING) > 0);
    b.conns()[0].send(&frame(&ping_cmd()));
    eventually("a pong", || b.count(T_PONG) > 0);
    // The broker goes quiet: the connection is closed, and a request on it fails.
    b.set_hook(|_: &Arc<FConn>, _: u32, _: &Fields, _: &[u8]| true);
    let cn: Arc<Conn> = cl.conns_for_test().pop().unwrap();
    eventually("the connection closed", || cn.failure().is_some());
    assert!(
        cn.request(&ctx, 99, "x", |_| ping_cmd()).is_err(),
        "a request on a closed connection"
    );
    assert!(cn.write(frame(&ping_cmd())).is_err(), "a write");
    assert!(cn.add(|_| {}).is_err(), "added");
    assert!(cn.queue(frame(&ping_cmd())).is_err(), "queued");
    // A new connection is dialled for the next request.
    b.clear_hook();
    cl.partitioned_metadata(&ctx, "t").unwrap();
}

#[test]
fn request_while_closing() {
    let b = FakeBroker::new();
    let cl = client(url(&b));
    let ctx = Ctx::new();
    b.set_hook(|c: &Arc<FConn>, typ: u32, _: &Fields, _: &[u8]| {
        if typ == T_PARTITIONED_METADATA {
            c.close();
            return true;
        }
        false
    });
    assert!(cl.partitioned_metadata(&ctx, "t").is_err(), "answered");
    // A consumer and a producer on a connection that closes.
    b.clear_hook();
    let cs = cl
        .subscribe(
            &ctx,
            "t",
            &SubscribeOptions {
                subscription: "s".into(),
                ..SubscribeOptions::default()
            },
        )
        .unwrap();
    b.close_conns();
    assert!(cs.receive(&ctx, soon()).is_err(), "received");
    cs.close(&ctx).unwrap();
    assert!(
        cs.ack_cumulative(&MessageId::default()).is_err(),
        "acknowledged"
    );
    assert!(cs.last_message_id(&ctx).is_err(), "asked");
    assert!(cs.backlog(&ctx).is_err(), "asked");
}

#[test]
fn proto() {
    // Skipping fields of every wire type, and failing on bad ones.
    let mut b = Pb::new().uint(1, 5).tag(2, WIRE_64);
    b.0.extend([0; 8]);
    let mut b = b.tag(3, WIRE_32);
    b.0.extend([0; 4]);
    let b = b.str(4, "x");
    let mut r = PbReader::new(&b.0);
    let mut n = 0;
    while r.field().is_some() {
        r.skip();
        n += 1;
    }
    assert_eq!(n, 4);
    assert!(r.check().is_ok());
    let mut cut32 = Pb::new().tag(1, WIRE_32).0;
    cut32.push(1);
    for bad in [
        vec![0x80],       // a cut tag
        vec![0x00],       // field 0
        vec![0x09, 1, 2], // a cut fixed64
        vec![0x0b],       // wire type 3
        vec![0x12, 5, 1], // a cut string
        vec![0x08, 0x80], // a cut varint
        vec![0x0a, 0x01], // bytes read as a varint below
        cut32,            // a cut fixed32
    ] {
        let mut r = PbReader::new(&bad);
        while r.field().is_some() {
            r.skip();
        }
        let mut r2 = PbReader::new(&bad);
        if r2.field().is_some() {
            r2.uint();
        }
        let mut r3 = PbReader::new(&bad);
        if r3.field().is_some() {
            r3.bytes();
        }
        assert!(
            r.check().is_err() || r2.check().is_err() || r3.check().is_err(),
            "{bad:x?} parsed"
        );
    }
    // An overlong varint.
    assert!(proto::uvarint(&[0xff; 10]).is_none());
    assert_eq!(proto::uvarint(&[0xff, 0x01]), Some((255, 2)));
    assert!(Command::decode(&[]).is_err(), "an empty command");
    assert!(
        Command::decode(&base(T_SEND_RECEIPT, &Pb::new().bytes(3, &[0xff]))).is_err(),
        "a bad message ID"
    );
    Command::decode(&base(
        T_AUTH_CHALLENGE,
        &Pb::new().msg(2, &Pb::new().bytes(5, &[])),
    ))
    .unwrap();
    Command::decode(&Pb::new().uint(1, u64::from(T_PING)).uint(99, 1).0).unwrap();
    assert!(Metadata::decode(&Pb::new().bytes(4, &[0xff]).0, false).is_err());
    let kv = KeyValue::decode(&Pb::new().str(1, "k").uint(3, 1).0).unwrap();
    assert_eq!(kv.key, "k");
    let m = MessageId::decode(&Pb::new().uint(1, 1).uint(9, 1).0).unwrap();
    assert_eq!(m.ledger, 1);
    // A negative int32, as protobuf writes it, read back.
    let m = MessageId::decode(&MessageId::entry(-1, -1).pb().0).unwrap();
    assert_eq!(m, MessageId::entry(-1, -1));
    // Errors and names.
    assert_eq!(Error::server(99, "").to_string(), "pulsar: error 99");
    assert_eq!(Error::server(11, "").to_string(), "pulsar: TopicNotFound");
    assert_eq!(Compression::Unknown(9).to_string(), "compression(9)");
    assert_eq!(Compression::Zstd.to_string(), "zstd");
    assert_eq!(Compression::parse(""), Ok(Compression::None));
    assert_eq!(Compression::parse("LZ4"), Ok(Compression::Lz4));
    assert!(Compression::parse("brotli").is_err());
    let a = MessageId {
        ledger: 1,
        entry: 2,
        partition: 0,
        batch_index: 3,
        batch_size: 0,
    };
    assert_eq!(a.to_string(), "1:2:0:3");
    let id = |l, e, b| MessageId {
        ledger: l,
        entry: e,
        partition: 0,
        batch_index: b,
        batch_size: 0,
    };
    for (x, y, want) in [
        (a, a, Cmp::Equal),
        (a, id(2, 0, 0), Cmp::Less),
        (id(2, 0, 0), a, Cmp::Greater),
        (a, id(1, 3, 0), Cmp::Less),
        (a, id(1, 2, -1), Cmp::Less),
        (id(1, 2, 4), a, Cmp::Greater),
    ] {
        assert_eq!(x.compare(&y), want, "{x} vs {y}");
    }
}

#[test]
fn compression() {
    let src = b"compress me ".repeat(500);
    for c in [
        Compression::None,
        Compression::Lz4,
        Compression::Zlib,
        Compression::Zstd,
        Compression::Snappy,
    ] {
        let z = compress(c, &src);
        assert_eq!(decompress(c, &z, src.len(), 1 << 20).unwrap(), src, "{c}");
        if c == Compression::None {
            continue;
        }
        assert!(z.len() < src.len() / 4, "{c}");
        assert!(
            decompress(c, &z, src.len() - 1, 1 << 20).is_err(),
            "{c}: a wrong size"
        );
        assert!(
            decompress(c, &z, src.len() + 1, 1 << 20).is_err(),
            "{c}: a wrong size"
        );
        assert_eq!(
            decompress(c, &z, src.len(), 10).unwrap_err().kind(),
            Kind::TooLarge,
            "{c}: past the bound"
        );
        assert!(decompress(c, b"junk", 4, 1 << 20).is_err(), "{c}: junk");
    }
    assert_eq!(
        decompress(Compression::Unknown(9), &src, 1, 10)
            .unwrap_err()
            .kind(),
        Kind::Unsupported
    );
}

#[test]
fn urls() {
    for (input, want) in [
        ("pulsar://a", "a:6650"),
        ("pulsar+ssl://a", "a:6651"),
        ("pulsar://a:1,b:2/", "a:1 b:2"),
        ("pulsar://[::1]:6650", "[::1]:6650"),
        ("pulsar+ssl://h.x:7,h.y", "h.x:7 h.y:6651"),
    ] {
        let (hosts, _) = parse_url(input).unwrap();
        assert_eq!(hosts.join(" "), want, "{input}");
    }
    for bad in ["http://a", "pulsar://", "pulsar://a/b", "pulsar://u@a"] {
        assert!(
            Client::new(
                Config {
                    url: bad.into(),
                    ..Config::default()
                },
                Net::own().unwrap()
            )
            .is_err(),
            "{bad} parsed"
        );
    }
    let (_, tls) = parse_url("pulsar+ssl://a").unwrap();
    assert!(tls);
    Client::new(
        Config {
            url: "pulsar+ssl://a".into(),
            ..Config::default()
        },
        Net::own().unwrap(),
    )
    .unwrap();
    // The key of bytes, as the Java client sends it.
    assert_eq!(key_string(b"k"), ("k".to_owned(), false));
    assert_eq!(key_string(&[0xff]), ("/w==".to_owned(), true));
}

/// An acknowledgement queued and the consumer closed at once: the broker has the
/// acknowledgement first, with no wait between them.
#[test]
fn ack_before_close() {
    let b = FakeBroker::new();
    let order = Arc::new(std::sync::Mutex::new(Vec::new()));
    let o = Arc::clone(&order);
    b.set_hook(move |_: &Arc<FConn>, typ: u32, _: &Fields, _: &[u8]| {
        if typ == T_ACK || typ == T_CLOSE_CONSUMER {
            o.lock().unwrap().push(typ);
        }
        false
    });
    let cl = client(url(&b));
    let ctx = Ctx::new();
    for _ in 0..20 {
        let cs = cl
            .subscribe(
                &ctx,
                "t",
                &SubscribeOptions {
                    subscription: "d".into(),
                    durable: true,
                    ..SubscribeOptions::default()
                },
            )
            .unwrap();
        cs.ack_cumulative(&MessageId::entry(FAKE_LEDGER, 0))
            .unwrap();
        cs.close(&ctx).unwrap();
    }
    let order = order.lock().unwrap();
    assert_eq!(order.len(), 40);
    for pair in order.chunks(2) {
        assert_eq!(pair, [T_ACK, T_CLOSE_CONSUMER], "{order:?}");
    }
}
