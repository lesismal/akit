//! What the client sends: fit's `TestParamsRoundTrip`, `TestCall`, `TestTransactions`,
//! `TestBulk` (their requests, read back as fit's fake reads them), the login's messages
//! (`TestLogin`, `TestFedAuth`, `TestNTLMLogin`), the pre-login (`TestEncryption`,
//! `TestPreloginEdges`), packets, and NTLM (`TestNTLM`).

use super::super::bulk::{self, BulkOptions};
use super::super::login::scramble;
use super::super::ntlm::{av_timestamp, ntlmv2_response, ntowfv2};
use super::super::packet::{self, HEADER_LEN, PKT_BULK, PKT_RPC, PKT_SQL_BATCH, STATUS_EOM};
use super::super::prelogin::{self, ENCRYPT_NOT_SUP, ENCRYPT_ON, ENCRYPT_REQ, ENCRYPT_STRICT};
use super::super::query::{self, Proc};
use super::*;

/// A parameter of an RPC request, as fit's fake reads it.
#[derive(Debug)]
struct RpcParam {
    name: String,
    output: bool,
    col: Column,
    value: Value,
}

/// An RPC request read: its procedure (a name, or an id's text), transaction descriptor and
/// parameters.
fn parse_rpc(body: &[u8]) -> (String, [u8; 8], Vec<RpcParam>) {
    let total = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
    let tx: [u8; 8] = body[10..18].try_into().unwrap();
    let mut r = reader(&body[total..]);
    let id = r.u16().unwrap();
    let proc = if id == 0xffff {
        r.u16().unwrap().to_string()
    } else {
        ucs2_string(r.take(usize::from(id) * 2).unwrap())
    };
    r.u16().unwrap();
    let mut params = Vec::new();
    while !r.is_empty() {
        let name = r.b_varchar().unwrap();
        let output = r.u8().unwrap() & 1 != 0;
        let col = read_type_info(&mut r, false).unwrap();
        let value = read_value(&mut r, &col, 1 << 30).unwrap();
        params.push(RpcParam {
            name,
            output,
            col,
            value,
        });
    }
    (proc, tx, params)
}

/// A SQL batch's text and transaction descriptor.
fn batch_sql(body: &[u8]) -> (String, [u8; 8]) {
    let total = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
    (
        ucs2_string(&body[total..]),
        body[10..18].try_into().unwrap(),
    )
}

fn text(v: &Value) -> &str {
    match v {
        Value::String(s) => s,
        other => panic!("{other:?}"),
    }
}

#[test]
fn params_round_trip() {
    let u = Uuid::parse("6F9619FF-8B86-D011-B42D-00C04FC964FF").unwrap();
    let at = clock::at(2026, 1, 2, 3, 4, 5, 600, 3600);
    let long = "x".repeat(5000);
    let date = clock::at(2026, 1, 2, 0, 0, 0, 0, 0);
    let s = |x: &str| Value::String(x.to_owned());
    let mut args: Vec<Param> = [
        Value::Null,
        Value::Bool(true),
        Value::Int(42),
        Value::Uint(7),
        Value::F32(0.5),
        Value::F64(0.25),
        s("s"),
        s(&long),
        Value::Bytes(vec![1]),
        Value::Bytes(vec![0; 9000]),
        Value::DateTime(at),
        Value::Duration(90 * 60 * 1_000_000_000),
        Value::Decimal("-12.345".into()),
        Value::Uuid(u),
    ]
    .into_iter()
    .map(Param::value)
    .collect();
    args.push(Param {
        name: "@named".into(),
        value: s("v"),
        ty: "varchar(10)".into(),
        output: false,
    });
    args.push(Param {
        value: Value::DateTime(date),
        ty: "date".into(),
        ..Param::default()
    });
    let want = [
        Value::Null,
        Value::Bool(true),
        Value::Int(42),
        Value::Int(7),
        Value::F32(0.5),
        Value::F64(0.25),
        s("s"),
        s(&long),
        Value::Bytes(vec![1]),
        Value::Bytes(vec![0; 9000]),
        Value::DateTime(at),
        Value::Duration(90 * 60 * 1_000_000_000),
        Value::Decimal("-12.345".into()),
        Value::Uuid(u),
        s("v"),
        Value::DateTime(date),
    ];
    let coll = Collation([0x09, 0x04, 0xd0, 0x00, 0x34]);
    let (typ, body) = query::query_request("SELECT @p1", &args, coll, &[0; 8]).unwrap();
    assert_eq!(typ, PKT_RPC);
    let (proc, tx, got) = parse_rpc(&body);
    assert_eq!((proc.as_str(), tx), ("10", [0; 8]));
    assert_eq!(
        (got[0].name.as_str(), &got[0].value),
        ("@stmt", &s("SELECT @p1"))
    );
    let decl = text(&got[1].value);
    assert!(
        decl.starts_with("@p1 nvarchar(4000),@p2 bit,@p3 bigint"),
        "{decl}"
    );
    assert!(decl.contains("@named varchar(10),@p16 date"), "{decl}");
    assert!(
        decl.contains("@p8 nvarchar(max)") && decl.contains("@p10 varbinary(max)"),
        "{decl}"
    );
    assert!(
        decl.contains("@p11 datetimeoffset(7),@p12 time(7),@p13 decimal(38,3)"),
        "{decl}"
    );
    assert_eq!(got[16].name, "@named");
    for (i, (p, w)) in got[2..].iter().zip(&want).enumerate() {
        assert_eq!(&p.value, w, "arg {i}");
    }
    // A varchar parameter takes the database's collation.
    assert_eq!(got[16].col.collation, coll);
    // No arguments: a batch.
    let (typ, body) = query::query_request("UPDATE", &[], coll, &[0; 8]).unwrap();
    assert_eq!(
        (typ, batch_sql(&body).0.as_str()),
        (PKT_SQL_BATCH, "UPDATE")
    );
    for bad in [
        Param::value(Value::Uint(u64::MAX)),
        Param {
            name: "x".into(),
            value: Value::Int(1),
            ..Param::default()
        },
        Param {
            value: Value::Int(1),
            ty: "nope".into(),
            ..Param::default()
        },
        Param {
            value: s("x"),
            ty: "int".into(),
            ..Param::default()
        },
        Param::value(Value::Decimal(format!("1.{}", "1".repeat(39)))),
    ] {
        assert!(
            query::query_request("X", std::slice::from_ref(&bad), coll, &[0; 8]).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn call_request() {
    let params = [
        Param {
            name: "@in".into(),
            value: Value::Int(5),
            ..Param::default()
        },
        Param {
            name: "@out".into(),
            value: Value::Int(0),
            ty: "int".into(),
            output: true,
        },
    ];
    let cols = query::param_columns(&params, Collation::default()).unwrap();
    let tx = [9; 8];
    let body = query::rpc_request(Proc::Name("dbo.p"), &params, &cols, &tx).unwrap();
    let (proc, got_tx, got) = parse_rpc(&body);
    assert_eq!((proc.as_str(), got_tx, got.len()), ("dbo.p", tx, 2));
    assert!(!got[0].output && got[1].output);
    assert_eq!(got[1].col.type_name(), "int");
    assert!(
        query::param_columns(
            &[Param {
                name: "nope".into(),
                ..Param::default()
            }],
            Collation::default()
        )
        .is_err()
    );
    let p = [Param {
        name: "@x".into(),
        value: Value::String("a".into()),
        ty: "int".into(),
        output: false,
    }];
    let cols = query::param_columns(&p, Collation::default()).unwrap();
    let e = query::rpc_request(Proc::Name("p"), &p, &cols, &tx).unwrap_err();
    assert!(e.to_string().contains("the parameter @x"), "{e}");
    assert!(query::rpc_request(Proc::Name("p"), &p, &[], &tx).is_err());
}

#[test]
fn transactions_sql() {
    assert_eq!(
        query::begin_sql("snapshot").unwrap(),
        "SET TRANSACTION ISOLATION LEVEL SNAPSHOT; BEGIN TRANSACTION"
    );
    assert_eq!(query::begin_sql("").unwrap(), "BEGIN TRANSACTION");
    assert!(query::begin_sql("read committed").is_ok());
    assert!(query::begin_sql("chaos").is_err());
    // Every request carries the descriptor.
    let desc = [1, 2, 3, 4, 5, 6, 7, 8];
    let body = query::sql_batch("work", &desc);
    assert_eq!(batch_sql(&body), ("work".to_owned(), desc));
    assert_eq!(
        &body[..22],
        &[
            22, 0, 0, 0, 18, 0, 0, 0, 2, 0, 1, 2, 3, 4, 5, 6, 7, 8, 1, 0, 0, 0
        ]
    );
    assert_eq!(
        batch_sql(&query::sql_batch(query::COMMIT_SQL, &[0; 8])).1,
        [0; 8]
    );
}

#[test]
fn bulk_load() {
    let coll = Collation([0x09, 0x04, 0xd0, 0x00, 0x34]);
    let cols = vec![
        Column {
            name: "id".into(),
            ..Column::new(TYPE_INTN, 4)
        },
        Column {
            name: "name".into(),
            collation: coll,
            flags: 1,
            ..Column::new(TYPE_NVARCHAR, 100)
        },
        Column {
            name: "doc".into(),
            collation: coll,
            flags: 1,
            ..Column::new(TYPE_BIGVARCHAR, -1)
        },
        Column {
            name: "t".into(),
            collation: coll,
            flags: 1,
            ..Column::new(TYPE_TEXT, i64::from(i32::MAX))
        },
    ];
    let names = ["id", "name", "doc", "t"];
    assert_eq!(
        bulk::select_columns_sql("dbo.t", &names).unwrap(),
        "SELECT TOP 0 [id], [name], [doc], [t] FROM dbo.t"
    );
    let collations = |n: &str| (n == "name").then(|| "Latin1_General_CI_AS".to_owned());
    let opts = BulkOptions {
        check_constraints: true,
        fire_triggers: true,
        keep_nulls: true,
        tab_lock: true,
        rows_per_batch: 10,
        order: vec!["id".into(), "name desc".into()],
    };
    let (sql, cols) = bulk::insert_bulk("dbo.t", &names, cols, &collations, coll, &opts).unwrap();
    assert_eq!(
        sql,
        "INSERT BULK dbo.t ([id] int, [name] nvarchar(50) COLLATE Latin1_General_CI_AS, [doc] varchar(max), [t] varchar(max)) WITH (CHECK_CONSTRAINTS, FIRE_TRIGGERS, KEEP_NULLS, TABLOCK, ROWS_PER_BATCH = 10, ORDER([id], [name] DESC))"
    );
    let big = "y".repeat(20000);
    let s = |x: &str| Value::String(x.to_owned());
    let mut msg = bulk::metadata(&cols);
    bulk::row(&mut msg, &cols, &[Value::Int(1), s("a"), s(&big), s("t")]).unwrap();
    let before = msg.len();
    assert!(
        bulk::row(
            &mut msg,
            &cols,
            &[s("x"), Value::Null, Value::Null, Value::Null]
        )
        .is_err()
    );
    assert!(bulk::row(&mut msg, &cols, &[Value::Int(1)]).is_err());
    assert_eq!(msg.len(), before, "a refused row leaves nothing");
    bulk::row(
        &mut msg,
        &cols,
        &[Value::Int(2), Value::Null, Value::Null, Value::Null],
    )
    .unwrap();
    msg.extend_from_slice(&bulk::done(2));
    // As BULK LOAD packets, read back as fit's fake reads them.
    let wire = packet::message(PKT_BULK, &msg, 4096);
    let mut at = 0;
    let mut payload = Vec::new();
    loop {
        let p = next_packet(&wire[at..]).unwrap();
        assert_eq!(p.header.ty, PKT_BULK);
        at += p.size();
        payload.extend_from_slice(p.body);
        if p.header.eom() {
            break;
        }
    }
    assert_eq!(payload, msg);
    let s2 = run(&payload).unwrap();
    assert_eq!(
        s2.rows,
        [
            vec![Value::Int(1), s("a"), s(&big), s("t")],
            vec![Value::Int(2), Value::Null, Value::Null, Value::Null]
        ]
    );
    assert_eq!((s2.cols.len(), s2.cols[1].name.as_str()), (4, "name"));
    // Refusals.
    let none = |_: &str| None;
    assert!(bulk::select_columns_sql("dbo.t", &[]).is_err());
    assert!(bulk::insert_bulk("dbo.t", &[], vec![], &none, coll, &BulkOptions::default()).is_err());
    let id = vec![Column::new(TYPE_INTN, 4)];
    let sideways = BulkOptions {
        order: vec!["id sideways".into()],
        ..BulkOptions::default()
    };
    assert!(bulk::insert_bulk("dbo.t", &["id"], id.clone(), &none, coll, &sideways).is_err());
    let variant = vec![Column {
        name: "v".into(),
        ..Column::new(TYPE_VARIANT, 8016)
    }];
    let e = bulk::insert_bulk(
        "dbo.t",
        &["v"],
        variant,
        &none,
        coll,
        &BulkOptions::default(),
    )
    .unwrap_err();
    assert!(e.to_string().contains("sql_variant"), "{e}");
    assert!(
        bulk::insert_bulk(
            "dbo.t",
            &["id", "x"],
            id,
            &none,
            coll,
            &BulkOptions::default()
        )
        .is_err()
    );
    // ntext, image and xml as the max types, xml in the database's collation.
    let legacy = vec![
        Column::new(TYPE_NTEXT, 100),
        Column::new(TYPE_IMAGE, 100),
        Column::new(TYPE_XML, -1),
    ];
    let (sql, legacy) = bulk::insert_bulk(
        "t",
        &["a", "b", "c"],
        legacy,
        &none,
        coll,
        &BulkOptions::default(),
    )
    .unwrap();
    assert_eq!(
        sql,
        "INSERT BULK t ([a] nvarchar(max), [b] varbinary(max), [c] nvarchar(max))"
    );
    assert_eq!(legacy[2].collation, coll);
    assert_eq!(bulk::quote_name("a]b"), "[a]]b]");
}

/// A LOGIN7 field by its offset's place.
fn login_field(b: &[u8], at: usize) -> Vec<u8> {
    let off = u16::from_le_bytes([b[at], b[at + 1]]) as usize;
    let n = u16::from_le_bytes([b[at + 2], b[at + 3]]) as usize;
    b[off..off + 2 * n].to_vec()
}

#[test]
fn login7_sql_auth() {
    let l = Login7 {
        hostname: "host",
        user: "sa",
        password: "secret",
        app_name: "akit",
        server_name: "db",
        database: "shop",
        packet_size: 4096,
        client_pid: 7,
        ..Login7::default()
    };
    let body = login7(&l).unwrap();
    assert_eq!(
        u32::from_le_bytes(body[..4].try_into().unwrap()) as usize,
        body.len()
    );
    assert_eq!(
        u32::from_le_bytes(body[4..8].try_into().unwrap()),
        TDS_VERSION
    );
    assert_eq!(u32::from_le_bytes(body[8..12].try_into().unwrap()), 4096);
    assert_eq!(&body[24..28], &[0xe0, 0x03, 0, 0]);
    assert_eq!(ucs2_string(&login_field(&body, 36)), "host");
    assert_eq!(ucs2_string(&login_field(&body, 40)), "sa");
    let mut pass = login_field(&body, 44);
    assert_eq!(pass, scramble("secret"));
    for x in &mut pass {
        *x ^= 0xa5;
        *x = x.rotate_left(4);
    }
    assert_eq!(ucs2_string(&pass), "secret");
    assert_eq!(ucs2_string(&login_field(&body, 60)), "akit");
    assert_eq!(ucs2_string(&login_field(&body, 68)), "shop");
    // No SSPI: its offset at the end of the data, its length 0.
    assert_eq!(
        u16::from_le_bytes([body[78], body[79]]) as usize,
        body.len()
    );
    assert_eq!(u16::from_le_bytes([body[80], body[81]]), 0);
    // Names too long for LOGIN7's offsets are refused.
    let huge = "h".repeat(40_000);
    assert!(
        login7(&Login7 {
            hostname: &huge,
            ..l
        })
        .is_err()
    );
}

#[test]
fn login7_fed_auth() {
    let nonce = [7u8; 32];
    for echo in [true, false] {
        let body = login7(&Login7 {
            hostname: "h",
            app_name: "akit",
            access_token: Some("eyJ0b2tlbg"),
            fed_auth_echo: echo,
            nonce: Some(&nonce),
            packet_size: 4096,
            ..Login7::default()
        })
        .unwrap();
        assert!(login_field(&body, 40).is_empty() && login_field(&body, 44).is_empty());
        assert_ne!(body[27] & 0x10, 0);
        let ib = u16::from_le_bytes([body[56], body[57]]) as usize;
        let cb = u16::from_le_bytes([body[58], body[59]]);
        assert_eq!(cb, 4);
        let ext_at = u32::from_le_bytes(body[ib..ib + 4].try_into().unwrap()) as usize;
        let tok = ucs2("eyJ0b2tlbg");
        let mut want = vec![0x02];
        want.extend_from_slice(&((1 + 4 + tok.len() + 32) as u32).to_le_bytes());
        want.push(if echo { 0x03 } else { 0x02 });
        want.extend_from_slice(&(tok.len() as u32).to_le_bytes());
        want.extend_from_slice(&tok);
        want.extend_from_slice(&nonce);
        want.push(0xff);
        assert_eq!(&body[ext_at..], &want[..]);
        assert_eq!(
            u32::from_le_bytes(body[..4].try_into().unwrap()) as usize,
            body.len()
        );
    }
}

#[test]
fn login7_sspi() {
    let neg = Ntlm {
        domain: "D".into(),
        user: "u".into(),
        password: "p".into(),
        workstation: "W".into(),
    }
    .negotiate();
    let body = login7(&Login7 {
        sspi: Some(&neg),
        ..Login7::default()
    })
    .unwrap();
    let ib = u16::from_le_bytes([body[78], body[79]]) as usize;
    let cb = u16::from_le_bytes([body[80], body[81]]);
    assert_eq!((&body[ib..ib + 8], cb), (&b"NTLMSSP\0"[..], 32));
    assert_ne!(body[25] & 0x80, 0);
    // A token of 64 KiB or more: its length in cbSSPILong.
    let long = vec![1u8; 70_000];
    let body = login7(&Login7 {
        sspi: Some(&long),
        ..Login7::default()
    })
    .unwrap();
    assert_eq!(u16::from_le_bytes([body[80], body[81]]), 0xffff);
    assert_eq!(u32::from_le_bytes(body[90..94].try_into().unwrap()), 70_000);
    let ib = u16::from_le_bytes([body[78], body[79]]) as usize;
    assert_eq!(&body[ib..], &long[..]);
    let body = login7(&Login7 {
        sspi: Some(&long[..0xfff0]),
        ..Login7::default()
    })
    .unwrap();
    assert_eq!(u16::from_le_bytes([body[80], body[81]]), 0xfff0);
}

/// A pre-login answer of options, each a token and its data.
fn pre_answer(opts: &[Vec<u8>]) -> Vec<u8> {
    let opts: Vec<(u8, Vec<u8>)> = opts.iter().map(|o| (o[0], o[1..].to_vec())).collect();
    prelogin::options(&opts)
}

/// A pre-login option's data.
fn pre_option(b: &[u8], token: u8) -> Option<Vec<u8>> {
    let mut i = 0;
    while i + 5 <= b.len() && b[i] != 0xff {
        let o = u16::from_be_bytes([b[i + 1], b[i + 2]]) as usize;
        let n = u16::from_be_bytes([b[i + 3], b[i + 4]]) as usize;
        if b[i] == token {
            return Some(b[o..o + n].to_vec());
        }
        i += 5;
    }
    None
}

#[test]
fn prelogin_messages() {
    let req = prelogin::request(Encrypt::On, 0x0102_0304, false);
    assert_eq!(pre_option(&req, 0).unwrap(), [0x11, 0, 0, 0, 0, 0]);
    assert_eq!(pre_option(&req, 1).unwrap(), [ENCRYPT_ON]);
    assert_eq!(pre_option(&req, 3).unwrap(), [1, 2, 3, 4]);
    assert_eq!(pre_option(&req, 4).unwrap(), [0]);
    assert!(pre_option(&req, 6).is_none());
    let req = prelogin::request(Encrypt::Off, 1, true);
    assert_eq!(pre_option(&req, 1).unwrap(), [ENCRYPT_NOT_SUP]);
    assert_eq!(pre_option(&req, 6).unwrap(), [1]);
    assert_eq!(
        pre_option(&prelogin::request(Encrypt::Strict, 1, false), 1).unwrap(),
        [ENCRYPT_STRICT]
    );
    // fit's fake's answer.
    let fake = [
        0,
        0,
        11,
        0,
        6,
        1,
        0,
        17,
        0,
        1,
        0xff,
        16,
        0,
        0x10,
        0x2d,
        0,
        0,
        ENCRYPT_NOT_SUP,
    ];
    let p = prelogin::parse(&fake).unwrap();
    assert_eq!(prelogin::version_text(p.version), "16.0.4141");
    assert_eq!(p.encryption, Some(ENCRYPT_NOT_SUP));
    // FEDAUTHREQUIRED and the nonce.
    let nonce = vec![7u8; 32];
    let mut n = vec![7];
    n.extend_from_slice(&nonce);
    let p = prelogin::parse(&pre_answer(&[
        vec![0, 16, 0, 0x10, 0x2d, 0, 0],
        vec![1, ENCRYPT_ON],
        vec![6, 1],
        n,
    ]))
    .unwrap();
    assert!(p.fed_auth_required);
    assert_eq!(p.nonce.map(|x| x.to_vec()), Some(nonce));
    // The first encryption counts.
    let p = prelogin::parse(&pre_answer(&[
        vec![1, ENCRYPT_REQ],
        vec![1, ENCRYPT_OFF_BYTE],
    ]))
    .unwrap();
    assert_eq!(p.encryption, Some(ENCRYPT_REQ));
    // Edges: an option cut (none read), one past the end.
    assert_eq!(prelogin::parse(&[1, 0, 6]).unwrap().encryption, None);
    assert!(prelogin::parse(&[1, 0, 50, 0, 1, 0xff]).is_err());
    assert_eq!(prelogin::parse(&[]).unwrap(), Prelogin::default());
}

const ENCRYPT_OFF_BYTE: u8 = prelogin::ENCRYPT_OFF;

#[test]
fn encryption_rules() {
    for (mode, server, want) in [
        (Encrypt::On, Some(ENCRYPT_ON), Ok(true)),
        (Encrypt::On, Some(ENCRYPT_REQ), Ok(true)),
        (
            Encrypt::On,
            Some(ENCRYPT_NOT_SUP),
            Err("does not offer encryption"),
        ),
        (Encrypt::Off, Some(ENCRYPT_REQ), Err("requires encryption")),
        (Encrypt::Off, None, Err("has no encryption")),
        (Encrypt::Off, Some(ENCRYPT_NOT_SUP), Ok(false)),
        (Encrypt::Strict, None, Ok(false)),
        (Encrypt::Strict, Some(ENCRYPT_REQ), Ok(false)),
    ] {
        match (mode.negotiate(server), want) {
            (Ok(got), Ok(w)) => assert_eq!(got, w, "{mode:?} {server:?}"),
            (Err(e), Err(w)) => assert!(e.to_string().contains(w), "{mode:?} {server:?}: {e}"),
            (got, w) => panic!("{mode:?} {server:?}: {got:?}, want {w:?}"),
        }
    }
    assert_eq!(Encrypt::parse("").unwrap(), Encrypt::On);
    assert_eq!(Encrypt::parse("strict").unwrap(), Encrypt::Strict);
    assert_eq!(Encrypt::parse("off").unwrap(), Encrypt::Off);
    assert!(Encrypt::parse("maybe").is_err());
}

#[test]
fn packets() {
    let payload: Vec<u8> = (0..10_000u32).map(|i| i as u8).collect();
    let wire = packet::message(PKT_SQL_BATCH, &payload, 4096);
    let mut at = 0;
    let mut got = Vec::new();
    let mut ids = Vec::new();
    loop {
        let p = next_packet(&wire[at..]).unwrap();
        assert!(p.size() <= 4096);
        ids.push(p.header.packet_id);
        at += p.size();
        got.extend_from_slice(p.body);
        if p.header.eom() {
            break;
        }
    }
    assert_eq!((got, at, ids), (payload, wire.len(), vec![1, 2, 3]));
    // An empty message is one packet, a header alone.
    assert_eq!(
        packet::message(PKT_RPC, &[], 4096),
        [PKT_RPC, STATUS_EOM, 0, 8, 0, 0, 1, 0]
    );
    assert_eq!(packet::attention(), [6, STATUS_EOM, 0, 8, 0, 0, 1, 0]);
    // A packet cut short needs more; one shorter than its header is malformed.
    for n in 0..wire.len().min(4096) {
        assert!(
            matches!(next_packet(&wire[..n]), Err(Error::NeedMore { .. })),
            "{n}"
        );
    }
    assert!(matches!(
        next_packet(&[4, 1, 0, 4, 0, 0, 1, 0]),
        Err(Error::Malformed(_))
    ));
    // A writer streams packets as they fill, and its sizes are held to 512..=32767.
    let mut w = MessageWriter::new(PKT_BULK, 1);
    let mut out = Vec::new();
    w.write(&[1; 600], &mut out);
    assert_eq!(out.len(), 512);
    w.finish(&mut out);
    let last = next_packet(&out[512..]).unwrap();
    assert_eq!(
        (last.body.len(), last.header.packet_id, last.header.eom()),
        (600 - (512 - HEADER_LEN), 2, true)
    );
    let h = Header {
        ty: 4,
        status: 1,
        length: 9,
        spid: 0x0102,
        packet_id: 3,
        window: 0,
    };
    assert_eq!(
        next_packet(&[h.bytes().to_vec(), vec![5]].concat())
            .unwrap()
            .header,
        h
    );
}

/// NTLMv2 against MS-NLMP's vectors (4.2.4) and the messages' layout.
#[test]
fn ntlm() {
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let unhex = |s: &str| {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect::<Vec<u8>>()
    };
    let key = ntowfv2("User", "Password", "Domain");
    assert_eq!(hex(&key), "0c868a403bfd7a93a3001ef22ef02e3f");
    let server = unhex("0123456789abcdef");
    let client = [0xaau8; 8];
    let info = unhex("02000c0044006f006d00610069006e0001000c0053006500720076006500720000000000");
    let (nt, lm) = ntlmv2_response(&key, &server, &client, 0, &info);
    assert_eq!(hex(&nt[..16]), "68cd0ab851e51c96aabc927bebef6a1c");
    assert_eq!(hex(&lm), "86c35097ac9cec102554764a57cccc19aaaaaaaaaaaaaaaa");

    let n = Ntlm {
        domain: "Domain".into(),
        user: "User".into(),
        password: "Password".into(),
        workstation: "COMPUTER".into(),
    };
    let neg = n.negotiate();
    assert_eq!((&neg[..8], neg[8], neg.len()), (&b"NTLMSSP\0"[..], 1, 32));
    let challenge = |info: &[u8]| {
        let mut b = b"NTLMSSP\0".to_vec();
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&[0, 0, 0, 0, 48, 0, 0, 0]);
        b.extend_from_slice(&neg[12..16]);
        b.extend_from_slice(&server);
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(&(info.len() as u16).to_le_bytes());
        b.extend_from_slice(&(info.len() as u16).to_le_bytes());
        b.extend_from_slice(&48u32.to_le_bytes());
        b.extend_from_slice(info);
        b
    };
    let stamp = filetime(&Time::default());
    assert_eq!(stamp, 116_444_736_000_000_000);
    let auth = n.authenticate(&challenge(&info), stamp, client).unwrap();
    let field = |auth: &[u8], at: usize| {
        let l = u16::from_le_bytes([auth[at], auth[at + 1]]) as usize;
        let o = u32::from_le_bytes(auth[at + 4..at + 8].try_into().unwrap()) as usize;
        auth[o..o + l].to_vec()
    };
    assert_eq!(auth[8], 3);
    assert_eq!(field(&auth, 12), lm);
    assert_eq!(field(&auth, 28), ucs2("Domain"));
    assert_eq!(field(&auth, 36), ucs2("User"));
    assert_eq!(field(&auth, 44), ucs2("COMPUTER"));
    let (want, _) = ntlmv2_response(&key, &server, &client, stamp, &info);
    assert_eq!(field(&auth, 20), want);
    // The server's time in its information: used, and the LM response zeros.
    let mut with_time = vec![7, 0, 8, 0];
    with_time.extend_from_slice(&42u64.to_le_bytes());
    with_time.extend_from_slice(&info);
    let auth = n
        .authenticate(&challenge(&with_time), stamp, client)
        .unwrap();
    assert_eq!(field(&auth, 12), [0; 24]);
    assert_eq!(
        u64::from_le_bytes(field(&auth, 20)[24..32].try_into().unwrap()),
        42
    );
    let ch = challenge(&info);
    for bad in [
        &[][..],
        &ch[..47],
        &[b"NTLMSSP\0\x03\0\0\0".to_vec(), vec![0; 40]].concat(),
    ] {
        assert!(n.authenticate(bad, stamp, client).is_err());
    }
    let mut cut = challenge(&info);
    cut[44..48].copy_from_slice(&1000u32.to_le_bytes());
    assert!(n.authenticate(&cut, stamp, client).is_err());
    // The system's clock and randomness.
    n.authenticate_now(&challenge(&info)).unwrap();
    assert_eq!(av_timestamp(&[7, 0, 8]), None);
    assert_eq!(av_timestamp(&[7, 0, 8, 0, 1]), None);
    for (s, d, u) in [
        (r"DOM\u", "DOM", "u"),
        ("u@dom.example", "dom.example", "u"),
        ("u", "", "u"),
    ] {
        assert_eq!(parse_ntlm_user(s), (d, u));
    }
    // fit's upper case, a character at a time: ß has no single upper case and stays.
    assert_eq!(ntowfv2("straße", "p", "D"), ntowfv2("STRAßE", "p", "D"));
}
