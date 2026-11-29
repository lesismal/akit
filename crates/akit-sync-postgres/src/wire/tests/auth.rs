//! fit's `auth_test.go`.

use std::sync::{Mutex, mpsc};
use std::time::Duration;

use akio::tls::RootCerts;
use akio_crypto::hash::Sha256;
use akio_crypto::pkey::SignatureAlgorithm;
use akit_sync::Ctx;

use super::super::auth::{Scram, end_point_hash};
use super::super::{ChannelBinding, Config, Conn, Error, SslMode, TlsOptions, server_version};
use super::{
    Fake, FakeOpts, cfg, connect, cs, fake_server, fake_server_opts, net, test_cert, u32b,
};

/// A config for the fake at `addr` with TLS: `mode`, the roots, the server name.
fn tls_cfg(addr: &str, mode: SslMode, roots: Option<RootCerts>, name: &str) -> Config {
    let mut c = cfg(addr);
    c.ssl_mode = mode;
    c.tls = TlsOptions {
        roots,
        server_name: name.to_owned(),
        ..TlsOptions::default()
    };
    c
}

/// SCRAM against the fake, over TLS or not, with each channel binding mode and the mechanisms
/// the server offers.
#[test]
fn scram_modes() {
    let (ec_cert, ec_roots, ec_leaf) = test_cert(false);
    let (ed_cert, ed_roots, _) = test_cert(true);
    let ec_cb = Sha256::digest(&ec_leaf).to_vec();
    let both: &[&str] = &["SCRAM-SHA-256-PLUS", "SCRAM-SHA-256"];
    let plain: &[&str] = &["SCRAM-SHA-256"];
    struct Case {
        name: &'static str,
        ed: Option<bool>,
        mechs: &'static [&'static str],
        ssl: SslMode,
        cb: ChannelBinding,
        gs2: &'static str,
        bound: bool,
        err: &'static str,
    }
    let case = |name, ed, mechs, ssl, cb, gs2, bound, err| Case {
        name,
        ed,
        mechs,
        ssl,
        cb,
        gs2,
        bound,
        err,
    };
    use ChannelBinding as B;
    use SslMode as M;
    let cases = [
        case(
            "plus",
            Some(false),
            both,
            M::VerifyFull,
            B::Prefer,
            "p=tls-server-end-point,,",
            true,
            "",
        ),
        case(
            "plus required",
            Some(false),
            both,
            M::VerifyFull,
            B::Require,
            "p=tls-server-end-point,,",
            true,
            "",
        ),
        case(
            "plus disabled",
            Some(false),
            both,
            M::VerifyFull,
            B::Disable,
            "n,,",
            false,
            "",
        ),
        case(
            "server cannot bind",
            Some(false),
            plain,
            M::VerifyFull,
            B::Prefer,
            "y,,",
            false,
            "",
        ),
        case(
            "no TLS",
            None,
            both,
            M::Disable,
            B::Prefer,
            "n,,",
            false,
            "",
        ),
        case(
            "ed25519 prefer",
            Some(true),
            both,
            M::VerifyFull,
            B::Prefer,
            "n,,",
            false,
            "",
        ),
        case(
            "ed25519 require",
            Some(true),
            both,
            M::VerifyFull,
            B::Require,
            "",
            false,
            "no hash",
        ),
        case(
            "required, server cannot",
            Some(false),
            plain,
            M::VerifyFull,
            B::Require,
            "",
            false,
            "channel binding is required",
        ),
        case(
            "no mechanism",
            Some(false),
            &["OTHER"],
            M::VerifyFull,
            B::Prefer,
            "",
            false,
            "no SASL mechanism",
        ),
        case(
            "only plus, no TLS",
            None,
            &["SCRAM-SHA-256-PLUS"],
            M::Disable,
            B::Prefer,
            "",
            false,
            "no SASL mechanism",
        ),
    ];
    for c in cases {
        let (cert, roots) = match c.ed {
            Some(false) => (Some(ec_cert.clone()), Some(ec_roots.clone())),
            Some(true) => (Some(ed_cert.clone()), Some(ed_roots.clone())),
            None => (None, None),
        };
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let (mechs, cb) = (c.mechs, ec_cb.clone());
        let srv = fake_server_opts(
            FakeOpts {
                cert: cert.clone(),
                ..FakeOpts::default()
            },
            move |f: &mut Fake| {
                f.startup();
                let gs2 = f.scram("secret", mechs, &cb);
                let _ = tx.lock().unwrap().send(gs2);
                f.until(b'X');
            },
        );
        let mut conf = tls_cfg(&srv.addr, c.ssl, roots, "");
        "secret".clone_into(&mut conf.password);
        conf.channel_binding = c.cb;
        let r = connect(conf);
        if !c.err.is_empty() {
            let e = r.err().unwrap_or_else(|| panic!("{}: connected", c.name));
            assert!(
                e.to_string().contains(c.err),
                "{}: {e}, want {:?}",
                c.name,
                c.err
            );
            continue;
        }
        let conn = r.unwrap_or_else(|e| panic!("{}: {e}", c.name));
        let gs2 = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(gs2, c.gs2, "{}", c.name);
        assert_eq!(conn.channel_bound(), c.bound, "{}", c.name);
        assert_eq!(conn.tls().is_some(), cert.is_some(), "{}", c.name);
    }

    // A wrong password is the server's error.
    let srv = fake_server(|f| {
        f.startup();
        f.scram("secret", &["SCRAM-SHA-256"], &[]);
    });
    let mut c = cfg(&srv.addr);
    "wrong".clone_into(&mut c.password);
    let e = connect(c).unwrap_err();
    assert_eq!(e.server().map(|s| s.code.as_str()), Some("28P01"), "{e}");
}

#[test]
fn tls_modes() {
    let (cert, roots, _) = test_cert(false);
    let srv = fake_server_opts(
        FakeOpts {
            cert: Some(cert),
            ..FakeOpts::default()
        },
        |f| {
            f.startup();
            f.ready();
            f.until(b'X');
        },
    );
    let none = RootCerts::empty;
    for (mode, name, roots, ok) in [
        (SslMode::VerifyFull, "", roots.clone(), true),
        (SslMode::VerifyFull, "wrong.example", roots.clone(), false),
        (SslMode::VerifyFull, "", none(), false),
        (SslMode::VerifyCa, "wrong.example", roots.clone(), true),
        (SslMode::VerifyCa, "", none(), false),
        (SslMode::Require, "wrong.example", none(), true),
    ] {
        let r = connect(tls_cfg(&srv.addr, mode, Some(roots), name));
        assert_eq!(r.is_ok(), ok, "{mode:?} {name:?}: {:?}", r.err());
    }
    // With no roots the system's are used, which do not know the fake's certificate.
    let e = connect(tls_cfg(&srv.addr, SslMode::VerifyFull, None, "")).unwrap_err();
    assert!(e.to_string().contains("TLS"), "{e}");
}

/// The authentication requests other than SCRAM, and malformed exchanges.
#[test]
fn auth_requests() {
    type Script = fn(&mut Fake);
    let cases: Vec<(&str, fn(&mut Config), Script, &str)> = vec![
        (
            "md5 refused",
            |_| {},
            |f| f.send(b'R', &[&u32b(5), &[1, 2, 3, 4]]),
            "MD5",
        ),
        (
            "md5 short",
            |c| c.allow_md5 = true,
            |f| f.send(b'R', &[&u32b(5), &[1]]),
            "malformed",
        ),
        (
            "cleartext refused",
            |_| {},
            |f| f.send(b'R', &[&u32b(3)]),
            "cleartext",
        ),
        (
            "cleartext",
            |c| {
                c.allow_cleartext = true;
                "pw".clone_into(&mut c.password);
            },
            |f| {
                f.send(b'R', &[&u32b(3)]);
                let (_, b) = f.read();
                if b != b"pw\0" {
                    f.fail(format!("password {b:?}"));
                }
                f.ready();
            },
            "",
        ),
        (
            "trust with binding required",
            |c| c.channel_binding = ChannelBinding::Require,
            Fake::ready,
            "channel binding",
        ),
        (
            "kerberos",
            |_| {},
            |f| f.send(b'R', &[&u32b(7)]),
            "method 7",
        ),
        (
            "error",
            |_| {},
            |f| f.err_resp("28000", "no pg_hba.conf entry"),
            "pg_hba",
        ),
        ("not R", |_| {}, |f| f.send(b'Z', &[b"I"]), "unexpected"),
        ("short R", |_| {}, |f| f.send(b'R', &[&[0]]), "unexpected"),
        (
            "negotiate version",
            |_| {},
            |f| {
                f.send(b'v', &[&u32b(196_608), &u32b(0)]);
                f.ready();
            },
            "",
        ),
        (
            "continue first",
            |_| {},
            |f| f.send(b'R', &[&u32b(11), b"r=x"]),
            "unexpected",
        ),
        (
            "final first",
            |_| {},
            |f| f.send(b'R', &[&u32b(12), b"v=x"]),
            "unexpected",
        ),
        (
            "bad mechanisms",
            |_| {},
            |f| f.send(b'R', &[&u32b(10), b"SCRAM"]),
            "malformed",
        ),
        (
            "ok before the proof",
            |_| {},
            |f| {
                f.send(b'R', &[&u32b(10), &cs("SCRAM-SHA-256"), &[0]]);
                f.read();
                f.ready();
            },
            "without proving",
        ),
        (
            "bad server first",
            |_| {},
            |f| {
                f.send(b'R', &[&u32b(10), &cs("SCRAM-SHA-256"), &[0]]);
                f.read();
                f.send(b'R', &[&u32b(11), b"e=other-error"]);
            },
            "other-error",
        ),
        (
            "bad server final",
            |_| {},
            |f| {
                f.send(b'R', &[&u32b(10), &cs("SCRAM-SHA-256"), &[0]]);
                let (_, b) = f.read();
                let s = String::from_utf8_lossy(&b).into_owned();
                let nonce = &s[s.find("r=").unwrap() + 2..];
                f.send(
                    b'R',
                    &[&u32b(11), format!("r={nonce}x,s=c2FsdA==,i=1").as_bytes()],
                );
                f.read();
                f.send(b'R', &[&u32b(12), b"e=invalid-proof"]);
            },
            "invalid-proof",
        ),
        (
            "key data short",
            |_| {},
            |f| {
                f.send(b'R', &[&u32b(0)]);
                f.send(b'K', &[&u32b(1)]);
            },
            "malformed",
        ),
        (
            "error after ok",
            |_| {},
            |f| {
                f.send(b'R', &[&u32b(0)]);
                f.err_resp("53300", "too many connections");
            },
            "too many",
        ),
        (
            "unexpected after ok",
            |_| {},
            |f| {
                f.send(b'R', &[&u32b(0)]);
                f.send(b'D', &[]);
            },
            "unexpected",
        ),
    ];
    for (name, conf, script, want) in cases {
        let tls = name == "trust with binding required";
        let opts = FakeOpts {
            cert: tls.then(|| test_cert(false).0),
            ..FakeOpts::default()
        };
        let srv = fake_server_opts(opts, move |f| {
            f.startup();
            script(f);
            f.until(b'X');
        });
        let mut c = cfg(&srv.addr);
        if tls {
            c.ssl_mode = SslMode::Require;
        }
        conf(&mut c);
        let r = connect(c);
        if want.is_empty() {
            r.unwrap_or_else(|e| panic!("{name}: {e}"));
            continue;
        }
        let e = r.err().unwrap_or_else(|| panic!("{name}: connected"));
        assert!(e.to_string().contains(want), "{name}: {e}, want {want:?}");
    }
}

#[test]
fn scram_messages() {
    let mut s = Scram::new("p");
    "n,,".clone_into(&mut s.gs2);
    s.client_first("", "abc");
    for m in ["r=abcd,s=!!,i=1", "r=abcd,s=c2FsdA==,i=0"] {
        assert!(s.server_first(m.as_bytes()).is_err(), "{m:?} accepted");
    }
    for m in ["x=1", "v=!!", "v=AAAA,ext"] {
        assert!(s.server_final(m.as_bytes()).is_err(), "{m:?} accepted");
    }
    for (alg, ok) in [
        (SignatureAlgorithm::RsaPkcs1Sha256, true),
        (SignatureAlgorithm::RsaPkcs1Sha384, true),
        (SignatureAlgorithm::RsaPkcs1Sha512, true),
        (SignatureAlgorithm::Ed25519, false),
    ] {
        let r = end_point_hash(alg, b"cert");
        assert_eq!(r.is_ok(), ok, "{alg:?}");
        if let Ok(cb) = r {
            assert!(cb.len() >= 32, "{alg:?}");
        }
    }
}

#[test]
fn connect_config() {
    assert!(SslMode::parse("prefer").is_err());
    assert!(ChannelBinding::parse("maybe").is_err());
    assert_eq!(SslMode::parse("").unwrap(), SslMode::VerifyFull);
    let c = Config {
        ssl_mode: SslMode::Disable,
        channel_binding: ChannelBinding::Require,
        ..Config::default()
    };
    assert!(connect(c).is_err(), "binding without TLS accepted");

    // A host without a port gets 5432; a context done before the dial fails it.
    let done = Ctx::new();
    done.cancel();
    let c = Config {
        address: "127.0.0.1".into(),
        ssl_mode: SslMode::Disable,
        ..Config::default()
    };
    assert_eq!(Conn::connect(&net(), &done, c).unwrap_err(), Error::Stopped);
    assert_eq!(super::super::with_port("127.0.0.1"), "127.0.0.1:5432");
    assert_eq!(super::super::with_port("::1"), "[::1]:5432");
    assert_eq!(super::super::with_port("db:6432"), "db:6432");

    // The startup parameters.
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let srv = fake_server(move |f| {
        let p = f.startup().unwrap_or_default();
        let _ = tx.lock().unwrap().send(p);
        f.ready();
        f.until(b'X');
    });
    let mut c = cfg(&srv.addr);
    "db".clone_into(&mut c.database);
    c.replication = true;
    c.params = vec![
        ("search_path".into(), "s".into()),
        ("user".into(), "ignored".into()),
        ("TimeZone".into(), "UTC".into()),
    ];
    let mut conn = connect(c).unwrap();
    let p = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    for (k, v) in [
        ("user", "u"),
        ("database", "db"),
        ("replication", "database"),
        ("search_path", "s"),
        ("client_encoding", "UTF8"),
        ("application_name", "akit"),
        ("TimeZone", "UTC"),
    ] {
        assert_eq!(p.get(k).map(String::as_str), Some(v), "{k}: {p:?}");
    }
    assert!(conn.tls().is_none());
    assert_eq!(conn.tx_status(), b'I');
    assert!(!conn.parameter_status("server_version").is_empty());
    assert_eq!(conn.err(), None);
    conn.close();
    conn.close();
    assert_eq!(conn.err(), Some(Error::Closed));

    // A server that never answers: the connect timeout ends it.
    let srv = fake_server(|f| {
        f.startup();
        f.read();
    });
    let mut c = cfg(&srv.addr);
    c.connect_timeout = Duration::from_millis(50);
    assert_eq!(connect(c).unwrap_err(), Error::Timeout);
    // A server that closes at once, with and without TLS asked for.
    let srv = fake_server(|_| {});
    for mode in [SslMode::Disable, SslMode::Require] {
        let mut c = cfg(&srv.addr);
        c.ssl_mode = mode;
        assert!(
            connect(c).is_err(),
            "{mode:?}: connected to a closed server"
        );
    }
}

#[test]
fn server_versions() {
    for (v, want) in [
        ("17.2 (Debian 17.2-1)", 170_002),
        ("13.18", 130_018),
        ("18beta1", 180_000),
        ("9.6.3", 0),
        ("x", 0),
    ] {
        assert_eq!(server_version(v), want, "{v:?}");
    }
}
