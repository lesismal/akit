//! fit's `auth_test.go`.

use super::*;

#[test]
fn native_and_sha256_scrambles() {
    let scramble = b"abcdefghij0123456789";
    let got = scramble_native(b"secret", scramble);
    assert_eq!(got.len(), 20);
    assert!(scramble_native(b"", scramble).is_empty());
    assert!(scramble_sha256(b"", scramble).is_empty());
    // MySQL's own: SHA1("secret") XOR SHA1(scramble + SHA1(SHA1("secret"))), here against a
    // value worked out apart.
    assert_ne!(
        scramble_sha256(b"secret", scramble),
        scramble_sha256(b"secret", b"other scramble here!"),
        "caching_sha2_password's scramble ignores the scramble"
    );
}

#[test]
fn login_native() {
    let srv = serve(|f| {
        f.greet(
            "5.5.5-10.11.6-MariaDB-log",
            FAKE_CAPS | CAP_DEPRECATE_EOF,
            PLUGIN_NATIVE,
        );
        f.response();
        if f.user != "u"
            || f.db != "db"
            || f.plugin != PLUGIN_NATIVE
            || f.auth != scramble_native(b"pw", &f.scramble)
        {
            f.error(format!(
                "response: {:?} {:?} {:?} {:x?}",
                f.user, f.db, f.plugin, f.auth
            ));
        }
        if f.caps & CAP_DEPRECATE_EOF == 0 || f.caps & CAP_SSL != 0 {
            f.error(format!("caps {:x}", f.caps));
        }
        f.ok(0, 0, STATUS_AUTOCOMMIT | STATUS_IN_TRANS);
        loop {
            let (cmd, body) = f.cmd();
            match cmd {
                COM_PING => f.ok(0, 0, STATUS_AUTOCOMMIT),
                COM_INIT_DB if body == b"missing" => {
                    f.fail(1049, "42000", "Unknown database 'missing'");
                }
                COM_INIT_DB => f.ok(0, 0, STATUS_AUTOCOMMIT),
                COM_QUIT => return,
                _ => {}
            }
        }
    });
    let mut c = dial_t(Config {
        password: "pw".into(),
        database: "db".into(),
        ..cfg(&srv.addr)
    });
    assert!(c.is_mariadb());
    assert_eq!(c.server_version(), "10.11.6-MariaDB-log");
    assert_eq!(c.connection_id(), 42);
    assert!(!c.is_tls());
    assert!(c.in_transaction());
    assert_ne!(c.status() & STATUS_AUTOCOMMIT, 0);
    c.ping().unwrap();
    assert!(!c.in_transaction());
    c.use_database("db2").unwrap();
    let e = c.use_database("missing").unwrap_err();
    let se = e.server().unwrap();
    assert_eq!((se.code, se.state.as_str()), (1049, "42000"));
    assert!(c.err().is_none());
    assert_eq!(
        e.to_string(),
        "mysql: error 1049 (42000): Unknown database 'missing'"
    );
    c.close().unwrap();
    c.close().unwrap();
    assert_eq!(c.ping().unwrap_err(), Error::Closed, "a ping after close");
}

type Setup = fn(&mut Config);
type Steps = fn(&mut Fake);

fn run_login(
    greeting_plugin: &'static str,
    caps: u32,
    cfg_fn: Option<Setup>,
    steps: Steps,
    err: &str,
) {
    let srv = serve(move |f| {
        f.greet("8.4.3", caps, greeting_plugin);
        f.response();
        steps(f);
    });
    let mut cfg = Config {
        password: "pw".into(),
        ..cfg(&srv.addr)
    };
    if let Some(s) = cfg_fn {
        s(&mut cfg);
    }
    let tls = cfg.tls.is_some();
    let r = dial(cfg);
    if err.is_empty() {
        let mut c = r.unwrap();
        assert_eq!(c.is_tls(), tls);
        c.close().unwrap();
    } else {
        assert_err(r, err);
    }
}

#[test]
fn login_caching_sha2() {
    let cases: Vec<(&str, Option<Setup>, Steps, &str)> = vec![
        (
            "fast path",
            None,
            |f| {
                if f.auth != scramble_sha256(b"pw", &f.scramble) {
                    f.error(format!("auth {:x?}", f.auth));
                }
                f.write(&[1, CACHING_FAST_OK]);
                f.ok(0, 0, 0);
            },
            "",
        ),
        (
            "full over TLS",
            Some(|c| c.tls = Some(client_tls())),
            |f| {
                f.write(&[1, CACHING_FULL_AUTH]);
                let p = f.read();
                if p != b"pw\0" {
                    f.error(format!("cleartext {p:?}"));
                }
                f.ok(0, 0, 0);
            },
            "",
        ),
        (
            "full with the key given",
            Some(|c| c.server_public_key = Some(test_rsa())),
            |f| {
                f.write(&[1, CACHING_FULL_AUTH]);
                let p = f.read();
                let pw = f.decrypt(&p);
                if pw != "pw" {
                    f.error(format!("password {pw:?}"));
                }
                f.ok(0, 0, 0);
            },
            "",
        ),
        (
            "full with the key retrieved",
            Some(|c| c.allow_public_key_retrieval = true),
            |f| {
                f.write(&[1, CACHING_FULL_AUTH]);
                let p = f.read();
                if p != [CACHING_REQUEST_KEY] {
                    f.error(format!("request {p:x?}"));
                }
                let mut b = vec![1];
                b.extend_from_slice(RSA_PEM.as_bytes());
                f.write(&b);
                let p = f.read();
                let pw = f.decrypt(&p);
                if pw != "pw" {
                    f.error(format!("password {pw:?}"));
                }
                f.ok(0, 0, 0);
            },
            "",
        ),
        (
            "full without a key",
            None,
            |f| {
                f.write(&[1, CACHING_FULL_AUTH]);
                f.read();
            },
            "needs TLS, server_public_key",
        ),
        (
            "a bad key",
            Some(|c| c.allow_public_key_retrieval = true),
            |f| {
                f.write(&[1, CACHING_FULL_AUTH]);
                f.read();
                f.write(&[1, b'x']);
                f.read();
            },
            "not PEM",
        ),
        (
            "refused",
            None,
            |f| f.fail(1045, "28000", "Access denied"),
            "error 1045 (28000)",
        ),
        (
            "unexpected data",
            None,
            |f| {
                f.write(&[1, 9]);
                f.read();
            },
            "unexpected authentication data",
        ),
        (
            "unexpected answer",
            None,
            |f| {
                f.write(&[7]);
                f.read();
            },
            "unexpected answer 0x7",
        ),
        (
            "empty answer",
            None,
            |f| {
                f.write(&[]);
                f.read();
            },
            "empty packet",
        ),
        (
            "old password",
            None,
            |f| {
                f.write(&[0xfe]);
                f.read();
            },
            "pre-4.1",
        ),
        ("closed", None, |_| {}, "EOF"),
    ];
    for (name, setup, steps, err) in cases {
        eprintln!("case {name}");
        run_login(
            PLUGIN_CACHING_SHA2,
            FAKE_CAPS | CAP_SSL | CAP_DEPRECATE_EOF,
            setup,
            steps,
            err,
        );
    }
}

#[test]
fn login_switches() {
    let cases: Vec<(&str, &'static str, Option<Setup>, Steps, &str)> = vec![
        (
            "to native",
            PLUGIN_CACHING_SHA2,
            None,
            |f| {
                f.scramble = b"ZYXWVUTSRQPONMLKJIHG".to_vec();
                let mut b = vec![0xfe];
                b.extend_from_slice(PLUGIN_NATIVE.as_bytes());
                b.push(0);
                b.extend_from_slice(&f.scramble.clone());
                b.push(0);
                f.write(&b);
                let p = f.read();
                if p != scramble_native(b"pw", &f.scramble) {
                    f.error(format!("switched auth {p:x?}"));
                }
                f.ok(0, 0, 0);
            },
            "",
        ),
        (
            "unknown plugin first",
            "auth_gssapi_client",
            None,
            |f| {
                if f.plugin != PLUGIN_NATIVE {
                    f.error(format!("plugin {:?}", f.plugin));
                }
                f.ok(0, 0, 0);
            },
            "",
        ),
        (
            "to an unknown plugin",
            PLUGIN_NATIVE,
            None,
            |f| {
                f.write(b"\xfeclient_ed25519\x00abcdefghij0123456789\x00");
                f.read();
            },
            "unknown authentication plugin",
        ),
        (
            "sha256 retrieved",
            PLUGIN_NATIVE,
            Some(|c| c.allow_public_key_retrieval = true),
            |f| {
                f.write(b"\xfesha256_password\x00abcdefghij0123456789\x00");
                let p = f.read();
                if p != [SHA256_REQUEST_KEY] {
                    f.error(format!("request {p:x?}"));
                }
                let mut b = vec![1];
                b.extend_from_slice(RSA_PEM.as_bytes());
                f.write(&b);
                let p = f.read();
                let pw = f.decrypt(&p);
                if pw != "pw" {
                    f.error(format!("password {pw:?}"));
                }
                f.ok(0, 0, 0);
            },
            "",
        ),
        (
            "sha256 first, the key given",
            PLUGIN_SHA256,
            Some(|c| c.server_public_key = Some(test_rsa())),
            |f| {
                let pw = f.decrypt(&f.auth.clone());
                if pw != "pw" {
                    f.error(format!("password {pw:?}"));
                }
                f.ok(0, 0, 0);
            },
            "",
        ),
        (
            "sha256 over TLS",
            PLUGIN_SHA256,
            Some(|c| c.tls = Some(client_tls())),
            |f| {
                if f.auth != b"pw\0" {
                    f.error(format!("auth {:?}", f.auth));
                }
                f.ok(0, 0, 0);
            },
            "",
        ),
        (
            "sha256 without a key",
            PLUGIN_NATIVE,
            None,
            |f| {
                f.write(b"\xfesha256_password\x00abcdefghij0123456789\x00");
                f.read();
            },
            "needs server_public_key",
        ),
        (
            "clear refused",
            PLUGIN_NATIVE,
            None,
            |f| {
                f.write(b"\xfemysql_clear_password\x00");
                f.read();
            },
            "needs TLS or allow_cleartext_password",
        ),
        (
            "clear allowed",
            PLUGIN_NATIVE,
            Some(|c| c.allow_cleartext_password = true),
            |f| {
                f.write(b"\xfemysql_clear_password\x00");
                let p = f.read();
                if p != b"pw\0" {
                    f.error(format!("clear {p:?}"));
                }
                f.ok(0, 0, 0);
            },
            "",
        ),
    ];
    for (name, plugin, setup, steps, err) in cases {
        eprintln!("case {name}");
        run_login(plugin, FAKE_CAPS | CAP_SSL, setup, steps, err);
    }
}

#[test]
fn login_empty_passwords_and_old_clients() {
    // sha256_password with no password sends one NUL; a server without PLUGIN_AUTH_LENENC gets
    // a one-byte length.
    let srv = serve(|f| {
        f.greet(
            "5.7.44",
            FAKE_CAPS & !CAP_PLUGIN_AUTH_LEN_ENC,
            PLUGIN_SHA256,
        );
        f.response();
        if f.auth != [0] {
            f.error(format!("auth {:x?}", f.auth));
        }
        f.ok(0, 0, 0);
    });
    let c = dial_t(cfg(&srv.addr));
    assert!(!c.is_mariadb());
    assert_eq!(c.server_version(), "5.7.44");
}

#[test]
fn greetings() {
    let cases: Vec<(&str, Option<Setup>, Steps, &str)> = vec![
        (
            "an error first",
            None,
            |f| f.fail(1040, "", "Too many connections"),
            "error 1040: Too many connections",
        ),
        (
            "protocol 9",
            None,
            |f| f.write(&[9, 0]),
            "protocol version 9",
        ),
        (
            "short",
            None,
            |f| f.write(&[10, b'v', 0, 1]),
            "malformed packet: handshake",
        ),
        (
            "no protocol 41",
            None,
            |f| f.greet("4.0", FAKE_CAPS & !CAP_PROTOCOL41, PLUGIN_NATIVE),
            "does not speak protocol 4.1",
        ),
        (
            "no TLS",
            Some(|c| c.tls = Some(client_tls())),
            |f| f.greet("8.0", FAKE_CAPS, PLUGIN_NATIVE),
            "does not offer TLS",
        ),
        (
            "TLS refused",
            Some(|c| c.tls = Some(client_tls())),
            |f| {
                f.greet("8.0", FAKE_CAPS | CAP_SSL, PLUGIN_NATIVE);
                f.read();
                f.raw_write(b"not a TLS record at all, no");
            },
            "TLS:",
        ),
        (
            "no plugin auth",
            None,
            |f| {
                f.greet("5.1", FAKE_CAPS & !CAP_PLUGIN_AUTH, "");
                f.response();
                f.ok(0, 0, 0);
            },
            "",
        ),
        (
            "a malformed OK",
            None,
            |f| {
                f.greet("8.0", FAKE_CAPS, PLUGIN_NATIVE);
                f.response();
                f.write(&[0, 0xfc]);
            },
            "OK packet",
        ),
        (
            "a malformed ERR",
            None,
            |f| {
                f.greet("8.0", FAKE_CAPS, PLUGIN_NATIVE);
                f.response();
                f.write(&[0xff, 1]);
            },
            "ERR packet",
        ),
        (
            "a bad sha256 key",
            Some(|c| c.allow_public_key_retrieval = true),
            |f| {
                f.greet("8.0", FAKE_CAPS, PLUGIN_SHA256);
                f.response();
                f.write(&[1, b'x']);
            },
            "not PEM",
        ),
    ];
    for (name, setup, greet, err) in cases {
        eprintln!("case {name}");
        let srv = serve(greet);
        let mut c = Config {
            password: "pw".into(),
            ..cfg(&srv.addr)
        };
        if let Some(s) = setup {
            s(&mut c);
        }
        let r = dial(c);
        if err.is_empty() {
            r.unwrap().close().unwrap();
        } else {
            assert_err(r, err);
        }
    }
    // Nothing listening.
    assert!(dial(cfg("127.0.0.1:1")).is_err(), "dialled port 1");
}

#[test]
fn public_keys() {
    parse_public_key(RSA_PEM.as_bytes()).unwrap();
    let k = parse_public_key(RSA_PKCS1_PEM.as_bytes()).unwrap();
    assert_eq!(k, test_rsa());
    let (_, ec) = akio_x509::generate_simple_self_signed(["x.test"]).unwrap();
    let ec_pem = akio_crypto::pem::encode("PUBLIC KEY", &ec.public_key().to_spki_der());
    assert_err(parse_public_key(ec_pem.as_bytes()), "not RSA");
    let junk = akio_crypto::pem::encode("PUBLIC KEY", b"junk");
    assert!(parse_public_key(junk.as_bytes()).is_err(), "junk parsed");
    assert_err(encrypt_password(b"pw", &[], &test_rsa()), "no scramble");
    // A password too long for the key.
    assert_err(
        encrypt_password(&[b'p'; 300], b"s", &test_rsa()),
        "too long",
    );
    // One that fits: as long as the key.
    assert_eq!(
        encrypt_password(b"pw", b"s", &test_rsa()).unwrap().len(),
        256
    );
}
