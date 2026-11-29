//! fit's `query_test.go`.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use akit_sync::{Ctx, Value};

use super::super::types::{OID_BYTEA, OID_INT4, OID_INTERVAL, OID_NUMERIC, OID_TEXT};
use super::super::{Config, Conn, Error, Lsn, ServerError, Stmt, parse_error, send_cancel};
use super::{
    Fake, FakeOpts, cfg, connect, cs, fake_server, fake_server_opts, net, session, session_cfg,
    u16b, u32b,
};

#[test]
fn simple_query_messages() {
    let notices = Arc::new(Mutex::new(Vec::new()));
    let srv = fake_server(|f| {
        f.startup();
        f.ready();
        f.read();
        f.send(b'N', &[&cs("SNOTICE"), &cs("C00000"), &cs("Mhello"), &[0]]);
        f.send(b'A', &[&u32b(1), &cs("chan"), &cs("payload")]);
        f.send(b'S', &[&cs("TimeZone"), &cs("UTC")]);
        f.row_desc(&[("a", OID_TEXT), ("b", OID_INT4)]);
        f.data_row(&[Some(b"x"), None]);
        f.send(b'C', &[&cs("SELECT 1")]);
        f.send(b'I', &[]);
        f.send(b'C', &[&cs("CREATE TABLE")]);
        f.send(b'H', &[&[0], &u16b(0)]);
        f.send(b'd', &[b"data"]);
        f.send(b'c', &[]);
        f.send(b'C', &[&cs("COPY 1")]);
        f.z();
        // A COPY FROM STDIN through simple_query is refused with CopyFail.
        f.read();
        f.send(b'G', &[&[0], &u16b(0)]);
        let (typ, b) = f.read();
        if typ != b'f' || !String::from_utf8_lossy(&b).contains("copy_in") {
            f.fail(format!("{} {b:?}", char::from(typ)));
        }
        f.err_resp("57014", "COPY from stdin failed");
        f.z();
        // An empty query.
        f.read();
        f.send(b'I', &[]);
        f.z();
        f.until(b'X');
    });
    let mut c = cfg(&srv.addr);
    let n = Arc::clone(&notices);
    c.on_notice = Some(Arc::new(move |e: &ServerError| {
        n.lock().unwrap().push(e.message.clone());
    }));
    let mut c = connect(c).unwrap();
    let res = c.simple_query("many").unwrap();
    assert_eq!(res.len(), 3, "{res:?}");
    assert_eq!(res[0].tag, "SELECT 1");
    assert_eq!(res[0].rows[0][0].as_deref(), Some(&b"x"[..]));
    assert_eq!(res[0].rows[0][1], None);
    assert_eq!(res[1].tag, "CREATE TABLE");
    assert_eq!(res[2].tag, "COPY 1");
    assert_eq!(res[0].fields[1].type_oid, OID_INT4);
    assert_eq!(*notices.lock().unwrap(), vec!["hello".to_owned()]);
    assert_eq!(c.parameter_status("TimeZone"), "UTC");
    let e = c.simple_query("COPY t FROM STDIN").unwrap_err();
    assert_eq!(e.server().map(|s| s.code.as_str()), Some("57014"), "{e}");
    assert_eq!(c.exec("", &[]).unwrap(), "");
}

fn simple(c: &mut Conn) -> Result<(), Error> {
    c.simple_query("q").map(|_| ())
}

fn query(c: &mut Conn) -> Result<(), Error> {
    c.query("q", &[])?.close()
}

/// Malformed and unexpected messages break the connection with an error.
#[test]
fn malformed_messages() {
    type Run = fn(&mut Conn) -> Result<(), Error>;
    let cases: Vec<(&str, Run, fn(&mut Fake), &str)> = vec![
        (
            "row description",
            simple,
            |f| {
                f.read();
                f.send(b'T', &[&[0]]);
            },
            "malformed RowDescription",
        ),
        (
            "row description field",
            simple,
            |f| {
                f.read();
                f.send(b'T', &[&u16b(1), &cs("a")]);
            },
            "malformed RowDescription",
        ),
        (
            "data row without description",
            simple,
            |f| {
                f.read();
                f.data_row(&[Some(b"1")]);
            },
            "unexpected",
        ),
        (
            "data row",
            simple,
            |f| {
                f.read();
                f.row_desc(&[("a", OID_TEXT)]);
                f.send(b'D', &[&u16b(1), &u32b(10), b"x"]);
            },
            "malformed DataRow",
        ),
        (
            "unknown message",
            simple,
            |f| {
                f.read();
                f.send(b'?', &[]);
            },
            "unexpected",
        ),
        (
            "too large",
            simple,
            |f| {
                f.read();
                f.send(b'C', &[&[0; 2000]]);
            },
            "beyond the bound",
        ),
        (
            "cut header",
            simple,
            |f| {
                f.read();
                f.write(&[b'C', 0]);
                f.close();
            },
            "unexpected EOF",
        ),
        (
            "cut body",
            simple,
            |f| {
                f.read();
                f.write(&[b'C', 0, 0, 0, 10, b'x']);
                f.close();
            },
            "unexpected EOF",
        ),
        (
            "param description",
            query,
            |f| {
                f.until(b'S');
                f.send(b'1', &[]);
                f.send(b't', &[&u16b(2), &u32b(1)]);
            },
            "malformed ParameterDescription",
        ),
        (
            "prepare row description",
            query,
            |f| {
                f.until(b'S');
                f.send(b'1', &[]);
                f.send(b'T', &[&[0]]);
            },
            "malformed RowDescription",
        ),
        (
            "prepare unexpected",
            query,
            |f| {
                f.until(b'S');
                f.send(b'D', &[]);
            },
            "unexpected",
        ),
        (
            "bind unexpected",
            query,
            |f| {
                f.prepared(&[], &[("a", OID_INT4)]);
                f.until(b'S');
                f.send(b'D', &[]);
            },
            "unexpected",
        ),
        (
            "rows unexpected",
            query,
            |f| {
                f.prepared(&[], &[("a", OID_INT4)]);
                f.until(b'S');
                f.send(b'2', &[]);
                f.send(b'?', &[]);
            },
            "unexpected",
        ),
        (
            "rows short",
            query,
            |f| {
                f.prepared(&[], &[("a", OID_INT4)]);
                f.until(b'S');
                f.send(b'2', &[]);
                f.data_row(&[]);
            },
            "malformed DataRow",
        ),
        (
            "rows split",
            query,
            |f| {
                f.prepared(&[], &[("a", OID_INT4)]);
                f.until(b'S');
                f.send(b'2', &[]);
                f.send(b'D', &[&[0]]);
            },
            "malformed DataRow",
        ),
        (
            "rows NULL length",
            query,
            |f| {
                f.prepared(&[], &[("a", OID_INT4)]);
                f.until(b'S');
                f.send(b'2', &[]);
                f.send(b'D', &[&u16b(1), &[0]]);
            },
            "malformed DataRow",
        ),
    ];
    for (name, run, script, want) in cases {
        let (mut conn, _srv) = session_cfg(
            Config {
                max_message_bytes: 1000,
                ..Config::default()
            },
            move |f| {
                script(f);
                f.until(b'X');
            },
        );
        let e = run(&mut conn)
            .err()
            .unwrap_or_else(|| panic!("{name}: no error"));
        assert!(e.to_string().contains(want), "{name}: {e}, want {want:?}");
        assert!(conn.err().is_some(), "{name}: the connection is not broken");
    }
}

#[test]
fn simple_query_budget() {
    let (mut c, _srv) = session_cfg(
        Config {
            max_message_bytes: 100,
            ..Config::default()
        },
        |f| {
            f.read();
            f.row_desc(&[("a", OID_TEXT)]);
            for _ in 0..5 {
                f.data_row(&[Some(&[0; 40])]);
            }
            f.send(b'C', &[&cs("SELECT 5")]);
            f.z();
            f.until(b'X');
        },
    );
    let e = c.simple_query("q").unwrap_err();
    assert!(e.to_string().contains("beyond"), "{e}");
    assert_eq!(c.err(), None, "the connection broke");
}

#[test]
fn extended_query() {
    let (mut c, _srv) = session(|f| {
        // exec with arguments: a NoData statement.
        f.prepared(&[OID_INT4, OID_BYTEA, OID_TEXT], &[]);
        f.until(b'S');
        f.send(b'2', &[]);
        f.send(b'C', &[&cs("INSERT 0 1")]);
        f.z();
        // A query whose rows end in an error, after a row that fails to decode.
        f.prepared(&[], &[("n", OID_NUMERIC), ("s", OID_INTERVAL)]);
        f.until(b'S');
        f.send(b'2', &[]);
        f.data_row(&[Some(&[1]), Some(b"1 day")]);
        f.data_row(&[Some(&[1]), Some(b"1 day")]);
        f.err_resp("22012", "division by zero");
        f.z();
        // Rows with every closing message, read whole.
        f.prepared(&[], &[("a", OID_INT4), ("s", OID_INTERVAL)]);
        f.until(b'S');
        f.send(b'2', &[]);
        f.data_row(&[Some(&u32b(5)), Some(b"1 day")]);
        f.data_row(&[None, None]);
        f.send(b's', &[]);
        f.send(b'C', &[&cs("SELECT 2")]);
        f.z();
        // A Bind refused.
        f.prepared(&[OID_INT4], &[]);
        f.until(b'S');
        f.err_resp("22P02", "invalid input syntax");
        f.z();
        // A Parse refused.
        f.until(b'S');
        f.err_resp("42601", "syntax error");
        f.z();
        // A named statement closed.
        f.prepared(&[OID_INT4], &[("a", OID_INT4)]);
        f.until(b'S');
        f.send(b'3', &[]);
        f.z();
        f.until(b'X');
    });
    let args = [
        Value::Int(1),
        Value::Bytes(vec![1]),
        Value::Bytes(b"t".to_vec()),
    ];
    assert_eq!(c.exec("INSERT", &args).unwrap(), "INSERT 0 1");
    {
        let mut rows = c.query("SELECT n, s", &[]).unwrap();
        assert!(!rows.next_row());
        let e = rows.err().unwrap().to_string();
        assert!(e.contains("column \"n\""), "{e}");
    }
    {
        let mut rows = c.query("SELECT a, s", &[]).unwrap();
        assert_eq!(rows.fields().len(), 2);
        assert_eq!(rows.fields()[0].format, 1);
        assert_eq!(rows.fields()[1].format, 0);
        let mut got = Vec::new();
        while rows.next_row() {
            got.push(rows.values().to_vec());
            assert_eq!(rows.raw_values().len(), 2, "raw values");
        }
        rows.close().unwrap();
        assert_eq!(rows.tag(), "SELECT 2");
        assert_eq!(
            got,
            vec![
                vec![Value::Int(5), Value::String("1 day".into())],
                vec![Value::Null, Value::Null]
            ]
        );
        assert!(!rows.next_row(), "a row after the end");
    }
    let e = c
        .exec("SELECT $1", &[Value::String("x".into())])
        .unwrap_err();
    assert_eq!(e.server().map(|s| s.code.as_str()), Some("22P02"), "{e}");
    let e = c.query("SELEC", &[]).unwrap_err();
    assert_eq!(e.server().map(|s| s.code.as_str()), Some("42601"), "{e}");
    let st = c.prepare("s1", "SELECT $1").unwrap();
    assert_eq!(st.params().len(), 1);
    assert_eq!(st.fields().len(), 1);
    assert_eq!(st.name(), "s1");
    assert!(c.query_stmt(&st, &[]).is_err(), "too few arguments");
    let e = c.query_stmt(&st, &[Value::Map(vec![])]).unwrap_err();
    assert!(e.to_string().contains("$1"), "{e}");
    c.close_stmt(&st).unwrap();
    assert_eq!(c.err(), None);
}

#[test]
fn busy_and_broken() {
    let (mut c, _srv) = session(|f| {
        f.read();
        f.send(b'W', &[&[0], &u16b(0)]);
        f.until(b'X');
    });
    c.cfg.replication = true;
    c.start_replication("s", Lsn(0), &[]).unwrap();
    // Rows and copies hold the connection by their borrow; a replication stream by Busy.
    assert_eq!(c.simple_query("x").unwrap_err(), Error::Busy);
    assert_eq!(c.prepare("", "x").unwrap_err(), Error::Busy);

    let srv = fake_server(|f| {
        f.startup();
        f.ready();
        f.until(b'X');
    });
    let ctx = Ctx::new();
    let mut c = Conn::connect(&net(), &ctx, cfg(&srv.addr)).unwrap();
    ctx.cancel();
    assert_eq!(c.simple_query("x").unwrap_err(), Error::Stopped);
    assert_eq!(
        c.err(),
        None,
        "a context done before the call broke the connection"
    );

    // A write that fails breaks the connection.
    let (mut c, _srv) = session(|f| {
        f.until(b'X');
    });
    c.kill();
    assert!(c.simple_query("x").is_err());
    assert!(c.err().is_some());
    assert!(c.prepare("", "x").is_err(), "a broken connection prepared");
    assert!(
        c.query_stmt(&Stmt::default(), &[]).is_err(),
        "a broken connection queried"
    );
    assert!(
        c.close_stmt(&Stmt::default()).is_err(),
        "a broken connection closed a statement"
    );
}

#[test]
fn broken_writes() {
    type Run = fn(&mut Conn) -> Result<(), Error>;
    let cases: Vec<(&str, Run)> = vec![
        ("prepare", |c| c.prepare("", "x").map(|_| ())),
        ("bind", |c| c.query_stmt(&Stmt::default(), &[]).map(|_| ())),
        ("close", |c| c.close_stmt(&Stmt::default())),
        ("copy in", |c| c.copy_in("x").map(|_| ())),
        ("copy to", |c| {
            c.copy_to("x", &mut std::io::sink()).map(|_| ())
        }),
        ("start replication", |c| {
            c.cfg.replication = true;
            c.start_replication("s", Lsn(0), &[])
        }),
    ];
    for (name, run) in cases {
        let (mut c, _srv) = session(|f| {
            f.until(b'X');
        });
        c.kill();
        assert!(run(&mut c).is_err(), "{name}: no error");
    }
}

/// A context that ends breaks the connection, returns [`Error::Stopped`], and sends a
/// `CancelRequest` with the backend's key.
#[test]
fn context_ends() {
    let (tx, rx) = mpsc::channel();
    let srv = fake_server_opts(
        FakeOpts {
            cancels: Some(tx),
            ..FakeOpts::default()
        },
        |f| {
            f.startup();
            f.ready();
            f.read(); // the query, never answered
            f.read(); // until the client closes
        },
    );
    let ctx = Ctx::new();
    let mut c = Conn::connect(&net(), &ctx, cfg(&srv.addr)).unwrap();
    let stop = ctx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        stop.cancel();
    });
    assert_eq!(
        c.simple_query("SELECT pg_sleep(100)").unwrap_err(),
        Error::Stopped
    );
    assert!(c.err().is_some(), "the connection is not broken");
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), (42, 7));
    assert!(
        c.simple_query("SELECT 1").is_err(),
        "a broken connection ran a query"
    );
    // A server that is gone is not an error.
    send_cancel(&net(), "127.0.0.1:1", 1, 2);
}

/// A wait past the timeout breaks the connection the same way, and cancels the query.
#[test]
fn timeout_cancels() {
    let (tx, rx) = mpsc::channel();
    let srv = fake_server_opts(
        FakeOpts {
            cancels: Some(tx),
            ..FakeOpts::default()
        },
        |f| {
            f.startup();
            f.ready();
            f.read();
            f.read();
        },
    );
    let mut conf = cfg(&srv.addr);
    conf.timeout = Duration::from_millis(100);
    let mut c = connect(conf).unwrap();
    assert_eq!(
        c.simple_query("SELECT pg_sleep(100)").unwrap_err(),
        Error::Timeout
    );
    assert_eq!(c.err(), Some(Error::Timeout));
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), (42, 7));
}

#[test]
fn error_fields() {
    let mut b = Vec::new();
    for f in "VSCMDHPWstcdn".chars() {
        b.push(f as u8);
        b.extend_from_slice(&cs(&format!("{f}v")));
    }
    b.push(0);
    let e = parse_error(&b);
    let want = ServerError {
        severity: "Vv".into(),
        code: "Cv".into(),
        message: "Mv".into(),
        detail: "Dv".into(),
        hint: "Hv".into(),
        position: "Pv".into(),
        where_: "Wv".into(),
        schema: "sv".into(),
        table: "tv".into(),
        column: "cv".into(),
        data_type: "dv".into(),
        constraint: "nv".into(),
    };
    assert_eq!(e, want);
    assert!(e.to_string().contains("Dv"));
    assert_eq!(parse_error(b"Mno end").message, "");
    let mut b = cs("Sonly");
    b.push(0);
    let e = parse_error(&b);
    assert_eq!(e.severity, "only");
    assert!(!e.to_string().contains(": :"), "{e}");
}
