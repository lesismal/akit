//! fit's `mssql_codepage_test.go`: varchar, char and varchar(max) columns of
//! `Chinese_PRC_CI_AS` (code page 936) holding Chinese text reach the records as text, not
//! bytes, in the snapshot and in the changes (fit's I215 decision 5, the source casting them to
//! nvarchar). With CDC, in a database of that collation: CDC keeps the non-ASCII characters of a
//! varchar column only in the database's own collation (they are question marks in the change
//! table otherwise, a limit Microsoft documents): a Latin varchar's ñ, which code page 936
//! lacks, is kept by the snapshot, lost by CDC, and the connection test warns of it (fit's I215
//! decision 14); not of a column of another collation of the same code page
//! (`Chinese_PRC_BIN`), whose characters CDC keeps. With change tracking, which reads the rows
//! themselves, in a database whose collation is Latin, beside a Latin varchar decoded as
//! before, of which there is no warning.

use std::sync::Arc;
use std::time::{Duration, Instant};

use akit_sync::{Kind, Op, Record};
use akit_sync_mssql::wire::Encrypt;

use crate::source::{run_source, source};
use crate::{Db, DbOpts, exec, guard, servers};

/// Checks a record's text; the Latin column's with change tracking, and in CDC's snapshot
/// alone (lossy).
fn check(r: &Record, n: &str, pad: &str, lossy: bool) {
    let mut want = vec![
        ("v", format!("中文{n}")),
        ("f", format!("汉字{n}{pad}")),
        ("m", format!("长文本{n}")),
        ("b", format!("同页{n}")),
    ];
    let l = r
        .after
        .get("l")
        .map(akit_sync::Value::text)
        .unwrap_or_default();
    if !lossy {
        want.push(("l", "cañón".to_owned()));
    } else {
        // ñ is not in code page 936 (ó is).
        assert_ne!(l, "cañón", "the Latin column through CDC kept its text");
        eprintln!("the Latin column through CDC, its collation not the database's: {l:?}");
    }
    for (col, w) in want {
        let v = r.after.get(col);
        assert!(
            v.is_some_and(|v| v.kind() == Kind::String && v.text() == w),
            "{col} of {:?}: {v:?}, want the text {w:?}",
            r.key
        );
    }
}

/// fit's `TestMSSQLSourceCodePage`.
#[test]
fn mssql_source_code_page() {
    let (_serial, servers) = servers("mssql_source_code_page");
    for s in servers {
        for (i, mode) in ["cdc", "change_tracking"].into_iter().enumerate() {
            eprintln!("{} {mode}", s.name);
            let ctx = guard(Duration::from_secs(4 * 60));
            let cdc = mode == "cdc";
            let db = Db::new(
                &s,
                &format!("cp936_{}", if cdc { "cdc" } else { "ct" }),
                DbOpts {
                    cdc,
                    ct: !cdc,
                    collation: cdc.then_some("Chinese_PRC_CI_AS"),
                },
            );
            let mut c = db.dial(&ctx, Encrypt::On);
            let table = "cp936";
            exec(
                &mut c,
                &ctx,
                &format!(
                    "CREATE TABLE dbo.{table} (id int PRIMARY KEY,
v varchar(20) COLLATE Chinese_PRC_CI_AS NULL, f char(8) COLLATE Chinese_PRC_CI_AS NULL,
m varchar(max) COLLATE Chinese_PRC_CI_AS NULL, b varchar(20) COLLATE Chinese_PRC_BIN NULL,
l varchar(20) COLLATE Latin1_General_CI_AS NULL)"
                ),
                &[],
            );
            let values = |id: i64, n: &str| {
                format!(
                    "INSERT INTO dbo.{table} VALUES ({id}, N'中文{n}', N'汉字{n}', N'长文本{n}', N'同页{n}', N'cañón')"
                )
            };
            exec(&mut c, &ctx, &values(1, "一"), &[]);
            if cdc {
                crate::capture(&mut c, &ctx, table);
            } else {
                exec(
                    &mut c,
                    &ctx,
                    &format!("ALTER TABLE dbo.{table} ENABLE CHANGE_TRACKING"),
                    &[],
                );
            }
            let src = Arc::new(source(&s, &db.name, |p| {
                p.tables = vec![format!("dbo.{table}")];
                mode.clone_into(&mut p.mode);
            }));
            // The connection test warns of the Latin column with CDC, and of nothing with
            // change tracking.
            let ws = src.test_warnings(&ctx).unwrap();
            if cdc {
                let want = format!(
                    "the column l of dbo.{table} is of the collation Latin1_General_CI_AS, not the database's Chinese_PRC_CI_AS: "
                );
                assert!(
                    ws.len() == 1
                        && ws[0].starts_with(&want)
                        && ws[0].contains("reach the sinks as ?"),
                    "warnings {ws:?}, want one starting {want:?}"
                );
                eprintln!("warning: {}", ws[0]);
            } else {
                assert!(ws.is_empty(), "warnings {ws:?}");
            }
            let mut r = run_source(src, &ctx, Arc::new(|_: &Record| {}));
            let mut seen: Vec<Record> = Vec::new();
            // The record of row `id`.
            let mut record = |id: i64| -> Record {
                let until = Instant::now() + Duration::from_secs(3 * 60);
                loop {
                    if let Some(rec) = seen.iter().find(|rec| {
                        rec.key.get("id").map(akit_sync::Value::as_int) == Some(id)
                            && !matches!(rec.op, Some(Op::Delete | Op::Ddl))
                    }) {
                        return rec.clone();
                    }
                    match r.next(until) {
                        Some(rec) => seen.push(rec),
                        None => panic!("no record of row {id}: {:?}", r.done),
                    }
                }
            };
            check(&record(1), "一", "  ", false);
            let id = 2 + i as i64;
            exec(&mut c, &ctx, &values(id, "二"), &[]);
            check(&record(id), "二", "  ", cdc);
            r.stop();
            c.close();
        }
    }
}
