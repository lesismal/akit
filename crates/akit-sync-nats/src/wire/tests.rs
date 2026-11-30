//! fit's `sync/nats/wire` tests, ported, against the in-process server over loopback TCP. The
//! client is driven by its owner, so a responder or a second party runs on a client of its own.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic
)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use akio_crypto::base64::URL_SAFE_NO_PAD;
use akit_sync::Ctx;
use akit_sync_net::Net;

use super::fake::{Action, Options, Server, eventually};
use super::{
    Client, Config, ConsumerConfig, ERR_CONSUMER_NOT_FOUND, ERR_STREAM_NOT_FOUND, Error, Event,
    FetchRequest, KeyPair, MAX_LINE, StreamConfig, header_get, parse_meta, seed_of,
};

fn net() -> Net {
    Net::own().unwrap()
}

fn cfg(addrs: &[String]) -> Config {
    Config {
        servers: addrs.to_vec(),
        dial_timeout: Duration::from_secs(2),
        reconnect_wait: Duration::from_millis(10),
        ..Config::default()
    }
}

fn dial(n: &Net, c: Config) -> Client {
    Client::dial(n, c, &Ctx::new()).unwrap()
}

/// The next message of a subscription, through wakes.
fn next_msg(c: &mut Client) -> (u64, super::Msg) {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(Instant::now() < until, "no message");
        if let Event::Msg(sid, m) = c.next(&Ctx::new()).unwrap() {
            return (sid, m);
        }
    }
}

fn jwt_of(kp: &KeyPair) -> String {
    format!(
        "{}.{}.sig",
        URL_SAFE_NO_PAD.encode(br#"{"alg":"ed25519-nkey"}"#),
        URL_SAFE_NO_PAD.encode(format!(r#"{{"sub":"{}"}}"#, kp.public()).as_bytes())
    )
}

#[test]
fn auth() {
    let kp = KeyPair::parse_seed(&seed_of(&[0; 32])).unwrap();
    let mut s2 = [0u8; 32];
    s2[0] = 1;
    let other = KeyPair::parse_seed(&seed_of(&s2)).unwrap();
    let n = net();
    let cases: Vec<(Options, Config, Config)> = vec![
        (
            Options {
                token: "t".to_owned(),
                ..Options::default()
            },
            Config {
                token: "t".to_owned(),
                ..Config::default()
            },
            Config {
                token: "u".to_owned(),
                ..Config::default()
            },
        ),
        (
            Options {
                user: "u".to_owned(),
                pass: "p".to_owned(),
                ..Options::default()
            },
            Config {
                user: "u".to_owned(),
                password: "p".to_owned(),
                name: "me".to_owned(),
                ..Config::default()
            },
            Config {
                user: "u".to_owned(),
                password: "x".to_owned(),
                ..Config::default()
            },
        ),
        (
            Options {
                nkey: kp.public().to_owned(),
                ..Options::default()
            },
            Config {
                nkey: Some(kp.clone()),
                ..Config::default()
            },
            Config {
                nkey: Some(other.clone()),
                ..Config::default()
            },
        ),
        (
            Options {
                jwt: true,
                ..Options::default()
            },
            Config {
                nkey: Some(kp.clone()),
                jwt: jwt_of(&kp),
                ..Config::default()
            },
            Config {
                nkey: Some(other.clone()),
                jwt: jwt_of(&kp),
                ..Config::default()
            },
        ),
    ];
    for (i, (o, ok, bad)) in cases.into_iter().enumerate() {
        let s = Server::start(o);
        let ok = Config {
            servers: vec![s.addr()],
            ..ok
        };
        let bad = Config {
            servers: vec![s.addr()],
            ..bad
        };
        let c = dial(&n, ok);
        assert!(
            c.connected() && c.info().server_id == "FAKE" && c.info().max_payload == 1 << 20,
            "{i}: {:?}",
            c.info()
        );
        let e = Client::dial(&n, bad, &Ctx::new()).unwrap_err();
        assert!(e.to_string().contains("Authorization"), "{i}: {e}");
    }
}

#[test]
fn pub_sub() {
    let s = Server::start(Options::default());
    let n = net();
    let mut c = dial(&n, cfg(&[s.addr()]));
    let ctx = Ctx::new();
    let sub = c.subscribe(&ctx, "a.*", "").unwrap();
    let q = c.subscribe(&ctx, "a.>", "grp").unwrap();
    let h = vec![
        ("K".to_owned(), "v1".to_owned()),
        ("K".to_owned(), "v2".to_owned()),
    ];
    c.publish(&ctx, "a.b", "r.x", Some(&h), b"hi").unwrap();
    c.publish(&ctx, "a.c", "", None, b"two").unwrap();
    c.flush(&ctx).unwrap();
    let mut got: Vec<(u64, super::Msg)> = (0..4).map(|_| next_msg(&mut c)).collect();
    got.sort_by_key(|(sid, m)| (*sid, m.subject.clone()));
    let (_, m) = &got[0];
    assert!(
        m.subject == "a.b"
            && m.reply == "r.x"
            && m.data == b"hi"
            && header_get(&m.header, "k") == Some("v1")
            && m.header.len() == 2
            && header_get(&m.header, "none").is_none(),
        "{m:?}"
    );
    assert!(got[1].1.data == b"two" && got[1].1.header.is_empty());
    assert!(got[0].0 == sub && got[2].0 == q);
    c.unsubscribe(q);
    c.unsubscribe(q);
    c.unsubscribe(sub);
    for (subj, reply) in [("", ""), ("a b", ""), ("a", "b c")] {
        assert_eq!(
            c.publish(&ctx, subj, reply, None, &[]).unwrap_err(),
            Error::BadSubject
        );
        assert_eq!(
            c.subscribe(&ctx, subj, reply).unwrap_err(),
            Error::BadSubject
        );
    }
    assert!(matches!(
        c.publish(&ctx, "a", "", None, &vec![0; 2 << 20]),
        Err(Error::MaxPayload(_))
    ));
    assert!(matches!(
        c.request(&ctx, "nobody", None, &[], Duration::from_secs(2)),
        Err(Error::NoResponders(_))
    ));
    // A responder, on a client of its own.
    let mut r = dial(&n, cfg(&[s.addr()]));
    r.subscribe(&ctx, "svc", "").unwrap();
    r.flush(&ctx).unwrap();
    let t = std::thread::spawn(move || {
        let (_, m) = next_msg(&mut r);
        let mut data = b"re:".to_vec();
        data.extend_from_slice(&m.data);
        r.publish(&Ctx::new(), &m.reply, "", None, &data).unwrap();
        r.flush(&Ctx::new()).unwrap();
    });
    let m = c
        .request(&ctx, "svc", None, b"q", Duration::from_secs(5))
        .unwrap();
    assert_eq!(m.data, b"re:q");
    t.join().unwrap();
    c.close();
    c.close();
    assert_eq!(
        c.publish(&ctx, "a", "", None, &[]).unwrap_err(),
        Error::Closed
    );
    assert_eq!(c.subscribe(&ctx, "a", "").unwrap_err(), Error::Closed);
    assert_eq!(c.flush(&ctx).unwrap_err(), Error::Closed);
}

#[test]
fn errors() {
    let s = Server::start(Options::default());
    let action = Arc::new(AtomicU32::new(0));
    let a2 = Arc::clone(&action);
    s.set_hook(Some(Arc::new(move |op, subject| {
        if op == "PUB" && subject == "x" {
            return match a2.load(Ordering::SeqCst) {
                1 => Action::Deny,
                2 => Action::Drop,
                3 => Action::Fatal,
                _ => Action::Normal,
            };
        }
        Action::Normal
    })));
    let n = net();
    let mut c = dial(&n, cfg(&[s.addr()]));
    let ctx = Ctx::new();
    action.store(1, Ordering::SeqCst);
    c.publish(&ctx, "x", "", None, &[]).unwrap();
    let e = c.flush(&ctx).unwrap_err();
    assert!(e.to_string().contains("Permissions"), "{e}");
    c.flush(&ctx).unwrap();
    // A request dropped times out.
    action.store(2, Ordering::SeqCst);
    assert!(matches!(
        c.request(&ctx, "x", None, &[], Duration::from_millis(50)),
        Err(Error::Timeout(_))
    ));
    // A fatal error: the client connects again.
    action.store(3, Ordering::SeqCst);
    c.publish(&ctx, "x", "", None, &[]).unwrap();
    assert!(c.flush(&ctx).is_err());
    action.store(0, Ordering::SeqCst);
    c.flush(&ctx).unwrap();
    assert!(c.connected());
    let stopped = Ctx::new();
    stopped.cancel();
    assert_eq!(
        c.request(&stopped, "x", None, &[], Duration::from_secs(1))
            .unwrap_err(),
        Error::Stopped
    );
}

/// Reads with [`Client::next`] for `ms` milliseconds.
fn spin(c: &mut Client, ms: u64) {
    let stop = Ctx::new();
    let s2 = stop.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        s2.cancel();
    });
    while c.next(&stop).is_ok() {}
    t.join().unwrap();
}

#[test]
fn reconnect() {
    let a = Server::start(Options::default());
    let b = Server::start(Options {
        connect_urls: vec!["127.0.0.1:1".to_owned()],
        ..Options::default()
    });
    let n = net();
    let mut c = dial(
        &n,
        Config {
            ping_interval: Duration::from_millis(20),
            ..cfg(&[a.addr(), b.addr()])
        },
    );
    let ctx = Ctx::new();
    c.subscribe(&ctx, "s", "").unwrap();
    a.close();
    // The loss is seen as the client reads, and it connects to b, its subscription with it.
    loop {
        if c.flush(&ctx).is_ok() && b.conns() == 1 {
            break;
        }
    }
    assert_eq!(c.servers().len(), 3, "{:?}", c.servers());
    c.publish(&ctx, "s", "", None, b"after").unwrap();
    assert_eq!(next_msg(&mut c).1.data, b"after");
    // Lame duck mode: the connection dropped, made again (to b, the only one alive).
    let g = c.generation();
    b.send_info(r#"{"ldm":true}"#);
    let until = Instant::now() + Duration::from_secs(5);
    while c.generation() == g && Instant::now() < until {
        spin(&mut c, 50);
    }
    assert!(c.generation() > g);
    // Pings go unanswered: the connection is taken for dead, and made again.
    let dropped = Arc::new(AtomicU32::new(0));
    let d2 = Arc::clone(&dropped);
    b.set_hook(Some(Arc::new(move |op, _| {
        if op == "PING" && d2.fetch_add(1, Ordering::SeqCst) < 2 {
            Action::Drop
        } else {
            Action::Normal
        }
    })));
    let g = c.generation();
    let until = Instant::now() + Duration::from_secs(5);
    while c.generation() == g && Instant::now() < until {
        spin(&mut c, 50);
    }
    assert!(c.generation() > g, "{:?}", c.last_error());
    b.set_hook(None);
    b.close();
    // Nothing to connect to: a call waits for a server, until its context is done.
    let stop = Ctx::new();
    let s2 = stop.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        s2.cancel();
    });
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(Instant::now() < until, "never stopped");
        if c.flush(&stop) == Err(Error::Stopped) {
            break;
        }
    }
    assert!(!c.connected());
    c.close();
}

#[test]
fn dial_fails() {
    let n = net();
    assert!(Client::dial(&n, Config::default(), &Ctx::new()).is_err());
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        let mut keep = Vec::new();
        for c in ln.incoming() {
            keep.push(c);
        }
    });
    let e = Client::dial(
        &n,
        Config {
            dial_timeout: Duration::from_millis(50),
            ..cfg(std::slice::from_ref(&addr))
        },
        &Ctx::new(),
    )
    .unwrap_err();
    assert!(
        e.to_string().contains("timeout") || e.to_string().contains("timed out"),
        "{e}"
    );
    let stopped = Ctx::new();
    stopped.cancel();
    assert!(Client::dial(&n, cfg(&[addr, "127.0.0.1:1".to_owned()]), &stopped).is_err());
}

/// Serves each connection a script: INFO, then, after CONNECT and PING, the script's line,
/// answering PINGs after it when it ends a line.
fn raw(info: &'static str, script: &'static str) -> String {
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for c in ln.incoming() {
            let Ok(mut c) = c else { return };
            std::thread::spawn(move || {
                let _ = c.write_all(info.as_bytes());
                let mut br = BufReader::new(c.try_clone().unwrap());
                let mut l = String::new();
                let _ = br.read_line(&mut l);
                let _ = br.read_line(&mut l);
                let _ = c.write_all(script.as_bytes());
                if !script.ends_with('\n') {
                    return;
                }
                loop {
                    let mut l = String::new();
                    if br.read_line(&mut l).unwrap_or(0) == 0 {
                        return;
                    }
                    if l == "PING\r\n" {
                        let _ = c.write_all(b"PONG\r\n");
                    }
                }
            });
        }
    });
    addr
}

#[test]
fn handshake_fails() {
    let n = net();
    let long: &'static str =
        Box::leak(format!("INFO {{}}\r\n{}\r\n", "x".repeat(MAX_LINE + 10)).into_boxed_str());
    for (info, reply, want) in [
        ("HELLO\r\n", "", "not INFO"),
        ("INFO {\r\n", "", "INFO"),
        ("INFO {}\r\n", "-ERR 'nope'\r\n", "nope"),
        ("INFO {}\r\n", "+OK\r\nINFO {\"max_payload\":5}\r\n", "time"),
        ("INFO {}\r\n", "+OK", "closed"),
        (long, "", "longer"),
    ] {
        let addr = raw(info, reply);
        let e = Client::dial(
            &n,
            Config {
                dial_timeout: Duration::from_millis(300),
                ..cfg(&[addr])
            },
            &Ctx::new(),
        )
        .unwrap_err();
        assert!(e.to_string().contains(want), "{info:?} {reply:?}: {e}");
    }
}

#[test]
fn bad_lines() {
    let n = net();
    for line in [
        "BOGUS\r\n",
        "MSG a\r\n",
        "MSG a x 1\r\nz\r\n",
        "MSG a 2 999999999\r\n",
        "MSG a 2 1\r\nzz\r\n",
        "HMSG a 2 5 4\r\n",
        "HMSG a 2 4 4\r\nXX\r\n\r\n",
        "HMSG a 2 16 16\r\nNATS/1.0 abc\r\n\r\n\r\n",
        "HMSG a 2 21 21\r\nNATS/1.0\r\nbadline\r\n\r\n\r\n",
    ] {
        let script: &'static str = Box::leak(format!("PONG\r\n{line}").into_boxed_str());
        let addr = raw("INFO {}\r\n", script);
        let mut c = dial(
            &n,
            Config {
                reconnect_wait: Duration::from_secs(3600),
                ..cfg(&[addr])
            },
        );
        let stop = Ctx::new();
        let s2 = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            s2.cancel();
        });
        while c.next(&stop).is_ok() {}
        assert!(c.last_error().is_some(), "{line:?}: no error");
        c.close();
    }
    // A message to no one, a server PING, +OK and a message with a status.
    let addr = raw(
        "INFO {}\r\n",
        "PONG\r\nMSG a 99 1\r\nx\r\nPING\r\n+OK\r\nHMSG a 1 24 24\r\nNATS/1.0 503 \r\nK:  v\r\n\r\n\r\n",
    );
    let mut c = dial(&n, cfg(&[addr]));
    c.flush(&Ctx::new()).unwrap();
}

#[test]
fn jet_stream() {
    let s = Server::start(Options::default());
    let n = net();
    let mut c = dial(&n, cfg(&[s.addr()]));
    let ctx = Ctx::new();
    let e = c.stream_info(&ctx, "S").unwrap_err();
    assert!(
        e.is_api(ERR_STREAM_NOT_FOUND) && e.to_string().contains("not found"),
        "{e}"
    );
    let si = c
        .create_stream(
            &ctx,
            &StreamConfig {
                name: "S".to_owned(),
                subjects: vec!["s.>".to_owned()],
                ..StreamConfig::default()
            },
        )
        .unwrap();
    assert_eq!(si.name, "S");
    for i in 0..3u64 {
        let h = vec![("Nats-Msg-Id".to_owned(), format!("id{i}"))];
        let tok = c.publish_js(&ctx, "s.a", &h, b"m").unwrap();
        let a = c
            .wait_js(&ctx, &tok, "s.a", Duration::from_secs(2))
            .unwrap();
        assert!(a.seq == i + 1 && !a.duplicate, "{a:?}");
    }
    let h = vec![("Nats-Msg-Id".to_owned(), "id0".to_owned())];
    let tok = c.publish_js(&ctx, "s.a", &h, b"m").unwrap();
    assert!(
        c.wait_js(&ctx, &tok, "s.a", Duration::from_secs(2))
            .unwrap()
            .duplicate
    );
    let tok = c.publish_js(&ctx, "nostream", &Vec::new(), &[]).unwrap();
    assert!(matches!(
        c.wait_js(&ctx, &tok, "nostream", Duration::from_secs(2)),
        Err(Error::NoResponders(_))
    ));
    let si = c.stream_info(&ctx, "S").unwrap();
    assert!(si.state.last_seq == 3 && si.state.msgs == 3, "{si:?}");
    assert!(
        c.consumer_info(&ctx, "S", "C")
            .unwrap_err()
            .is_api(ERR_CONSUMER_NOT_FOUND)
    );
    let ci = c
        .create_consumer(
            &ctx,
            "S",
            &ConsumerConfig {
                durable: "C".to_owned(),
                ack_policy: "all".to_owned(),
                deliver_policy: "by_start_sequence".to_owned(),
                opt_start_seq: 2,
                filter_subject: "s.>".to_owned(),
                ..ConsumerConfig::default()
            },
        )
        .unwrap();
    assert_eq!(ci.num_pending, 2);
    let req = |batch, expires: u64, no_wait| FetchRequest {
        batch,
        expires: Duration::from_millis(expires),
        no_wait,
    };
    let (msgs, res) = c.fetch(
        &ctx,
        "S",
        "C",
        req(5, 0, true),
        Duration::from_secs(2),
        &mut |_| {},
    );
    res.unwrap();
    assert_eq!(msgs.len(), 2);
    let meta = parse_meta(&msgs[1].reply).unwrap();
    assert!(
        meta.stream == "S"
            && meta.consumer == "C"
            && meta.stream_seq == 3
            && meta.consumer_seq == 2,
        "{meta:?}"
    );
    c.ack(&ctx, &msgs[1].reply).unwrap();
    c.flush(&ctx).unwrap();
    assert_eq!(s.pending("S", "C"), Some((0, 3)));
    // Expires with nothing: 408, no messages.
    let (msgs, res) = c.fetch(
        &ctx,
        "S",
        "C",
        req(1, 20, false),
        Duration::from_secs(2),
        &mut |_| {},
    );
    assert!(res.is_ok() && msgs.is_empty());
    // A message arriving while a pull waits, from another client.
    let mut p = dial(&n, cfg(&[s.addr()]));
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        p.publish(&Ctx::new(), "s.b", "", None, b"late").unwrap();
        p.flush(&Ctx::new()).unwrap();
    });
    let (msgs, res) = c.fetch(
        &ctx,
        "S",
        "C",
        req(1, 1000, false),
        Duration::from_secs(2),
        &mut |_| {},
    );
    t.join().unwrap();
    res.unwrap();
    assert!(msgs.len() == 1 && msgs[0].data == b"late");
    // A consumer deleted under a waiting pull: 409.
    let s2 = s.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        s2.remove_consumer("S", "C");
    });
    let (_, res) = c.fetch(
        &ctx,
        "S",
        "C",
        req(1, 1000, false),
        Duration::from_secs(2),
        &mut |_| {},
    );
    t.join().unwrap();
    let e = res.unwrap_err();
    assert!(
        matches!(e, Error::Status(409, _)) && e.to_string().contains("409"),
        "{e}"
    );
    c.create_consumer(
        &ctx,
        "S",
        &ConsumerConfig {
            durable: "D".to_owned(),
            ack_policy: "explicit".to_owned(),
            ..ConsumerConfig::default()
        },
    )
    .unwrap();
    c.delete_consumer(&ctx, "S", "D").unwrap();
    assert!(
        c.delete_consumer(&ctx, "S", "D")
            .unwrap_err()
            .is_api(ERR_CONSUMER_NOT_FOUND)
    );
    // Bad names.
    let errs = vec![
        c.stream_info(&ctx, "a.b").map(|_| ()),
        c.create_stream(
            &ctx,
            &StreamConfig {
                name: "*".to_owned(),
                ..StreamConfig::default()
            },
        )
        .map(|_| ()),
        c.consumer_info(&ctx, "S", ">").map(|_| ()),
        c.create_consumer(&ctx, "S", &ConsumerConfig::default())
            .map(|_| ()),
        c.delete_consumer(&ctx, "", "x"),
        c.fetch(
            &ctx,
            "S",
            "a b",
            FetchRequest::default(),
            Duration::from_secs(1),
            &mut |_| {},
        )
        .1,
    ];
    for e in errs {
        let e = e.unwrap_err();
        assert!(e.to_string().contains("name"), "{e}");
    }
    // An ack that asks for an answer gets one.
    c.create_consumer(
        &ctx,
        "S",
        &ConsumerConfig {
            durable: "E".to_owned(),
            ack_policy: "all".to_owned(),
            ..ConsumerConfig::default()
        },
    )
    .unwrap();
    let (msgs, res) = c.fetch(
        &ctx,
        "S",
        "E",
        req(10, 0, true),
        Duration::from_secs(2),
        &mut |_| {},
    );
    res.unwrap();
    c.ack_sync(&ctx, &msgs.last().unwrap().reply).unwrap();
    assert_eq!(s.pending("S", "E").map(|p| p.0), Some(0));
    // The connection lost under a pull.
    let s3 = s.clone();
    let lost = Arc::new(AtomicBool::new(false));
    let l2 = Arc::clone(&lost);
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        s3.kick();
        l2.store(true, Ordering::SeqCst);
    });
    let (_, res) = c.fetch(
        &ctx,
        "S",
        "E",
        req(1, 5000, false),
        Duration::from_secs(5),
        &mut |_| {},
    );
    t.join().unwrap();
    assert!(res.is_err() && lost.load(Ordering::SeqCst));
    eventually("connected", || c.flush(&ctx).is_ok());
    c.close();
    assert_eq!(
        c.publish_js(&ctx, "s.a", &Vec::new(), &[]).unwrap_err(),
        Error::Closed
    );
}
