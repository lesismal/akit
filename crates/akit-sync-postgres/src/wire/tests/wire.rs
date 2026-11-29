//! fit's `wire_test.go`.

use std::sync::mpsc;

use akit_sync::{Date, Time, Value};

use super::super::auth::{Scram, md5_password};
use super::super::types::{OID_DATE, OID_INT4, OID_TIMESTAMP, OID_TIMESTAMPTZ, decode_numeric};
use super::super::{
    Error, INFINITY, Lsn, OID_TIMESTAMP as TS, append_copy_row, append_param, decode_binary,
    quote_identifier, quote_literal, rows_affected,
};
use super::{cfg, connect, cs, fake_server, u16b, u32b};

/// The RFC 7677 exchange, with the client's nonce fixed.
#[test]
fn scram_vector() {
    let mut s = Scram::new("pencil");
    "n,,".clone_into(&mut s.gs2);
    let first = s.client_first("user", "rOprNGfwEbeRWgbNEkqO");
    assert_eq!(first, b"n,,n=user,r=rOprNGfwEbeRWgbNEkqO");
    let fin = s
        .server_first(b"r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096")
        .unwrap();
    let want = "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ=";
    assert_eq!(String::from_utf8(fin).unwrap(), want);
    s.server_final(b"v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=")
        .unwrap();
    assert!(
        s.server_final(b"v=AAAATRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=")
            .is_err(),
        "a wrong server signature was accepted"
    );
    assert!(
        s.server_first(b"r=other,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096")
            .is_err(),
        "a nonce not extending the client's was accepted"
    );
    assert!(
        s.server_first(b"r=rOprNGfwEbeRWgbNEkqOx,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=999999999")
            .is_err(),
        "unbounded iterations were accepted"
    );
}

#[test]
fn md5() {
    let srv = fake_server(|f| {
        f.startup();
        f.send(b'R', &[&u32b(5), &[1, 2, 3, 4]]);
    });
    let mut c = cfg(&srv.addr);
    "p".clone_into(&mut c.password);
    assert_eq!(connect(c.clone()).unwrap_err(), Error::Md5Refused);

    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let srv = fake_server(move |f| {
        f.startup();
        f.send(b'R', &[&u32b(5), &[1, 2, 3, 4]]);
        let (_, b) = f.read();
        let p = String::from_utf8_lossy(&b)
            .trim_end_matches('\0')
            .to_owned();
        tx.lock().unwrap().send(p).unwrap();
        f.ready();
        f.read();
    });
    c.address.clone_from(&srv.addr);
    c.allow_md5 = true;
    let conn = connect(c).unwrap();
    let p = rx.recv().unwrap();
    assert_eq!(p, md5_password("u", "p", &[1, 2, 3, 4]));
    assert!(p.starts_with("md5"));
    assert_eq!(conn.server_version(), 160_004);
    assert_eq!(conn.backend_pid(), 42);
}

#[test]
fn cleartext_and_tls_refused() {
    let srv = fake_server(|f| {
        f.startup();
        f.send(b'R', &[&u32b(3)]);
    });
    assert_eq!(
        connect(cfg(&srv.addr)).unwrap_err(),
        Error::CleartextRefused
    );
    let srv = fake_server(|f| {
        f.startup(); // the SSLRequest
        f.write(b"N");
    });
    let mut c = cfg(&srv.addr);
    c.ssl_mode = super::SslMode::VerifyFull;
    assert_eq!(connect(c).unwrap_err(), Error::TlsRefused);
    let mut c = cfg(&srv.addr);
    c.channel_binding = super::super::ChannelBinding::Require;
    assert!(connect(c).is_err(), "channel binding without TLS accepted");
}

/// A server that closes the connection in the middle of a result is an error, not a hang.
#[test]
fn close_mid_result() {
    let srv = fake_server(|f| {
        f.startup();
        f.ready();
        f.until(b'S');
        f.send(b'1', &[]);
        f.send(b't', &[&u16b(0)]);
        f.send(
            b'T',
            &[
                &u16b(1),
                b"n\0",
                &u32b(0),
                &u16b(0),
                &u32b(OID_INT4),
                &u16b(4),
                &u32b(0xFFFF_FFFF),
                &u16b(0),
            ],
        );
        f.z();
        f.until(b'S');
        f.send(b'2', &[]);
        f.send(b'D', &[&u16b(1), &u32b(4), &u32b(7)]);
        // and the connection closes
    });
    let mut c = connect(cfg(&srv.addr)).unwrap();
    {
        let mut rows = c.query("SELECT n FROM t", &[]).unwrap();
        assert!(rows.next_row());
        assert_eq!(rows.values()[0], Value::Int(7));
        assert!(!rows.next_row(), "a row after the close");
        assert_eq!(rows.err(), Some(&Error::UnexpectedEof));
    }
    assert!(c.err().is_some(), "the connection is not broken");
}

#[test]
fn error_keeps_connection() {
    let srv = fake_server(|f| {
        f.startup();
        f.ready();
        f.read();
        f.send(
            b'E',
            &[b"SERROR\0VERROR\0C42P01\0Mrelation \"x\" does not exist\0\0"],
        );
        f.z();
        f.read();
        f.send(
            b'T',
            &[
                &u16b(1),
                b"one\0",
                &u32b(0),
                &u16b(0),
                &u32b(OID_INT4),
                &u16b(4),
                &u32b(0xFFFF_FFFF),
                &u16b(0),
            ],
        );
        f.send(b'D', &[&u16b(1), &u32b(1), b"1"]);
        f.send(b'C', &[&cs("SELECT 1")]);
        f.z();
        f.read();
    });
    let mut c = connect(cfg(&srv.addr)).unwrap();
    let e = c.simple_query("SELECT * FROM x").unwrap_err();
    assert_eq!(e.server().unwrap().code, "42P01");
    let res = c.simple_query("SELECT 1").unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].rows[0][0].as_deref(), Some(&b"1"[..]));
    assert_eq!(res[0].tag, "SELECT 1");
}

pub(super) fn numeric(weight: i16, sign: u16, dscale: u16, digits: &[u16]) -> Vec<u8> {
    let mut b = u16b(digits.len() as u16);
    b.extend_from_slice(&u16b(weight as u16));
    b.extend_from_slice(&u16b(sign));
    b.extend_from_slice(&u16b(dscale));
    for d in digits {
        b.extend_from_slice(&u16b(*d));
    }
    b
}

#[test]
fn decode_numerics() {
    for (b, want) in [
        (numeric(1, 0, 3, &[1, 2345, 6780]), "12345.678"),
        (numeric(-1, 0x4000, 4, &[12]), "-0.0012"),
        (numeric(0, 0, 0, &[]), "0"),
        (numeric(0, 0, 2, &[]), "0.00"),
        (numeric(2, 0, 0, &[1]), "100000000"),
        (numeric(0, 0, 10, &[3, 1415, 9265, 3589]), "3.1415926535"),
        (numeric(0, 0xC000, 0, &[]), "NaN"),
        (numeric(0, 0xF000, 0, &[]), "-Infinity"),
    ] {
        assert_eq!(decode_numeric(&b).unwrap(), want, "{b:?}");
    }
    assert!(
        decode_numeric(&[0, 5, 0]).is_err(),
        "a short numeric decoded"
    );
}

#[test]
fn decode_arrays() {
    // int4[2][2] = {{1,2},{3,NULL}}
    let mut b = u32b(2);
    b.extend_from_slice(&u32b(1));
    b.extend_from_slice(&u32b(OID_INT4));
    for _ in 0..2 {
        b.extend_from_slice(&u32b(2));
        b.extend_from_slice(&u32b(1));
    }
    for v in [1, 2, 3] {
        b.extend_from_slice(&u32b(4));
        b.extend_from_slice(&u32b(v));
    }
    b.extend_from_slice(&u32b(0xFFFF_FFFF));
    let want = Value::Array(vec![
        Value::Array(vec![Value::Int(1), Value::Int(2)]),
        Value::Array(vec![Value::Int(3), Value::Null]),
    ]);
    assert_eq!(decode_binary(1007, &b).unwrap(), want);
    assert!(
        decode_binary(1007, &b[..b.len() - 6]).is_err(),
        "a short array decoded"
    );
    let mut empty = u32b(0);
    empty.extend_from_slice(&[0; 8]);
    assert_eq!(decode_binary(1007, &empty).unwrap(), Value::Array(vec![]));
}

#[test]
fn decode_times() {
    let b = (86_400_000_000i64 + 1).to_be_bytes();
    assert_eq!(
        decode_binary(OID_TIMESTAMPTZ, &b).unwrap(),
        Value::Time(Time::utc(946_684_800 + 86_400, 1000))
    );
    assert_eq!(
        decode_binary(OID_TIMESTAMP, &i64::MAX.to_be_bytes()).unwrap(),
        Value::String(INFINITY.into())
    );
    // -1 day
    assert_eq!(
        decode_binary(OID_DATE, &u32b(0xFFFF_FFFF)).unwrap(),
        Value::Date(Date {
            year: 1999,
            month: 12,
            day: 31
        })
    );
}

/// The instant of a wall clock at `offset` seconds east of UTC.
pub(super) fn time_at(ymd: (i64, u32, u32), hms: (i64, i64, i64), nanos: u32, offset: i32) -> Time {
    let days = akit_observe::time::days_from_civil(ymd.0, ymd.1, ymd.2);
    let secs = days * 86_400 + hms.0 * 3600 + hms.1 * 60 + hms.2 - i64::from(offset);
    Time {
        secs,
        nanos,
        offset,
    }
}

fn param(oid: u32, v: &Value) -> (String, bool) {
    let mut b = Vec::new();
    let not_null = append_param(&mut b, oid, v).unwrap();
    (String::from_utf8(b).unwrap(), not_null)
}

#[test]
fn params() {
    let s = |x: &str| Value::String(x.into());
    for (oid, v, want) in [
        (
            0,
            Value::Array(vec![
                s("a\"b"),
                Value::Null,
                Value::Bytes(vec![1]),
                s("c\\d"),
            ]),
            r#"{"a\"b",NULL,"\\x01","c\\d"}"#,
        ),
        (
            0,
            Value::Array(vec![
                Value::Array(vec![Value::Int(1), Value::Int(2)]),
                Value::Array(vec![Value::Int(3), Value::Int(4)]),
            ]),
            r#"{{"1","2"},{"3","4"}}"#,
        ),
        (0, Value::Float(f64::NEG_INFINITY), "-Infinity"),
        (0, Value::Float(0.1), "0.1"),
        (0, Value::Uint(u64::MAX), "18446744073709551615"),
        (
            OID_DATE,
            Value::Time(time_at((2024, 2, 29), (23, 0, 0), 0, 0)),
            "2024-02-29",
        ),
        (
            TS,
            Value::Time(time_at((2024, 2, 29), (23, 0, 0), 5000, 0)),
            "2024-02-29 23:00:00.000005",
        ),
        (
            OID_TIMESTAMPTZ,
            Value::Time(time_at((2024, 2, 29), (23, 0, 0), 0, 3600)),
            "2024-02-29 23:00:00+01:00",
        ),
        (0, Value::Decimal("1.50".into()), "1.50"),
    ] {
        assert_eq!(param(oid, &v), (want.to_owned(), true), "{v:?}");
    }
    assert_eq!(param(0, &Value::Null), (String::new(), false));
    assert!(
        append_param(&mut Vec::new(), 0, &Value::Map(vec![])).is_err(),
        "a map was accepted"
    );
}

#[test]
fn copy_row() {
    let mut got = Vec::new();
    append_copy_row(
        &mut got,
        &[
            Value::Int(1),
            Value::String("a\tb\nc\\".into()),
            Value::Null,
            Value::Bytes(vec![0xff]),
            Value::Bool(true),
        ],
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(got).unwrap(),
        "1\ta\\tb\\nc\\\\\t\\N\t\\\\xff\tt\n"
    );
}

#[test]
fn lsn() {
    let l = Lsn::parse("16/B374D848").unwrap();
    assert_eq!(l, Lsn(0x16_B374_D848));
    assert_eq!(l.to_string(), "16/B374D848");
    assert!(Lsn::parse("G/1").is_err(), "a bad LSN parsed");
    assert!(Lsn::parse("16B374D848").is_err(), "a bad LSN parsed");
}

#[test]
fn quote() {
    assert_eq!(quote_identifier("a\"b"), "\"a\"\"b\"");
    assert_eq!(quote_literal("it's"), "'it''s'");
    assert_eq!(quote_literal("a\\b"), "E'a\\\\b'");
    assert_eq!(rows_affected("INSERT 0 5"), 5);
    assert_eq!(rows_affected("BEGIN"), -1);
    assert_eq!(rows_affected("SELECT x"), -1);
}
