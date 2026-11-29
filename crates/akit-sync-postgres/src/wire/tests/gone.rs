//! fit's `gone_test.go`.

use akit_sync::{Ctx, Value};

use super::super::types::{OID_INT4, OID_TEXT, append_param, decode_binary, decode_numeric};
use super::super::{Conn, Error, Lsn, SslMode, TlsOptions, append_copy_row};
use super::wire::numeric;
use super::{
    Fake, FakeOpts, cfg, connect, fake_server, fake_server_opts, net, repl_session, session,
    test_cert, u16b, u32b,
};

/// The server goes away after reading a request, before answering: each call fails with the
/// connection's error and leaves the connection broken.
#[test]
fn server_gone_mid_call() {
    type Call = fn(&mut Conn) -> Result<(), Error>;
    let cases: Vec<(&str, fn(&mut Fake), Call)> = vec![
        (
            "copy in",
            |f| {
                f.read();
            },
            |c| c.copy_in("COPY t FROM STDIN").map(|_| ()),
        ),
        (
            "copy in close",
            |f| {
                f.read();
                f.send(b'G', &[&[0], &u16b(0)]);
                f.read_copy();
            },
            |c| {
                let mut w = c
                    .copy_in("COPY t FROM STDIN")
                    .map_err(|e| Error::Other(format!("unexpected: {e}")))?;
                w.write_row(&[Value::String("a".into()), Value::Int(1)])
                    .map_err(|e| Error::Other(format!("unexpected: {e}")))?;
                w.close().map(|_| ())
            },
        ),
        (
            "copy to",
            |f| {
                f.read();
                f.send(b'H', &[&[0], &u16b(0)]);
            },
            |c| {
                c.copy_to("COPY t TO STDOUT", &mut std::io::sink())
                    .map(|_| ())
            },
        ),
        (
            "prepare",
            |f| {
                f.until(b'S');
            },
            |c| c.prepare("s", "SELECT 1").map(|_| ()),
        ),
        (
            "query",
            |f| {
                f.prepared(&[], &[("a", OID_TEXT)]);
                f.until(b'S');
            },
            |c| {
                let st = c
                    .prepare("s", "SELECT 1")
                    .map_err(|e| Error::Other(format!("unexpected: {e}")))?;
                c.query_stmt(&st, &[]).map(|_| ())
            },
        ),
        (
            "error then gone",
            |f| {
                f.read();
                f.err_resp("42P01", "no such table");
            },
            |c| c.copy_in("COPY t FROM STDIN").map(|_| ()),
        ),
        (
            "short body",
            |f| {
                f.read();
                f.write(&[b'T', 0, 0, 0, 40]); // the header, no body
            },
            |c| c.simple_query("SELECT 1").map(|_| ()),
        ),
    ];
    for (name, script, call) in cases {
        let (mut conn, _srv) = session(script);
        let e = call(&mut conn)
            .err()
            .unwrap_or_else(|| panic!("{name}: no error"));
        assert!(!e.to_string().contains("unexpected: "), "{name}: {e}");
        // A server error before the connection went: the drain reading to ReadyForQuery is
        // what ended it; either way it is broken.
        assert!(
            conn.err().is_some(),
            "{name}: {e}, the connection is not broken"
        );
        if name == "short body" {
            assert_eq!(e, Error::UnexpectedEof, "{name}");
        }
    }
}

#[test]
fn startup_gone_after_auth() {
    let srv = fake_server(|f| {
        f.startup();
        f.send(b'R', &[&u32b(0)]);
    });
    assert_eq!(connect(cfg(&srv.addr)).unwrap_err(), Error::UnexpectedEof);
}

#[test]
fn replication_gone() {
    // START_REPLICATION read, then nothing.
    let (mut c, _s1) = repl_session("16.4", |f| {
        f.read();
    });
    assert!(c.start_replication("s", Lsn(0), &[]).is_err());
    assert!(c.err().is_some());

    // A context done before the command: refused, the connection kept.
    let srv = fake_server(|f| {
        f.startup();
        f.ready();
        f.until(b'X');
    });
    let ctx = Ctx::new();
    let mut conf = cfg(&srv.addr);
    conf.replication = true;
    let mut c = Conn::connect(&net(), &ctx, conf).unwrap();
    ctx.cancel();
    assert_eq!(c.start_replication("s", Lsn(0), &[]), Err(Error::Stopped));
    assert_eq!(c.err(), None);

    // In the stream, the server goes after the CopyDone.
    let (mut c, _s2) = repl_session("16.4", |f| {
        f.read();
        f.send(b'W', &[&[0], &u16b(0)]);
        f.until(b'c');
    });
    c.start_replication("s", Lsn(0), &[]).unwrap();
    assert!(c.end_replication().is_err());
    assert!(c.err().is_some());

    // A context that is done refuses the receive without touching the stream.
    let srv = fake_server(|f| {
        f.startup();
        f.ready();
        f.read();
        f.send(b'W', &[&[0], &u16b(0)]);
        f.until(b'X');
    });
    let ctx = Ctx::new();
    let mut conf = cfg(&srv.addr);
    conf.replication = true;
    let mut c = Conn::connect(&net(), &ctx, conf).unwrap();
    c.start_replication("s", Lsn(0), &[]).unwrap();
    ctx.cancel();
    assert_eq!(c.receive_replication().err(), Some(Error::Stopped));
    assert_eq!(c.err(), None);
}

#[test]
fn scram_only_plus_unbindable() {
    // The server offers only -PLUS over TLS with a certificate whose hash cannot bind: with
    // binding preferred, nothing is left to use.
    let (cert, roots, _) = test_cert(true);
    let srv = fake_server_opts(
        FakeOpts {
            cert: Some(cert),
            ..FakeOpts::default()
        },
        |f| {
            f.startup();
            f.scram("secret", &["SCRAM-SHA-256-PLUS"], &[]);
        },
    );
    let mut c = cfg(&srv.addr);
    c.ssl_mode = SslMode::VerifyFull;
    c.tls = TlsOptions {
        roots: Some(roots),
        ..TlsOptions::default()
    };
    "secret".clone_into(&mut c.password);
    let e = connect(c).unwrap_err();
    assert!(e.to_string().contains("no SASL mechanism"), "{e}");
}

#[test]
fn malformed_values() {
    // A numeric whose digits do not match its count.
    let mut b = numeric(0, 0, 0, &[1, 2]);
    b.push(0);
    assert!(
        decode_numeric(&b).is_err(),
        "a numeric of a bad length decoded"
    );
    // Dimensions whose product passes the bytes there are.
    let mut b = u32b(2);
    for v in [0, OID_INT4, 6, 1, 6, 1] {
        b.extend_from_slice(&u32b(v));
    }
    let e = decode_binary(1007, &b).unwrap_err();
    assert!(e.to_string().contains("malformed"), "{e}");
    // Elements cut short of their length words.
    let mut b = u32b(1);
    for v in [0, OID_INT4, 3, 1, 4, 9] {
        b.extend_from_slice(&u32b(v));
    }
    let e = decode_binary(1007, &b).unwrap_err();
    assert!(e.to_string().contains("short"), "{e}");
    // A NULL element of an array.
    let mut got = Vec::new();
    let a = Value::Array(vec![Value::Null, Value::Int(1)]);
    assert!(append_param(&mut got, 0, &a).unwrap());
    assert_eq!(got, br#"{NULL,"1"}"#);
}

#[test]
fn copy_row_carriage_return() {
    let mut got = Vec::new();
    append_copy_row(&mut got, &[Value::String("a\rb".into()), Value::Null]).unwrap();
    assert_eq!(got, b"a\\rb\t\\N\n");
}
