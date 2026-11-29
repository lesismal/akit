//! fit's `stmt_test.go`.

use std::collections::HashMap;
use std::sync::mpsc;

use super::*;

impl Fake {
    /// Answers a prepare with `n` parameters and `cols`.
    pub(super) fn prepare_ok(&mut self, id: u32, n: usize, cols: &[Column]) {
        let mut b = vec![0];
        b.extend_from_slice(&id.to_le_bytes());
        b.extend_from_slice(&(cols.len() as u16).to_le_bytes());
        b.extend_from_slice(&(n as u16).to_le_bytes());
        b.extend_from_slice(&[0, 0, 0]);
        self.write(&b);
        if n > 0 {
            for _ in 0..n {
                self.write(&col_def(&col("?", TYPE_VAR_STRING)));
            }
            self.eof();
        }
        if !cols.is_empty() {
            for c in cols {
                self.write(&col_def(c));
            }
            self.eof();
        }
    }

    /// Reads an execute's statement ID and its parameters' values, as the client reads binary
    /// values.
    pub(super) fn execute(&mut self, body: &[u8], n: usize) -> (u32, Vec<Owned>) {
        let mut r = Rd::new(body);
        let id = r.u32();
        r.take(5);
        if n == 0 {
            return (id, Vec::new());
        }
        let nulls = r.take(n.div_ceil(8)).unwrap_or_default().to_vec();
        if r.u8() != 1 {
            self.error("fake: types not bound");
        }
        let types = r.take(2 * n).unwrap_or_default().to_vec();
        let mut vals = vec![Owned::Null; n];
        for (i, v) in vals.iter_mut().enumerate() {
            if nulls[i / 8] & (1 << (i % 8)) != 0 {
                continue;
            }
            let mut c = col("", types[2 * i]);
            if types[2 * i + 1] & 0x80 != 0 {
                c.flags = FLAG_UNSIGNED;
            }
            *v = Owned::from(binary_value(&c, &mut r).value(body));
        }
        if r.bad || !r.left().is_empty() {
            self.error(format!(
                "fake: a malformed execute ({}, {} left)",
                r.bad,
                r.left().len()
            ));
        }
        (id, vals)
    }

    /// Sends a binary row of `vals`, encoded as parameters are.
    pub(super) fn binary_row(&mut self, cols: &[Column], vals: &[Owned]) {
        let mut b = vec![0];
        let mut nulls = vec![0u8; (cols.len() + 9) / 8];
        let mut data = Vec::new();
        let mut types = Vec::new();
        for (i, v) in vals.iter().enumerate() {
            let n = match v {
                Owned::Int(n) => *n,
                _ => 0,
            };
            match (v, cols[i].typ) {
                (Owned::Null, _) => nulls[(i + 2) / 8] |= 1 << ((i + 2) % 8),
                (_, TYPE_TINY) => data.push(n as u8),
                (_, TYPE_SHORT | TYPE_YEAR) => data.extend_from_slice(&(n as u16).to_le_bytes()),
                (_, TYPE_LONG | TYPE_INT24) => data.extend_from_slice(&(n as u32).to_le_bytes()),
                (v, _) => {
                    append_param(&mut types, &mut data, param_of(v), &Zone::utc());
                }
            }
        }
        b.extend_from_slice(&nulls);
        b.extend_from_slice(&data);
        self.write(&b);
    }
}

/// The parameter an owned value is sent as.
pub(super) fn param_of(v: &Owned) -> Param<'_> {
    match v {
        Owned::Null => Param::Null,
        Owned::Int(v) => Param::Int(*v),
        Owned::Uint(v) => Param::Uint(*v),
        Owned::Float(v) => Param::Float(*v),
        Owned::Double(v) => Param::Double(*v),
        Owned::DateTime(v) => Param::DateTime(*v),
        Owned::Time(v) => Param::Time(*v),
        Owned::Bytes(v) => Param::Bytes(v),
    }
}

/// An owned value as fit's tests print it (`%v`).
pub(super) fn show(v: &Owned) -> String {
    match v {
        Owned::Int(n) => n.to_string(),
        Owned::Uint(n) => n.to_string(),
        Owned::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        v => format!("{v:?}"),
    }
}

fn stmt_cols() -> Vec<Column> {
    vec![
        col("ti", TYPE_TINY),
        col("s", TYPE_SHORT),
        col("y", TYPE_YEAR),
        col("l", TYPE_LONG),
        colf("bi", TYPE_LONGLONG, FLAG_UNSIGNED),
        col("f", TYPE_FLOAT),
        col("d", TYPE_DOUBLE),
        col("v", TYPE_VAR_STRING),
        col("dt", TYPE_DATETIME),
        col("tm", TYPE_TIME),
        col("n", TYPE_BLOB),
    ]
}

fn stmt_row() -> Vec<Owned> {
    vec![
        Owned::Int(-1),
        Owned::Int(-300),
        Owned::Int(2026),
        Owned::Int(-70000),
        Owned::Uint(1 << 63),
        Owned::Float(0.5),
        Owned::Double(1e100),
        bytes("v"),
        Owned::DateTime(dt(2026, 11, 8, 1, 2, 3, 4)),
        Owned::Time(-60_000_000),
        Owned::Null,
    ]
}

const NARGS: usize = 11;

#[test]
fn prepared_statements() {
    let jan1 = std::time::UNIX_EPOCH + Duration::from_secs(1_767_225_600); // 2026-01-01 UTC
    let args: Vec<Param<'_>> = vec![
        Param::Null,
        true.into(),
        (-1i64).into(),
        2u16.into(),
        1.5f32.into(),
        2.5f64.into(),
        "s".into(),
        (&[1u8][..]).into(),
        DateTime {
            year: 1,
            ..DateTime::default()
        }
        .into(),
        Param::Time(1_000_000),
        jan1.into(),
    ];
    for deprecate in [false, true] {
        let caps = if deprecate {
            FAKE_CAPS | CAP_DEPRECATE_EOF
        } else {
            FAKE_CAPS
        };
        let (closed_tx, closed) = mpsc::channel();
        let srv = serve(move |f| {
            f.login(caps);
            let cols = stmt_cols();
            loop {
                let (cmd, body) = f.cmd();
                match cmd {
                    COM_STMT_PREPARE => match &body[..] {
                        b"SELECT ROW" => f.prepare_ok(1, NARGS, &cols),
                        b"INSERT ?" => f.prepare_ok(2, 1, &[]),
                        b"BAD" => f.fail(1064, "42000", "syntax"),
                        b"WEIRD" => f.write(&[7]),
                        q => f.error(format!("prepare {:?}", String::from_utf8_lossy(q))),
                    },
                    COM_STMT_EXECUTE => {
                        let id = u32::from_le_bytes(body[..4].try_into().unwrap());
                        let n = match id {
                            1 => NARGS,
                            2 => 1,
                            _ => 0,
                        };
                        let (id, vals) = f.execute(&body, n);
                        match id {
                            1 => {
                                let want = vec![
                                    Owned::Null,
                                    Owned::Int(1),
                                    Owned::Int(-1),
                                    Owned::Uint(2),
                                    Owned::Float(1.5),
                                    Owned::Double(2.5),
                                    bytes("s"),
                                    Owned::Bytes(vec![1]),
                                    Owned::DateTime(DateTime {
                                        year: 1,
                                        ..DateTime::default()
                                    }),
                                    Owned::Time(1_000_000),
                                    Owned::DateTime(dt(2026, 1, 1, 0, 0, 0, 0)),
                                ];
                                if vals != want {
                                    f.error(format!("args {vals:?}"));
                                }
                                f.write(&[cols.len() as u8]);
                                for c in &cols {
                                    f.write(&col_def(c));
                                }
                                f.eof();
                                f.binary_row(&cols, &stmt_row());
                                f.binary_row(&cols, &stmt_row());
                                f.end(0);
                            }
                            2 if vals[0] == Owned::Int(0) => {
                                f.fail(1062, "23000", "Duplicate entry");
                            }
                            2 => f.ok(1, 9, 0),
                            _ => {}
                        }
                    }
                    COM_STMT_RESET => f.ok(0, 0, 0),
                    COM_STMT_CLOSE => {
                        closed_tx
                            .send(u32::from_le_bytes(body[..4].try_into().unwrap()))
                            .unwrap();
                    }
                    _ => return,
                }
            }
        });
        let closed_id = || closed.recv_timeout(Duration::from_secs(10)).unwrap();
        let mut c = dial_t(cfg(&srv.addr));
        let mut st = c.prepare("SELECT ROW").unwrap();
        assert_eq!(st.num_params(), NARGS);
        assert_eq!(st.columns().len(), stmt_cols().len());
        assert_eq!(st.id(), 1);
        for _ in 0..2 {
            let mut rows = st.query(&mut c, &args).unwrap();
            let mut n = 0;
            while rows.next_row().unwrap() {
                assert_eq!(row_of(&rows), stmt_row());
                n += 1;
            }
            assert_eq!(n, 2);
            rows.close().unwrap();
        }
        assert_err(st.exec(&mut c, &[1i64.into()]), "1 arguments for 11");
        st.reset(&mut c).unwrap();
        st.close(&mut c).unwrap();
        st.close(&mut c).unwrap();
        assert!(st.exec(&mut c, &args).is_err(), "a closed statement");
        assert_eq!(closed_id(), 1);
        // exec and query with arguments prepare, run and close.
        let res = c.exec("INSERT ?", &[5i64.into()]).unwrap();
        assert_eq!((res.affected_rows, res.last_insert_id), (1, 9));
        assert_eq!(closed_id(), 2);
        let e = c.exec("INSERT ?", &[0i64.into()]).unwrap_err();
        assert_eq!(e.server().unwrap().code, 1062);
        assert_eq!(closed_id(), 2);
        assert!(
            c.exec("INSERT ?", &[1i64.into(), 2i64.into()]).is_err(),
            "two arguments for one"
        );
        assert_eq!(closed_id(), 2);
        let e = c.exec("BAD", &[1i64.into()]).unwrap_err();
        assert!(e.server().is_some(), "{e}");
        assert_err(c.prepare("WEIRD"), "answer 0x7");
    }
}

#[test]
fn prepared_broken() {
    let cases: Vec<(&str, fn(&mut Fake), &str)> = vec![
        ("short", |f| f.write(&[0, 1]), "prepare OK"),
        ("closed", |f| f.close(), "EOF"),
        (
            "closed in the params",
            |f| {
                let mut b = vec![0];
                b.extend_from_slice(&1u32.to_le_bytes());
                b.extend_from_slice(&[0, 0, 1, 0, 0, 0, 0]);
                f.write(&b);
                f.close();
            },
            "EOF",
        ),
        (
            "closed in the columns",
            |f| {
                let mut b = vec![0];
                b.extend_from_slice(&1u32.to_le_bytes());
                b.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0]);
                f.write(&b);
                f.close();
            },
            "EOF",
        ),
    ];
    for (name, script, want) in cases {
        let srv = serve(move |f| {
            f.login(FAKE_CAPS);
            f.cmd();
            script(f);
        });
        let mut c = dial_t(cfg(&srv.addr));
        let e = c.prepare("SELECT ?").unwrap_err();
        assert!(
            e.to_string().contains(want),
            "{name}: got {e}, want {want:?}"
        );
        assert!(c.err().is_some(), "{name}");
    }
    // Binary rows that do not parse.
    for (name, row) in [
        ("header", &[1u8, 0, 0][..]),
        ("short", &[0, 0][..]),
        ("long", &[0, 0, 1, 0, 0, 0, 9][..]),
        ("value", &[0, 0, 1][..]),
    ] {
        let srv = serve(move |f| {
            f.login(FAKE_CAPS);
            f.cmd();
            f.prepare_ok(1, 0, &[]);
            f.cmd();
            f.write(&[1]);
            f.write(&col_def(&col("l", TYPE_LONG)));
            f.eof();
            f.write(row);
            thread::sleep(Duration::from_millis(50));
        });
        let mut c = dial_t(cfg(&srv.addr));
        let mut st = c.prepare("SELECT 1").unwrap();
        let mut rows = st.query(&mut c, &[]).unwrap();
        let e = rows.next_row().unwrap_err();
        assert!(matches!(e.cause(), Error::Malformed(_)), "{name}: {e}");
    }
    // A statement's close that cannot be written.
    let srv = serve(|f| {
        f.login(FAKE_CAPS);
        f.cmd();
        f.prepare_ok(1, 1, &[]);
        f.cmd();
        f.ok(0, 0, 0);
    });
    let mut c = dial_t(cfg(&srv.addr));
    let mut st = c.prepare("SELECT ?").unwrap();
    st.exec(&mut c, &[1i64.into()]).unwrap();
    c.t.close();
    assert!(st.close(&mut c).is_err(), "a close on a closed socket");
    assert!(
        st.exec(&mut c, &[1i64.into()]).is_err(),
        "an execute on a broken connection"
    );
    st.close(&mut c).unwrap();
}

/// The executes a fake saw, for the test to read back by a query (`GOT`), and the statements
/// left open (`OPEN`).
fn insert_server() -> Server {
    serve(|f| {
        f.login(FAKE_CAPS | CAP_DEPRECATE_EOF);
        let mut next = 1u32;
        let mut prepared: HashMap<u32, usize> = HashMap::new();
        let mut got: Vec<(usize, Owned)> = Vec::new();
        loop {
            let (cmd, body) = f.cmd();
            match cmd {
                COM_QUERY => match &body[..] {
                    b"OPEN" => f.ok(prepared.len() as u64, 0, 0),
                    b"GOT" => {
                        let s: Vec<String> = got
                            .iter()
                            .map(|(n, v)| format!("{n}:{}", show(v)))
                            .collect();
                        got.clear();
                        let mut b = vec![0, 0, 0, 0, 0, 0, 0];
                        b.extend_from_slice(s.join(" ").as_bytes());
                        f.write(&b);
                    }
                    _ => {
                        f.columns(&[col("m", TYPE_LONGLONG)]);
                        f.row1(b"64000000");
                        f.end(0);
                    }
                },
                COM_STMT_PREPARE => {
                    let q = String::from_utf8(body).unwrap();
                    if !q.starts_with("INSERT INTO t (a, b) VALUES (?,?)")
                        || !q.ends_with(" ON DUPLICATE KEY UPDATE b = b")
                    {
                        f.error(format!("prepare {q:.80}"));
                    }
                    let n = q.matches('?').count();
                    prepared.insert(next, n);
                    f.prepare_ok(next, n, &[]);
                    next += 1;
                }
                COM_STMT_EXECUTE => {
                    let id = u32::from_le_bytes(body[..4].try_into().unwrap());
                    let n = prepared.get(&id).copied().unwrap_or(0);
                    let (_, vals) = f.execute(&body, n);
                    got.push((n / 2, vals[0].clone()));
                    if vals[0] == Owned::Int(-1) {
                        f.fail(1062, "23000", "Duplicate");
                        continue;
                    }
                    f.ok((n / 2) as u64, got.len() as u64, 0);
                }
                COM_STMT_CLOSE => {
                    prepared.remove(&u32::from_le_bytes(body[..4].try_into().unwrap()));
                }
                _ => return,
            }
        }
    })
}

#[test]
fn insert_rows() {
    let srv = insert_server();
    let mut c = dial_t(cfg(&srv.addr));
    let none: &[Vec<Param<'_>>] = &[];
    assert_eq!(
        c.insert_rows("INSERT", none, "").unwrap(),
        ExecResult::default()
    );
    let head = "INSERT INTO t (a, b) VALUES";
    let tail = "ON DUPLICATE KEY UPDATE b = b";
    // 40,000 rows of two placeholders: 32,767 rows a statement at most.
    let rows: Vec<Vec<Param<'_>>> = (0..40_000i64).map(|i| vec![i.into(), "v".into()]).collect();
    let res = c.insert_rows(head, &rows, tail).unwrap();
    assert_eq!((res.affected_rows, res.last_insert_id), (40_000, 1));
    let seen = |c: &mut Conn| c.exec("GOT", &[]).unwrap().info;
    assert_eq!(seen(&mut c), "32767:0 7233:32767");
    // Rows of 10 KB: about 9 a statement in 100,000 bytes.
    c.max_allow = 100_000;
    let x = "x".repeat(10_000);
    let rows: Vec<Vec<Param<'_>>> = (0..30i64).map(|i| vec![i.into(), (&x).into()]).collect();
    c.insert_rows(head, &rows, tail).unwrap();
    assert_eq!(seen(&mut c), "9:0 9:9 9:18 3:27");
    let open = |c: &mut Conn| c.exec("OPEN", &[]).unwrap().affected_rows;
    assert_eq!(open(&mut c), 0, "statements left open");
    // Failures: a statement refused, rows of different lengths, rows of nothing.
    let e = c
        .insert_rows(head, &[vec![(-1i64).into(), "x".into()]], tail)
        .unwrap_err();
    assert!(e.server().is_some(), "{e}");
    assert!(
        c.insert_rows(
            "INSERT",
            &[vec![1i64.into(), 2i64.into()], vec![1i64.into()]],
            ""
        )
        .is_err(),
        "rows of different lengths"
    );
    assert!(
        c.insert_rows("INSERT", &[Vec::<Param<'_>>::new()], "")
            .is_err(),
        "rows of nothing"
    );
    assert_eq!(open(&mut c), 0, "statements left open");
    assert_eq!(
        insert::row_size(&[
            Param::Time(1_000_000),
            Param::Bytes(b"ab"),
            "abc".into(),
            Param::Null
        ]),
        4 * 11 + 4 + 2 + 3
    );
}

#[test]
fn max_allowed_packet() {
    let cases: Vec<(&str, fn(&mut Fake), &str)> = vec![
        (
            "none",
            |f| {
                f.columns(&[col("m", TYPE_VAR_STRING)]);
                f.row1(b"x");
                f.end(0);
            },
            "not read",
        ),
        (
            "unsigned",
            |f| {
                f.columns(&[colf("m", TYPE_LONGLONG, FLAG_UNSIGNED)]);
                f.row1(b"1024");
                f.end(0);
            },
            "",
        ),
        ("refused", |f| f.fail(1227, "42000", "denied"), "denied"),
        (
            "broken",
            |f| {
                f.columns(&[col("m", TYPE_LONGLONG)]);
                f.row1(b"1024");
                f.close();
            },
            "EOF",
        ),
    ];
    for (name, script, want) in cases {
        let srv = serve(move |f| {
            f.login(FAKE_CAPS);
            f.cmd();
            script(f);
            f.cmd();
        });
        let mut c = dial_t(cfg(&srv.addr));
        let r = c.max_allowed_packet();
        if want.is_empty() {
            assert_eq!(r.unwrap(), 1024, "{name}");
            assert_eq!(c.max_allowed_packet().unwrap(), 1024, "{name}: not kept");
            continue;
        }
        let e = r.unwrap_err();
        assert!(
            e.to_string().contains(want),
            "{name}: got {e}, want {want:?}"
        );
        assert!(
            c.insert_rows("INSERT", &[vec![Param::Int(1)]], "").is_err(),
            "{name}: rows inserted without max_allowed_packet"
        );
    }
}
