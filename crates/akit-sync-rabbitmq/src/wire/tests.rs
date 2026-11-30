//! fit's `sync/rabbitmq/wire` tests, ported, against the in-process broker over loopback TCP.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic
)]

use std::time::Duration;

use akit_sync::Ctx;
use akit_sync_net::Net;

use super::codec::{
    BASIC_ACK, BASIC_CANCEL, BASIC_CONSUME, BASIC_CONSUME_OK, BASIC_QOS, BASIC_QOS_OK,
    CHANNEL_CLOSE, CHANNEL_FLOW, CHANNEL_OPEN, CONFIRM_SELECT, CONFIRM_SELECT_OK,
    CONNECTION_BLOCKED, CONNECTION_CLOSE, CONNECTION_SECURE, CONNECTION_START, CONNECTION_START_OK,
    CONNECTION_TUNE, CONNECTION_UNBLOCKED, Dec, Enc, FRAME_BODY, FRAME_HEADER, FRAME_HEARTBEAT,
    FRAME_METHOD, FieldValue, Properties, QUEUE_DECLARE, QUEUE_DECLARE_OK, Table, append_frame,
    parse_frame, read_header,
};
use super::fake::{Ack, Broker, deliver_method, eventually};
use super::{CODE_ACCESS_REFUSED, CODE_NOT_FOUND, Config, Conn, DEFAULT_MAX_BODY, Error};

fn net() -> Net {
    Net::own().unwrap()
}

fn dial(n: &Net, cfg: &Config) -> Conn {
    Conn::dial(n, cfg, &Ctx::new()).unwrap()
}

fn frame(typ: u8, ch: u16, p: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    append_frame(&mut b, typ, ch, p);
    b
}

fn table(kv: &[(&str, FieldValue)]) -> Table {
    kv.iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

#[test]
fn consume() {
    let b = Broker::new();
    b.st.lock().unwrap().frame_max = 4096;
    let n = net();
    let mut cfg = b.cfg();
    cfg.name = "akit-test".to_owned();
    let mut c = dial(&n, &cfg);
    assert_eq!(c.frame_max(), 4096);
    assert_eq!(c.heartbeat(), Duration::ZERO);
    assert_eq!(
        b.st.lock().unwrap().props.get("connection_name"),
        Some(&FieldValue::Str("akit-test".to_owned()))
    );
    let ctx = Ctx::new();
    c.qos(&ctx, 10).unwrap();
    let tag = c
        .consume(
            &ctx,
            "q",
            "",
            &table(&[("x-stream-offset", FieldValue::I64(5))]),
        )
        .unwrap();
    assert_eq!(tag, "amq.ctag-q");
    let q = c
        .queue_declare(&ctx, "q", true, true, &Table::new())
        .unwrap();
    assert!(q.messages == 3 && q.name == "q", "{q:?}");
    let fc = b.conn();
    let body = vec![b'x'; 10000];
    let props = Properties {
        message_id: "m1".to_owned(),
        headers: Some(table(&[("h", FieldValue::Str("v".to_owned()))])),
        timestamp: Some(1_700_000_000),
        delivery_mode: 2,
        ..Properties::default()
    };
    fc.deliver(1, &deliver_method(1, false, "k1"), &props, &body, 4000);
    fc.deliver(
        1,
        &deliver_method(2, true, "k2"),
        &Properties::default(),
        &[],
        1,
    );
    let d1 = loop {
        if let Some(d) = c.next_delivery(&ctx).unwrap() {
            break d;
        }
    };
    let d2 = loop {
        if let Some(d) = c.next_delivery(&ctx).unwrap() {
            break d;
        }
    };
    assert!(
        d1.delivery_tag == 1
            && d1.routing_key == "k1"
            && d1.exchange == "ex"
            && d1.body == body
            && d1.properties == props
            && d1.consumer_tag == "ctag",
        "{d1:?}"
    );
    assert!(
        d2.delivery_tag == 2 && d2.redelivered && d2.body.is_empty(),
        "{d2:?}"
    );
    c.ack(&ctx, 2, true).unwrap();
    c.nack(&ctx, 3, false, true).unwrap();
    eventually("acks", || b.snapshot().1.len() == 2);
    assert_eq!(
        b.snapshot().1,
        vec![
            Ack {
                tag: 2,
                multiple: true,
                nack: false,
                requeue: false
            },
            Ack {
                tag: 3,
                multiple: false,
                nack: true,
                requeue: true
            }
        ]
    );
    // A queue that is not there closes the channel, and so the connection.
    let e = c
        .queue_declare(&ctx, "none", true, false, &Table::new())
        .unwrap_err();
    assert!(
        matches!(&e, Error::Broker { code, connection: false, method, .. } if *code == CODE_NOT_FOUND && *method == QUEUE_DECLARE)
            && e.to_string().contains("channel"),
        "{e}"
    );
    assert!(c.err().is_some());
    assert!(c.next_delivery(&ctx).is_err());
    assert!(c.qos(&ctx, 1).is_err(), "a call on a closed connection");
    c.close();
}

#[test]
fn publish() {
    let b = Broker::new();
    b.st.lock().unwrap().frame_max = 4096;
    let n = net();
    let mut c = dial(&n, &b.cfg());
    let ctx = Ctx::new();
    // Without confirms, no sequence numbers.
    assert_eq!(
        c.publish(&ctx, "", "a", false, &Properties::default(), b"x")
            .unwrap(),
        0
    );
    c.confirm_select(&ctx).unwrap();
    let big = vec![b'y'; 9000];
    let mut seqs = Vec::new();
    for k in ["a", "nack", "unroutable", "b"] {
        let p = Properties {
            message_id: k.to_owned(),
            delivery_mode: 2,
            ..Properties::default()
        };
        seqs.push(c.publish(&ctx, "ex", k, true, &p, &big).unwrap());
    }
    assert_eq!(seqs, [1, 2, 3, 4]);
    assert_eq!(c.wait_confirms(&ctx, 1, 4).unwrap(), [2]);
    let rets = c.take_returns();
    assert!(
        rets.len() == 1
            && rets[0].code == 312
            && rets[0].properties.message_id == "unroutable"
            && rets[0].body.len() == 9000,
        "{rets:?}"
    );
    assert!(c.take_returns().is_empty(), "returns taken twice");
    let (pubs, _, _) = b.snapshot();
    assert!(
        pubs.len() == 5
            && pubs[1].body == big
            && pubs[1].exchange == "ex"
            && pubs[1].mandatory
            && pubs[1].props.delivery_mode == 2,
        "{} published",
        pubs.len()
    );
    // A multiple ack confirms those before it.
    let s1 = c
        .publish(&ctx, "", "hold", false, &Properties::default(), &[])
        .unwrap();
    let s2 = c
        .publish(&ctx, "", "hold", false, &Properties::default(), &[])
        .unwrap();
    b.conn()
        .send(1, &Enc::method(BASIC_ACK).u64(s2).bits(&[true]));
    assert!(c.wait_confirms(&ctx, s1, s2).unwrap().is_empty());
    // Too large, and names too long.
    assert!(matches!(
        c.publish(
            &ctx,
            "",
            "k",
            false,
            &Properties::default(),
            &vec![0; DEFAULT_MAX_BODY + 1]
        ),
        Err(Error::TooLarge(_))
    ));
    assert!(
        c.publish(
            &ctx,
            &"e".repeat(256),
            "k",
            false,
            &Properties::default(),
            &[]
        )
        .is_err()
    );
    // A confirm that never comes times out, and fails the connection.
    let s3 = c
        .publish(&ctx, "", "hold", false, &Properties::default(), &[])
        .unwrap();
    let stopped = Ctx::new();
    stopped.cancel();
    assert_eq!(
        c.wait_confirms(&stopped, s3, s3).unwrap_err(),
        Error::Stopped
    );
    let mut c = dial(&n, &b.cfg());
    c.confirm_select(&ctx).unwrap();
    let s = c
        .publish(&ctx, "", "hold", false, &Properties::default(), &[])
        .unwrap();
    c.set_timeout(Duration::from_millis(50));
    let e = c.wait_confirms(&ctx, s, s).unwrap_err();
    assert!(e.to_string().contains("confirmed none"), "{e}");
    assert!(c.wait_confirms(&ctx, s, s).is_err(), "failed connection");
    assert!(
        c.publish(&ctx, "", "k", false, &Properties::default(), &[])
            .is_err(),
        "publish on a failed connection"
    );
    // The connection lost while waiting.
    let mut c = dial(&n, &b.cfg());
    c.confirm_select(&ctx).unwrap();
    let s = c
        .publish(&ctx, "", "hold", false, &Properties::default(), &[])
        .unwrap();
    b.conn().close();
    assert!(c.wait_confirms(&ctx, s, s).is_err(), "lost connection");
}

#[test]
fn blocked() {
    let b = Broker::new();
    let n = net();
    let mut c = dial(&n, &b.cfg());
    let ctx = Ctx::new();
    let fc = b.conn();
    // The broker's block is seen while a call reads.
    fc.send(0, &Enc::method(CONNECTION_BLOCKED).short("low on memory"));
    c.qos(&ctx, 1).unwrap();
    // A publish waits for the unblock.
    let fc2 = fc.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        fc2.send(0, &Enc::method(CONNECTION_UNBLOCKED));
    });
    c.publish(&ctx, "", "k", false, &Properties::default(), &[])
        .unwrap();
    t.join().unwrap();
    // channel.flow stops it too, and is answered.
    fc.send(1, &Enc::method(CHANNEL_FLOW).bits(&[false]));
    c.qos(&ctx, 1).unwrap();
    c.set_timeout(Duration::from_millis(50));
    let e = c
        .publish(&ctx, "", "k", false, &Properties::default(), &[])
        .unwrap_err();
    assert!(
        matches!(&e, Error::Blocked(w) if w.contains("channel.flow")),
        "{e}"
    );
    // A new connection, blocked, a stopped wait ends.
    let mut c = dial(&n, &b.cfg());
    b.conn()
        .send(0, &Enc::method(CONNECTION_BLOCKED).short("disk"));
    c.qos(&ctx, 1).unwrap();
    let stopped = Ctx::new();
    stopped.cancel();
    assert_eq!(
        c.publish(&stopped, "", "k", false, &Properties::default(), &[])
            .unwrap_err(),
        Error::Stopped
    );
    // A lost connection ends the wait.
    let mut c = dial(&n, &b.cfg());
    let fc = b.conn();
    fc.send(0, &Enc::method(CONNECTION_BLOCKED).short("disk"));
    c.qos(&ctx, 1).unwrap();
    fc.close();
    assert!(
        c.publish(&ctx, "", "k", false, &Properties::default(), &[])
            .is_err(),
        "published on a lost connection"
    );
}

#[test]
fn dial_errors() {
    let ctx = Ctx::new();
    let n = net();
    assert!(
        Conn::dial(&n, &Config::default(), &ctx).is_err(),
        "no addresses"
    );
    let b = Broker::new();
    // A node that refuses is passed over.
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_addr = dead.local_addr().unwrap().to_string();
    drop(dead);
    let mut cfg = b.cfg();
    cfg.addrs = vec![dead_addr, b.addr()];
    dial(&n, &cfg);

    let mut cfg = b.cfg();
    cfg.password = "wrong".to_owned();
    let e = Conn::dial(&n, &cfg, &ctx).unwrap_err();
    assert!(
        matches!(&e, Error::Broker { code, connection: true, .. } if *code == CODE_ACCESS_REFUSED)
            && e.to_string().contains("connection"),
        "wrong password: {e}"
    );
    let mut cfg = b.cfg();
    cfg.external = true;
    let e = Conn::dial(&n, &cfg, &ctx).unwrap_err();
    assert!(e.to_string().contains("does not take EXTERNAL"), "{e}");

    type Start = Box<dyn Fn(&super::fake::FakeConn) + Send + Sync>;
    let cases: Vec<(&str, Start)> = vec![
        (
            "challenge",
            Box::new(|fc| {
                fc.send(
                    0,
                    &Enc::method(CONNECTION_START)
                        .u8(0)
                        .u8(9)
                        .table(&Table::new())
                        .long(b"PLAIN")
                        .long(b"en_US"),
                );
                std::thread::sleep(Duration::from_millis(20));
                fc.raw(&frame(FRAME_HEARTBEAT, 0, &[]));
                fc.send(0, &Enc::method(CONNECTION_SECURE).long(b"challenge"));
            }),
        ),
        (
            "was expected",
            Box::new(|fc| fc.send(0, &Enc::method(CONNECTION_TUNE).u16(0).u32(0).u16(0))),
        ),
        (
            "malformed",
            Box::new(|fc| fc.raw(&frame(FRAME_BODY, 0, b"x"))),
        ),
        (
            "malformed",
            Box::new(|fc| fc.send(0, &Enc::method(CONNECTION_START).u8(0).u8(9).u32(10))),
        ),
        ("", Box::new(|fc| fc.raw(b"AMQP\x00\x00\x09\x01"))),
    ];
    for (want, f) in cases {
        let f = std::sync::Arc::new(f);
        b.set_hook(move |fc, _, id, _| {
            if id == 0 {
                f(fc);
                return true;
            }
            false
        });
        let e = Conn::dial(&n, &b.cfg(), &ctx).unwrap_err();
        assert!(e.to_string().contains(want), "{want}: {e}");
    }
    // The channel refused.
    b.set_hook(|fc, _, id, _| {
        if id == CHANNEL_OPEN {
            fc.send(
                1,
                &Enc::method(CHANNEL_CLOSE)
                    .u16(530)
                    .short("NOT_ALLOWED")
                    .u32(CHANNEL_OPEN),
            );
            return true;
        }
        false
    });
    let e = Conn::dial(&n, &b.cfg(), &ctx).unwrap_err();
    assert!(matches!(e, Error::Broker { code: 530, .. }), "{e}");
    b.set_hook(|_, _, _, _| false);
    // No answer within the timeout, and a stopped pipeline.
    b.st.lock().unwrap().no_start = true;
    let mut cfg = b.cfg();
    cfg.timeout = Duration::from_millis(100);
    let e = Conn::dial(&n, &cfg, &ctx).unwrap_err();
    assert!(e.to_string().contains("timeout"), "silent broker: {e}");
    let stopped = Ctx::new();
    stopped.cancel();
    assert_eq!(
        Conn::dial(&n, &b.cfg(), &stopped).unwrap_err(),
        Error::Stopped
    );
}

#[test]
fn heartbeats() {
    let b = Broker::new();
    b.st.lock().unwrap().heartbeat = 1;
    let n = net();
    let mut cfg = b.cfg();
    cfg.heartbeat = Some(Duration::ZERO);
    let mut c = dial(&n, &cfg);
    assert_eq!(c.heartbeat(), Duration::from_secs(1));
    assert_eq!(b.st.lock().unwrap().tuned[2], 1);
    eventually("a heartbeat sent", || b.snapshot().2 > 0);
    // The broker's heartbeats keep it; silence ends it.
    b.conn().raw(&frame(FRAME_HEARTBEAT, 0, &[]));
    let ctx = Ctx::new();
    let e = loop {
        match c.next_delivery(&ctx) {
            Ok(_) => {}
            Err(e) => break e,
        }
    };
    assert!(e.to_string().contains("no heartbeat"), "{e}");
    // The lower of the two is agreed.
    b.st.lock().unwrap().heartbeat = 60;
    cfg.heartbeat = Some(Duration::from_secs(10));
    assert_eq!(dial(&n, &cfg).heartbeat(), Duration::from_secs(10));
    cfg.heartbeat = Some(Duration::ZERO);
    b.st.lock().unwrap().heartbeat = 0;
    assert_eq!(dial(&n, &cfg).heartbeat(), Duration::ZERO);
}

/// What the protocol does not allow, each ending the connection.
#[test]
fn bad_frames() {
    let head = deliver_method(1, false, "k").0;
    let hdr = |size: u64| frame(FRAME_HEADER, 1, &Properties::default().header(size));
    let cat = |parts: &[Vec<u8>]| parts.concat();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("frame end", vec![FRAME_METHOD, 0, 1, 0, 0, 0, 1, 0, 0]),
        ("too large", vec![FRAME_METHOD, 0, 1, 0, 0x10, 0, 0]),
        ("unknown type", frame(9, 1, &[])),
        ("short method", frame(FRAME_METHOD, 1, &[1])),
        (
            "other channel",
            frame(FRAME_METHOD, 7, &Enc::method(BASIC_QOS_OK).0),
        ),
        ("lone body", frame(FRAME_BODY, 1, b"x")),
        ("lone header", hdr(1)),
        (
            "body past size",
            cat(&[
                frame(FRAME_METHOD, 1, &head),
                hdr(1),
                frame(FRAME_BODY, 1, b"xy"),
            ]),
        ),
        (
            "method in body",
            cat(&[frame(FRAME_METHOD, 1, &head), frame(FRAME_METHOD, 1, &head)]),
        ),
        (
            "body over max",
            cat(&[
                frame(FRAME_METHOD, 1, &head),
                hdr(DEFAULT_MAX_BODY as u64 + 1),
            ]),
        ),
        (
            "bad header",
            cat(&[
                frame(FRAME_METHOD, 1, &head),
                frame(FRAME_HEADER, 1, &[0, 61, 0, 0]),
            ]),
        ),
        (
            "header class",
            cat(&[
                frame(FRAME_METHOD, 1, &head),
                frame(
                    FRAME_HEADER,
                    1,
                    &Enc::default().u16(50).u16(0).u64(0).u16(0).0,
                ),
            ]),
        ),
        (
            "more flags",
            cat(&[
                frame(FRAME_METHOD, 1, &head),
                frame(
                    FRAME_HEADER,
                    1,
                    &Enc::default().u16(60).u16(0).u64(0).u16(1).0,
                ),
            ]),
        ),
        (
            "cancel",
            frame(
                FRAME_METHOD,
                1,
                &Enc::method(BASIC_CANCEL).short("ctag").bits(&[true]).0,
            ),
        ),
        (
            "channel close",
            frame(
                FRAME_METHOD,
                1,
                &Enc::method(CHANNEL_CLOSE)
                    .u16(406)
                    .short("PRECONDITION_FAILED")
                    .u32(0)
                    .0,
            ),
        ),
        (
            "connection gone",
            frame(
                FRAME_METHOD,
                0,
                &Enc::method(CONNECTION_CLOSE)
                    .u16(320)
                    .short("CONNECTION_FORCED")
                    .u32(0)
                    .0,
            ),
        ),
    ];
    let n = net();
    for (name, raw) in cases {
        let b = Broker::new();
        let mut c = dial(&n, &b.cfg());
        b.conn().raw(&raw);
        let ctx = Ctx::new();
        let mut got = None;
        for _ in 0..100 {
            match c.next_delivery(&ctx) {
                Ok(_) => {}
                Err(e) => {
                    got = Some(e);
                    break;
                }
            }
        }
        assert!(got.is_some() && c.err().is_some(), "{name}: survived");
    }
}

#[test]
fn calls() {
    let b = Broker::new();
    let n = net();
    let mut c = dial(&n, &b.cfg());
    let ctx = Ctx::new();
    c.set_timeout(Duration::from_millis(50));
    b.set_hook(|_, _, id, _| id == BASIC_QOS);
    let e = c.qos(&ctx, 1).unwrap_err();
    assert!(e.to_string().contains("no answer"), "silent: {e}");
    let mut c = dial(&n, &b.cfg());
    let stopped = Ctx::new();
    stopped.cancel();
    b.set_hook(|_, _, _, _| false);
    assert_eq!(c.qos(&stopped, 1).unwrap_err(), Error::Stopped);
    let mut c = dial(&n, &b.cfg());
    b.set_hook(|fc, _, id, _| {
        if id == BASIC_QOS {
            fc.send(1, &Enc::method(CONFIRM_SELECT_OK));
            return true;
        }
        false
    });
    let e = c.qos(&ctx, 1).unwrap_err();
    assert!(e.to_string().contains("was expected"), "wrong answer: {e}");
    assert!(c.ack(&ctx, 1, false).is_err(), "ack on a failed connection");
}

#[test]
fn call_errors() {
    let b = Broker::new();
    b.set_hook(|fc, _, id, _| {
        match id {
            BASIC_CONSUME => fc.send(1, &Enc::method(BASIC_CONSUME_OK)),
            QUEUE_DECLARE => fc.send(1, &Enc::method(QUEUE_DECLARE_OK).short("q")),
            CONFIRM_SELECT => fc.send(1, &Enc::method(CHANNEL_CLOSE).u16(406).short("no").u32(0)),
            _ => return false,
        }
        true
    });
    let n = net();
    let mut c = dial(&n, &b.cfg());
    let ctx = Ctx::new();
    assert!(
        c.consume(&ctx, "q", "t", &Table::new()).is_err(),
        "a short consume-ok"
    );
    let mut c = dial(&n, &b.cfg());
    assert!(
        c.queue_declare(&ctx, "q", false, true, &Table::new())
            .is_err(),
        "a short declare-ok"
    );
    let mut c = dial(&n, &b.cfg());
    assert!(c.confirm_select(&ctx).is_err(), "confirm refused");
    assert!(
        c.consume(&ctx, "q", "t", &Table::new()).is_err(),
        "on a closed channel"
    );
}

#[test]
fn close() {
    let b = Broker::new();
    let n = net();
    let mut c = dial(&n, &b.cfg());
    c.close();
    assert_eq!(c.err(), Some(&Error::Closed));
    c.close();
    // A broker that never answers close: closed after the timeout.
    b.set_hook(|_, _, id, _| id == CONNECTION_CLOSE);
    let mut cfg = b.cfg();
    cfg.timeout = Duration::from_millis(50);
    let mut c = dial(&n, &cfg);
    c.close();
    assert_eq!(c.err(), Some(&Error::Closed));
}

#[test]
fn codec() {
    let inner = table(&[("in", FieldValue::Str("side".to_owned()))]);
    let input = table(&[
        ("nil", FieldValue::Void),
        ("t", FieldValue::Bool(true)),
        ("f", FieldValue::Bool(false)),
        ("b", FieldValue::I8(-1)),
        ("B", FieldValue::U8(2)),
        ("s", FieldValue::I16(-3)),
        ("u", FieldValue::U16(4)),
        ("I", FieldValue::I32(-5)),
        ("i", FieldValue::U32(6)),
        ("l", FieldValue::I64(-7)),
        ("f32", FieldValue::F32(1.5)),
        ("f64", FieldValue::F64(2.5)),
        (
            "D",
            FieldValue::Decimal {
                scale: 2,
                value: 314,
            },
        ),
        ("S", FieldValue::Str("str".to_owned())),
        ("x", FieldValue::Bytes(vec![1, 2])),
        ("T", FieldValue::Timestamp(1_700_000_000)),
        ("F", FieldValue::Table(inner)),
        (
            "A",
            FieldValue::Array(vec![
                FieldValue::Str("a".to_owned()),
                FieldValue::I64(1),
                FieldValue::Array(vec![]),
            ]),
        ),
    ]);
    let e = Enc::default().table(&input);
    let mut d = Dec::new(&e.0);
    let out = d.table(0);
    assert!(d.err.is_none() && out == input, "{out:?} {:?}", d.err);
    // Too deep, unknown types, short data.
    let mut deep = Table::new();
    for _ in 0..18 {
        deep = table(&[("d", FieldValue::Table(deep))]);
    }
    let e = Enc::default().table(&deep);
    let mut d = Dec::new(&e.0);
    d.table(0);
    assert!(d.err.is_some(), "too deep");
    let mut arr = FieldValue::Array(vec![]);
    for _ in 0..18 {
        arr = FieldValue::Array(vec![arr]);
    }
    let e = Enc::default().table(&table(&[("a", arr)]));
    let mut d = Dec::new(&e.0);
    d.table(0);
    assert!(d.err.is_some(), "arrays too deep");
    for (name, b) in [
        ("unknown", Enc::default().u32(3).short("k").u8(b'Z').0),
        ("short", Enc::default().u32(10).0),
        ("array", Enc::default().u32(6).short("k").u8(b'A').u32(9).0),
        ("length", vec![0, 0]),
    ] {
        let mut d = Dec::new(&b);
        d.table(0);
        assert!(d.err.is_some(), "{name}: no error");
    }
    let mut d = Dec::new(&[]);
    assert!(d.u8() == 0 && d.u16() == 0 && d.u32() == 0 && d.u64() == 0);
    // Properties, every one.
    let p = Properties {
        content_type: "a".to_owned(),
        content_encoding: "b".to_owned(),
        headers: Some(table(&[("h", FieldValue::Str("v".to_owned()))])),
        delivery_mode: 2,
        priority: 3,
        correlation_id: "c".to_owned(),
        reply_to: "r".to_owned(),
        expiration: "60000".to_owned(),
        message_id: "m".to_owned(),
        timestamp: Some(1_700_000_000),
        typ: "t".to_owned(),
        user_id: "u".to_owned(),
        app_id: "app".to_owned(),
    };
    let (size, got) = read_header(&p.header(42)).unwrap();
    assert!(size == 42 && got == p, "{got:?}");
    // A cluster id is read past.
    let h = Enc::default().u16(60).u16(0).u64(0).u16(1 << 2).short("c");
    read_header(&h.0).unwrap();
    assert_eq!(Enc::default().short(&"x".repeat(300)).0[0], 255);
    // Frames.
    let (f, took) = parse_frame(&frame(FRAME_METHOD, 3, b"abc"), 4096)
        .unwrap()
        .unwrap();
    assert!(f.channel == 3 && f.payload == b"abc" && took == 11, "{f:?}");
    assert!(
        parse_frame(&[1, 0, 0, 0, 0, 0, 5, 1], 4096)
            .unwrap()
            .is_none(),
        "a cut frame waits"
    );
    let _ = CONNECTION_START_OK;
}
