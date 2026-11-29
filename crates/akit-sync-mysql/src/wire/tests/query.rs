//! fit's `query_test.go`.

use std::time::Instant;

use super::*;

/// Columns of every kind, with a text row of them and the values it reads as.
fn text_types() -> Vec<(Column, Option<&'static [u8]>, Owned)> {
    vec![
        (col("ti", TYPE_TINY), Some(b"-128"), Owned::Int(-128)),
        (
            colf("tiu", TYPE_TINY, FLAG_UNSIGNED),
            Some(b"255"),
            Owned::Uint(255),
        ),
        (
            col("bi", TYPE_LONGLONG),
            Some(b"-9223372036854775808"),
            Owned::Int(i64::MIN),
        ),
        (
            colf("biu", TYPE_LONGLONG, FLAG_UNSIGNED),
            Some(b"18446744073709551615"),
            Owned::Uint(u64::MAX),
        ),
        (
            colf("y", TYPE_YEAR, FLAG_UNSIGNED),
            Some(b"2155"),
            Owned::Int(2155),
        ),
        (col("f", TYPE_FLOAT), Some(b"-1.5"), Owned::Float(-1.5)),
        (
            col("d", TYPE_DOUBLE),
            Some(b"1.25e-300"),
            Owned::Double(1.25e-300),
        ),
        (
            col("dt", TYPE_DATE),
            Some(b"2026-11-08"),
            Owned::DateTime(dt(2026, 11, 8, 0, 0, 0, 0)),
        ),
        (
            col("dtm", TYPE_DATETIME),
            Some(b"2026-11-08 01:02:03.5"),
            Owned::DateTime(dt(2026, 11, 8, 1, 2, 3, 500_000)),
        ),
        (
            col("ts", TYPE_TIMESTAMP),
            Some(b"0000-00-00 00:00:00"),
            Owned::DateTime(DateTime::default()),
        ),
        (
            col("tm", TYPE_TIME),
            Some(b"-838:59:58.999999"),
            Owned::Time(-hms(838, 59, 58, 999_999)),
        ),
        (
            col("tm0", TYPE_TIME),
            Some(b"01:00:00"),
            Owned::Time(hms(1, 0, 0, 0)),
        ),
        (col("de", TYPE_NEWDECIMAL), Some(b"-1.50"), bytes("-1.50")),
        (
            Column {
                collation: 45,
                ..col("s", TYPE_VAR_STRING)
            },
            Some("héllo".as_bytes()),
            bytes("héllo"),
        ),
        (col("n", TYPE_VAR_STRING), None, Owned::Null),
        (col("e", TYPE_STRING), Some(b""), bytes("")),
    ]
}

#[test]
fn text_query() {
    for deprecate in [false, true] {
        let caps = if deprecate {
            FAKE_CAPS | CAP_DEPRECATE_EOF
        } else {
            FAKE_CAPS
        };
        let srv = serve(move |f| {
            f.login(caps);
            loop {
                let (cmd, body) = f.cmd();
                if cmd != COM_QUERY {
                    return;
                }
                let q = String::from_utf8(body).unwrap();
                match q.as_str() {
                    "SELECT types" => {
                        let tt = text_types();
                        let cols: Vec<Column> = tt.iter().map(|t| t.0.clone()).collect();
                        let row: Vec<Option<&[u8]>> = tt.iter().map(|t| t.1).collect();
                        f.columns(&cols);
                        f.text_row(&row);
                        f.text_row(&row);
                        f.end(STATUS_AUTOCOMMIT);
                    }
                    "INSERT" => f.write(b"\x00\x03\x07\x02\x00\x01\x00Records: 3"),
                    "CALL" => {
                        f.columns(&[col("a", TYPE_LONG)]);
                        f.row1(b"1");
                        f.end(STATUS_MORE_RESULTS_EXIST);
                        f.columns(&[col("b", TYPE_LONG)]);
                        f.row1(b"2");
                        f.row1(b"3");
                        f.end(STATUS_MORE_RESULTS_EXIST);
                        f.ok(0, 0, STATUS_AUTOCOMMIT);
                    }
                    "START TRANSACTION" => f.ok(0, 0, STATUS_IN_TRANS),
                    "COMMIT" | "ROLLBACK" => f.ok(0, 0, STATUS_AUTOCOMMIT),
                    _ => f.fail(1064, "42000", &format!("syntax: {q}")),
                }
            }
        });
        let mut c = dial_t(Config {
            password: "pw".into(),
            ..cfg(&srv.addr)
        });
        let tt = text_types();
        {
            let mut rows = c.query("SELECT types", &[]).unwrap();
            assert_eq!(rows.columns().len(), tt.len());
            let mut n = 0;
            while rows.next_row().unwrap() {
                for (i, v) in row_of(&rows).into_iter().enumerate() {
                    assert_eq!(v, tt[i].2, "{}", tt[i].0.name);
                }
                n += 1;
            }
            assert!(rows.err().is_none());
            assert_eq!(n, 2);
            assert_eq!(rows.result().status, STATUS_AUTOCOMMIT);
            assert!(!rows.next_result_set().unwrap(), "a second result set");
            rows.close().unwrap();
        }
        let res = c.exec("INSERT", &[]).unwrap();
        assert_eq!(
            res,
            ExecResult {
                affected_rows: 3,
                last_insert_id: 7,
                status: 2,
                warnings: 1,
                info: "Records: 3".into()
            }
        );
        c.begin_transaction().unwrap();
        assert!(c.in_transaction());
        c.rollback().unwrap();
        assert!(!c.in_transaction());
        c.begin_transaction().unwrap();
        c.commit().unwrap();
        assert!(!c.in_transaction());
        // Several results, read and skipped.
        {
            let mut rows = c.query("CALL", &[]).unwrap();
            let mut got = Vec::new();
            loop {
                let mut k = 0;
                while rows.next_row().unwrap() {
                    k += 1;
                }
                got.push(k);
                if !rows.next_result_set().unwrap() {
                    break;
                }
            }
            assert_eq!(got, [1, 2, 0]);
            rows.close().unwrap();
        }
        // Rows dropped unread are read to their end: the connection is free.
        drop(c.query("CALL", &[]).unwrap());
        c.exec("INSERT", &[]).unwrap();
        c.close().unwrap();
    }
}

#[test]
fn text_query_errors() {
    let srv = serve(|f| {
        f.login(FAKE_CAPS);
        loop {
            let (cmd, body) = f.cmd();
            if cmd != COM_QUERY {
                return;
            }
            match &body[..] {
                b"ERR" => {
                    f.columns(&[col("a", TYPE_LONG)]);
                    f.row1(b"1");
                    f.fail(1317, "70100", "interrupted");
                }
                b"INFILE" => {
                    f.write(b"\xfbfile.csv");
                    let p = f.read();
                    if !p.is_empty() {
                        f.error(format!("infile answer {p:?}"));
                    }
                    f.ok(0, 0, 0);
                }
                b"BAD" => f.fail(1064, "42000", "syntax"),
                b"TX" => f.ok(0, 0, STATUS_IN_TRANS),
                _ => f.write(&[0, 0, 0]),
            }
        }
    });
    let mut c = dial_t(cfg(&srv.addr));
    {
        let mut rows = c.query("ERR", &[]).unwrap();
        assert!(rows.next_row().unwrap());
        let e = rows.next_row().unwrap_err();
        assert_eq!(e.server().unwrap().code, 1317);
        assert!(rows.close().is_err());
    }
    assert!(c.err().is_none());
    assert_err(c.exec("INFILE", &[]), "LOCAL");
    let e = c.exec("BAD", &[]).unwrap_err();
    assert_eq!(e.server().unwrap().code, 1064);
    c.exec("TX", &[]).unwrap();
    assert!(c.in_transaction());
    // The fake's OK has no status: a short OK read.
    assert!(c.commit().is_err(), "a short OK read");
}

/// Runs one query against a fake answering it with `script`, and returns the rows' error,
/// which must break the connection.
fn broken(caps: u32, script: fn(&mut Fake)) -> Error {
    let srv = serve(move |f| {
        f.login(caps);
        f.cmd();
        script(f);
        thread::sleep(Duration::from_millis(50));
    });
    let mut c = dial_t(cfg(&srv.addr));
    let err = match c.query("SELECT", &[]) {
        Err(e) => e,
        Ok(mut rows) => {
            let e = loop {
                match rows.next_row() {
                    Ok(true) => {}
                    Ok(false) => panic!("rows ended without an error"),
                    Err(e) => break e,
                }
            };
            assert_eq!(rows.close().unwrap_err(), e, "close and err differ");
            e
        }
    };
    let broke = c.err().cloned().expect("not broken");
    assert_eq!(c.ping().unwrap_err(), broke, "a broken connection pinged");
    err
}

#[test]
fn broken_results() {
    let cases: Vec<(&str, u32, fn(&mut Fake), &str)> = vec![
        (
            "closed mid-result",
            FAKE_CAPS,
            |f| {
                f.columns(&[col("a", TYPE_LONG)]);
                f.row1(b"1");
                f.close();
            },
            "EOF",
        ),
        (
            "closed mid-packet",
            FAKE_CAPS,
            |f| {
                f.columns(&[col("a", TYPE_LONG)]);
                let seq = f.seq;
                f.raw_write(&[10, 0, 0, seq, 1]);
                f.close();
            },
            "unexpected EOF",
        ),
        (
            "closed before the columns",
            FAKE_CAPS,
            |f| {
                f.write(&[1]);
                f.close();
            },
            "EOF",
        ),
        ("closed before the header", FAKE_CAPS, |f| f.close(), "EOF"),
        (
            "out of order",
            FAKE_CAPS,
            |f| {
                f.seq = 5;
                f.write(&[0, 0, 0, 0, 0]);
            },
            "packet 5, expected 1",
        ),
        (
            "a column count of 0",
            FAKE_CAPS,
            |f| f.write(&[0xfc, 0, 0]),
            "column count",
        ),
        (
            "a malformed column",
            FAKE_CAPS,
            |f| {
                f.write(&[1]);
                f.write(&[3, b'd']);
            },
            "column definition",
        ),
        (
            "no EOF after the columns",
            FAKE_CAPS,
            |f| {
                f.write(&[1]);
                f.write(&col_def(&col("a", TYPE_LONG)));
                f.row1(b"1");
            },
            "no EOF",
        ),
        (
            "closed before the EOF",
            FAKE_CAPS,
            |f| {
                f.write(&[1]);
                f.write(&col_def(&col("a", TYPE_LONG)));
                f.close();
            },
            "EOF",
        ),
        (
            "an empty row",
            FAKE_CAPS,
            |f| {
                f.columns(&[col("a", TYPE_LONG)]);
                f.write(&[]);
            },
            "empty row",
        ),
        (
            "a short row",
            FAKE_CAPS,
            |f| {
                f.columns(&[col("a", TYPE_LONG)]);
                f.write(&[5, b'1']);
            },
            "text row",
        ),
        (
            "a long row",
            FAKE_CAPS,
            |f| {
                f.columns(&[col("a", TYPE_LONG)]);
                f.text_row(&[Some(b"1"), Some(b"2")]);
            },
            "longer than its columns",
        ),
        (
            "a bad integer",
            FAKE_CAPS,
            |f| {
                f.columns(&[col("a", TYPE_LONG)]);
                f.row1(b"x");
            },
            "column a",
        ),
        (
            "a bad date",
            FAKE_CAPS,
            |f| {
                f.columns(&[col("d", TYPE_DATE)]);
                f.row1(b"2026/11/08");
            },
            "column d",
        ),
        (
            "a bad time",
            FAKE_CAPS,
            |f| {
                f.columns(&[col("t", TYPE_TIME)]);
                f.row1(b"1:2");
            },
            "column t",
        ),
        (
            "a malformed end",
            FAKE_CAPS | CAP_DEPRECATE_EOF,
            |f| {
                f.columns(&[col("a", TYPE_LONG)]);
                f.write(&[0xfe, 0xfc]);
            },
            "OK packet",
        ),
        (
            "a malformed OK",
            FAKE_CAPS,
            |f| f.write(&[0, 0xfd, 1]),
            "OK packet",
        ),
        (
            "closed after an infile",
            FAKE_CAPS,
            |f| {
                f.write(b"\xfbx");
                f.read();
                f.close();
            },
            "EOF",
        ),
    ];
    for (name, caps, script, want) in cases {
        let e = broken(caps, script);
        assert!(
            e.to_string().contains(want),
            "{name}: got {e}, want {want:?}"
        );
    }
}

#[test]
fn packets_past_one_payload() {
    let big: Arc<Vec<u8>> = Arc::new(
        b"0123456789abcdef"
            .iter()
            .copied()
            .cycle()
            .take((MAX_PAYLOAD / 16 + 100) * 16)
            .collect(),
    );
    // With the command byte, one whole payload.
    let exact = "x".repeat(MAX_PAYLOAD - 1);
    let big2 = big.clone();
    let srv = serve(move |f| {
        f.login(FAKE_CAPS);
        loop {
            let (cmd, body) = f.cmd();
            if cmd != COM_QUERY {
                return;
            }
            if body != b"ROW" {
                f.ok(body.len() as u64, 0, 0);
                continue;
            }
            f.columns(&[col("b", TYPE_LONG_BLOB)]);
            f.row1(&big2);
            f.row1(b"small");
            f.end(0);
        }
    });
    let mut c = dial_t(cfg(&srv.addr));
    let res = c.exec(&exact, &[]).unwrap();
    assert_eq!(res.affected_rows, exact.len() as u64);
    let big_s = String::from_utf8(big.to_vec()).unwrap();
    let res = c.exec(&big_s, &[]).unwrap();
    assert_eq!(res.affected_rows, big.len() as u64);
    {
        let mut rows = c.query("ROW", &[]).unwrap();
        assert!(rows.next_row().unwrap());
        assert_eq!(rows.value(0), Some(Value::Bytes(&big)), "the big row");
        assert!(rows.next_row().unwrap());
        assert_eq!(rows.value(0), Some(Value::Bytes(b"small")));
        rows.close().unwrap();
    }
    c.exec("x", &[]).unwrap();
    assert!(c.wbuf.capacity() <= packet::KEEP_BUFFER);
    assert!(c.rbuf.capacity() <= packet::KEEP_BUFFER);
}

#[test]
fn packet_too_large() {
    let srv = serve(|f| {
        f.login(FAKE_CAPS);
        f.cmd();
        f.columns(&[col("b", TYPE_BLOB)]);
        f.row1(&[0; 2000]);
    });
    let mut c = dial_t(Config {
        max_packet_size: 1000,
        ..cfg(&srv.addr)
    });
    let mut rows = c.query("SELECT", &[]).unwrap();
    let e = rows.next_row().unwrap_err();
    assert!(matches!(e.cause(), Error::PacketTooLarge(_)), "{e}");
}

/// A fake that logs in, reads a command, and says nothing until the client leaves.
fn silent(f: &mut Fake) {
    f.login(FAKE_CAPS);
    f.cmd();
    f.read();
}

#[test]
fn timeouts() {
    let srv = serve(silent);
    let mut c = dial_t(Config {
        timeout: Duration::from_millis(100),
        ..cfg(&srv.addr)
    });
    let e = c.exec("SELECT SLEEP(10)", &[]).unwrap_err();
    assert_eq!(e.cause(), &Error::TimedOut, "timeout: {e}");

    // The context cancelled mid-call.
    let srv = serve(silent);
    let ctx = Ctx::new();
    let mut c = Conn::dial(net(), cfg(&srv.addr), &ctx).unwrap();
    let ctx2 = ctx.clone();
    let t = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        ctx2.cancel();
    });
    let start = Instant::now();
    let e = c.exec("SELECT SLEEP(10)", &[]).unwrap_err();
    t.join().unwrap();
    assert_eq!(e.cause(), &Error::Stopped, "a context cancelled: {e}");
    assert!(start.elapsed() < Duration::from_secs(10));

    // A context done before the call does not break the connection.
    let srv = serve(|f| {
        f.login(FAKE_CAPS);
        f.cmd();
        f.ok(0, 0, 0);
    });
    let ctx = Ctx::new();
    let mut c = Conn::dial(net(), cfg(&srv.addr), &ctx).unwrap();
    ctx.cancel();
    assert_eq!(c.ping().unwrap_err(), Error::Stopped);
    assert!(c.err().is_none());

    // A dial cancelled.
    let srv = serve(|_| {});
    assert_eq!(
        Conn::dial(net(), cfg(&srv.addr), &ctx).unwrap_err(),
        Error::Stopped
    );

    // A greeting that never comes.
    let srv = serve(|f| {
        f.read();
    });
    let e = dial(Config {
        timeout: Duration::from_millis(100),
        ..cfg(&srv.addr)
    })
    .unwrap_err();
    assert_eq!(e.cause(), &Error::TimedOut, "{e}");
}

#[test]
fn writes_fail() {
    let srv = serve(|f| f.login(FAKE_CAPS));
    let mut c = dial_t(cfg(&srv.addr));
    c.t.close();
    assert!(
        c.query("SELECT 1", &[]).is_err(),
        "query on a closed socket"
    );
    let mut c = dial_t(cfg(&serve(|f| f.login(FAKE_CAPS)).addr));
    c.t.close();
    assert!(c.prepare("SELECT 1").is_err(), "prepare on a closed socket");
    let mut c = dial_t(cfg(&serve(|f| f.login(FAKE_CAPS)).addr));
    c.t.close();
    assert!(c.ping().is_err(), "ping on a closed socket");
    c.close().unwrap();
}

#[test]
fn ping_answers() {
    for (name, answer) in [
        ("unexpected", Some(&[7u8][..])),
        ("empty", Some(&[][..])),
        ("none", None),
    ] {
        let srv = serve(move |f| {
            f.login(FAKE_CAPS);
            f.cmd();
            if let Some(a) = answer {
                f.write(a);
            }
        });
        let mut c = dial_t(cfg(&srv.addr));
        assert!(c.ping().is_err(), "{name}");
        assert!(c.err().is_some(), "{name}");
    }
}

/// Encodes `p` as a parameter and decodes it as a binary value of `col`.
fn round_trip(p: Param<'_>, col: &Column, zone: &Zone) -> Owned {
    let (mut ts, mut vs) = (Vec::new(), Vec::new());
    let null = append_param(&mut ts, &mut vs, p, zone);
    assert!(!null && ts.len() == 2, "{p:?}");
    if matches!(
        col.typ,
        TYPE_TINY | TYPE_LONGLONG | TYPE_FLOAT | TYPE_DOUBLE
    ) {
        assert_eq!(ts[0], col.typ, "{p:?}: type");
    }
    let (v, bad, left) = binary_owned(col, &vs);
    assert!(!bad && left == 0, "{p:?}");
    v
}

#[test]
fn values_round_trip() {
    let zone = Zone::fixed("x", 3600);
    let at = at_2026_01_02();
    let u = |t| colf("", t, FLAG_UNSIGNED);
    let s = |t| col("", t);
    let cases: Vec<(Param<'_>, Column, Owned)> = vec![
        (true.into(), s(TYPE_TINY), Owned::Int(1)),
        (false.into(), s(TYPE_TINY), Owned::Int(0)),
        ((-5i8).into(), s(TYPE_LONGLONG), Owned::Int(-5)),
        ((-5i16).into(), s(TYPE_LONGLONG), Owned::Int(-5)),
        ((-5i32).into(), s(TYPE_LONGLONG), Owned::Int(-5)),
        ((-5isize).into(), s(TYPE_LONGLONG), Owned::Int(-5)),
        (i64::MIN.into(), s(TYPE_LONGLONG), Owned::Int(i64::MIN)),
        (5usize.into(), u(TYPE_LONGLONG), Owned::Uint(5)),
        (5u8.into(), u(TYPE_LONGLONG), Owned::Uint(5)),
        (5u16.into(), u(TYPE_LONGLONG), Owned::Uint(5)),
        (5u32.into(), u(TYPE_LONGLONG), Owned::Uint(5)),
        (u64::MAX.into(), u(TYPE_LONGLONG), Owned::Uint(u64::MAX)),
        (1.5f32.into(), s(TYPE_FLOAT), Owned::Float(1.5)),
        (2.5f64.into(), s(TYPE_DOUBLE), Owned::Double(2.5)),
        ("s".into(), s(TYPE_STRING), bytes("s")),
        (
            (&[0u8, 1][..]).into(),
            s(TYPE_BLOB),
            Owned::Bytes(vec![0, 1]),
        ),
        (Param::Bytes(b"{}"), s(TYPE_JSON), bytes("{}")),
        (
            DateTime::default().into(),
            s(TYPE_DATETIME),
            Owned::DateTime(DateTime::default()),
        ),
        (
            dt(2026, 1, 2, 0, 0, 0, 0).into(),
            s(TYPE_DATE),
            Owned::DateTime(dt(2026, 1, 2, 0, 0, 0, 0)),
        ),
        (
            dt(2026, 1, 2, 0, 0, 1, 0).into(),
            s(TYPE_DATETIME),
            Owned::DateTime(dt(2026, 1, 2, 0, 0, 1, 0)),
        ),
        (
            dt(2026, 1, 2, 3, 4, 5, 6).into(),
            s(TYPE_TIMESTAMP),
            Owned::DateTime(dt(2026, 1, 2, 3, 4, 5, 6)),
        ),
        (
            Param::SystemTime(at),
            s(TYPE_DATETIME),
            Owned::DateTime(dt(2026, 1, 2, 4, 4, 5, 6)),
        ),
        (Param::Time(0), s(TYPE_TIME), Owned::Time(0)),
        (
            Param::Time(-hms(30, 0, 1, 0)),
            s(TYPE_TIME),
            Owned::Time(-hms(30, 0, 1, 0)),
        ),
        (
            Param::Time(hms(1, 0, 0, 1)),
            s(TYPE_TIME),
            Owned::Time(hms(1, 0, 0, 1)),
        ),
    ];
    for (p, c, want) in &cases {
        assert_eq!(&round_trip(*p, c, &zone), want, "{p:?}");
    }
    for p in [Param::Null, Param::from(None::<i64>)] {
        let (mut ts, mut vs) = (Vec::new(), Vec::new());
        assert!(
            append_param(&mut ts, &mut vs, p, &zone),
            "{p:?} is not NULL"
        );
        assert_eq!(ts[0], TYPE_NULL);
    }
    // Binary values of the narrower types, and malformed temporals.
    let narrow: Vec<(Column, &[u8], Owned)> = vec![
        (s(TYPE_TINY), &[0xff], Owned::Int(-1)),
        (u(TYPE_TINY), &[0xff], Owned::Uint(255)),
        (s(TYPE_SHORT), &[0xff, 0xff], Owned::Int(-1)),
        (u(TYPE_SHORT), &[0xff, 0xff], Owned::Uint(65535)),
        (s(TYPE_YEAR), &[0x6b, 0x08], Owned::Int(2155)),
        (s(TYPE_LONG), &[0xff; 4], Owned::Int(-1)),
        (
            u(TYPE_INT24),
            &[0xff, 0xff, 0xff, 0],
            Owned::Uint(16_777_215),
        ),
        (s(TYPE_LONGLONG), &[0xff; 8], Owned::Int(-1)),
        (
            s(TYPE_NEWDECIMAL),
            &[4, b'1', b'.', b'5', b'0'],
            bytes("1.50"),
        ),
    ];
    for (c, b, want) in narrow {
        let (v, bad, _) = binary_owned(&c, b);
        assert_eq!(v, want, "{b:x?}");
        assert!(!bad);
    }
    for (t, b) in [
        (TYPE_DATETIME, &[5u8, 0, 0, 0, 0, 0][..]),
        (TYPE_TIME, &[5, 0, 0, 0, 0, 0][..]),
        (TYPE_LONGLONG, &[1][..]),
    ] {
        let (_, bad, _) = binary_owned(&s(t), b);
        assert!(bad, "{b:x?} read as type {t:x}");
    }
}

/// 2026-01-02 03:04:05.000006 UTC.
fn at_2026_01_02() -> std::time::SystemTime {
    std::time::UNIX_EPOCH + Duration::new(1_767_323_045, 6_000)
}

#[test]
fn temporal_text() {
    for s in [
        "2026-11-08 1",
        "2026-1x-08",
        "2026-11-08 01:02:03.1234567",
        "2026-11-08 0x:02:03",
        "2026-11-08T01:02:03",
        "x026-11-08",
    ] {
        assert!(parse_date_time(s.as_bytes()).is_none(), "{s:?} parsed");
    }
    for s in [
        ":00:00",
        "1:00",
        "1:0x:00",
        "1:00:00.",
        "1:00:00x1",
        "1234567890:00:00",
    ] {
        assert!(parse_time(s.as_bytes()).is_none(), "{s:?} parsed");
    }
    let d = dt(2026, 11, 8, 1, 2, 3, 4);
    assert_eq!(d.to_string(), "2026-11-08 01:02:03.000004");
    assert_eq!(
        DateTime {
            year: 1,
            ..DateTime::default()
        }
        .to_string(),
        "0001-00-00 00:00:00"
    );
    assert!(!d.is_zero());
    assert!(DateTime::default().is_zero());
    let utc = Zone::utc();
    let (secs, us) = d.to_unix(&utc);
    assert_eq!(DateTime::from_unix(secs, us, &utc), d);
    let c = Column {
        collation: BINARY_COLLATION,
        flags: FLAG_UNSIGNED,
        ..Column::default()
    };
    assert!(c.is_binary() && c.unsigned());
}

#[test]
fn packet_helpers() {
    for n in [
        0u64,
        250,
        251,
        65535,
        65536,
        (1 << 24) - 1,
        1 << 24,
        u64::MAX,
    ] {
        let mut b = Vec::new();
        append_len_enc(&mut b, n);
        let mut r = Rd::new(&b);
        assert_eq!(r.len_enc(), (n, false), "{n}");
        assert!(!r.bad && r.left().is_empty());
    }
    for b in [&[0xffu8][..], &[0xfc, 1], &[3, b'a']] {
        let mut r = Rd::new(b);
        r.len_enc_bytes();
        assert!(r.bad, "{b:x?} read");
    }
    let mut r = Rd::new(&[0xfb]);
    assert!(r.len_enc_bytes().is_none() && !r.bad, "NULL");
    let mut r = Rd::new(&[0]);
    assert_eq!(
        r.len_enc_bytes(),
        Some(&[][..]),
        "an empty string read as NULL"
    );
    let mut r = Rd::new(b"abc");
    assert_eq!(r.nul(), b"abc");
    assert_eq!((r.u16(), r.u24(), r.u32(), r.u64()), (0, 0, 0, 0));
    assert!(r.bad, "reads past the end");
    let mut h = [0u8; 4];
    put_header(&mut h, 0x03_0201, 9);
    assert_eq!(u32::from_le_bytes(h), 0x0903_0201);
}
