//! fit's `sync/mqtt/wire` tests (`client_test.go`, `more_test.go`), ported against the fake
//! broker and raw servers over loopback TCP. fit's client reads on a goroutine of its own; this
//! one reads when its owner polls, so the tests poll where fit's waited.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::panic,
    clippy::too_many_lines
)]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use akit_sync::Ctx;

use super::client::{auth_of, auth_packet, pubrel};
use super::fake::*;
use super::packet::*;
use super::*;

const VERSIONS: [u8; 2] = [VERSION_311, VERSION_5];

fn cfg(addr: &str, v: u8, id: &str) -> Config {
    Config {
        address: addr.to_owned(),
        version: v,
        client_id: id.to_owned(),
        ..Config::default()
    }
}

fn msg(topic: &str, qos: u8, payload: &[u8]) -> Message {
    Message {
        topic: topic.to_owned(),
        qos,
        payload: payload.to_vec(),
        ..Message::default()
    }
}

/// Polls `c` for `ms`, taking what it reads.
fn pump(c: &mut Client, ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    let ctx = Ctx::new();
    while Instant::now() < until {
        if c.poll(&ctx, until).is_err() {
            return;
        }
    }
}

/// Polls `c` until the server's side has read the client's next packet: the client's answer to
/// what the server wrote comes once `c` has read it, however long the host takes.
fn pump_next(c: &mut Client, raw: &mut Raw) -> (u8, Vec<u8>) {
    std::thread::scope(|s| {
        let next = s.spawn(|| raw.next());
        while !next.is_finished() {
            pump(c, 5);
        }
        next.join().unwrap()
    })
}

/// Polls `c` until `cond` holds.
fn pump_until(c: &mut Client, what: &str, cond: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < deadline, "waited in vain for {what}");
        pump(c, 5);
    }
}

fn bg() -> Ctx {
    Ctx::new()
}

/// fit's `TestPubSub`: every message arrives once, at the QoS of the publish and
/// subscription's least, and the broker lets go of each once acknowledged.
#[test]
fn pub_sub() {
    for v in VERSIONS {
        let b = Broker::new();
        let mut sub = dial(cfg(&b.addr(), v, "sub"));
        let codes = sub
            .subscribe(
                &bg(),
                &[
                    Subscription {
                        filter: "a/+".into(),
                        qos: 2,
                        ..Subscription::default()
                    },
                    Subscription {
                        filter: "b/#".into(),
                        qos: 1,
                        ..Subscription::default()
                    },
                ],
            )
            .unwrap();
        assert_eq!(codes, [2, 1]);
        let mut p = dial(Config {
            clean_start: true,
            ..cfg(&b.addr(), v, "")
        });
        for q in 0..=2u8 {
            p.publish(&bg(), &msg(&format!("a/{q}"), q, &[q])).unwrap();
            let m = next(&mut sub);
            assert_eq!(
                (
                    m.topic.as_str(),
                    m.qos,
                    m.payload.as_slice(),
                    m.dup,
                    m.retain
                ),
                (format!("a/{q}").as_str(), q, &[q][..], false, false)
            );
            sub.ack(&m).unwrap();
        }
        p.publish(
            &bg(),
            &Message {
                retain: true,
                ..msg("b/c/d", 2, b"")
            },
        )
        .unwrap();
        let m = next(&mut sub);
        assert!(m.qos == 1 && m.retain && m.topic == "b/c/d", "{m:?}");
        none(&mut sub);
        // The QoS 1 message of b/c/d is not acknowledged; the others are.
        pump_until(&mut sub, "acknowledgements", || b.inflight("sub") == 1);
        let flow = b.flow();
        assert!(
            flow.contains("PUBREC") && flow.contains("PUBREL") && flow.contains("PUBACK"),
            "{flow}"
        );
        assert_eq!(b.published().len(), 4);
    }
}

/// fit's `TestSessionResumed`: messages not acknowledged come again, as duplicates, on the
/// session's next connection, and those published while the client was away come then too; a
/// clean start drops them.
#[test]
fn session_resumed() {
    for v in VERSIONS {
        let b = Broker::new();
        let c = Config {
            session_expiry: Duration::from_secs(3600),
            ..cfg(&b.addr(), v, "s")
        };
        let mut sub = dial(c.clone());
        assert!(!sub.session_present());
        sub.subscribe(
            &bg(),
            &[Subscription {
                filter: "t".into(),
                qos: 2,
                ..Subscription::default()
            }],
        )
        .unwrap();
        let mut p = dial(Config {
            clean_start: true,
            ..cfg(&b.addr(), v, "p")
        });
        for i in 0..3u8 {
            p.publish(&bg(), &msg("t", 1 + i % 2, &[i])).unwrap();
        }
        let m0 = next(&mut sub);
        next(&mut sub);
        next(&mut sub);
        sub.ack(&m0).unwrap();
        wait_for("the first acknowledged", || b.inflight("s") == 2);
        sub.close();
        sub.close();
        assert_eq!(sub.err(), Some(&Error::Closed));
        wait_for("the session let go", || !b.connected("s"));
        p.publish(&bg(), &msg("t", 1, &[3])).unwrap();
        let mut sub = dial(c.clone());
        assert!(sub.session_present());
        for i in 1..=3u8 {
            let m = next(&mut sub);
            assert!(m.payload[0] == i && m.dup == (i < 3), "{i}: {m:?}");
            sub.ack(&m).unwrap();
        }
        pump_until(&mut sub, "all acknowledged", || b.inflight("s") == 0);
        sub.close();
        let sub = dial(Config {
            clean_start: true,
            ..c
        });
        assert!(!sub.session_present());
    }
}

/// fit's `TestQoS2Once`: a QoS 2 message the server sends again before it is acknowledged is not
/// handed out again, nor after its PUBREC; PUBREL is answered PUBCOMP.
#[test]
fn qos2_once() {
    for v in VERSIONS {
        let s = RawServer::new();
        let (mut c, mut raw) = raw_client(&s, cfg("", v, "x"), &connack_ok(v));
        let publish = |raw: &mut Raw, dup: bool| {
            let mut first = TYPE_PUBLISH << 4 | 2 << 1;
            if dup {
                first |= 8;
            }
            let mut body = Vec::new();
            append_string(&mut body, "q");
            append_u16(&mut body, 7);
            if v == VERSION_5 {
                body.push(0);
            }
            body.extend_from_slice(b"x");
            raw.write(&packet(first, &body));
        };
        publish(&mut raw, false);
        publish(&mut raw, true);
        let m = next(&mut c);
        none(&mut c);
        c.ack(&m).unwrap();
        assert_eq!(raw.next(), (TYPE_PUBREC << 4, vec![0, 7]));
        publish(&mut raw, true);
        none(&mut c);
        assert_eq!(raw.next().0, TYPE_PUBREC << 4);
        raw.write(&[TYPE_PUBREL << 4 | 2, 2, 0, 7]);
        assert_eq!(pump_next(&mut c, &mut raw), (TYPE_PUBCOMP << 4, vec![0, 7]));
        // Once released, the identifier is a new message's.
        publish(&mut raw, false);
        next(&mut c);
    }
}

/// fit's `TestProperties`: every MQTT 5 property of a message from a publisher to a
/// subscriber, left out in 3.1.1.
#[test]
fn properties() {
    let b = Broker::new();
    b.set(|s| s.sub_ids = true);
    let mut sub = dial(cfg(&b.addr(), 0, "sub"));
    sub.subscribe(
        &bg(),
        &[Subscription {
            filter: "p".into(),
            qos: 1,
            no_local: true,
            retain_as_published: true,
            retain_handling: 1,
            id: 0,
        }],
    )
    .unwrap();
    let mut sub3 = dial(cfg(&b.addr(), VERSION_311, "sub3"));
    sub3.subscribe(
        &bg(),
        &[Subscription {
            filter: "p".into(),
            qos: 1,
            ..Subscription::default()
        }],
    )
    .unwrap();
    assert_eq!(b.subscribes("sub")[0].1, 1 | 4 | 8 | 1 << 4);
    let mut p = dial(Config {
        clean_start: true,
        ..cfg(&b.addr(), 0, "")
    });
    let mut want = Message {
        payload_utf8: true,
        message_expiry: Duration::from_secs(90),
        content_type: "text/plain".into(),
        response_topic: "r".into(),
        correlation_data: Some(vec![1, 2]),
        user_properties: vec![
            UserProperty::new("a", "1"),
            UserProperty::new("a", "2"),
            UserProperty::new("b", ""),
        ],
        ..msg("p", 1, "héllo".as_bytes())
    };
    p.publish(&bg(), &want).unwrap();
    let mut m = next(&mut sub);
    m.id = 0;
    want.subscription_ids = vec![300];
    assert_eq!(m, want);
    let m3 = next(&mut sub3);
    assert!(
        m3.content_type.is_empty()
            && m3.user_properties.is_empty()
            && m3.payload == "héllo".as_bytes(),
        "{m3:?}"
    );
    // A 3.1.1 publisher sends none.
    let mut p3 = dial(Config {
        clean_start: true,
        ..cfg(&b.addr(), VERSION_311, "")
    });
    p3.publish(&bg(), &want).unwrap();
    let m = next(&mut sub);
    assert!(
        m.content_type.is_empty() && m.user_properties.is_empty(),
        "{m:?}"
    );
}

/// fit's `TestTopicAliases`: the client sends aliases for as many topics as the server takes,
/// and reads those the server sends.
#[test]
fn topic_aliases() {
    let b = Broker::new();
    b.set(|s| {
        s.aliases = true;
        s.connack = Some(Arc::new(|w: &mut PropsWriter| {
            w.u16(PROP_TOPIC_ALIAS_MAXIMUM, 2);
        }));
    });
    let mut sub = dial(Config {
        topic_alias_maximum: 1,
        ..cfg(&b.addr(), 0, "sub")
    });
    sub.subscribe(
        &bg(),
        &[Subscription {
            filter: "#".into(),
            ..Subscription::default()
        }],
    )
    .unwrap();
    let mut p = dial(Config {
        clean_start: true,
        ..cfg(&b.addr(), 0, "")
    });
    let topics = ["x", "y", "z", "x", "y", "z", "x"];
    for t in topics {
        p.publish(&bg(), &msg(t, 0, t.as_bytes())).unwrap();
    }
    for t in topics {
        let m = next(&mut sub);
        assert!(m.topic == t && m.payload == t.as_bytes(), "{t}: {m:?}");
    }
    let got = b.published();
    for (i, t) in topics.iter().enumerate() {
        assert_eq!(got[i].topic, *t);
    }
    assert_eq!(p.aliases(), 2);
}

/// fit's `TestBadAliases`: an alias past the client's most, or one never set, ends the
/// connection with reason codes.
#[test]
fn bad_aliases() {
    for (topic, alias, code) in [("t", 3u16, 0x94u8), ("", 1, 0x82)] {
        let s = RawServer::new();
        let (mut c, mut raw) = raw_client(
            &s,
            Config {
                topic_alias_maximum: 2,
                ..cfg("", 0, "x")
            },
            &connack_ok(VERSION_5),
        );
        let mut w = PropsWriter::default();
        w.u16(PROP_TOPIC_ALIAS, alias);
        let mut b = Vec::new();
        append_string(&mut b, topic);
        w.append_to(&mut b);
        raw.write(&packet(TYPE_PUBLISH << 4, &b));
        done(&mut c);
        let (first, body) = raw.next();
        assert!(
            first == TYPE_DISCONNECT << 4 && body[0] == code,
            "{first:x} {body:x?}"
        );
    }
}

/// fit's `TestAuth`: refusals of both versions are connect errors, of credentials.
#[test]
fn auth() {
    for v in VERSIONS {
        let b = Broker::new();
        b.set(|s| s.users = Some(HashMap::from([("u".to_owned(), "pw".to_owned())])));
        let mut c = dial(Config {
            username: "u".into(),
            password: "pw".into(),
            ..cfg(&b.addr(), v, "a")
        });
        assert_eq!(b.wait_conn().user, "u");
        c.close();
        for (u, p) in [("u", "no"), ("", "")] {
            let e = try_dial(Config {
                username: u.into(),
                password: p.into(),
                ..cfg(&b.addr(), v, "a")
            })
            .unwrap_err();
            assert!(
                e.is_auth() && e.to_string().contains("bad user name or password"),
                "{e}"
            );
        }
    }
    // A v5 password alone is sent.
    let b = Broker::new();
    b.set(|s| s.users = Some(HashMap::from([(String::new(), "pw".to_owned())])));
    assert!(
        try_dial(Config {
            password: "pw".into(),
            ..cfg(&b.addr(), 0, "a")
        })
        .is_err()
    );
}

/// fit's `TestConnectErrors`: refusals of every kind, and their text.
#[test]
fn connect_errors() {
    for (v, code, want, auth) in [
        (VERSION_311, 1, "unacceptable protocol version", false),
        (VERSION_311, 5, "not authorized", true),
        (VERSION_311, 9, "unknown return code", false),
        (VERSION_5, 0x87, "not authorized", true),
        (VERSION_5, 0x8C, "bad authentication method", true),
        (VERSION_5, 0x85, "client identifier not valid", false),
        (VERSION_5, 0x7F, "unknown reason", false),
    ] {
        let b = Broker::new();
        b.set(|s| {
            s.refuse = code;
            s.connack = Some(Arc::new(|w: &mut PropsWriter| {
                w.str(PROP_REASON_STRING, "because");
            }));
        });
        let e = try_dial(cfg(&b.addr(), v, "a")).unwrap_err();
        let Error::Connect(ce) = &e else {
            panic!("{e}")
        };
        let s = e.to_string();
        assert!(
            ce.code == code
                && ce.auth() == auth
                && s.contains(want)
                && (v == VERSION_5) == s.contains("because"),
            "{v} {code:x}: {e}"
        );
    }
}

/// fit's `TestConfigErrors`: what CONNECT cannot carry fails before connecting.
#[test]
fn config_errors() {
    for c in [
        Config {
            version: 3,
            ..Config::default()
        },
        Config {
            version: VERSION_311,
            ..Config::default()
        },
        Config {
            version: VERSION_311,
            client_id: "a".into(),
            password: "p".into(),
            ..Config::default()
        },
        Config {
            client_id: "a\0".into(),
            ..Config::default()
        },
        Config {
            client_id: "a".into(),
            keep_alive: Duration::from_secs(70000),
            ..Config::default()
        },
    ] {
        let e = try_dial(Config {
            address: "127.0.0.1:1".into(),
            ..c.clone()
        })
        .unwrap_err();
        assert!(!e.to_string().contains("connect to"), "{c:?}: {e}");
    }
    assert!(try_dial(cfg("127.0.0.1:1", 0, "a")).is_err());
}

/// fit's `TestConnectFlow`: what CONNECT carries, and a keep-alive the server sets.
#[test]
fn connect_flow() {
    let b = Broker::new();
    b.set(|s| {
        s.connack = Some(Arc::new(|w: &mut PropsWriter| {
            w.u16(PROP_SERVER_KEEP_ALIVE, 0);
        }));
    });
    let c = dial(Config {
        keep_alive: Duration::from_millis(1500),
        session_expiry: Duration::from_secs(5400),
        receive_maximum: 100_000,
        max_packet_size: 1 << 30,
        topic_alias_maximum: 1 << 20,
        ..cfg(&b.addr(), 0, "a")
    });
    let conn = b.wait_conn();
    assert_eq!(conn.keep_alive, 2);
    assert_eq!(
        (
            conn.props.session_expiry,
            conn.props.receive_max,
            conn.props.max_packet,
            conn.props.alias_max
        ),
        (
            5400,
            65535,
            u32::try_from(MAX_REMAINING + 5).unwrap(),
            65535
        )
    );
    assert_eq!(c.keep_alive(), Duration::ZERO);
    // A server-assigned client ID, in 3.1.1 with a clean start too.
    dial(Config {
        clean_start: true,
        ..cfg(&b.addr(), VERSION_311, "")
    });
    dial(cfg(&b.addr(), 0, ""));
}

/// fit's `TestKeepAlive`: pings, stays up while answered, and ends the connection on a ping not
/// answered.
#[test]
fn keep_alive() {
    let b = Broker::new();
    let mut c = dial(Config {
        keep_alive: Duration::from_secs(1),
        ..cfg(&b.addr(), 0, "a")
    });
    pump(&mut c, 1300);
    assert_eq!(c.err(), None);
    assert!(b.flow().contains("PINGREQ"), "{}", b.flow());
    b.set(|s| s.no_ping = true);
    assert_eq!(done(&mut c), Error::KeepAlive);
}

/// fit's `TestKeepAliveWhileFull`: a server's answer that waits behind messages not taken is
/// not a keep-alive missed.
#[test]
fn keep_alive_while_full() {
    let s = RawServer::new();
    let (mut c, mut raw) = raw_client(
        &s,
        Config {
            keep_alive: Duration::from_secs(1),
            receive_maximum: 1,
            ..cfg("", 0, "a")
        },
        &connack_ok(VERSION_5),
    );
    for _ in 0..2 {
        let mut b = Vec::new();
        append_string(&mut b, "t");
        b.push(0);
        raw.write(&packet(TYPE_PUBLISH << 4, &b));
    }
    assert_eq!(raw.next().0, TYPE_PINGREQ << 4);
    std::thread::sleep(Duration::from_millis(1600));
    raw.write(&[TYPE_PINGRESP << 4, 0]);
    next(&mut c);
    next(&mut c);
    assert_eq!(c.err(), None);
}

/// fit's `TestPublishRefused`: reason codes of 0x80 and over are errors; below, as no matching
/// subscribers, are not.
#[test]
fn publish_refused() {
    let b = Broker::new();
    b.set(|s| s.codes = HashMap::from([("bad".to_owned(), 0x90), ("quiet".to_owned(), 0x10)]));
    let mut c = dial(cfg(&b.addr(), 0, "a"));
    for q in 1..=2 {
        let e = c.publish(&bg(), &msg("bad", q, b"")).unwrap_err();
        let Error::Reason(r) = &e else { panic!("{e}") };
        assert!(
            r.code == 0x90 && r.reason == "no" && e.to_string().contains("topic name invalid: no"),
            "{e}"
        );
        c.publish(&bg(), &msg("quiet", q, b"")).unwrap();
    }
    assert_eq!(
        ReasonError {
            packet: "PUBACK",
            code: 0x97,
            reason: String::new()
        }
        .to_string(),
        "mqtt: PUBACK 0x97 quota exceeded"
    );
    assert_eq!(c.inflight(), 0);
}

/// fit's `TestServerLimits`: QoS and retain the server does not take, and packets past its size,
/// fail the publish alone.
#[test]
fn server_limits() {
    let b = Broker::new();
    b.set(|s| {
        s.connack = Some(Arc::new(|w: &mut PropsWriter| {
            w.byte(PROP_MAXIMUM_QOS, 1);
            w.byte(PROP_RETAIN_AVAILABLE, 0);
            w.u32(PROP_MAXIMUM_PACKET_SIZE, 100);
            w.u16(PROP_RECEIVE_MAXIMUM, 1);
        }));
    });
    let mut c = dial(cfg(&b.addr(), 0, "a"));
    for m in [
        msg("t", 2, b""),
        Message {
            retain: true,
            ..msg("t", 0, b"")
        },
    ] {
        assert!(matches!(c.publish(&bg(), &m), Err(Error::NotSupported(_))));
    }
    for m in [msg("t", 3, b""), msg("+", 0, b"")] {
        assert!(c.publish(&bg(), &m).is_err());
    }
    for q in 0..=1 {
        assert!(matches!(
            c.publish(&bg(), &msg("t", q, &[0; 100])),
            Err(Error::PacketTooLarge(_))
        ));
    }
    c.publish(&bg(), &msg("t", 1, &[0; 50])).unwrap();
    assert_eq!(c.max_inflight(), 1);
}

/// fit's `TestInflight`: publishes past `max_inflight` wait for room, the timeout bounding the
/// wait, as it bounds `wait`; the connection lost fails the publishes under way.
#[test]
fn inflight() {
    let b = Broker::new();
    b.set(|s| s.hold_acks = true);
    let mut c = dial(Config {
        max_inflight: 2,
        timeout: Duration::from_millis(100),
        ..cfg(&b.addr(), 0, "a")
    });
    let conn = b.wait_conn();
    let d1 = c.send(&bg(), &msg("t", 1, b"")).unwrap().unwrap();
    c.send(&bg(), &msg("t", 2, b"")).unwrap();
    assert!(matches!(
        c.send(&bg(), &msg("t", 1, b"")),
        Err(Error::Timeout(_))
    ));
    assert!(matches!(c.wait(&bg(), d1), Err(Error::Timeout(_))));
    // QoS 0 is not bounded.
    c.publish(&bg(), &msg("t", 0, b"")).unwrap();
    // The connection lost fails the publishes under way.
    conn.cut();
    let e = c.wait(&bg(), d1).unwrap_err();
    assert!(e.to_string().contains("the connection to"), "{e}");
    assert!(c.send(&bg(), &msg("t", 1, b"")).is_err());
    assert!(c.publish(&bg(), &msg("t", 0, b"")).is_err());
    assert!(
        c.subscribe(
            &bg(),
            &[Subscription {
                filter: "t".into(),
                ..Subscription::default()
            }]
        )
        .is_err()
    );
    assert!(c.ack(&msg("t", 1, b"")).is_err());
    assert!(c.ack(&msg("t", 2, b"")).is_err());
    c.ack(&msg("t", 0, b"")).unwrap();
}

fn sub(f: &str) -> Subscription {
    Subscription {
        filter: f.to_owned(),
        ..Subscription::default()
    }
}

/// fit's `TestSubscribeErrors`: refused filters, filters not valid, a SUBACK not coming or of
/// another count.
#[test]
fn subscribe_errors() {
    let b = Broker::new();
    b.set(|s| {
        s.deny.insert("no".to_owned());
    });
    let mut c = dial(Config {
        timeout: Duration::from_millis(100),
        ..cfg(&b.addr(), 0, "a")
    });
    let e = c.subscribe(&bg(), &[sub("ok"), sub("no")]).unwrap_err();
    let Error::Reason(r) = &e else { panic!("{e}") };
    assert!(r.code == 0x87 && r.reason == "as asked", "{e}");
    for subs in [
        vec![],
        vec![sub("a/#/b")],
        vec![Subscription { qos: 3, ..sub("a") }],
        vec![Subscription {
            retain_handling: 3,
            ..sub("a")
        }],
    ] {
        assert!(c.subscribe(&bg(), &subs).is_err(), "{subs:?}");
    }
    b.set(|s| s.no_suback = true);
    assert!(matches!(
        c.subscribe(&bg(), &[sub("x")]),
        Err(Error::Timeout(_))
    ));
    // A SUBACK of another count.
    let s = RawServer::new();
    let (mut c, mut raw) = raw_client(&s, cfg("", VERSION_311, "a"), &connack_ok(VERSION_311));
    let h = std::thread::spawn(move || {
        raw.next();
        raw.write(&[TYPE_SUBACK << 4, 3, 0, 1, 0]);
        raw
    });
    let e = c.subscribe(&bg(), &[sub("a"), sub("b")]).unwrap_err();
    assert!(e.to_string().contains("1 codes for 2"), "{e}");
    drop(h.join());
}

/// fit's `TestAcks`: PUBACK, PUBREC and PUBCOMP a client does not wait for.
#[test]
fn acks() {
    let s = RawServer::new();
    let (mut c, mut raw) = raw_client(&s, cfg("", 0, "a"), &connack_ok(VERSION_5));
    let d = c.send(&bg(), &msg("t", 2, b"")).unwrap().unwrap();
    let (_, body) = raw.next();
    let id = body[3..5].to_vec();
    // A PUBACK of a QoS 2 publish, and a PUBCOMP before the PUBREC, are let be.
    raw.write(&[&[TYPE_PUBACK << 4, 2][..], &id].concat());
    raw.write(&[&[TYPE_PUBCOMP << 4, 2][..], &id].concat());
    raw.write(&[&[TYPE_PUBREC << 4, 2][..], &id].concat());
    assert_eq!(
        pump_next(&mut c, &mut raw),
        (TYPE_PUBREL << 4 | 2, id.clone())
    );
    // A PUBREC again is answered PUBREL again; one of nothing, PUBREL of reason 0x92.
    raw.write(&[&[TYPE_PUBREC << 4, 2][..], &id].concat());
    assert_eq!(
        pump_next(&mut c, &mut raw),
        (TYPE_PUBREL << 4 | 2, id.clone())
    );
    raw.write(&[TYPE_PUBREC << 4, 2, 0x55, 0x55]);
    assert_eq!(
        pump_next(&mut c, &mut raw),
        (TYPE_PUBREL << 4 | 2, vec![0x55, 0x55, 0x92])
    );
    // PUBCOMP with a reason code and properties.
    raw.write(&[&[TYPE_PUBCOMP << 4, 4][..], &id, &[0, 0]].concat());
    c.wait(&bg(), d).unwrap();
    // PUBREC 0x80 ends a QoS 2 publish without PUBREL.
    let d = c.send(&bg(), &msg("t", 2, b"")).unwrap().unwrap();
    let (_, body) = raw.next();
    raw.write(&[&[TYPE_PUBREC << 4, 3][..], &body[3..5], &[0x80]].concat());
    let e = c.wait(&bg(), d).unwrap_err();
    assert!(
        e.to_string().contains("PUBREC 0x80 unspecified error"),
        "{e}"
    );
    // v3.1.1 PUBREL to a PUBREC of nothing has no reason code.
    assert_eq!(pubrel(VERSION_311, 1, 0x92).len(), 4);
}

fn publish_packet(flags: u8, body: &[u8]) -> Vec<u8> {
    packet(TYPE_PUBLISH << 4 | flags, body)
}

fn topic_then(t: &str, rest: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    append_string(&mut b, t);
    b.extend_from_slice(rest);
    b
}

/// fit's `TestBadPackets`: what the server sends that MQTT does not allow ends the connection,
/// with a DISCONNECT of its reason in MQTT 5.
#[test]
fn bad_packets() {
    for (i, (v, p, code, want)) in [
        (
            VERSION_5,
            vec![0x30, 0xFF, 0xFF, 0xFF, 0xFF, 0x01],
            0x81,
            "malformed",
        ),
        (
            VERSION_5,
            publish_packet(6, &topic_then("t", &[])),
            0x81,
            "QoS 3",
        ),
        (
            VERSION_5,
            publish_packet(2, &topic_then("t", &[0, 0, 0])),
            0x82,
            "identifier 0",
        ),
        (
            VERSION_5,
            publish_packet(0, &topic_then("+", &[0])),
            0x82,
            "wildcard",
        ),
        (
            VERSION_5,
            publish_packet(0, &topic_then("t", &[4, 0x0B, 1, 0x0B, 0])),
            0x82,
            "subscription identifier 0",
        ),
        (
            VERSION_5,
            publish_packet(0, &topic_then("t", &[1, 0x7E])),
            0x81,
            "malformed",
        ),
        (
            VERSION_5,
            publish_packet(0, &topic_then("t", &[5, 0x26, 0, 1, b'a', 0])),
            0x81,
            "malformed",
        ),
        (
            VERSION_5,
            publish_packet(0, &topic_then("t", &[2, 0x01])),
            0x81,
            "malformed",
        ),
        (
            VERSION_5,
            publish_packet(0, &topic_then("t\0", &[0])),
            0x81,
            "malformed",
        ),
        (
            VERSION_5,
            publish_packet(0, &[0, 5, b'a']),
            0x81,
            "malformed",
        ),
        (VERSION_5, vec![TYPE_PUBACK << 4, 1, 0], 0x81, "PUBACK"),
        (
            VERSION_5,
            vec![TYPE_PUBACK << 4, 5, 0, 1, 0, 1, 0],
            0x81,
            "PUBACK",
        ),
        (VERSION_5, vec![TYPE_PUBREL << 4, 2, 0, 1], 0x81, "PUBREL"),
        (VERSION_5, vec![TYPE_PUBREL << 4 | 2, 1, 0], 0x81, "PUBREL"),
        (
            VERSION_5,
            vec![TYPE_SUBACK << 4, 3, 0, 1, 0],
            0x81,
            "SUBACK",
        ),
        (VERSION_5, vec![TYPE_PINGRESP << 4 | 1, 0], 0x81, "flags"),
        (VERSION_5, vec![TYPE_CONNACK << 4, 2, 0, 0], 0x82, "CONNACK"),
        (VERSION_5, vec![TYPE_AUTH << 4, 0], 0x82, "AUTH"),
        (VERSION_311, vec![TYPE_DISCONNECT << 4, 0], 0, "DISCONNECT"),
        (
            VERSION_5,
            vec![TYPE_DISCONNECT << 4, 0],
            0,
            "DISCONNECT 0x00",
        ),
        (
            VERSION_5,
            vec![TYPE_DISCONNECT << 4, 5, 0x8B, 3, 0x1F, 0, 0],
            0,
            "server shutting down",
        ),
        (
            VERSION_5,
            vec![0x30, 0x80, 0x80, 0x80, 0x80],
            0x81,
            "malformed",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let s = RawServer::new();
        let (mut c, mut raw) = raw_client(&s, cfg("", v, "a"), &connack_ok(v));
        raw.write(&p);
        let e = done(&mut c);
        assert!(e.to_string().contains(want), "{i}: {e}");
        if code != 0 {
            let (first, body) = raw.next();
            assert!(
                first == TYPE_DISCONNECT << 4 && body[0] == code,
                "{i}: {first:x} {body:x?}"
            );
        }
    }
}

/// fit's `TestPacketSizes`: a packet past `max_packet_size` ends the connection; one at it does
/// not.
#[test]
fn packet_sizes() {
    for v in VERSIONS {
        let s = RawServer::new();
        let (mut c, mut raw) = raw_client(
            &s,
            Config {
                max_packet_size: 64,
                ..cfg("", v, "a")
            },
            &connack_ok(v),
        );
        let mut body = Vec::new();
        append_string(&mut body, "t");
        if v == VERSION_5 {
            body.push(0);
        }
        let ok = packet(
            TYPE_PUBLISH << 4,
            &[&body[..], &vec![0; 62 - body.len()]].concat(),
        );
        assert_eq!(ok.len(), 64);
        raw.write(&ok);
        next(&mut c);
        raw.write(&packet(
            TYPE_PUBLISH << 4,
            &[&body[..], &vec![0; 63 - body.len()]].concat(),
        ));
        assert!(matches!(done(&mut c), Error::PacketTooLarge(_)));
        if v == VERSION_5 {
            let (first, b) = raw.next();
            assert!(
                first == TYPE_DISCONNECT << 4 && b[0] == 0x95,
                "{first:x} {b:x?}"
            );
        }
    }
}

/// fit's `TestDialErrors`: no answer, another answer, a malformed CONNACK, the context done.
#[test]
fn dial_errors() {
    let s = RawServer::new();
    let try_with = |c: Config, ctx: Ctx, answer: Option<&[u8]>| -> Error {
        let c = Config {
            address: s.addr(),
            client_id: "a".into(),
            ..c
        };
        let h = std::thread::spawn(move || Client::dial(&net(), c, &ctx));
        let raw = s.accept(answer);
        if answer.is_some() {
            raw.close();
        }
        let e = h.join().unwrap().unwrap_err();
        drop(raw);
        e
    };
    try_with(
        Config {
            timeout: Duration::from_millis(50),
            ..Config::default()
        },
        Ctx::new(),
        None,
    );
    let ctx = Ctx::new();
    let cancel = ctx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        cancel.cancel();
    });
    assert_eq!(try_with(Config::default(), ctx, None), Error::Stopped);
    for answer in [
        vec![TYPE_PINGRESP << 4, 0],
        vec![TYPE_CONNACK << 4, 1, 0],
        vec![TYPE_CONNACK << 4, 2, 2, 0],
        vec![TYPE_CONNACK << 4, 3, 0, 0, 0],
        vec![],
    ] {
        let (v, a) = if answer.len() == 5 {
            // Version 5, no properties.
            (VERSION_5, vec![TYPE_CONNACK << 4, 2, 0, 0])
        } else {
            (VERSION_311, answer.clone())
        };
        try_with(
            Config {
                version: v,
                ..Config::default()
            },
            Ctx::new(),
            Some(&a),
        );
    }
}

fn temp_file(name: &str, data: &[u8]) -> String {
    let p = std::env::temp_dir().join(format!("akit-mqtt-{}-{name}", crate::random_hex(6)));
    std::fs::write(&p, data).unwrap();
    p.to_string_lossy().into_owned()
}

/// fit's `TestTLS`: connects over TLS, the server's certificate checked.
#[test]
fn tls() {
    use akio::tls::{Certificate, PrivateKey, ServerConfig};
    use std::io::{BufReader, Write as _};
    let (cert, key) = akio_x509::generate_simple_self_signed(["mqtt.test"]).unwrap();
    let cert_pem = cert.to_pem();
    let chain = Certificate::from_pem(cert_pem.as_bytes()).unwrap();
    let k = PrivateKey::from_pem(key.to_pkcs8_pem().as_bytes()).unwrap();
    let scfg = ServerConfig::builder(chain, k).build().unwrap();
    let ln = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for nc in ln.incoming() {
            let Ok(nc) = nc else { return };
            let scfg = scfg.clone();
            std::thread::spawn(move || {
                let mut t = akio::tls::stream::Stream::server(&scfg, nc);
                let Ok((first, _)) = read_packet(&mut t, 1 << 20) else {
                    return;
                };
                assert_eq!(first, TYPE_CONNECT << 4);
                let _ = t.write_all(&connack_ok(VERSION_5));
                let Ok((_, body)) = read_packet(&mut t, 1 << 20) else {
                    return;
                };
                let _ = t.write_all(&[TYPE_SUBACK << 4, 4, body[0], body[1], 0, 0]);
                let mut r = BufReader::new(t);
                while read_packet(&mut r, 1 << 20).is_ok() {}
            });
        }
    });
    let ca = temp_file("ca.pem", cert_pem.as_bytes());
    let tc = akit_sync_net::tls_config(&akit_sync_net::TlsFiles {
        ca_file: ca.clone(),
        ..akit_sync_net::TlsFiles::default()
    })
    .unwrap();
    let mut c = dial(Config {
        tls: Some(tc.clone()),
        server_name: "mqtt.test".into(),
        ..cfg(&addr, 0, "a")
    });
    c.subscribe(&bg(), &[sub("t")]).unwrap();
    let e = try_dial(Config {
        tls: Some(tc),
        ..cfg(&addr, 0, "a")
    })
    .unwrap_err();
    assert!(e.to_string().contains("TLS"), "{e}");
    let _ = std::fs::remove_file(ca);
}

/// fit's `TestCloseDisconnects`: `close` sends DISCONNECT, normal; a takeover closes the old
/// connection.
#[test]
fn close_disconnects() {
    for v in VERSIONS {
        let b = Broker::new();
        let mut c = dial(cfg(&b.addr(), v, "a"));
        let conn = b.wait_conn();
        c.close();
        assert_eq!(conn.disconnect(), Some(0));
    }
    let b = Broker::new();
    let mut c = dial(cfg(&b.addr(), 0, "a"));
    let _c2 = dial(cfg(&b.addr(), 0, "a"));
    assert_ne!(done(&mut c), Error::Closed);
}

/// fit's `TestPacketIDs`: identifiers skip those in use, wrap past 65535, and run out.
#[test]
fn packet_ids() {
    let b = Broker::new();
    let mut c = dial(Config {
        max_inflight: 1 << 20,
        ..cfg(&b.addr(), 0, "a")
    });
    c.hold_ids([1]);
    c.hold_request(2);
    assert_eq!(c.alloc_id().unwrap(), 3);
    c.set_next_id(65535);
    assert_eq!(c.alloc_id().unwrap(), 3);
    c.hold_ids(0..=u16::MAX);
    assert!(c.alloc_id().is_err());
    // The same on send and subscribe.
    assert!(c.send(&bg(), &msg("t", 1, b"")).is_err());
    c.clear_ids();
    c.hold_ids(0..=u16::MAX);
    assert!(c.subscribe(&bg(), &[sub("t")]).is_err());
    c.clear_ids();
}

/// fit's `TestSendAfterFail`: a send after the connection failed takes no room.
#[test]
fn send_after_fail() {
    let b = Broker::new();
    let mut c = dial(cfg(&b.addr(), 0, "a"));
    c.set_err(Some(Error::other("gone")));
    let e = c.send(&bg(), &msg("t", 1, b"")).unwrap_err();
    assert_eq!(e.to_string(), "gone");
    assert_eq!(c.inflight(), 0);
    c.set_err(None);
}

/// fit's `TestTopics`: matching (the names and filters are akit-config's tests).
#[test]
fn topics() {
    for (f, t, ok) in [
        ("a/b", "a/b", true),
        ("a/+", "a/b", true),
        ("a/+", "a/b/c", false),
        ("a/#", "a", true),
        ("a/#", "a/b/c", true),
        ("#", "a/b", true),
        ("#", "$SYS/a", false),
        ("+/a", "$SYS/a", false),
        ("$SYS/#", "$SYS/a", true),
        ("+/+", "/x", true),
        ("a/b", "a", false),
        ("a", "a/b", false),
        ("$share/g/a/+", "a/b", true),
        ("a/b/c", "a/x/c", false),
    ] {
        assert_eq!(match_topic(f, t), ok, "{f:?} {t:?}");
    }
    assert!(valid_topic_name("a").is_ok() && valid_topic_name("a/#").is_err());
    assert!(valid_topic_filter("a/#").is_ok() && valid_topic_filter("a/#/b").is_err());
}

/// fit's `TestProps`: every property MQTT 5 has, the ones kept and the ones let go.
#[test]
fn props() {
    let mut w = PropsWriter::default();
    w.byte(PROP_PAYLOAD_FORMAT, 1);
    w.u32(PROP_MESSAGE_EXPIRY, 5);
    w.str(PROP_CONTENT_TYPE, "c");
    w.str(PROP_RESPONSE_TOPIC, "r");
    w.bin(PROP_CORRELATION_DATA, &[9]);
    w.varint(PROP_SUBSCRIPTION_ID, 268_435_455);
    w.u32(PROP_SESSION_EXPIRY, 6);
    w.str(PROP_ASSIGNED_CLIENT_ID, "id");
    w.u16(PROP_SERVER_KEEP_ALIVE, 7);
    w.str(PROP_AUTH_METHOD, "m");
    w.bin(PROP_AUTH_DATA, &[1]);
    w.byte(PROP_REQUEST_PROBLEM_INFO, 1);
    w.u32(PROP_WILL_DELAY, 1);
    w.byte(PROP_REQUEST_RESP_INFO, 1);
    w.str(PROP_RESPONSE_INFO, "i");
    w.str(PROP_SERVER_REFERENCE, "s");
    w.str(PROP_REASON_STRING, "why");
    w.u16(PROP_RECEIVE_MAXIMUM, 8);
    w.u16(PROP_TOPIC_ALIAS_MAXIMUM, 9);
    w.u16(PROP_TOPIC_ALIAS, 10);
    w.byte(PROP_MAXIMUM_QOS, 1);
    w.byte(PROP_RETAIN_AVAILABLE, 0);
    w.user(&[UserProperty::new("k", "v")]);
    w.u32(PROP_MAXIMUM_PACKET_SIZE, 11);
    w.byte(PROP_WILDCARD_AVAILABLE, 1);
    w.byte(PROP_SUB_ID_AVAILABLE, 1);
    w.byte(PROP_SHARED_AVAILABLE, 1);
    let mut b = Vec::new();
    w.append_to(&mut b);
    let mut r = Reader::new(&b);
    let p = r.props();
    assert!(!r.bad && r.left() == 0);
    let want = Props {
        payload_utf8: true,
        expiry: Some(5),
        content_type: "c".into(),
        response_topic: "r".into(),
        correlation: Some(vec![9]),
        sub_ids: vec![268_435_455],
        session_expiry: 6,
        assigned_id: "id".into(),
        server_keep_alive: Some(7),
        reason: "why".into(),
        receive_max: 8,
        alias_max: 9,
        alias: 10,
        max_qos: Some(1),
        retain_available: Some(0),
        sub_ids_available: Some(1),
        max_packet: 11,
        user: vec![UserProperty::new("k", "v")],
        auth_method: "m".into(),
        auth_data: Some(vec![1]),
        will_delay: 1,
    };
    assert_eq!(p, want);
    // Lengths that overrun.
    for b in [&[5u8, 1][..], &[0x80, 0x80, 0x80, 0x80, 1], &[2, 0x01], &[]] {
        let mut r = Reader::new(b);
        r.props();
        assert!(r.bad, "{b:x?} read");
    }
    let mut r = Reader::new(&[0, 3, b'a']);
    assert!(r.binary().is_none() && r.bad);
    let mut r = Reader::new(&[1]);
    assert!(r.u32() == 0 && r.u16() == 0 && r.bad);
    assert_eq!(type_name(TYPE_AUTH), "AUTH");
}

/// fit's `TestReadPacket`: packets cut short.
#[test]
fn read_packet_cut() {
    for b in [&[][..], &[0x30], &[0x30, 0x80], &[0x30, 2, 0]] {
        let s = RawServer::new();
        let (mut c, mut raw) = raw_client(&s, cfg("", 0, "a"), &connack_ok(VERSION_5));
        raw.write(b);
        raw.close();
        let e = done(&mut c);
        assert!(e.to_string().contains("closed"), "{b:x?}: {e}");
    }
}

/// fit's `TestLostWhileWaiting`: a subscribe waiting for its SUBACK, and messages not taken,
/// end with the connection.
#[test]
fn lost_while_waiting() {
    let b = Broker::new();
    b.set(|s| s.no_suback = true);
    let mut c = dial(cfg(&b.addr(), 0, "b"));
    let conn = b.wait_conn();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        conn.cut();
    });
    assert!(c.subscribe(&bg(), &[sub("t")]).is_err());
    let s = RawServer::new();
    let (mut c, mut raw) = raw_client(
        &s,
        Config {
            receive_maximum: 1,
            ..cfg("", 0, "a")
        },
        &connack_ok(VERSION_5),
    );
    for _ in 0..3 {
        raw.write(&publish_packet(0, &topic_then("t", &[0])));
    }
    std::thread::sleep(Duration::from_millis(20));
    c.close();
    assert_eq!(c.err(), Some(&Error::Closed));
}

/// fit's `TestUnsubscribe`: a filter unsubscribed stops delivering, the others go on; version 5
/// says which filters had no subscription, and which the server refused.
#[test]
fn unsubscribe() {
    for v in VERSIONS {
        let b = Broker::new();
        let mut s = dial(cfg(&b.addr(), v, "sub"));
        s.subscribe(
            &bg(),
            &[
                Subscription {
                    qos: 1,
                    ..sub("a/+")
                },
                Subscription {
                    qos: 1,
                    ..sub("b/#")
                },
            ],
        )
        .unwrap();
        let codes = s.unsubscribe(&bg(), &["b/#".into(), "c".into()]).unwrap();
        let want: &[u8] = if v == VERSION_311 {
            &[0, 0]
        } else {
            &[0, 0x11]
        };
        assert_eq!(codes, want);
        let mut p = dial(Config {
            clean_start: true,
            ..cfg(&b.addr(), v, "")
        });
        for t in ["b/x", "a/1"] {
            p.publish(&bg(), &msg(t, 1, b"")).unwrap();
        }
        assert_eq!(next(&mut s).topic, "a/1");
        b.set(|st| {
            st.deny_unsub.insert("a/+".to_owned());
        });
        let r = s.unsubscribe(&bg(), &["a/+".into()]);
        if v == VERSION_5 {
            let Err(Error::Reason(r)) = r else {
                panic!("{r:?}")
            };
            assert!(r.packet == "UNSUBACK" && r.code == 0x87);
        }
    }
}

/// fit's `TestUnsubscribeErrors`: what cannot be unsubscribed, answers of the wrong kind or
/// count, and an answer that does not come.
#[test]
fn unsubscribe_errors() {
    let b = Broker::new();
    let mut c = dial(Config {
        timeout: Duration::from_millis(100),
        ..cfg(&b.addr(), 0, "a")
    });
    assert!(c.unsubscribe(&bg(), &[]).is_err());
    assert!(c.unsubscribe(&bg(), &["a/#/b".into()]).is_err());
    b.set(|s| s.unsub_codes = Some(vec![0, 0]));
    let e = c.unsubscribe(&bg(), &["a".into()]).unwrap_err();
    assert!(e.to_string().contains("2 codes for 1"), "{e}");
    for v in VERSIONS {
        b.set(|s| {
            s.unsub_codes = Some(vec![0]);
            s.unsub_as = TYPE_SUBACK;
        });
        let mut w = dial(cfg(&b.addr(), v, "w"));
        let e = w.unsubscribe(&bg(), &["a".into()]).unwrap_err();
        assert!(e.to_string().contains("answered with SUBACK"), "{e}");
    }
    b.set(|s| {
        s.unsub_as = 0;
        s.unsub_codes = None;
        s.no_unsuback = true;
    });
    assert!(matches!(
        c.unsubscribe(&bg(), &["a".into()]),
        Err(Error::Timeout(_))
    ));
    b.set(|s| {
        s.unsub_codes = Some(vec![]);
        s.no_unsuback = false;
    });
    assert!(c.unsubscribe(&bg(), &["a".into()]).is_err());
    assert!(
        matches!(c.err(), Some(Error::Malformed(_))),
        "{:?}",
        c.err()
    );
    assert!(c.unsubscribe(&bg(), &["a".into()]).is_err());
}

/// fit's `TestWill`: a connection lost publishes its will, with its QoS, retain flag and
/// version 5's properties and delay; `close` does not.
#[test]
fn will() {
    for v in VERSIONS {
        let b = Broker::new();
        let mut s = dial(cfg(&b.addr(), v, "sub"));
        s.subscribe(
            &bg(),
            &[Subscription {
                qos: 2,
                ..sub("will/#")
            }],
        )
        .unwrap();
        let will = Will {
            message: Message {
                retain: true,
                payload_utf8: true,
                message_expiry: Duration::from_secs(60),
                content_type: "text/plain".into(),
                response_topic: "r".into(),
                correlation_data: Some(vec![1]),
                user_properties: vec![UserProperty::new("k", "v")],
                ..msg("will/a", 1, b"gone")
            },
            delay: Duration::from_millis(1500),
        };
        b.wait_conn();
        let _a = dial(Config {
            will: Some(will.clone()),
            ..cfg(&b.addr(), v, "a")
        });
        let conn = b.wait_conn();
        conn.cut();
        let m = next(&mut s);
        assert!(
            m.topic == "will/a" && m.payload == b"gone" && m.qos == 1 && m.retain,
            "{m:?}"
        );
        if v == VERSION_5 {
            assert!(
                m.content_type == "text/plain"
                    && m.payload_utf8
                    && m.response_topic == "r"
                    && m.correlation_data == Some(vec![1])
                    && m.user_properties == will.message.user_properties
                    && m.message_expiry == Duration::from_secs(60),
                "{m:?}"
            );
        }
        let want = if v == VERSION_5 {
            Duration::from_secs(2)
        } else {
            Duration::ZERO
        };
        assert_eq!(conn.will_delay(), Some(want));
        s.ack(&m).unwrap();
        let mut c2 = dial(Config {
            will: Some(Will {
                message: msg("will/b", 0, b""),
                delay: Duration::ZERO,
            }),
            ..cfg(&b.addr(), v, "b")
        });
        c2.close();
        none(&mut s);
    }
}

/// fit's `TestWillErrors`: a will CONNECT cannot carry fails before connecting.
#[test]
fn will_errors() {
    for w in [
        Will::default(),
        Will {
            message: msg("a/+", 0, b""),
            ..Will::default()
        },
        Will {
            message: msg("a", 3, b""),
            ..Will::default()
        },
        Will {
            message: msg("a", 0, &[0; 70000]),
            ..Will::default()
        },
    ] {
        let e = try_dial(Config {
            will: Some(w),
            ..cfg("127.0.0.1:1", 0, "a")
        })
        .unwrap_err();
        assert!(!e.to_string().contains("connect to"), "{e}");
    }
}

/// fit's `TestSCRAMVectors`: the exchanges of RFC 5802 (SHA-1) and RFC 7677 (SHA-256).
#[test]
fn scram_vectors() {
    for (method, nonce, first, fin, server) in [
        (
            SCRAM_SHA1,
            "fyko+d2lbbFgONRv9qkxdawL",
            "r=fyko+d2lbbFgONRv9qkxdawL3rfcNHYJY1ZVvWVs7j,s=QSXCR+Q6sek8bf92,i=4096",
            "c=biws,r=fyko+d2lbbFgONRv9qkxdawL3rfcNHYJY1ZVvWVs7j,p=v0X8v3Bz2T0CJGbJQyF0X+HI4Ts=",
            "v=rmF9pqV8S7suAoZWja4dJRkFsKQ=",
        ),
        (
            SCRAM_SHA256,
            "rOprNGfwEbeRWgbNEkqO",
            "r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096",
            "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ=",
            "v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=",
        ),
    ] {
        let a = scram(method, "user", "pencil").unwrap().with_nonce(nonce);
        assert_eq!(a.method(), method);
        let (mut x, data) = a.start().unwrap();
        assert_eq!(data.unwrap(), format!("n,,n=user,r={nonce}").into_bytes());
        assert_eq!(
            String::from_utf8(x.next(first.as_bytes()).unwrap()).unwrap(),
            fin
        );
        x.done(server.as_bytes()).unwrap();
        assert!(x.done(b"v=AAAA").is_err());
    }
}

/// fit's `TestSCRAMErrors`: the methods and users `scram` refuses, and server messages an
/// exchange refuses.
#[test]
fn scram_errors() {
    assert!(scram("SCRAM-MD5", "u", "p").is_err());
    assert!(scram(SCRAM_SHA512, "", "p").is_err());
    let a = scram(SCRAM_SHA512, "a=b,c", "p").unwrap().with_nonce("abc");
    let (mut x, data) = a.start().unwrap();
    assert_eq!(data.unwrap(), b"n,,n=a=3Db=2Cc,r=abc");
    assert!(matches!(x.done(b"v="), Err(Error::Scram(_))));
    for m in [
        "",
        "r",
        "e=other-error",
        "r=abcd,s=c2FsdA==,i=1,m=ext",
        "r=xyz1,s=c2FsdA==,i=1",
        "r=abc,s=c2FsdA==,i=1",
        "r=abcd,s=!,i=1",
        "r=abcd,i=1",
        "r=abcd,s=c2FsdA==,i=x",
        "r=abcd,s=c2FsdA==,i=0",
        "r=abcd,s=c2FsdA==,i=99999999",
    ] {
        assert!(
            matches!(x.next(m.as_bytes()), Err(Error::Scram(_))),
            "{m:?}"
        );
    }
    x.next(b"r=abcd,s=c2FsdA==,i=2,r=ignored").unwrap();
    assert!(x.next(b"r=abcd,s=c2FsdA==,i=2").is_err());
    for m in ["e=invalid-proof", "x=1", "v=!!"] {
        assert!(
            matches!(x.done(m.as_bytes()), Err(Error::Scram(_))),
            "{m:?}"
        );
    }
}

/// fit's `TestEnhancedAuth`: SCRAM with the fake broker, and re-authentication; a wrong
/// password, a server that does not know it, and a method it does not take are refused.
#[test]
fn enhanced_auth() {
    let b = Broker::new();
    b.set(|s| s.scram = Some(HashMap::from([("u".to_owned(), "pw".to_owned())])));
    for m in [SCRAM_SHA1, SCRAM_SHA256, SCRAM_SHA512] {
        let a = scram(m, "u", "pw").unwrap();
        let mut c = dial(Config {
            username: "u".into(),
            auth: Some(Arc::new(a)),
            ..cfg(&b.addr(), 0, "a")
        });
        c.reauthenticate(&bg()).unwrap();
        c.subscribe(&bg(), &[sub("t")]).unwrap();
        c.close();
    }
    let auth = |pw: &str| -> Option<Arc<dyn Authenticator>> {
        Some(Arc::new(scram(SCRAM_SHA256, "u", pw).unwrap()))
    };
    let e = try_dial(Config {
        auth: auth("no"),
        ..cfg(&b.addr(), 0, "a")
    })
    .unwrap_err();
    let Error::Connect(ce) = &e else {
        panic!("{e}")
    };
    assert!(ce.code == 0x87 && ce.auth());
    b.set(|s| s.bad_sig = true);
    let e = try_dial(Config {
        auth: auth("pw"),
        ..cfg(&b.addr(), 0, "a")
    })
    .unwrap_err();
    assert!(
        matches!(e, Error::Scram(_)) && e.to_string().contains("authenticate with"),
        "{e}"
    );
    b.set(|s| {
        s.bad_sig = false;
        s.no_final = true;
    });
    let e = try_dial(Config {
        auth: auth("pw"),
        ..cfg(&b.addr(), 0, "a")
    })
    .unwrap_err();
    assert!(matches!(e, Error::Scram(_)), "{e}");
    b.set(|s| {
        s.no_final = false;
        s.scram = None;
    });
    let e = try_dial(Config {
        auth: auth("pw"),
        ..cfg(&b.addr(), 0, "a")
    })
    .unwrap_err();
    assert!(matches!(&e, Error::Connect(c) if c.code == 0x8C), "{e}");
    let e = try_dial(Config {
        auth: auth("pw"),
        ..cfg(&b.addr(), VERSION_311, "a")
    })
    .unwrap_err();
    assert!(!e.to_string().contains("connect to"), "{e}");
    let e = try_dial(Config {
        auth: Some(Arc::new(FailAuth)),
        ..cfg(&b.addr(), 0, "a")
    })
    .unwrap_err();
    assert_eq!(e.to_string(), "no start");
}

/// An authenticator that cannot start.
#[derive(Debug)]
struct FailAuth;

impl Authenticator for FailAuth {
    fn method(&self) -> &str {
        "FAIL"
    }

    fn start(&self) -> Result<Started, Error> {
        Err(Error::other("no start"))
    }
}

/// An authenticator whose first start works, and the next fail.
#[derive(Debug)]
struct OnceAuth(Scram, std::sync::atomic::AtomicU32);

impl Authenticator for OnceAuth {
    fn method(&self) -> &str {
        self.0.method()
    }

    fn start(&self) -> Result<Started, Error> {
        if self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 {
            return Err(Error::other("no start"));
        }
        self.0.start()
    }
}

/// fit's `TestReauthErrors`: re-authentication without a method, two at once, one that does not
/// finish, a server's refusal, and one the server's checks fail.
#[test]
fn reauth_errors() {
    let b = Broker::new();
    b.set(|s| s.scram = Some(HashMap::from([("u".to_owned(), "pw".to_owned())])));
    let mut plain = dial(cfg(&b.addr(), 0, "p"));
    assert!(plain.reauthenticate(&bg()).is_err());
    let a: Arc<dyn Authenticator> = Arc::new(scram(SCRAM_SHA256, "u", "pw").unwrap());
    let mut c = dial(Config {
        auth: Some(Arc::clone(&a)),
        timeout: Duration::from_millis(100),
        ..cfg(&b.addr(), 0, "a")
    });
    b.set(|s| s.hold_reauth = true);
    assert!(matches!(c.reauthenticate(&bg()), Err(Error::Timeout(_))));
    let e = c.reauthenticate(&bg()).unwrap_err();
    assert!(e.to_string().contains("under way"), "{e}");
    c.close();
    assert_eq!(c.reauthenticate(&bg()), Err(Error::Closed));
    // The password changed: the server's DISCONNECT ends the connection.
    b.set(|s| s.hold_reauth = false);
    let mut c = dial(Config {
        auth: Some(Arc::clone(&a)),
        ..cfg(&b.addr(), 0, "a")
    });
    b.set(|s| s.scram = Some(HashMap::from([("u".to_owned(), "new".to_owned())])));
    assert!(matches!(c.reauthenticate(&bg()), Err(Error::Reason(r)) if r.code == 0x87));
    b.set(|s| s.scram = Some(HashMap::from([("u".to_owned(), "pw".to_owned())])));
    let mut c = dial(Config {
        auth: Some(Arc::clone(&a)),
        ..cfg(&b.addr(), 0, "a")
    });
    b.set(|s| s.bad_sig = true);
    assert!(matches!(c.reauthenticate(&bg()), Err(Error::Scram(_))));
    b.set(|s| s.bad_sig = false);
    let mut c = dial(Config {
        auth: Some(Arc::new(OnceAuth(
            scram(SCRAM_SHA256, "u", "pw").unwrap(),
            0.into(),
        ))),
        ..cfg(&b.addr(), 0, "a")
    });
    assert_eq!(c.reauthenticate(&bg()).unwrap_err().to_string(), "no start");
}

/// The authenticator of the raw server's tests: its data is "1", "2", and it takes "ok" as the
/// end.
#[derive(Debug)]
struct RawAuth;

#[derive(Debug)]
struct RawExchange;

impl Authenticator for RawAuth {
    fn method(&self) -> &str {
        "RAW"
    }

    fn start(&self) -> Result<Started, Error> {
        Ok((Box::new(RawExchange), None))
    }
}

impl AuthExchange for RawExchange {
    fn next(&mut self, data: &[u8]) -> Result<Vec<u8>, Error> {
        if data == b"bad" {
            return Err(Error::other("bad step"));
        }
        Ok(b"2".to_vec())
    }

    fn done(&mut self, data: &[u8]) -> Result<(), Error> {
        if data == b"ok" {
            Ok(())
        } else {
            Err(Error::other("not ok"))
        }
    }
}

fn raw_auth(code: u8, method: &str, data: &str) -> Vec<u8> {
    auth_packet(code, method, Some(data.as_bytes()))
}

fn raw_ok(data: &str) -> Vec<u8> {
    let mut w = PropsWriter::default();
    w.str(PROP_AUTH_METHOD, "RAW");
    w.bin(PROP_AUTH_DATA, data.as_bytes());
    let mut b = vec![0, 0];
    w.append_to(&mut b);
    packet(TYPE_CONNACK << 4, &b)
}

fn raw_auth_cfg(addr: &str, v: u8) -> Config {
    Config {
        auth: Some(Arc::new(RawAuth)),
        ..cfg(addr, v, "a")
    }
}

/// fit's `TestAuthFlow`: the AUTH exchanges from a raw server: CONNECT's, with an AUTH of the
/// wrong code, method or shape, and a re-authentication's.
#[test]
fn auth_flow() {
    for (answer, want) in [
        (raw_auth(0x00, "RAW", ""), "not continue"),
        (raw_auth(0x18, "OTHER", ""), "not continue"),
        (raw_auth(0x18, "RAW", "bad"), "bad step"),
        (packet(TYPE_AUTH << 4, &[0x18, 9]), "malformed"),
        (packet(TYPE_AUTH << 4, &[]), "not continue"),
        (raw_ok("no"), "not ok"),
    ] {
        let s = RawServer::new();
        let c = raw_auth_cfg(&s.addr(), VERSION_5);
        let h = std::thread::spawn(move || try_dial(c));
        let raw = s.accept(Some(&answer));
        let e = h.join().unwrap().unwrap_err();
        assert!(e.to_string().contains(want), "{answer:x?}: {e}");
        raw.close();
    }
    // A whole exchange, then a re-authentication of two steps.
    let s = RawServer::new();
    let c = raw_auth_cfg(&s.addr(), VERSION_5);
    let h = std::thread::spawn(move || try_dial(c));
    let mut raw = s.accept(Some(&raw_auth(0x18, "RAW", "1")));
    let (first, body) = raw.next();
    assert_eq!(first, TYPE_AUTH << 4);
    let (code, p) = auth_of(&body).unwrap();
    assert!(code == 0x18 && p.auth_data == Some(b"2".to_vec()) && p.auth_method == "RAW");
    raw.write(&raw_ok("ok"));
    let mut c = h.join().unwrap().unwrap();
    let h = std::thread::spawn(move || {
        let (first, body) = raw.next();
        assert!(first == TYPE_AUTH << 4 && body[0] == 0x19);
        raw.write(&raw_auth(0x18, "RAW", "1"));
        assert_eq!(raw.next().0, TYPE_AUTH << 4);
        raw.write(&raw_auth(0x00, "RAW", "ok"));
        raw
    });
    c.reauthenticate(&bg()).unwrap();
    drop(h.join());
    // AUTH no re-authentication asked for, of a code a server does not send, malformed, a step
    // that fails: each ends the connection.
    for (reauth, answer, code) in [
        (false, raw_auth(0x18, "RAW", ""), 0x82),
        (true, raw_auth(0x19, "RAW", ""), 0x82),
        (true, packet(TYPE_AUTH << 4, &[0x18, 9]), 0x81),
        (true, raw_auth(0x18, "RAW", "bad"), 0x80),
    ] {
        let s = RawServer::new();
        let c = raw_auth_cfg(&s.addr(), VERSION_5);
        let h = std::thread::spawn(move || try_dial(c));
        let mut raw = s.accept(None);
        raw.write(&raw_auth(0x18, "RAW", "1"));
        raw.next();
        raw.write(&raw_ok("ok"));
        let mut c = h.join().unwrap().unwrap();
        let h = std::thread::spawn(move || {
            if reauth {
                raw.next();
            }
            raw.write(&answer);
            let (first, body) = raw.next();
            (first, body)
        });
        if reauth {
            assert!(c.reauthenticate(&bg()).is_err());
        } else {
            done(&mut c);
        }
        let (first, body) = h.join().unwrap();
        assert!(
            first == TYPE_DISCONNECT << 4 && body[0] == code,
            "{first:x} {body:x?}"
        );
    }
    // A 3.1.1 server that sends AUTH.
    let s = RawServer::new();
    let (mut c, mut raw) = raw_client(&s, cfg("", VERSION_311, "a"), &connack_ok(VERSION_311));
    raw.write(&raw_auth(0x18, "RAW", ""));
    assert!(done(&mut c).to_string().contains("AUTH"));
}

/// fit's `TestSubscriptionIDs`: a subscription's identifier rides in its SUBSCRIBE, and the
/// server puts those of the subscriptions a message matches on it; a subscription subscribed to
/// again takes its new one, or none.
#[test]
fn subscription_ids() {
    let b = Broker::new();
    let mut s = dial(cfg(&b.addr(), 0, "sub"));
    assert!(s.subscription_ids_available());
    for x in [
        Subscription {
            qos: 1,
            id: 7,
            ..sub("a/+")
        },
        Subscription {
            qos: 1,
            id: MAX_SUBSCRIPTION_ID,
            ..sub("a/#")
        },
        Subscription { qos: 1, ..sub("b") },
    ] {
        s.subscribe(&bg(), &[x]).unwrap();
    }
    let mut p = dial(Config {
        clean_start: true,
        ..cfg(&b.addr(), 0, "")
    });
    let mut publish = |s: &mut Client, t: &str| -> Message {
        p.publish(&bg(), &msg(t, 1, b"")).unwrap();
        let m = next(s);
        s.ack(&m).unwrap();
        m
    };
    assert_eq!(
        publish(&mut s, "a/1").subscription_ids,
        [7, MAX_SUBSCRIPTION_ID]
    );
    assert!(publish(&mut s, "b").subscription_ids.is_empty());
    // Two filters of one identifier, in one SUBSCRIBE; a/# again, without.
    s.subscribe(
        &bg(),
        &[
            Subscription {
                qos: 1,
                id: 8,
                ..sub("a/+")
            },
            Subscription {
                qos: 1,
                id: 8,
                ..sub("b")
            },
        ],
    )
    .unwrap();
    s.subscribe(
        &bg(),
        &[Subscription {
            qos: 1,
            ..sub("a/#")
        }],
    )
    .unwrap();
    assert_eq!(publish(&mut s, "a/1").subscription_ids, [8]);
    assert_eq!(publish(&mut s, "b").subscription_ids, [8]);
    for subs in [
        vec![
            Subscription { id: 1, ..sub("x") },
            Subscription { id: 2, ..sub("y") },
        ],
        vec![Subscription {
            id: MAX_SUBSCRIPTION_ID + 1,
            ..sub("x")
        }],
        vec![sub("x"), Subscription { id: 1, ..sub("y") }],
    ] {
        let e = s.subscribe(&bg(), &subs).unwrap_err();
        assert!(e.to_string().contains("identifier"), "{subs:?}: {e}");
    }
    // Neither 3.1.1 nor a server whose CONNACK says no takes them.
    let sub3 = dial(cfg(&b.addr(), VERSION_311, "sub3"));
    b.set(|st| {
        st.connack = Some(Arc::new(|w: &mut PropsWriter| {
            w.byte(PROP_SUB_ID_AVAILABLE, 0);
        }));
    });
    let no = dial(cfg(&b.addr(), 0, "no"));
    for mut c in [sub3, no] {
        assert!(!c.subscription_ids_available());
        assert!(matches!(
            c.subscribe(&bg(), &[Subscription { id: 1, ..sub("x") }]),
            Err(Error::NotSupported(_))
        ));
        c.subscribe(&bg(), &[sub("x")]).unwrap();
    }
    b.set(|st| {
        st.connack = Some(Arc::new(|w: &mut PropsWriter| {
            w.byte(PROP_SUB_ID_AVAILABLE, 1);
        }));
    });
    assert!(dial(cfg(&b.addr(), 0, "yes")).subscription_ids_available());
}
