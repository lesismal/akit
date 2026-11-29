//! fit's `cover_test.go`.

use std::sync::mpsc;

use super::*;

fn err_write() -> Error {
    Error::Io("fake: write refused".to_owned())
}

/// A fake that logs in and reads commands until the client leaves.
fn serve_idle(f: &mut Fake) {
    f.login(FAKE_CAPS | CAP_DEPRECATE_EOF);
    loop {
        f.cmd();
    }
}

/// Each command whose packet cannot be written breaks the connection with the write's error,
/// and later calls fail with it.
#[test]
fn command_writes_fail() {
    let calls: Vec<(&str, fn(&mut Conn) -> Result<(), Error>)> = vec![
        ("ping", |c| c.ping()),
        ("prepare", |c| c.prepare("SELECT 1").map(|_| ())),
        // A packet past one payload: its first header, then its data.
        ("long header", |c| {
            c.exec(&"x".repeat(MAX_PAYLOAD), &[]).map(|_| ())
        }),
    ];
    for (name, call) in calls {
        let srv = serve(serve_idle);
        let mut c = dial_t(cfg(&srv.addr));
        c.fail_writes = Some(0);
        let e = call(&mut c).unwrap_err();
        assert_eq!(e.cause(), &err_write(), "{name}: {e}");
        assert!(c.err().is_some(), "{name}");
        assert_eq!(c.ping().unwrap_err().cause(), &err_write(), "{name}");
        assert_eq!(
            c.start_binlog(COM_BINLOG_DUMP, &[]).unwrap_err().cause(),
            &err_write(),
            "{name}"
        );
    }
    // The data after the first header.
    let srv = serve(serve_idle);
    let mut c = dial_t(cfg(&srv.addr));
    c.fail_writes = Some(1);
    let e = c.exec(&"x".repeat(MAX_PAYLOAD), &[]).unwrap_err();
    assert_eq!(e.cause(), &err_write(), "{e}");
}

/// An execute that cannot be written breaks the connection; the statements of a broken
/// connection fail to execute and to close.
#[test]
fn statement_writes_fail() {
    let srv = serve(|f| {
        f.login(FAKE_CAPS | CAP_DEPRECATE_EOF);
        f.cmd();
        f.prepare_ok(1, 1, &[]);
        f.cmd();
        f.prepare_ok(2, 1, &[]);
        loop {
            f.cmd();
        }
    });
    let mut c = dial_t(cfg(&srv.addr));
    let mut a = c.prepare("SELECT ?").unwrap();
    let mut b = c.prepare("SELECT ?").unwrap();
    c.fail_writes = Some(0);
    assert_eq!(
        a.exec(&mut c, &[1i64.into()]).unwrap_err().cause(),
        &err_write()
    );
    assert_eq!(
        b.exec(&mut c, &[1i64.into()]).unwrap_err().cause(),
        &err_write()
    );
    assert_eq!(b.close(&mut c).unwrap_err().cause(), &err_write());
}

/// An execute's parameters past the kept buffer's size go, and the buffer they took is not
/// kept for the next one.
#[test]
fn large_parameters() {
    let big = "p".repeat(2 * packet::KEEP_BUFFER);
    let (tx, got) = mpsc::channel();
    let srv = serve(move |f| {
        f.login(FAKE_CAPS | CAP_DEPRECATE_EOF);
        f.cmd();
        f.prepare_ok(1, 1, &[]);
        for _ in 0..2 {
            let (_, body) = f.cmd();
            let (_, vals) = f.execute(&body, 1);
            let n = match &vals[0] {
                Owned::Bytes(b) => b.len(),
                _ => 0,
            };
            tx.send(n).unwrap();
            f.ok(1, 0, STATUS_AUTOCOMMIT);
        }
        loop {
            f.cmd();
        }
    });
    let got = || got.recv_timeout(Duration::from_secs(10)).unwrap();
    let mut c = dial_t(cfg(&srv.addr));
    let mut st = c.prepare("INSERT INTO t VALUES (?)").unwrap();
    let res = st.exec(&mut c, &[(&big).into()]).unwrap();
    assert_eq!(res.affected_rows, 1);
    assert_eq!(got(), big.len());
    assert_eq!(
        (c.pvals.capacity(), c.ptypes.capacity()),
        (0, 0),
        "a buffer kept"
    );
    st.exec(&mut c, &["small".into()]).unwrap();
    assert_eq!(got(), 5);
    assert!(c.pvals.capacity() > 0);
}

/// The statement a query with arguments prepares is closed after its rows; a close that
/// cannot be written is the rows' error.
#[test]
fn query_with_args_close_fails() {
    let srv = serve(|f| {
        f.login(FAKE_CAPS | CAP_DEPRECATE_EOF);
        f.cmd();
        f.prepare_ok(1, 1, &[]);
        f.cmd();
        f.ok(0, 0, STATUS_AUTOCOMMIT);
        loop {
            f.cmd();
        }
    });
    let mut c = dial_t(cfg(&srv.addr));
    c.fail_writes = Some(2); // the prepare and the execute
    let e = match c.query("DO ?", &[1i64.into()]) {
        Ok(rows) => rows.close().unwrap_err(),
        Err(e) => e,
    };
    assert_eq!(e.cause(), &err_write(), "{e}");
    assert!(c.err().is_some());
}

/// The empty file answering LOAD DATA LOCAL cannot be written.
#[test]
fn load_data_local_write_fails() {
    let srv = serve(|f| {
        f.login(FAKE_CAPS | CAP_DEPRECATE_EOF);
        f.cmd();
        f.write(b"\xfb/etc/passwd");
        loop {
            f.read();
        }
    });
    let mut c = dial_t(cfg(&srv.addr));
    c.fail_writes = Some(1);
    let e = c
        .exec("LOAD DATA LOCAL INFILE '/etc/passwd' INTO TABLE t", &[])
        .unwrap_err();
    assert_eq!(e.cause(), &err_write(), "{e}");
}

/// Text inserts whose statement cannot be written, and prepared inserts whose prepare the
/// server refuses.
#[test]
fn insert_writes_fail() {
    let got = Arc::new(Mutex::new(Vec::new()));
    let srv = serve(literal::insert_fake(1 << 20, got.clone()));
    let mut c = dial_t(cfg(&srv.addr));
    let head = "INSERT INTO t (a, b) VALUES";
    c.insert_rows_text(head, &[vec![1i64.into(), "a".into()]], "")
        .unwrap();
    c.fail_writes = Some(0); // max_allowed_packet is known by now
    let e = c
        .insert_rows_text(head, &[vec![2i64.into(), "b".into()]], "")
        .unwrap_err();
    assert_eq!(e.cause(), &err_write(), "{e}");

    let srv = serve(|f| {
        f.login(FAKE_CAPS | CAP_DEPRECATE_EOF);
        f.cmd();
        f.columns(&[col("m", TYPE_LONGLONG)]);
        f.row1(b"64000000");
        f.end(0);
        f.cmd();
        f.fail(1146, "42S02", "Table 'db.t' doesn't exist");
        loop {
            f.cmd();
        }
    });
    let mut c = dial_t(cfg(&srv.addr));
    let e = c
        .insert_rows(
            "INSERT INTO t (a) VALUES",
            &[vec![Param::Bytes(br#"{"a":1}"#)]],
            "",
        )
        .unwrap_err();
    assert_eq!(e.server().map(|s| s.code), Some(1146), "{e}");
    assert!(c.err().is_none());
    assert_eq!(
        insert::row_size(&[
            Param::Bytes(b"[1]"),
            "ab".into(),
            Param::Bytes(b"c"),
            Param::Time(0),
            7i64.into()
        ]),
        5 * 11 + 3 + 2 + 1 + 4
    );
}

/// Rows closed with results left read them all, OKs and result sets, and leave the
/// connection usable.
#[test]
fn more_results_closed() {
    let srv = serve(|f| {
        f.login(FAKE_CAPS | CAP_DEPRECATE_EOF);
        f.cmd();
        f.ok(1, 0, STATUS_AUTOCOMMIT | STATUS_MORE_RESULTS_EXIST);
        f.columns(&[col("a", TYPE_VAR_STRING)]);
        f.row1(b"x");
        f.row1(b"y");
        f.end(STATUS_AUTOCOMMIT | STATUS_MORE_RESULTS_EXIST);
        f.ok(2, 0, STATUS_AUTOCOMMIT);
        f.cmd();
        f.ok(0, 0, STATUS_AUTOCOMMIT);
        loop {
            f.cmd();
        }
    });
    let mut c = dial_t(cfg(&srv.addr));
    let rows = c.query("CALL p()", &[]).unwrap();
    rows.close().unwrap();
    c.ping().unwrap();
}

/// A packet past one payload cut in its middle, and a packet whose bytes stop coming until
/// the timeout.
#[test]
fn packet_reads_cut() {
    let srv = serve(|f| {
        f.login(FAKE_CAPS);
        f.cmd();
        let mut b = vec![0xff, 0xff, 0xff, 1];
        b.extend_from_slice(&[0; 100]);
        f.raw_write(&b);
    });
    let mut c = dial_t(cfg(&srv.addr));
    assert_err(c.ping(), "unexpected EOF");
    let (stop_tx, stop) = mpsc::channel::<()>();
    let srv = serve(move |f| {
        f.login(FAKE_CAPS);
        f.cmd();
        f.raw_write(&[100, 0, 0, 1, 0, 0]);
        let _ = stop.recv_timeout(Duration::from_secs(30));
    });
    // Long enough for the login on a slow runner.
    let mut c = dial_t(Config {
        timeout: Duration::from_secs(2),
        ..cfg(&srv.addr)
    });
    let e = c.ping().unwrap_err();
    drop(stop_tx);
    assert_eq!(e.cause(), &Error::TimedOut, "{e}");
}

/// Once the connection's context is done, its writes fail at once.
#[test]
fn cancelled_call_writes() {
    let srv = serve(|f| {
        f.login(FAKE_CAPS);
        loop {
            f.cmd();
        }
    });
    let ctx = Ctx::new();
    let mut c = Conn::dial(net(), cfg(&srv.addr), &ctx).unwrap();
    ctx.cancel();
    let b = c.start_command(COM_PING);
    assert_eq!(c.write_packet(b).unwrap_err(), Error::Stopped);
}

/// Data sent past the greeting before TLS, a plugin the client cannot answer, and passwords
/// too long for the server's RSA key.
#[test]
fn login_errors() {
    // The greeting and a stray packet in one write.
    let srv = serve(|f| {
        f.start_capture();
        f.greet("8.4.3", FAKE_CAPS | CAP_SSL, PLUGIN_NATIVE);
        f.write(b"stray");
        f.flush_capture();
        // The client may answer before it sees the stray packet: what it sends is not
        // checked, only read until it hangs up.
        f.drain();
    });
    let e = dial(Config {
        tls: Some(client_tls()),
        ..cfg(&srv.addr)
    })
    .unwrap_err();
    assert!(matches!(e.cause(), Error::Malformed(_)), "{e}");
    assert!(e.to_string().contains("after the greeting"), "{e}");

    let srv = serve(|f| {
        f.greet("8.4.3", FAKE_CAPS, PLUGIN_SHA256);
        f.read();
    });
    assert_err(
        dial(Config {
            password: "pw".into(),
            ..cfg(&srv.addr)
        }),
        "needs server_public_key",
    );

    let long = "p".repeat(300);
    let srv = serve(|f| {
        f.greet("8.4.3", FAKE_CAPS, PLUGIN_SHA256);
        f.response();
        let mut b = vec![1];
        b.extend_from_slice(RSA_PEM.as_bytes());
        f.write(&b);
        f.read();
    });
    assert_err(
        dial(Config {
            password: long.clone(),
            allow_public_key_retrieval: true,
            ..cfg(&srv.addr)
        }),
        "too long",
    );

    let srv = serve(|f| {
        f.greet("8.4.3", FAKE_CAPS, PLUGIN_CACHING_SHA2);
        f.response();
        f.write(&[1, CACHING_FULL_AUTH]);
        f.read();
    });
    assert_err(
        dial(Config {
            password: long,
            server_public_key: Some(test_rsa()),
            ..cfg(&srv.addr)
        }),
        "too long",
    );
}
