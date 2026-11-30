//! The connection against the fake server: fit's `client_test.go` and the network cases of
//! `edges_test.go` and `auth_test.go` (the routing).

use std::net::TcpListener;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use akit_sync::Ctx;

use super::super::bulk::BulkOptions;
use super::super::packet::{PKT_ATTENTION, PKT_BULK, PKT_REPLY, PKT_RPC};
use super::super::prelogin::{ENCRYPT_NOT_SUP, ENCRYPT_ON, ENCRYPT_REQ};
use super::super::tokens::*;
use super::super::*;
use super::fake::{Fake, arg, batch_sql, dial, net, parse_rpc, request_sql, test_cert};
use super::{
    all_types, bvarchar, t_colmeta, t_done, t_env, t_info, t_login_ack, t_message, t_nbcrow,
    t_return_status, t_return_value, t_row, t_sspi,
};

fn int_col(name: &str) -> Column {
    let mut c = Column::new(TYPE_INTN, 4);
    c.name = name.to_owned();
    c
}

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

/// A context that ends after `ms` milliseconds.
fn ctx_after(ms: u64) -> Ctx {
    let c = Ctx::new();
    let c2 = c.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(ms));
        c2.cancel();
    });
    c
}

#[test]
fn login() {
    let f = Fake::new().start();
    let infos = Arc::new(Mutex::new(Vec::new()));
    let mut cfg = f.config();
    let i2 = Arc::clone(&infos);
    cfg.on_info = Some(Arc::new(move |e: &ServerError| {
        i2.lock().unwrap().push(e.message.clone());
    }));
    let mut c = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap();
    assert_eq!(c.database(), "shop");
    assert_eq!(c.packet_size(), 4096);
    assert_eq!(c.server_version(), "16.0.4141");
    assert_eq!(c.collation().code_page(), 1252);
    assert!(!c.tls());
    let infos = infos.lock().unwrap().clone();
    assert!(infos.len() == 1 && infos[0].contains("shop"), "{infos:?}");
    assert!(c.err().is_none() && !c.in_transaction());
    // The pre-login asked for no encryption (off).
    assert!(f.pre_in().contains(&ENCRYPT_NOT_SUP));
    c.close();
    c.close();
    assert_eq!(c.exec(&Ctx::new(), "SELECT 1", &[]), Err(Error::Closed));
}

#[test]
fn login_refused() {
    let f = Fake::new().start();
    let mut cfg = f.config();
    cfg.password = "wrong".to_owned();
    let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
    match &e {
        Error::Server { error, login, .. } => assert!(error.number == 18456 && *login),
        _ => panic!("{e:?}"),
    }
    let m = e.to_string();
    assert!(
        m.contains("refused the login") && m.contains("in proc, line 7"),
        "{m}"
    );
    f.login(|p, _| p.reply(&[t_done(TOK_DONE, 0, 0)]));
    let e = Conn::dial(&net(), &f.config(), &Ctx::new()).unwrap_err();
    assert!(e.to_string().contains("without a LOGINACK"), "{e}");
    f.login(|p, _| p.close());
    assert!(Conn::dial(&net(), &f.config(), &Ctx::new()).is_err());
}

#[test]
fn dial_config() {
    let ctx = Ctx::new();
    for cfg in [
        Config {
            address: "x".into(),
            packet_size: 100,
            ..Config::default()
        },
        Config {
            address: "x".into(),
            access_token: Some(Arc::new(|_: &Ctx| Ok("t".to_owned()))),
            encrypt: Encrypt::Off,
            ..Config::default()
        },
    ] {
        assert!(matches!(
            Conn::dial(&net(), &cfg, &ctx),
            Err(Error::Refused(_))
        ));
    }
    // A host without a port gets 1433: nothing listens there here.
    let cfg = Config {
        address: "127.0.0.1".into(),
        timeout: Duration::from_secs(2),
        encrypt: Encrypt::Off,
        ..Config::default()
    };
    let e = Conn::dial(&net(), &cfg, &ctx).unwrap_err();
    assert!(e.to_string().contains("127.0.0.1:1433"), "{e}");
    // A server that never answers: the login times out.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let t = thread::spawn(move || {
        if let Ok((mut c, _)) = l.accept() {
            let mut b = [0u8; 1024];
            while matches!(std::io::Read::read(&mut c, &mut b), Ok(n) if n > 0) {}
        }
    });
    let start = Instant::now();
    let cfg = Config {
        address: addr,
        encrypt: Encrypt::Off,
        timeout: Duration::from_millis(200),
        ..Config::default()
    };
    assert!(Conn::dial(&net(), &cfg, &ctx).is_err());
    assert!(start.elapsed() < Duration::from_secs(3));
    t.join().unwrap();
    // A context already done dials nothing.
    let done = Ctx::new();
    done.cancel();
    assert!(matches!(
        Conn::dial(&net(), &f_config_off("127.0.0.1:1"), &done),
        Err(Error::Cancelled(_))
    ));
}

fn f_config_off(addr: &str) -> Config {
    Config {
        address: addr.to_owned(),
        encrypt: Encrypt::Off,
        ..Config::default()
    }
}

fn seven(f: &Fake) {
    f.handle(|p, _, _| {
        let c = int_col("x");
        p.reply(&[
            t_colmeta(std::slice::from_ref(&c)),
            t_row(&[c], &[Value::Int(7)]),
            t_done(TOK_DONE, DONE_COUNT, 1),
        ]);
    });
}

#[test]
fn encryption() {
    struct Case {
        name: &'static str,
        mode: Encrypt,
        enc: u8,
        no_enc: bool,
        strict: bool,
        want_err: &'static str,
    }
    let cases = [
        Case {
            name: "on",
            mode: Encrypt::On,
            enc: ENCRYPT_ON,
            no_enc: false,
            strict: false,
            want_err: "",
        },
        Case {
            name: "on, required",
            mode: Encrypt::On,
            enc: ENCRYPT_REQ,
            no_enc: false,
            strict: false,
            want_err: "",
        },
        Case {
            name: "on, not supported",
            mode: Encrypt::On,
            enc: ENCRYPT_NOT_SUP,
            no_enc: false,
            strict: false,
            want_err: "does not offer encryption",
        },
        Case {
            name: "off, required",
            mode: Encrypt::Off,
            enc: ENCRYPT_REQ,
            no_enc: false,
            strict: false,
            want_err: "requires encryption",
        },
        Case {
            name: "off, no option",
            mode: Encrypt::Off,
            enc: 0,
            no_enc: true,
            strict: false,
            want_err: "has no encryption",
        },
        Case {
            name: "strict",
            mode: Encrypt::Strict,
            enc: 0,
            no_enc: true,
            strict: true,
            want_err: "",
        },
    ];
    for tc in cases {
        let (files, server, _dir) = test_cert(tc.strict.then_some("tds/8.0"));
        let f = Fake::new();
        f.set(|o| {
            o.tls = Some(server);
            o.enc = tc.enc;
            o.no_enc = tc.no_enc;
            o.strict = tc.strict;
        });
        seven(&f);
        let f = f.start();
        let mut cfg = f.config();
        cfg.encrypt = tc.mode;
        cfg.tls = files;
        let r = Conn::dial(&net(), &cfg, &Ctx::new());
        if !tc.want_err.is_empty() {
            let e = r.unwrap_err();
            assert!(e.to_string().contains(tc.want_err), "{}: {e}", tc.name);
            continue;
        }
        let mut c = r.unwrap_or_else(|e| panic!("{}: {e}", tc.name));
        assert!(c.tls(), "{}", tc.name);
        let (_, rows) = c.query_all(&Ctx::new(), "SELECT 7", &[]).unwrap();
        assert_eq!(rows, vec![vec![Value::Int(7)]], "{}", tc.name);
        // Larger than a packet, both ways, over TLS.
        let big = "x".repeat(20_000);
        assert!(c.exec(&Ctx::new(), &big, &[]).is_ok(), "{}", tc.name);
    }
    // A certificate the roots do not hold is refused, inside the pre-login and first.
    for strict in [false, true] {
        let (_, server, _dir) = test_cert(strict.then_some("tds/8.0"));
        let f = Fake::new();
        f.set(|o| {
            o.tls = Some(server);
            o.enc = ENCRYPT_ON;
            o.strict = strict;
            o.no_enc = strict;
        });
        let f = f.start();
        let mut cfg = f.config();
        cfg.encrypt = if strict { Encrypt::Strict } else { Encrypt::On };
        let e = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap_err();
        assert!(e.to_string().contains("TLS"), "strict {strict}: {e}");
    }
}

#[test]
fn types_round_trip() {
    let (mut cols, mut ins, mut outs) = all_types();
    // time(3) of 25 h is refused: out of the row.
    let i = ins
        .iter()
        .position(|v| matches!(v, Value::Duration(d) if *d >= 24 * 3_600_000_000_000))
        .unwrap();
    cols.remove(i);
    ins.remove(i);
    outs.remove(i);
    let f = Fake::new();
    f.set(|o| o.reply_size = 512);
    let (c2, i2) = (cols.clone(), ins.clone());
    f.handle(move |p, _, _| {
        p.reply(&[
            t_colmeta(&c2),
            t_row(&c2, &i2),
            t_nbcrow(&c2, &i2),
            t_done(TOK_DONE, DONE_COUNT, 2),
        ]);
    });
    let f = f.start();
    let mut c = dial(&f);
    let mut rows = c.query(&Ctx::new(), "SELECT *", &[]).unwrap();
    let got = rows.columns().to_vec();
    assert!(got.len() == cols.len() && got[0].name == cols[0].name && got[0].nullable());
    let mut n = 0;
    while let Some(r) = rows.next_row().unwrap() {
        n += 1;
        for (i, v) in r.iter().enumerate() {
            assert_eq!(
                v,
                &outs[i],
                "row {n} {} ({})",
                cols[i].name,
                cols[i].type_name()
            );
        }
    }
    assert_eq!(n, 2);
    rows.close().unwrap();
    assert_eq!(rows.affected(), 2);
}

#[test]
fn params_round_trip() {
    let f = Fake::new();
    let seen = Arc::new(Mutex::new(None));
    let s2 = Arc::clone(&seen);
    f.handle(move |p, ty, body| {
        let (proc_name, tx, params) = parse_rpc(body);
        let mut cols = Vec::new();
        let mut vals = Vec::new();
        for q in params.iter().skip(2) {
            let mut c = q.col.clone();
            c.name.clone_from(&q.name);
            cols.push(c);
            vals.push(q.value.clone());
        }
        *s2.lock().unwrap() = Some((ty, proc_name, tx, params));
        p.reply(&[
            t_colmeta(&cols),
            t_row(&cols, &vals),
            t_done(TOK_DONEINPROC, DONE_COUNT, 1),
            t_return_status(0),
            t_done(TOK_DONEPROC, DONE_COUNT, 9),
        ]);
    });
    let f = f.start();
    let mut c = dial(&f);
    let u = Uuid::parse("6F9619FF-8B86-D011-B42D-00C04FC964FF").unwrap();
    let at = Time {
        secs: 1_767_319_445,
        nanos: 600,
        offset: 3600,
    };
    let long = "x".repeat(5000);
    let day = Time::utc(1_767_312_000, 0);
    let args: Vec<Param> = vec![
        arg(Value::Null),
        arg(Value::Bool(true)),
        arg(Value::Int(42)),
        arg(Value::Uint(7)),
        arg(Value::F32(0.5)),
        arg(Value::F64(0.25)),
        arg(s("s")),
        arg(s(&long)),
        arg(Value::Bytes(vec![1])),
        arg(Value::Bytes(vec![0; 9000])),
        arg(Value::DateTime(at)),
        arg(Value::Duration(90 * 60_000_000_000)),
        arg(Value::Decimal("-12.345".into())),
        arg(Value::Uuid(u)),
        Param {
            name: "@named".into(),
            value: s("v"),
            ty: "varchar(10)".into(),
            output: false,
        },
        Param {
            value: Value::DateTime(day),
            ty: "date".into(),
            ..Param::default()
        },
    ];
    let want: Vec<Value> = vec![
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
        Value::Duration(90 * 60_000_000_000),
        Value::Decimal("-12.345".into()),
        Value::Uuid(u),
        s("v"),
        Value::DateTime(day),
    ];
    let (_, rows) = c.query_all(&Ctx::new(), "SELECT @p1", &args).unwrap();
    for (i, (v, w)) in rows[0].iter().zip(&want).enumerate() {
        assert_eq!(v, w, "arg {i}");
    }
    let (ty, proc_name, tx, got) = seen.lock().unwrap().take().unwrap();
    assert!(ty == PKT_RPC && proc_name == "10" && tx == [0; 8]);
    assert_eq!(got[0].name, "@stmt");
    assert_eq!(got[0].value, s("SELECT @p1"));
    let Value::String(decl) = &got[1].value else {
        panic!("{:?}", got[1])
    };
    assert!(
        decl.starts_with("@p1 nvarchar(4000),@p2 bit,@p3 bigint")
            && decl.contains("@named varchar(10),@p16 date"),
        "{decl}"
    );
    assert_eq!(got[16].name, "@named");
    assert_eq!(c.exec(&Ctx::new(), "UPDATE", &[arg(Value::Int(1))]), Ok(1));
    for bad in [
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
        arg(Value::Decimal(format!("1.{}", "1".repeat(39)))),
    ] {
        assert!(
            c.exec(&Ctx::new(), "X", std::slice::from_ref(&bad))
                .is_err(),
            "{bad:?}"
        );
    }
    // The connection goes on after a refused argument: nothing was sent.
    assert!(c.err().is_none());
}

#[test]
fn call() {
    let f = Fake::new();
    f.handle(|p, _, body| {
        let (proc_name, _, params) = parse_rpc(body);
        assert!(proc_name == "dbo.p" && params.len() == 2 && params[1].output);
        let col = int_col("n");
        let mut m = Column::new(TYPE_NVARCHAR, 20);
        m.name = "m".into();
        p.reply(&[
            t_colmeta(std::slice::from_ref(&col)),
            t_row(std::slice::from_ref(&col), &[Value::Int(1)]),
            t_done(TOK_DONEINPROC, DONE_COUNT | DONE_MORE, 1),
            t_colmeta(std::slice::from_ref(&col)),
            t_row(std::slice::from_ref(&col), &[Value::Int(2)]),
            t_row(std::slice::from_ref(&col), &[Value::Int(3)]),
            t_colmeta(std::slice::from_ref(&m)),
            t_row(std::slice::from_ref(&m), &[s("m")]),
            t_done(TOK_DONEINPROC, DONE_COUNT | DONE_MORE, 1),
            t_return_value("@out", &Column::new(TYPE_INTN, 4), &Value::Int(99)),
            t_return_status(-3),
            t_done(TOK_DONEPROC, DONE_COUNT, 3),
        ]);
    });
    let f = f.start();
    let mut c = dial(&f);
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
    let mut rows = c.call(&Ctx::new(), "dbo.p", &params).unwrap();
    let mut sets = Vec::new();
    loop {
        let mut set = Vec::new();
        while let Some(r) = rows.next_row().unwrap() {
            set.push(r[0].clone());
        }
        sets.push(set);
        if !rows.next_result_set().unwrap() {
            break;
        }
    }
    assert_eq!(
        sets,
        vec![
            vec![Value::Int(1)],
            vec![Value::Int(2), Value::Int(3)],
            vec![s("m")]
        ]
    );
    assert_eq!(rows.return_status(), Some(-3));
    assert_eq!(rows.output("@out"), Some(&Value::Int(99)));
    assert_eq!(rows.affected(), 2);
    assert!(!rows.next_result_set().unwrap());
    assert_eq!(rows.next_row(), Ok(None));
    rows.close().unwrap();
    drop(rows);
    let bad = Param {
        name: "nope".into(),
        ..Param::default()
    };
    assert!(c.call(&Ctx::new(), "p", &[bad]).is_err());
    let bad = Param {
        name: "@x".into(),
        value: s("a"),
        ty: "int".into(),
        output: false,
    };
    assert!(c.call(&Ctx::new(), "p", &[bad]).is_err());
}

#[test]
fn server_errors() {
    let f = Fake::new();
    f.handle(|p, ty, body| {
        let col = int_col("n");
        match request_sql(ty, body).as_str() {
            "two errors" => p.reply(&[
                t_message(TOK_ERROR, 8134, 16, "Divide by zero error encountered."),
                t_message(TOK_ERROR, 3621, 16, "The statement has been terminated."),
                t_done(TOK_DONE, DONE_ERROR, 0),
            ]),
            "error in rows" => p.reply(&[
                t_colmeta(std::slice::from_ref(&col)),
                t_row(&[col], &[Value::Int(1)]),
                t_message(TOK_ERROR, 245, 16, "Conversion failed"),
                t_done(TOK_DONE, DONE_ERROR, 0),
            ]),
            "fatal" => p.reply(&[
                t_message(TOK_ERROR, 21, 20, "fatal"),
                t_done(TOK_DONE, DONE_ERROR | DONE_SRVERROR, 0),
            ]),
            "no metadata" => p.reply(&[vec![TOK_COLMETADATA, 0xff, 0xff], t_done(TOK_DONE, 0, 0)]),
            _ => p.reply(&[t_done(TOK_DONE, DONE_COUNT, 3)]),
        }
    });
    let f = f.start();
    let mut c = dial(&f);
    let ctx = Ctx::new();
    match c.exec(&ctx, "two errors", &[]) {
        Err(Error::Server { error, more, .. }) => {
            assert!(error.number == 8134 && more.len() == 1 && more[0].number == 3621);
        }
        r => panic!("{r:?}"),
    }
    assert!(c.err().is_none());
    assert!(matches!(
        c.query(&ctx, "two errors", &[]),
        Err(Error::Server { .. })
    ));
    {
        let mut rows = c.query(&ctx, "error in rows", &[]).unwrap();
        assert_eq!(rows.next_row().unwrap(), Some(vec![Value::Int(1)]));
        assert!(matches!(rows.next_row(), Err(Error::Server { error, .. }) if error.number == 245));
        assert!(matches!(rows.close(), Err(Error::Server { .. })));
    }
    {
        let mut rows = c.query(&ctx, "no metadata", &[]).unwrap();
        assert_eq!(rows.next_row(), Ok(None));
        assert!(rows.columns().is_empty());
    }
    assert_eq!(c.exec(&ctx, "ok", &[]), Ok(3));
    assert!(c.exec(&ctx, "fatal", &[]).is_err());
    assert!(c.err().is_some());
    assert!(c.exec(&ctx, "ok", &[]).is_err());
}

#[test]
fn transactions() {
    let f = Fake::new();
    let desc = [1, 2, 3, 4, 5, 6, 7, 8];
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = Arc::clone(&seen);
    f.handle(move |p, _, body| {
        let (sql, tx) = batch_sql(body);
        s2.lock().unwrap().push((sql.clone(), tx));
        if sql.ends_with("BEGIN TRANSACTION") {
            let mut v = vec![8];
            v.extend_from_slice(&desc);
            p.reply(&[t_env(8, &v), t_done(TOK_DONE, 0, 0)]);
        } else if sql.contains("COMMIT") {
            p.reply(&[t_env(9, &[0]), t_done(TOK_DONE, 0, 0)]);
        } else if sql.contains("ROLLBACK") {
            p.reply(&[t_env(10, &[0]), t_done(TOK_DONE, 0, 0)]);
        } else {
            p.reply(&[t_done(TOK_DONE, 0, 0)]);
        }
    });
    let f = f.start();
    let mut c = dial(&f);
    let ctx = Ctx::new();
    c.begin(&ctx, "snapshot").unwrap();
    assert!(c.in_transaction());
    c.exec(&ctx, "work", &[]).unwrap();
    c.commit(&ctx).unwrap();
    assert!(!c.in_transaction());
    c.begin(&ctx, "").unwrap();
    c.rollback(&ctx).unwrap();
    assert!(!c.in_transaction());
    {
        let seen = seen.lock().unwrap();
        assert_eq!(
            seen[0].0,
            "SET TRANSACTION ISOLATION LEVEL SNAPSHOT; BEGIN TRANSACTION"
        );
        // The descriptor goes in the headers of the calls in the transaction, and only them.
        assert_eq!(seen[0].1, [0; 8]);
        assert_eq!(seen[1].1, desc);
        assert_eq!(seen[2].1, desc);
        assert_eq!(seen[3].1, [0; 8]);
        assert_eq!(seen[4].1, desc);
    }
    assert!(matches!(c.begin(&ctx, "chaos"), Err(Error::Refused(_))));
    c.begin(&ctx, "read committed").unwrap();
    c.rollback(&ctx).unwrap();
    f.handle(|p, _, _| p.reply(&[t_done(TOK_DONE, 0, 0)]));
    let e = c.begin(&ctx, "").unwrap_err();
    assert!(e.to_string().contains("no transaction"), "{e}");
}

/// A fake for the cancellation cases; the attentions it saw counted.
fn cancel_fake(attns: &Arc<AtomicU32>) -> Fake {
    let f = Fake::new();
    let a = Arc::clone(attns);
    f.handle(move |p, ty, body| {
        let col = int_col("n");
        let cols = std::slice::from_ref(&col);
        match request_sql(ty, body).as_str() {
            "slow" => {
                // A row, then nothing until the attention.
                p.send_part(
                    PKT_REPLY,
                    &[t_colmeta(cols), t_row(cols, &[Value::Int(1)])].concat(),
                    false,
                );
                if let Ok((PKT_ATTENTION, _)) = p.read_msg() {
                    a.fetch_add(1, Ordering::SeqCst);
                    p.reply(&[
                        t_row(cols, &[Value::Int(2)]),
                        t_done(TOK_DONE, DONE_ATTN, 0),
                    ]);
                }
            }
            "deaf" => {
                // Answers neither the query nor the attention.
                drop(p.read_msg());
            }
            "late" => {
                // A row, a pause, the rest of the answer whatever came meanwhile; then the
                // attention's answer in a message of its own.
                p.send_part(
                    PKT_REPLY,
                    &[t_colmeta(cols), t_row(cols, &[Value::Int(1)])].concat(),
                    false,
                );
                thread::sleep(Duration::from_millis(50));
                p.reply(&[t_done(TOK_DONE, DONE_COUNT, 1)]);
                if let Ok((PKT_ATTENTION, _)) = p.read_msg() {
                    a.fetch_add(1, Ordering::SeqCst);
                    p.reply(&[t_done(TOK_DONE, DONE_ATTN, 0)]);
                }
            }
            "rows deaf" => {
                // Rows, then deaf to the attention.
                p.send_part(
                    PKT_REPLY,
                    &[
                        t_colmeta(cols),
                        t_row(cols, &[Value::Int(1)]),
                        t_row(cols, &[Value::Int(2)]),
                    ]
                    .concat(),
                    false,
                );
                drop(p.read_msg());
            }
            "rows" => {
                // Rows, then the rest when the client asks (an attention, or not).
                p.send_part(
                    PKT_REPLY,
                    &[
                        t_colmeta(cols),
                        t_row(cols, &[Value::Int(1)]),
                        t_row(cols, &[Value::Int(2)]),
                    ]
                    .concat(),
                    false,
                );
                if let Ok((PKT_ATTENTION, _)) = p.read_msg() {
                    a.fetch_add(1, Ordering::SeqCst);
                    p.reply(&[t_done(TOK_DONE, DONE_ATTN, 0)]);
                }
            }
            _ => p.reply(&[
                t_colmeta(cols),
                t_row(cols, &[Value::Int(1)]),
                t_row(cols, &[Value::Int(2)]),
                t_done(TOK_DONE, DONE_COUNT, 2),
            ]),
        }
    });
    f.start()
}

#[test]
fn cancel_by_attention() {
    let attns = Arc::new(AtomicU32::new(0));
    let f = cancel_fake(&attns);
    let mut c = dial(&f);
    // A context ended between two reads: an attention, answered; the connection goes on.
    let ctx = Ctx::new();
    {
        let mut rows = c.query(&ctx, "rows", &[]).unwrap();
        assert_eq!(rows.next_row().unwrap(), Some(vec![Value::Int(1)]));
        ctx.cancel();
        assert_eq!(rows.next_row().unwrap(), Some(vec![Value::Int(2)]));
        assert!(matches!(rows.next_row(), Err(Error::Cancelled(_))));
    }
    assert_eq!(attns.load(Ordering::SeqCst), 1);
    assert!(c.err().is_none());
    let (_, rows) = c.query_all(&Ctx::new(), "fast", &[]).unwrap();
    assert_eq!(rows.len(), 2);
    // Rows closed early cancel the rest.
    {
        let mut rows = c.query(&Ctx::new(), "slow", &[]).unwrap();
        assert!(rows.next_row().unwrap().is_some());
        rows.close().unwrap();
    }
    assert_eq!(attns.load(Ordering::SeqCst), 2);
    // Dropped unread, the same.
    {
        let mut rows = c.query(&Ctx::new(), "slow", &[]).unwrap();
        assert!(rows.next_row().unwrap().is_some());
    }
    assert_eq!(attns.load(Ordering::SeqCst), 3);
    assert_eq!(c.query_all(&Ctx::new(), "fast", &[]).unwrap().1.len(), 2);
    // A context already ended sends nothing.
    let done = Ctx::new();
    done.cancel();
    assert!(matches!(
        c.exec(&done, "fast", &[]),
        Err(Error::Cancelled(_))
    ));
    // An attention crossing the answer: the answer whole, then the attention's, read before
    // the next call.
    {
        let mut rows = c.query(&Ctx::new(), "late", &[]).unwrap();
        assert!(rows.next_row().unwrap().is_some());
        rows.close().unwrap();
    }
    assert_eq!(attns.load(Ordering::SeqCst), 4);
    assert_eq!(c.query_all(&Ctx::new(), "fast", &[]).unwrap().1.len(), 2);
    assert!(c.err().is_none());
}

#[test]
fn attention_never_answered() {
    let attns = Arc::new(AtomicU32::new(0));
    let f = cancel_fake(&attns);
    let mut cfg = f.config();
    cfg.attention_timeout = Duration::from_millis(150);
    let mut c = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap();
    // The server sends rows of an answer, then is deaf to the attention: closed in time.
    let ctx = Ctx::new();
    let start = Instant::now();
    {
        let mut rows = c.query(&ctx, "rows deaf", &[]).unwrap();
        assert!(rows.next_row().unwrap().is_some());
        ctx.cancel();
        // The second row is there; then the attention's answer never comes.
        let mut last = Ok(None);
        for _ in 0..3 {
            last = rows.next_row();
            if last.is_err() {
                break;
            }
        }
        let e = last.unwrap_err();
        assert!(matches!(e, Error::Cancelled(_)), "{e:?}");
    }
    assert!(start.elapsed() < Duration::from_secs(3));
    assert!(c.err().is_some());
}

#[test]
fn cancel_during_a_wait_sends_an_attention() {
    let attns = Arc::new(AtomicU32::new(0));
    let f = cancel_fake(&attns);
    let mut cfg = f.config();
    cfg.attention_timeout = Duration::from_millis(150);
    let mut c = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap();
    // The context ends while the client waits: the wait ends, an attention goes, its answer
    // is read (after the rest of the answer, "late"), and the connection goes on.
    for (i, sql) in ["slow", "late"].into_iter().enumerate() {
        let start = Instant::now();
        let e = c.query_all(&ctx_after(20), sql, &[]).unwrap_err();
        assert!(matches!(e, Error::Cancelled(_)), "{sql}: {e:?}");
        assert!(start.elapsed() < Duration::from_secs(3), "{sql}");
        assert_eq!(attns.load(Ordering::SeqCst), i as u32 + 1, "{sql}");
        assert!(c.err().is_none(), "{sql}: {:?}", c.err());
        assert_eq!(c.query_all(&Ctx::new(), "fast", &[]).unwrap().1.len(), 2);
    }
    // A server deaf to the attention: the connection is closed once its time passes.
    let start = Instant::now();
    let e = c.query_all(&ctx_after(20), "deaf", &[]).unwrap_err();
    assert!(e.to_string().contains("did not answer"), "{e}");
    assert!(start.elapsed() < Duration::from_secs(3));
    assert!(c.err().is_some());
    // While logging in, the dial fails.
    let f2 = Fake::new();
    f2.login(|p, _| {
        drop(p.read_msg());
    });
    let f2 = f2.start();
    let start = Instant::now();
    let e = Conn::dial(&net(), &f2.config(), &ctx_after(100)).unwrap_err();
    assert!(matches!(e, Error::Cancelled(_)), "{e:?}");
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn cancel_mid_send_closes() {
    // A bulk load whose server stops reading once it has taken INSERT BULK: the rows fill the
    // queue, the client waits for it to drain, and the load's context ends meanwhile.
    let f = Fake::new();
    f.handle(|p, ty, body| {
        let sql = request_sql(ty, body);
        if sql.starts_with("SELECT TOP 0") {
            let mut c = Column::new(TYPE_BIGVARBINARY, -1);
            c.name = "b".into();
            p.reply(&[t_colmeta(&[c]), t_done(TOK_DONE, 0, 0)]);
        } else {
            p.reply(&[t_done(TOK_DONE, 0, 0)]);
            thread::sleep(Duration::from_millis(1500));
        }
    });
    let f = f.start();
    let mut c = dial(&f);
    let ctx = Ctx::new();
    let mut b = c
        .begin_bulk(&ctx, "dbo.t", &["b"], &BulkOptions::default())
        .unwrap();
    let c2 = ctx.clone();
    let t = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        c2.cancel();
    });
    let start = Instant::now();
    let row = [Value::Bytes(vec![7; 64 << 10])];
    let e = loop {
        if let Err(e) = b.write_row(&row) {
            break e;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "never waited");
    };
    t.join().unwrap();
    assert!(
        matches!(&e, Error::Cancelled(m) if m.contains("cut short")),
        "{e:?}"
    );
    assert!(start.elapsed() < Duration::from_secs(3));
    drop(b);
    assert!(c.err().is_some());
}

#[test]
fn cut_mid_result() {
    let f = Fake::new();
    let mut col = Column::new(TYPE_NVARCHAR, -1);
    col.name = "s".into();
    f.handle(move |p, ty, body| {
        let row = t_row(std::slice::from_ref(&col), &[s(&"x".repeat(10_000))]);
        match request_sql(ty, body).as_str() {
            "cut" => {
                let mut b = t_colmeta(std::slice::from_ref(&col));
                b.extend_from_slice(&row[..row.len() / 2]);
                p.send_part(PKT_REPLY, &b, false);
                p.close();
            }
            "silent" => {
                let mut b = t_colmeta(std::slice::from_ref(&col));
                b.extend_from_slice(&row[..100]);
                b.truncate(50);
                p.send_part(PKT_REPLY, &b, false);
            }
            _ => p.reply(&[t_done(TOK_DONE, 0, 0)]),
        }
    });
    let f = f.start();
    let mut c = dial(&f);
    assert!(c.query_all(&Ctx::new(), "cut", &[]).is_err());
    assert!(c.err().is_some());
    let mut cfg = f.config();
    cfg.timeout = Duration::from_millis(200);
    let mut c2 = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap();
    let start = Instant::now();
    assert!(c2.query_all(&Ctx::new(), "silent", &[]).is_err());
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn bulk() {
    let f = Fake::new();
    let coll = Collation([0x09, 0x04, 0xd0, 0x00, 0x34]);
    let mk = |name: &str, ty: u8, size: i64, coll: Collation, flags: u16| {
        let mut c = Column::new(ty, size);
        c.name = name.into();
        c.collation = coll;
        c.flags = flags;
        c
    };
    let cols = vec![
        mk("id", TYPE_INTN, 4, Collation::default(), 0),
        mk("name", TYPE_NVARCHAR, 100, coll, 1),
        mk("doc", TYPE_BIGVARCHAR, -1, coll, 1),
        mk("t", TYPE_TEXT, i64::from(i32::MAX), coll, 1),
    ];
    let sqls = Arc::new(Mutex::new(Vec::new()));
    let loaded = Arc::new(Mutex::new((Vec::new(), Vec::new())));
    let (s2, l2, c2) = (Arc::clone(&sqls), Arc::clone(&loaded), cols.clone());
    f.handle(move |p, ty, body| {
        if ty == PKT_BULK {
            let mut d = Decoder::new(1 << 20);
            let mut pos = 0;
            let mut rows = Vec::new();
            loop {
                let (t, n) = d.next(&body[pos..]).unwrap();
                pos += n;
                match t {
                    Token::Row(v) => rows.push(v),
                    Token::Done(_) => break,
                    _ => {}
                }
            }
            let n = rows.len() as u64;
            *l2.lock().unwrap() = (rows, d.columns().to_vec());
            p.reply(&[t_done(TOK_DONE, DONE_COUNT, n)]);
            return;
        }
        let sql = request_sql(ty, body);
        s2.lock().unwrap().push(sql.clone());
        if sql.starts_with("SELECT TOP 0") {
            p.reply(&[t_colmeta(&c2), t_done(TOK_DONE, DONE_COUNT, 0)]);
        } else if sql.starts_with("SELECT name, collation_name") {
            let cc = [
                mk("name", TYPE_NVARCHAR, 256, coll, 0),
                mk("collation_name", TYPE_NVARCHAR, 256, coll, 0),
            ];
            p.reply(&[
                t_colmeta(&cc),
                t_row(&cc, &[s("name"), s("Latin1_General_CI_AS")]),
                t_done(TOK_DONE, DONE_COUNT, 1),
            ]);
        } else if sql.starts_with("INSERT BULK") {
            p.reply(&[t_done(TOK_DONE, 0, 0)]);
        } else {
            p.reply(&[
                t_message(TOK_ERROR, 1, 16, "no"),
                t_done(TOK_DONE, DONE_ERROR, 0),
            ]);
        }
    });
    let f = f.start();
    let mut c = dial(&f);
    let ctx = Ctx::new();
    let opts = BulkOptions {
        check_constraints: true,
        fire_triggers: true,
        keep_nulls: true,
        tab_lock: true,
        rows_per_batch: 10,
        order: vec!["id".into(), "name desc".into()],
    };
    let big = "y".repeat(20_000);
    {
        let mut b = c
            .begin_bulk(&ctx, "dbo.t", &["id", "name", "doc", "t"], &opts)
            .unwrap();
        assert_eq!(b.columns().len(), 4);
        b.write_row(&[Value::Int(1), s("a"), s(&big), s("t")])
            .unwrap();
        assert!(
            b.write_row(&[s("x"), Value::Null, Value::Null, Value::Null])
                .is_err()
        );
        assert!(b.write_row(&[Value::Int(1)]).is_err());
        b.write_row(&[Value::Int(2), Value::Null, Value::Null, Value::Null])
            .unwrap();
        assert_eq!(b.close(), Ok(2));
        assert!(b.close().is_err());
        assert!(
            b.write_row(&[Value::Int(1), Value::Null, Value::Null, Value::Null])
                .is_err()
        );
    }
    let want = "INSERT BULK dbo.t ([id] int, [name] nvarchar(50) COLLATE Latin1_General_CI_AS, [doc] varchar(max), [t] varchar(max)) WITH (CHECK_CONSTRAINTS, FIRE_TRIGGERS, KEEP_NULLS, TABLOCK, ROWS_PER_BATCH = 10, ORDER([id], [name] DESC))";
    {
        let sqls = sqls.lock().unwrap();
        assert_eq!(sqls[0], "SELECT TOP 0 [id], [name], [doc], [t] FROM dbo.t");
        assert_eq!(sqls[2], want);
    }
    {
        let (rows, meta) = loaded.lock().unwrap().clone();
        assert_eq!(
            rows,
            vec![
                vec![Value::Int(1), s("a"), s(&big), s("t")],
                vec![Value::Int(2), Value::Null, Value::Null, Value::Null]
            ]
        );
        assert!(meta.len() == 4 && meta[1].name == "name");
    }
    // By an iterator.
    let n = c
        .bulk_insert(
            &ctx,
            "dbo.t",
            &["id", "name", "doc", "t"],
            &BulkOptions::default(),
            (0..3).map(|i| vec![Value::Int(i), Value::Null, s("d"), Value::Null]),
        )
        .unwrap();
    assert_eq!(n, 3);
    assert!(c.err().is_none());
    // Refusals.
    assert!(
        c.begin_bulk(&ctx, "dbo.t", &[], &BulkOptions::default())
            .is_err()
    );
    let bad = BulkOptions {
        order: vec!["id sideways".into()],
        ..BulkOptions::default()
    };
    assert!(c.begin_bulk(&ctx, "dbo.t", &["id"], &bad).is_err());
    assert!(c.err().is_none());
    // A row refused by the iterator's load: the load ends, the connection with it.
    let e = c
        .bulk_insert(
            &ctx,
            "dbo.t",
            &["id", "name", "doc", "t"],
            &BulkOptions::default(),
            [vec![s("x"), Value::Null, Value::Null, Value::Null]],
        )
        .unwrap_err();
    assert!(matches!(e, Error::Refused(_)), "{e:?}");
    assert!(c.err().is_some());
    // INSERT BULK refused.
    let mut c = dial(&f);
    f.handle(move |p, ty, body| {
        if request_sql(ty, body).starts_with("SELECT TOP 0") {
            p.reply(&[t_colmeta(&[int_col("id")]), t_done(TOK_DONE, 0, 0)]);
        } else {
            p.reply(&[
                t_message(TOK_ERROR, 4861, 16, "no bulk"),
                t_done(TOK_DONE, DONE_ERROR, 0),
            ]);
        }
    });
    assert!(matches!(
        c.begin_bulk(&ctx, "dbo.t", &["id"], &BulkOptions::default()),
        Err(Error::Server { .. })
    ));
    assert!(c.err().is_none());
}

#[test]
fn broken_paths() {
    let f = Fake::new();
    f.handle(|p, ty, body| match request_sql(ty, body).as_str() {
        "short packet" => p.write_raw(&[PKT_REPLY, 1, 0, 4, 0, 0, 1, 0]),
        "close" => p.close(),
        _ => p.reply(&[t_done(TOK_DONE, 0, 0)]),
    });
    let f = f.start();
    let ctx = Ctx::new();
    let mut c = dial(&f);
    assert!(c.exec(&ctx, "short packet", &[]).is_err());
    assert!(c.err().is_some());
    assert!(c.exec(&ctx, "x", &[]).is_err());
    assert!(c.query(&ctx, "x", &[]).is_err());
    assert!(c.call(&ctx, "p", &[]).is_err());
    assert!(c.query_all(&ctx, "x", &[]).is_err());
    assert!(
        c.begin_bulk(&ctx, "t", &["a"], &BulkOptions::default())
            .is_err()
    );
    let mut c = dial(&f);
    assert!(c.query(&ctx, "close", &[]).is_err());
    // A request cut short by its context closes the connection: a big one, the context ending
    // while it goes.
    let mut c = dial(&f);
    let big = "z".repeat(4 << 20);
    let r = c.exec(&ctx_after(1), &big, &[]);
    if r.is_err() {
        assert!(matches!(r, Err(Error::Cancelled(_))), "{r:?}");
    }
}

#[test]
fn prelogin_edges() {
    for (name, reply) in [
        ("cut option", Some(vec![1u8, 0, 6])),
        ("option past the end", Some(vec![1, 0, 50, 0, 1, 0xff])),
        ("too large", None),
    ] {
        let f = Fake::new();
        match reply {
            Some(r) => f.set(|o| o.pre = Some(r)),
            None => f.set(|o| o.pre = Some(vec![0; 20_000])),
        }
        let f = f.start();
        let mut cfg = f.config();
        cfg.max_value_bytes = 10_000;
        cfg.timeout = Duration::from_secs(2);
        assert!(Conn::dial(&net(), &cfg, &Ctx::new()).is_err(), "{name}");
    }
}

#[test]
fn rows_edges() {
    let f = Fake::new();
    f.handle(|p, ty, body| {
        let col = int_col("n");
        let cols = std::slice::from_ref(&col);
        match request_sql(ty, body).as_str() {
            "back to back" => p.reply(&[
                t_colmeta(cols),
                t_row(cols, &[Value::Int(1)]),
                t_colmeta(cols),
                t_row(cols, &[Value::Int(2)]),
                t_done(TOK_DONE, DONE_COUNT, 2),
            ]),
            "cut in rows" => {
                p.send_part(
                    PKT_REPLY,
                    &[t_colmeta(cols), t_row(cols, &[Value::Int(1)])].concat(),
                    false,
                );
                p.close();
            }
            "cut before rows" => {
                p.send_part(PKT_REPLY, &t_info(1, "x"), false);
                p.close();
            }
            _ => p.reply(&[t_done(TOK_DONE, DONE_COUNT, 0)]),
        }
    });
    let f = f.start();
    let ctx = Ctx::new();
    let mut c = dial(&f);
    {
        let mut rows = c.query(&ctx, "back to back", &[]).unwrap();
        let mut got = Vec::new();
        loop {
            while let Some(r) = rows.next_row().unwrap() {
                got.push(r[0].clone());
            }
            if !rows.next_result_set().unwrap() {
                break;
            }
        }
        assert_eq!(got, vec![Value::Int(1), Value::Int(2)]);
    }
    {
        let mut rows = c.query(&ctx, "no rows", &[]).unwrap();
        assert_eq!(rows.next_row(), Ok(None));
        assert_eq!(rows.next_result_set(), Ok(false));
        assert!(rows.columns().is_empty());
    }
    {
        let mut rows = c.query(&ctx, "cut in rows", &[]).unwrap();
        assert!(rows.next_row().unwrap().is_some());
        assert!(rows.next_row().is_err());
        assert!(rows.close().is_err());
    }
    let mut c = dial(&f);
    assert!(c.query(&ctx, "cut before rows", &[]).is_err());
}

#[test]
fn routing_followed_once() {
    let to = Fake::new().start();
    let route = |h: &str, port: u16| {
        let mut v = vec![0u8];
        v.extend_from_slice(&port.to_le_bytes());
        let mut u = Vec::new();
        append_us_varchar(&mut u, h);
        v.extend_from_slice(&u);
        let mut b = vec![20u8];
        b.extend_from_slice(&(v.len() as u16).to_le_bytes());
        b.extend_from_slice(&v);
        b.extend_from_slice(&[0, 0]);
        let mut t = vec![TOK_ENVCHANGE];
        t.extend_from_slice(&(b.len() as u16).to_le_bytes());
        t.extend_from_slice(&b);
        t
    };
    let port: u16 = to.addr.rsplit_once(':').unwrap().1.parse().unwrap();
    let from = Fake::new();
    let r1 = route("127.0.0.1", port);
    from.login(move |p, _| p.reply(&[r1.clone(), t_login_ack(), t_done(TOK_DONE, 0, 0)]));
    let from = from.start();
    let c = Conn::dial(&net(), &from.config(), &Ctx::new()).unwrap();
    assert_eq!(c.address(), to.addr);
    assert_eq!(c.database(), "shop");
    // The routed server routes again: not followed.
    let r2 = route("elsewhere", 1);
    to.login(move |p, _| {
        p.reply(&[
            r2.clone(),
            t_env(1, &bvarchar("shop")),
            t_login_ack(),
            t_done(TOK_DONE, 0, 0),
        ]);
    });
    let c = Conn::dial(&net(), &from.config(), &Ctx::new()).unwrap();
    assert_eq!(c.address(), to.addr);
    // Malformed routings.
    for b in [
        vec![TOK_ENVCHANGE, 3, 0, 20, 0, 0],
        vec![TOK_ENVCHANGE, 9, 0, 20, 7, 0, 1, 0x99, 0x05, 0, 0, 0],
        vec![TOK_ENVCHANGE, 9, 0, 20, 7, 0, 0, 0x99, 0x05, 5, 0, 0],
    ] {
        from.login(move |p, _| p.reply(&[b.clone(), t_login_ack(), t_done(TOK_DONE, 0, 0)]));
        let e = Conn::dial(&net(), &from.config(), &Ctx::new()).unwrap_err();
        assert!(
            e.to_string().contains("routing") || e.to_string().contains("ENVCHANGE"),
            "{e}"
        );
    }
}

#[test]
fn sspi_exchange() {
    // I206b's hook: the login's SSPI tokens go back and forth through it.
    struct Rec(Arc<Mutex<Vec<String>>>);
    impl Sspi for Rec {
        fn start(&mut self, _: &Ctx, spn: &str) -> Result<Vec<u8>, String> {
            self.0.lock().unwrap().push(spn.to_owned());
            Ok(b"first".to_vec())
        }
        fn next(&mut self, _: &Ctx, input: &[u8]) -> Result<Option<Vec<u8>>, String> {
            self.0
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(input).into_owned());
            Ok(Some(b"second".to_vec()))
        }
    }
    let f = Fake::new();
    f.login(|p, _| {
        p.reply(&[t_sspi(b"challenge")]);
        let Ok((ty, body)) = p.read_msg() else { return };
        assert_eq!((ty, body.as_slice()), (0x11, &b"second"[..]));
        p.reply(&[
            t_env(1, &bvarchar("shop")),
            t_login_ack(),
            t_done(TOK_DONE, 0, 0),
        ]);
    });
    let f = f.start();
    let rec = Arc::new(Mutex::new(Vec::new()));
    let mut cfg = f.config();
    let r2 = Arc::clone(&rec);
    cfg.sspi = Some(Arc::new(move || {
        Box::new(Rec(Arc::clone(&r2))) as Box<dyn Sspi>
    }));
    let c = Conn::dial(&net(), &cfg, &Ctx::new()).unwrap();
    assert_eq!(c.database(), "shop");
    let port = f.addr.rsplit_once(':').unwrap().1;
    assert_eq!(
        *rec.lock().unwrap(),
        vec![format!("MSSQLSvc/127.0.0.1:{port}"), "challenge".to_owned()]
    );
}
