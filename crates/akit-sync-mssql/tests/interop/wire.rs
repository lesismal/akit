//! fit's `mssql_test.go`: the client against the servers: logging in encrypted and not, and
//! with a wrong password; TDS 8's strict encryption; every type written as a parameter and read
//! back, and literals the server made; a bulk load and transactions; a request cancelled, a
//! result closed early, and a session killed mid-result.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use akit_sync::Time;
use akit_sync_mssql::wire::{BulkOptions, Encrypt, Error, Param, Uuid, Value};
use akit_sync_net::Net;

use crate::{Db, DbOpts, arg, cancel_after, exec, guard, query, servers, strict_servers, utc};

/// fit's `TestMSSQLWireLogin`: a session encrypted and one not, each in the database it asked
/// for; a wrong password refused (18456).
#[test]
fn mssql_wire_login() {
    let (_serial, servers) = servers("mssql_wire_login");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(&s, "wire_login", DbOpts::default());
        for mode in [Encrypt::On, Encrypt::Off] {
            let mut c = db.dial(&ctx, mode);
            let rows = query(
                &mut c,
                &ctx,
                "SELECT DB_NAME(), encrypt_option FROM sys.dm_exec_connections WHERE session_id = @@SPID",
                &[],
            );
            let enc = if mode == Encrypt::Off {
                "FALSE"
            } else {
                "TRUE"
            };
            assert_eq!(
                rows[0],
                vec![Value::String(db.name.clone()), Value::String(enc.into())],
                "{mode:?}"
            );
            assert_eq!(c.tls(), mode != Encrypt::Off, "{mode:?}");
            c.close();
        }
        let mut cfg = s.config(&db.name, Encrypt::On);
        "wrong".clone_into(&mut cfg.password);
        let r = akit_sync_mssql::wire::Conn::dial(&Net::own().unwrap(), &cfg, &ctx);
        assert!(
            matches!(&r, Err(e @ Error::Server { login: true, .. }) if e.to_string().contains("18456")),
            "a wrong password: {:?}",
            r.err()
        );
    }
}

/// fit's `TestMSSQLWireStrict`: TDS 8's strict encryption (TLS first, ALPN `tds/8.0`) to the
/// servers of `AKIT_SYNC_MSSQL_STRICT` (mssql.sh's SQL Server 2025), the certificate verified
/// against mssql.sh's CA: a session encrypted from its first byte, the server's TDS 8. A server
/// name the certificate does not hold, and the system's roots without the CA, are refused
/// before any TDS. TDS 7.x's on and off still work beside it.
#[test]
fn mssql_wire_strict() {
    let (_serial, servers) = strict_servers("mssql_wire_strict");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(&s, "wire_strict", DbOpts::default());
        let mut c = db.dial(&ctx, Encrypt::Strict);
        assert!(c.tls(), "strict without TLS");
        let rows = query(
            &mut c,
            &ctx,
            "SELECT DB_NAME(), encrypt_option, protocol_version FROM sys.dm_exec_connections WHERE session_id = @@SPID",
            &[],
        );
        assert_eq!(
            rows[0],
            vec![
                Value::String(db.name.clone()),
                Value::String("TRUE".into()),
                Value::Int(0x0800_0000),
            ],
            "the strict session"
        );
        c.close();
        for mode in [Encrypt::On, Encrypt::Off] {
            let mut c = db.dial(&ctx, mode);
            assert_eq!(
                query(&mut c, &ctx, "SELECT 1", &[]),
                vec![vec![Value::Int(1)]]
            );
            c.close();
        }
        let net = Net::own().unwrap();
        let mut cfg = s.config(&db.name, Encrypt::Strict);
        "elsewhere.fit.test".clone_into(&mut cfg.server_name);
        let r = akit_sync_mssql::wire::Conn::dial(&net, &cfg, &ctx);
        assert!(r.is_err(), "a name the certificate does not hold");
        eprintln!("another name: {}", r.err().unwrap());
        let mut cfg = s.config(&db.name, Encrypt::Strict);
        cfg.tls.ca_file.clear();
        let r = akit_sync_mssql::wire::Conn::dial(&net, &cfg, &ctx);
        assert!(r.is_err(), "the system's roots, without the CA");
        eprintln!("without the CA: {}", r.err().unwrap());
    }
}

fn typed(value: Value, ty: &str) -> Param {
    Param {
        value,
        ty: ty.to_owned(),
        ..Param::default()
    }
}

/// The instant of a time value, its offset left out.
fn instant(v: &Value) -> Option<(i64, u32)> {
    match v {
        Value::DateTime(t) => Some((t.secs, t.nanos)),
        _ => None,
    }
}

/// fit's `TestMSSQLWireTypes`: every type written as a parameter and read back, a row of NULLs,
/// the column types as the server describes them, and literals the server made.
#[test]
fn mssql_wire_types() {
    let (_serial, servers) = servers("mssql_wire_types");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(&s, "wire_types", DbOpts::default());
        let mut c = db.dial(&ctx, Encrypt::On);
        exec(
            &mut c,
            &ctx,
            "CREATE TABLE dbo.types (id int PRIMARY KEY, ti tinyint, si smallint, bi bigint, b bit,
            r real, f float, d decimal(38,10), n numeric(5,2), m money, sm smallmoney,
            dt datetime, sdt smalldatetime, da date, tm time(7), dt2 datetime2(7), dto datetimeoffset(7),
            u uniqueidentifier, vc varchar(100), vcm varchar(max), c char(4), nv nvarchar(100), nvm nvarchar(max), nc nchar(3),
            vb varbinary(100), vbm varbinary(max), bn binary(3), x xml, tx text, ntx ntext, im image, rv rowversion, v sql_variant)",
            &[],
        );
        let u = Uuid::parse("6F9619FF-8B86-D011-B42D-00C04FC964FF").unwrap();
        let at = utc(2026, 11, 10, 13, 14, 15, 123_456_700);
        // The same instant at +05:30.
        let zoned = Time {
            offset: 5 * 3600 + 30 * 60,
            ..at
        };
        let tm = 13 * 3_600_000_000_000 + 100;
        let long = "long ünïcode 𝄞 ".repeat(2000);
        let blob: Vec<u8> = [0u8, 1, 2, 255].repeat(10_000);
        let dec = |s: &str| Value::Decimal(s.to_owned());
        let st = |s: &str| Value::String(s.to_owned());
        let params = vec![
            arg(Value::Int(1)),
            arg(Value::Int(200)),
            arg(Value::Int(-300)),
            arg(Value::Int(-9_007_199_254_740_993)),
            arg(Value::Bool(true)),
            arg(Value::F32(1.5)),
            arg(Value::F64(2.25)),
            arg(dec("-1234567890123456789012345678.0123456789")),
            arg(dec("123.45")),
            arg(dec("-922337203685477.5808")),
            arg(dec("214748.3647")),
            typed(Value::DateTime(at), "datetime"),
            typed(Value::DateTime(at), "smalldatetime"),
            typed(Value::DateTime(at), "date"),
            arg(Value::Duration(tm)),
            typed(Value::DateTime(at), "datetime2(7)"),
            arg(Value::DateTime(zoned)),
            arg(Value::Uuid(u)),
            typed(st("café €"), "varchar(100)"),
            typed(st(&"v".repeat(9000)), "varchar(max)"),
            typed(st("ab"), "char(4)"),
            arg(st("日本語 𝄞")),
            arg(st(&long)),
            arg(st("abc")),
            arg(Value::Bytes(vec![1, 2, 3])),
            arg(Value::Bytes(blob.clone())),
            typed(Value::Bytes(vec![9, 8, 7]), "binary(3)"),
            arg(st("<a b=\"1\">x</a>")),
            typed(st("text"), "varchar(max)"),
            arg(st("ntext")),
            arg(Value::Bytes(vec![5, 6])),
            typed(Value::Int(7), "int"),
        ];
        let marks: Vec<String> = (1..=params.len()).map(|i| format!("@p{i}")).collect();
        exec(
            &mut c,
            &ctx,
            &format!(
                "INSERT INTO dbo.types (id, ti, si, bi, b, r, f, d, n, m, sm, dt, sdt, da, tm, dt2, dto, u, vc, vcm, c, nv, nvm, nc, vb, vbm, bn, x, tx, ntx, im, v) VALUES ({})",
                marks.join(", ")
            ),
            &params,
        );
        exec(&mut c, &ctx, "INSERT INTO dbo.types (id) VALUES (2)", &[]);
        let (cols, rows) = c
            .query_all(&ctx, "SELECT * FROM dbo.types ORDER BY id", &[])
            .unwrap();
        let want = vec![
            Value::Int(1),
            Value::Int(200),
            Value::Int(-300),
            Value::Int(-9_007_199_254_740_993),
            Value::Bool(true),
            Value::F32(1.5),
            Value::F64(2.25),
            dec("-1234567890123456789012345678.0123456789"),
            dec("123.45"),
            dec("-922337203685477.5808"),
            dec("214748.3647"),
            Value::DateTime(utc(2026, 11, 10, 13, 14, 15, 123_000_000)),
            Value::DateTime(utc(2026, 11, 10, 13, 14, 0, 0)),
            Value::DateTime(utc(2026, 11, 10, 0, 0, 0, 0)),
            Value::Duration(tm),
            Value::DateTime(at),
            Value::DateTime(zoned),
            Value::Uuid(u),
            st("café €"),
            st(&"v".repeat(9000)),
            st("ab  "),
            st("日本語 𝄞"),
            st(&long),
            st("abc"),
            Value::Bytes(vec![1, 2, 3]),
            Value::Bytes(blob),
            Value::Bytes(vec![9, 8, 7]),
            st("<a b=\"1\">x</a>"),
            st("text"),
            st("ntext"),
            Value::Bytes(vec![5, 6]),
        ];
        let mut bad = Vec::new();
        for (i, w) in want.iter().enumerate() {
            let got = &rows[0][i];
            let same = match instant(w) {
                // Times as instants.
                Some(t) => instant(got) == Some(t),
                None => got == w,
            };
            if !same {
                let mut g = format!("{got:?}");
                g.truncate(200);
                bad.push(format!(
                    "{} ({}): {g}, want {:.200}",
                    cols[i].name,
                    cols[i].type_name(),
                    format!("{w:?}")
                ));
            }
        }
        assert!(bad.is_empty(), "read back:\n{}", bad.join("\n"));
        assert!(
            matches!(&rows[0][31], Value::Bytes(rv) if rv.len() == 8)
                && cols[31].type_name() == "timestamp",
            "rowversion {:?} {}",
            rows[0][31],
            cols[31].type_name()
        );
        assert!(
            rows[0][32] == Value::Int(7) && cols[32].type_name() == "sql_variant",
            "sql_variant {:?} {}",
            rows[0][32],
            cols[32].type_name()
        );
        for (i, v) in rows[1].iter().enumerate().skip(1) {
            assert!(
                i == 31 || *v == Value::Null,
                "{}: {v:?} in the row of NULLs",
                cols[i].name
            );
        }
        // The column types as the server describes them.
        for (col, typ) in [
            ("d", "decimal(38,10)"),
            ("n", "numeric(5,2)"),
            ("tm", "time(7)"),
            ("dto", "datetimeoffset(7)"),
            ("vcm", "varchar(max)"),
            ("nv", "nvarchar(100)"),
            ("c", "char(4)"),
            ("vbm", "varbinary(max)"),
            ("x", "xml"),
            ("tx", "text"),
        ] {
            let got = cols
                .iter()
                .find(|c| c.name == col)
                .map(akit_sync_mssql::wire::Column::type_name);
            assert_eq!(got.as_deref(), Some(typ), "the column {col}");
        }
        // Values written by the server read back as their literals say.
        let lit = query(
            &mut c,
            &ctx,
            "SELECT CAST('2026-01-02T03:04:05.1234567+01:00' AS datetimeoffset(7)), CAST(-0.5 AS decimal(3,1)),
            CAST(0.0001 AS smallmoney), CAST('00:00:00.999' AS time(3)), CAST(N'x' AS sql_variant), CAST('6F9619FF-8B86-D011-B42D-00C04FC964FF' AS uniqueidentifier)",
            &[],
        );
        assert_eq!(
            instant(&lit[0][0]),
            Some((utc(2026, 1, 2, 2, 4, 5, 0).secs, 123_456_700)),
            "the datetimeoffset literal {:?}",
            lit[0][0]
        );
        assert_eq!(
            lit[0][1..],
            [
                dec("-0.5"),
                dec("0.0001"),
                Value::Duration(999_000_000),
                st("x"),
                Value::Uuid(u),
            ],
            "the literals"
        );
        c.close();
    }
}

/// fit's `TestMSSQLWireBulkAndTx`: 5000 rows bulk loaded, with NULLs, max types and text; a
/// transaction rolled back leaves nothing, one committed stays.
#[test]
fn mssql_wire_bulk_and_tx() {
    let (_serial, servers) = servers("mssql_wire_bulk_and_tx");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(&s, "wire_bulk", DbOpts::default());
        let mut c = db.dial(&ctx, Encrypt::On);
        exec(
            &mut c,
            &ctx,
            "CREATE TABLE dbo.bulk_load (id int PRIMARY KEY, name nvarchar(50) NULL, note varchar(max) COLLATE Latin1_General_CS_AS NULL, amount decimal(12,2), at datetime2(3), raw varbinary(max) NULL, t text NULL)",
            &[],
        );
        let at = utc(2026, 11, 10, 1, 2, 3, 4_000_000);
        let opts = BulkOptions {
            tab_lock: true,
            order: vec!["id".into()],
            keep_nulls: true,
            ..BulkOptions::default()
        };
        {
            let mut b = c
                .begin_bulk(
                    &ctx,
                    "dbo.bulk_load",
                    &["id", "name", "note", "amount", "at", "raw", "t"],
                    &opts,
                )
                .unwrap();
            for i in 1..=5000i64 {
                let name = if i % 10 == 0 {
                    Value::Null
                } else {
                    Value::String(format!("name {i} ü"))
                };
                b.write_row(&[
                    Value::Int(i),
                    name,
                    Value::String("n".repeat((i % 300) as usize)),
                    Value::Decimal(format!("{i}.{:02}", i % 100)),
                    Value::DateTime(at),
                    Value::Bytes(vec![i as u8; (i % 50) as usize]),
                    Value::String("t".into()),
                ])
                .unwrap();
            }
            assert_eq!(b.close().unwrap(), 5000, "rows loaded");
        }
        let rows = query(
            &mut c,
            &ctx,
            "SELECT COUNT(*), SUM(amount), COUNT(name), MAX(at) FROM dbo.bulk_load",
            &[],
        );
        assert_eq!(
            rows[0][..3],
            [
                Value::Int(5000),
                Value::Decimal("12504975.00".into()),
                Value::Int(4500)
            ],
            "{rows:?}"
        );
        assert_eq!(instant(&rows[0][3]), Some((at.secs, at.nanos)), "MAX(at)");
        // A transaction rolled back leaves nothing; one committed stays.
        c.begin(&ctx, "READ COMMITTED").unwrap();
        let ins = "INSERT INTO dbo.bulk_load (id, amount, at) VALUES (@p1, 1, SYSDATETIME())";
        exec(&mut c, &ctx, ins, &[arg(Value::Int(100_000))]);
        c.rollback(&ctx).unwrap();
        assert!(!c.in_transaction(), "in a transaction after the rollback");
        c.begin(&ctx, "").unwrap();
        exec(&mut c, &ctx, ins, &[arg(Value::Int(100_001))]);
        c.commit(&ctx).unwrap();
        let rows = query(
            &mut c,
            &ctx,
            "SELECT id FROM dbo.bulk_load WHERE id >= 100000",
            &[],
        );
        assert_eq!(rows, vec![vec![Value::Int(100_001)]]);
        c.close();
    }
}

/// fit's `TestMSSQLWireCancel`: a WAITFOR cut by its context is cancelled on the server, no
/// request of the session left, and the connection takes the next query; rows closed early
/// cancel the rest of a long result; a session killed mid-result is an error, not a hang.
#[test]
fn mssql_wire_cancel() {
    let (_serial, servers) = servers("mssql_wire_cancel");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(&s, "wire_cancel", DbOpts::default());
        let mut c = db.dial(&ctx, Encrypt::On);
        let mut watch = db.dial(&ctx, Encrypt::Off);
        let spid = query(&mut c, &ctx, "SELECT @@SPID", &[])[0][0].clone();
        let start = Instant::now();
        let r = c.exec(
            &cancel_after(&ctx, Duration::from_secs(2)),
            "WAITFOR DELAY '00:01:00'",
            &[],
        );
        assert!(
            matches!(r, Err(Error::Cancelled(_))) && start.elapsed() < Duration::from_secs(20),
            "{r:?} after {:?}",
            start.elapsed()
        );
        // The server cancelled it: no request of the session runs, and the connection takes
        // the next query.
        let reqs = query(
            &mut watch,
            &ctx,
            "SELECT COUNT(*) FROM sys.dm_exec_requests WHERE session_id = @p1",
            &[arg(spid.clone())],
        );
        assert_eq!(reqs, vec![vec![Value::Int(0)]], "the session's requests");
        assert_eq!(
            query(&mut c, &ctx, "SELECT 1", &[]),
            vec![vec![Value::Int(1)]]
        );
        // Rows closed early cancel the rest of a long result.
        {
            let mut rows = c
                .query(
                    &ctx,
                    "SELECT a.object_id FROM sys.all_objects a CROSS JOIN sys.all_objects b",
                    &[],
                )
                .unwrap();
            assert!(rows.next_row().unwrap().is_some(), "no first row");
            rows.close().unwrap();
        }
        // A session killed mid-result is an error, not a hang.
        let (first_tx, first_rx) = mpsc::channel();
        let (killed_tx, killed_rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel();
        let cctx = ctx.clone();
        std::thread::spawn(move || {
            let r = (|| {
                let mut rows = c.query(
                    &cctx,
                    "SELECT a.object_id, REPLICATE('x', 1000) FROM sys.all_objects a CROSS JOIN sys.all_objects b",
                    &[],
                )?;
                let first = rows.next_row()?;
                let _ = first_tx.send(first.is_some());
                let _ = killed_rx.recv();
                while rows.next_row()?.is_some() {}
                Ok::<(), Error>(())
            })();
            let _ = done_tx.send(r);
        });
        assert_eq!(
            first_rx.recv_timeout(Duration::from_secs(60)),
            Ok(true),
            "no first row"
        );
        let Value::Int(spid) = spid else {
            panic!("@@SPID {spid:?}")
        };
        exec(&mut watch, &ctx, &format!("KILL {spid}"), &[]);
        killed_tx.send(()).unwrap();
        match done_rx.recv_timeout(Duration::from_secs(90)) {
            Ok(r) => assert!(r.is_err(), "no error after KILL"),
            Err(_) => panic!("a hang after KILL"),
        }
        watch.close();
    }
}
