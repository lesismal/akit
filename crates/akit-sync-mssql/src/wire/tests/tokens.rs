//! Tokens: fit's `TestTokenEdges`, and the answers of `TestTypesRoundTrip`, `TestCall`,
//! `TestServerErrors`, `TestTransactions`, `TestRouting` and the login's, read by the decoder.

use super::*;

#[test]
fn types_round_trip() {
    let (mut cols, mut ins, mut outs) = all_types();
    // time(3) of 25 hours is refused: out of the row.
    let i = ins
        .iter()
        .position(|v| matches!(v, Value::Duration(d) if *d >= 24 * 3_600_000_000_000))
        .unwrap();
    cols.remove(i);
    ins.remove(i);
    outs.remove(i);
    let msg = cat(&[
        t_colmeta(&cols),
        t_row(&cols, &ins),
        t_nbcrow(&cols, &ins),
        t_done(TOK_DONE, DONE_COUNT, 2),
    ]);
    // Whole, and in packets of 512 bytes fed one at a time.
    for s in [run(&msg).unwrap(), run_packets(&msg, 512).unwrap()] {
        assert_eq!(s.cols, cols);
        assert!(s.cols[0].nullable());
        assert_eq!(s.rows.len(), 2);
        for row in &s.rows {
            for ((v, w), c) in row.iter().zip(&outs).zip(&cols) {
                assert_eq!(v, w, "{} ({})", c.name, c.type_name());
            }
        }
        assert_eq!(s.affected, 2);
    }
}

#[test]
fn token_edges() {
    let col = Column {
        name: "n".into(),
        ..Column::new(TYPE_INTN, 4)
    };
    let int4 = Column::new(TYPE_INTN, 4);
    let rv = t_return_value("@o", &int4, &Value::Int(5));
    let skip16 = |tok: u8| vec![tok, 2, 0, 1, 2];
    let sess = vec![TOK_SESSIONSTATE, 2, 0, 0, 0, 1, 2];
    let full = cat(&[
        t_env(1, &bvarchar("db2")),
        t_env(4, &bvarchar("8192")),
        t_env(4, &bvarchar("99")),
        t_env(2, &bvarchar("us_english")),
        t_env(17, &[0]),
        t_colmeta(std::slice::from_ref(&col)),
        skip16(TOK_ORDER),
        skip16(TOK_TABNAME),
        skip16(TOK_COLINFO),
        sess,
        t_row(std::slice::from_ref(&col), &[Value::Int(1)]),
        t_info(1, "info"),
        rv.clone(),
        t_login_ack(),
        t_feature_ack(),
        t_done(TOK_DONEINPROC, DONE_COUNT, 1),
        t_return_status(1),
        t_done(TOK_DONE, DONE_COUNT, 2),
    ]);
    let s = run(&full).unwrap();
    assert_eq!(s.database, "db2");
    assert_eq!(s.packet_size, 8192);
    assert_eq!(s.outputs["@o"], Value::Int(5));
    assert_eq!(s.affected, 3);
    assert_eq!(s.status, Some(1));
    assert_eq!(s.infos[0].message, "info");
    assert!(s.tokens.contains(&Token::Order(vec![0x0201])));
    assert!(
        s.tokens
            .contains(&Token::EnvChange(EnvChange::PacketSize(None)))
    );
    assert!(s.tokens.contains(&Token::EnvChange(EnvChange::Other(2))));
    assert!(
        s.tokens
            .contains(&Token::FeatureExtAck(vec![(0x0a, vec![1])]))
    );
    assert!(s.tokens.contains(&Token::LoginAck(LoginAck {
        interface: 1,
        tds_version: TDS_VERSION,
        prog_name: "Microsoft SQL Server".into(),
        prog_version: [16, 0, 0x10, 0x2d],
    })));
    // Every prefix needs more, read whole or a token at a time.
    for n in 1..full.len() {
        match run(&full[..n]) {
            Err(Error::NeedMore { need }) => assert!(need > 0),
            other => panic!("a prefix of {n} read: {other:?}"),
        }
    }
    for bad in [
        vec![0x01],                                                  // an unknown token
        vec![TOK_ENVCHANGE, 1, 0, 1],                                // too short
        vec![TOK_ENVCHANGE, 3, 0, 1, 5, 0],                          // its value cut
        vec![TOK_ENVCHANGE, 3, 0, 7, 5, 0],                          // its bytes cut
        vec![TOK_ERROR, 2, 0, 1, 2],                                 // too short
        vec![TOK_ERROR, 10, 0, 1, 0, 0, 0, 1, 16, 9, 0, 0, 0],       // its text cut
        vec![TOK_ERROR, 9, 0, 1, 0, 0, 0, 1, 16, 0, 0, 3],           // its server cut
        vec![TOK_ERROR, 12, 0, 1, 0, 0, 0, 1, 16, 0, 0, 0, 0, 0, 0], // its line cut
        cat(&[
            t_colmeta(std::slice::from_ref(&col))[..3].to_vec(),
            vec![0, 0, 0, 0, 0, 0, 0x99],
        ]), // an unknown type
        cat(&[rv[..12].to_vec(), vec![0x99]]),                       // a return value cut
        cat(&[rv[..15].to_vec(), vec![0x99]]), // a return value of an unknown type
        cat(&[rv[..15].to_vec(), vec![TYPE_INTN, 4, 3, 1, 2, 3]]), // a value of the wrong size
        cat(&[
            t_colmeta(&[Column {
                name: "s".into(),
                ..Column::new(TYPE_INTN, 4)
            }]),
            vec![TOK_ROW, 3, 1, 2, 3],
        ]), // a row value of the wrong size
        cat(&[vec![TOK_LOGINACK, 3, 0], vec![1, 0, 0]]), // a LOGINACK cut inside
    ] {
        assert!(run(&bad).is_err(), "{bad:x?}");
    }
    // Those whose length is given and inside it is wrong: malformed, not more to read.
    for bad in [
        vec![TOK_ENVCHANGE, 1, 0, 1],
        vec![TOK_ERROR, 9, 0, 1, 0, 0, 0, 1, 16, 0, 0, 3],
        cat(&[rv[..15].to_vec(), vec![0x99]]),
    ] {
        assert!(
            matches!(Decoder::new(100).next(&bad), Err(Error::Malformed(_))),
            "{bad:x?}"
        );
    }
}

#[test]
fn done_status() {
    let d = |kind, status| Done {
        kind,
        status,
        cur_cmd: 0,
        row_count: 4,
    };
    assert!(d(DoneKind::Done, 0).is_final());
    assert!(!d(DoneKind::Done, DONE_MORE).is_final());
    assert!(!d(DoneKind::InProc, 0).is_final());
    assert!(d(DoneKind::Proc, 0).is_final());
    assert_eq!(d(DoneKind::Done, DONE_COUNT).affected(), 4);
    assert_eq!(d(DoneKind::Proc, DONE_COUNT).affected(), 0);
    assert_eq!(d(DoneKind::Done, 0).affected(), 0);
    assert!(d(DoneKind::Done, DONE_ATTN).attention());
    assert!(d(DoneKind::Done, DONE_SRVERROR | DONE_ERROR).server_error());
}

#[test]
fn call_answer() {
    let col = Column {
        name: "n".into(),
        ..Column::new(TYPE_INTN, 4)
    };
    let one = std::slice::from_ref(&col);
    let m = Column {
        name: "m".into(),
        ..Column::new(TYPE_NVARCHAR, 20)
    };
    let msg = cat(&[
        t_colmeta(one),
        t_row(one, &[Value::Int(1)]),
        t_done(TOK_DONEINPROC, DONE_COUNT | DONE_MORE, 1),
        t_colmeta(one),
        t_row(one, &[Value::Int(2)]),
        t_row(one, &[Value::Int(3)]),
        t_colmeta(std::slice::from_ref(&m)),
        t_row(std::slice::from_ref(&m), &[Value::String("m".into())]),
        t_done(TOK_DONEINPROC, DONE_COUNT | DONE_MORE, 1),
        t_return_value("@out", &Column::new(TYPE_INTN, 4), &Value::Int(99)),
        t_return_status(-3),
        t_done(TOK_DONEPROC, DONE_COUNT, 3),
    ]);
    let s = run(&msg).unwrap();
    // The result sets, split where each COLMETADATA begins one.
    let mut sets: Vec<Vec<Value>> = Vec::new();
    for t in &s.tokens {
        match t {
            Token::ColMetadata(_) => sets.push(Vec::new()),
            Token::Row(v) => sets.last_mut().unwrap().push(v[0].clone()),
            _ => {}
        }
    }
    assert_eq!(
        sets,
        [
            vec![Value::Int(1)],
            vec![Value::Int(2), Value::Int(3)],
            vec![Value::String("m".into())]
        ]
    );
    assert_eq!(s.status, Some(-3));
    assert_eq!(s.outputs["@out"], Value::Int(99));
    assert_eq!(s.affected, 2);
    let Some(Token::ReturnValue { column, .. }) = s
        .tokens
        .iter()
        .find(|t| matches!(t, Token::ReturnValue { .. }))
    else {
        panic!("no return value");
    };
    assert_eq!((column.name.as_str(), column.flags), ("@out", 1));
}

#[test]
fn server_errors() {
    let col = Column {
        name: "n".into(),
        ..Column::new(TYPE_INTN, 4)
    };
    let one = std::slice::from_ref(&col);
    let s = run(&cat(&[
        t_message(TOK_ERROR, 8134, 16, "Divide by zero error encountered."),
        t_message(TOK_ERROR, 3621, 16, "The statement has been terminated."),
        t_done(TOK_DONE, DONE_ERROR, 0),
    ]))
    .unwrap();
    assert_eq!(s.errors.len(), 2);
    assert_eq!((s.errors[0].number, s.errors[1].number), (8134, 3621));
    assert_eq!(
        s.errors[0].to_string(),
        "mssql: error 8134, class 16, state 1: Divide by zero error encountered. (in proc, line 7)"
    );
    assert_eq!(s.errors[0].server, "fake");
    let s = run(&cat(&[
        t_colmeta(one),
        t_row(one, &[Value::Int(1)]),
        t_message(TOK_ERROR, 245, 16, "Conversion failed"),
        t_done(TOK_DONE, DONE_ERROR, 0),
    ]))
    .unwrap();
    assert_eq!((s.rows.len(), s.errors[0].number), (1, 245));
    let s = run(&cat(&[
        t_message(TOK_ERROR, 21, 20, "fatal"),
        t_done(TOK_DONE, DONE_ERROR | DONE_SRVERROR, 0),
    ]))
    .unwrap();
    assert!(s.errors[0].class >= 20);
    assert!(
        s.tokens
            .iter()
            .any(|t| matches!(t, Token::Done(d) if d.server_error()))
    );
    // No metadata: no columns.
    let s = run(&cat(&[
        vec![TOK_COLMETADATA, 0xff, 0xff],
        t_done(TOK_DONE, 0, 0),
    ]))
    .unwrap();
    assert_eq!(s.tokens[0], Token::ColMetadata(None));
    assert!(s.cols.is_empty());
    let s = run(&t_done(TOK_DONE, DONE_COUNT, 3)).unwrap();
    assert_eq!(s.affected, 3);
}

#[test]
fn transactions_and_login() {
    let desc = [1, 2, 3, 4, 5, 6, 7, 8];
    let mut begin = vec![8];
    begin.extend_from_slice(&desc);
    let s = run(&cat(&[t_env(8, &begin), t_done(TOK_DONE, 0, 0)])).unwrap();
    assert_eq!(s.tx, desc);
    for typ in [9, 10, 17] {
        let mut s2 = Session {
            tx: desc,
            ..Session::default()
        };
        let mut d = Decoder::new(10);
        let (t, _) = d.next(&t_env(typ, &[0])).unwrap();
        s2.apply(&t);
        assert_eq!(s2.tx, [0; 8], "{typ}");
    }
    // A descriptor not of 8 bytes is not one.
    let (t, _) = Decoder::new(10).next(&t_env(8, &[2, 1, 2])).unwrap();
    assert_eq!(t, Token::EnvChange(EnvChange::BeginTransaction(None)));
    // The login's answer, as fit's fake sends it.
    let s = run(&cat(&[
        t_env(1, &bvarchar("shop")),
        t_env(7, &[5, 0x09, 0x04, 0xd0, 0x00, 0x34]),
        t_env(4, &bvarchar("4096")),
        t_info(5701, "Changed database context to 'shop'."),
        t_login_ack(),
        t_feature_ack(),
        t_done(TOK_DONE, 0, 0),
    ]))
    .unwrap();
    assert_eq!(
        (s.database.as_str(), s.packet_size, s.collation.code_page()),
        ("shop", 4096, 1252)
    );
    assert!(s.infos[0].message.contains("shop"));
    // SSPI's token, which ends a login's answer without a DONE.
    let (t, n) = Decoder::new(10).next(&t_sspi(b"ok")).unwrap();
    assert_eq!((t, n), (Token::Sspi(b"ok".to_vec()), 5));
}

#[test]
fn routing() {
    let route = |h: &str, p: u16| {
        let mut v = vec![0];
        v.extend_from_slice(&p.to_le_bytes());
        append_us_varchar(&mut v, h);
        let mut b = vec![20];
        b.extend_from_slice(&(v.len() as u16).to_le_bytes());
        b.extend_from_slice(&v);
        b.extend_from_slice(&[0, 0]);
        let mut t = vec![TOK_ENVCHANGE];
        t.extend_from_slice(&(b.len() as u16).to_le_bytes());
        t.extend_from_slice(&b);
        t
    };
    let s = run(&cat(&[
        route("db.example", 11000),
        t_login_ack(),
        t_done(TOK_DONE, 0, 0),
    ]))
    .unwrap();
    assert_eq!(s.route, Some(("db.example".into(), 11000)));
    for b in [
        vec![TOK_ENVCHANGE, 3, 0, 20, 0, 0],
        vec![TOK_ENVCHANGE, 9, 0, 20, 7, 0, 1, 0x99, 0x05, 0, 0, 0],
        vec![TOK_ENVCHANGE, 9, 0, 20, 7, 0, 0, 0x99, 0x05, 5, 0, 0],
    ] {
        match Decoder::new(10).next(&b) {
            Err(Error::Malformed(m)) => assert!(m.contains("routing"), "{m}"),
            other => panic!("{b:x?}: {other:?}"),
        }
    }
}

/// A decoder keeps its result set's columns for its rows, and passes over a token it cannot
/// finish without taking anything.
#[test]
fn decoder_resumes() {
    let col = Column::new(TYPE_NVARCHAR, -1);
    let one = std::slice::from_ref(&col);
    let big = "x".repeat(10_000);
    let msg = cat(&[
        t_colmeta(one),
        t_row(one, &[Value::String(big.clone())]),
        t_done(TOK_DONE, 0, 0),
    ]);
    let mut d = Decoder::new(1 << 20);
    let (_, n) = d.next(&msg).unwrap();
    assert_eq!(d.columns(), one);
    let rest = &msg[n..];
    // A PLP needs its chunks: what it asks for grows as it learns of them.
    match d.next(&rest[..100]) {
        Err(Error::NeedMore { need }) => assert!(need > 100),
        other => panic!("{other:?}"),
    }
    let (t, _) = d.next(rest).unwrap();
    assert_eq!(t, Token::Row(vec![Value::String(big)]));
    // The bound counts across chunks.
    Decoder::new(100).next(&t_colmeta(one)).unwrap();
    let mut small = Decoder::new(100);
    small.next(&t_colmeta(one)).unwrap();
    assert!(matches!(small.next(rest), Err(Error::TooLarge(_))));
}
