//! The snapshot's tests (fit's `source_snapshot_test.go` and `snappos_test.go`, and the snapshot's
//! parts of `source_test.go`, `source_more_test.go` and `cover_test.go`), against the in-process
//! fake of `source_fake.rs`: a server with tables `shop.t` (`id`, `v`) of the given ids,
//! `other.x` without a primary key, and `mysql.user`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::type_complexity
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akit_sync::{
    Chunk, Chunker, Ctx, Date, Field, Kind, Op, Record, Run, Source, Time, Value, append_plain,
};

use crate::binlog::EventType;
use crate::source::{MysqlSource, Position, stopped};
use crate::source_fake::*;
use crate::source_gtid::GtidSet;
use crate::source_snapshot::{
    KeyArg, SnapPos, quote_ident, snap_head, snap_pos, utc_text, wire_value,
};
use crate::wire::{self, Column, Error, Param};

const FULL: &[&str] = &["id", "v"];
const W: EventType = EventType::WRITE_ROWS_V2;

type FailFn = Box<dyn Fn(&str) -> Option<Error> + Send>;

/// A fake server with tables for snapshots (fit's `snapFake`).
struct Snap {
    f: Fake,
    ids: Arc<Mutex<Vec<i64>>>,
    /// When set, fails the queries it matches.
    fail: Arc<Mutex<Option<FailFn>>>,
}

fn err_on(sub: &'static str) -> FailFn {
    Box::new(move |q: &str| q.contains(sub).then(cut))
}

fn bytes(s: &str) -> Option<String> {
    Some(s.to_owned())
}

fn snap_fake(ids: &[i64]) -> Snap {
    let f = Fake::new();
    let ids = Arc::new(Mutex::new(ids.to_vec()));
    let fail: Arc<Mutex<Option<FailFn>>> = Arc::new(Mutex::new(None));
    {
        let (ids, fail) = (Arc::clone(&ids), Arc::clone(&fail));
        f.st().query = Some(Box::new(move |q: &str, args: &[&str]| {
            if let Some(e) = fail.lock().unwrap().as_ref().and_then(|f| f(q)) {
                return Some(Err(e));
            }
            let arg = |i: usize| args.get(i).copied().unwrap_or_default();
            Some(Ok(
                if q.contains("information_schema.TABLES WHERE TABLE_TYPE") {
                    vec![
                        vec![bytes("shop"), bytes("t")],
                        vec![bytes("other"), bytes("x")],
                        vec![bytes("mysql"), bytes("user")],
                    ]
                } else if q.contains("TABLE_ROWS") {
                    vec![vec![Some(ids.lock().unwrap().len().to_string())]]
                } else if q.contains("information_schema.COLUMNS") {
                    if arg(1) == "nokey" || arg(1) == "x" {
                        vec![vec![bytes("a"), bytes("int"), bytes("int(11)"), None]]
                    } else {
                        vec![
                            vec![bytes("id"), bytes("bigint"), bytes("bigint(20)"), None],
                            vec![
                                bytes("v"),
                                bytes("varchar"),
                                bytes("varchar(9)"),
                                bytes("utf8mb4_bin"),
                            ],
                        ]
                    }
                } else if q.contains("information_schema.STATISTICS") {
                    if arg(1) == "t" {
                        vec![vec![bytes("id")]]
                    } else {
                        Vec::new()
                    }
                } else {
                    return None;
                },
            ))
        }));
    }
    {
        let (ids, fail) = (Arc::clone(&ids), Arc::clone(&fail));
        f.st().values = Some(Box::new(move |q: &str, args: &[Param<'_>]| {
            if let Some(e) = fail.lock().unwrap().as_ref().and_then(|f| f(q)) {
                return Some(Err(e));
            }
            if !q.starts_with("SELECT `id`") {
                return None;
            }
            let int_col = Column {
                typ: wire::TYPE_LONGLONG,
                ..Column::default()
            };
            let str_col = Column {
                typ: wire::TYPE_VAR_STRING,
                collation: 45,
                ..Column::default()
            };
            let full = q.starts_with("SELECT `id`, `v` FROM");
            let cols = if full {
                vec![int_col, str_col]
            } else {
                vec![int_col]
            };
            Some(Ok((cols, rows(&ids.lock().unwrap(), q, args, full))))
        }));
    }
    Snap { f, ids, fail }
}

/// The rows of a page's or a bound's query of `shop.t`.
fn rows(ids: &[i64], q: &str, args: &[Param<'_>], full: bool) -> Vec<Vec<Wv>> {
    let (mut gt, mut ge, mut lt) = (i64::MIN, i64::MIN, i64::MAX);
    let mut args = args.iter();
    for (op, to) in [
        ("(`id`) > (?)", &mut gt),
        ("(`id`) >= (?)", &mut ge),
        ("(`id`) < (?)", &mut lt),
    ] {
        if q.contains(op) {
            let Some(Param::Int(n)) = args.next() else {
                panic!("{q}: {args:?}")
            };
            *to = *n;
        }
    }
    let tail = &q[q.rfind("LIMIT ").unwrap() + 6..];
    let mut parts = tail.split(" OFFSET ");
    let limit: usize = parts.next().unwrap().parse().unwrap();
    let mut offset: usize = parts.next().map_or(0, |o| o.parse().unwrap());
    let mut out = Vec::new();
    for &id in ids {
        if (gt != i64::MIN && id <= gt) || id < ge || id >= lt {
            continue;
        }
        if offset > 0 {
            offset -= 1;
            continue;
        }
        if out.len() == limit {
            break;
        }
        if full {
            out.push(vec![Wv::Int(id), Wv::Bytes(format!("v{id}").into_bytes())]);
        } else {
            out.push(vec![Wv::Int(id)]);
        }
    }
    out
}

fn ids(recs: &[Record]) -> String {
    recs.iter()
        .map(|r| r.key.get("id").map_or(0, Value::as_int).to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn plain(v: &Value) -> String {
    let mut b = String::new();
    append_plain(&mut b, v).unwrap();
    b
}

fn encode(set: &str) -> Vec<u8> {
    GtidSet::parse(set).unwrap().encode()
}

fn run(f: &Fake, extra: &str) -> Running {
    start(source(f, extra), Opts::default())
}

fn run_from(f: &Fake, extra: &str, from: &str) -> Running {
    start(
        source(f, extra),
        Opts {
            from: Some(from.to_owned()),
            ..Opts::default()
        },
    )
}

/// A transaction of GTID 6 inserting id 9 into `shop.t`.
fn tx9() -> Vec<Item> {
    Stream::new("bin.000001", 157, "8.4.3")
        .gtid(UUID_A, 6)
        .query("shop", "BEGIN")
        .table(10, "shop", "t", Some(FULL), &[0])
        .rows(W, 10, &[img(9, Some("x"))])
        .xid()
        .items
}

fn start_pos() -> String {
    format!(r#"{{"gtids":"{UUID_A}:1-5","file":"bin.000001","pos":157"#)
}

/// fit's `TestSnapshotThenStream`: the tables read by key, a page at a time, then the binlog
/// from the position read before them; a run from inside the snapshot reads the rows after its
/// key; a checkpoint in the stream reads no snapshot, unless `always`; `never` none.
#[test]
fn snapshot_then_stream() {
    let s = snap_fake(&[1, 2, 3, 4, 5]);
    let f = &s.f;
    f.push_stream(tx9());
    let extra = r#""tables": ["shop.*"], "batch_size": 2, "snapshot": "initial""#;
    let mut r = run(f, extra);
    let recs = r.take(6);
    let _ = r.stop();
    assert_eq!(ids(&recs), "1,2,3,4,5,9");
    let start = start_pos();
    assert_eq!(
        recs[2].position.as_deref().unwrap(),
        format!(
            r#"{start},"snapshot":{{"table":"shop.t","key":{{"map":{{"id":{{"int":3}}}}}}}}}}"#
        )
    );
    assert_eq!(recs[4].position.as_deref().unwrap(), format!("{start}}}"));
    assert_eq!((recs[4].op, recs[4].tx.id.as_str()), (Some(Op::Insert), ""));
    assert_eq!(recs[0].source, "mysql");
    let v = recs[0].after.get("v").unwrap();
    assert_eq!((v.text(), v.kind()), ("v1", Kind::String));
    let d = f.dumps();
    assert_eq!(d.len(), 1);
    assert!(d[0].ends_with(&encode(&format!("{UUID_A}:1-5"))));
    let e = f.execs();
    assert!(e[0].contains("time_zone = '+00:00'"), "{e:?}");
    assert_eq!(
        e[1],
        "SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ"
    );
    assert_eq!(e[2], "START TRANSACTION WITH CONSISTENT SNAPSHOT");
    assert_eq!(e[3], "COMMIT");
    assert_eq!(e.len(), 9, "{e:?}");
    // The snapshot's connection closed before the stream: the stream's and the lag's open.
    assert!(f.st().open <= 2);

    // From the snapshot's checkpoint: the rows after its key, then the stream from its start.
    f.push_stream(Stream::new("bin.000001", 157, "8.4.3").items);
    let mut r = run_from(f, extra, recs[2].position.as_deref().unwrap());
    assert_eq!(ids(&r.take(2)), "4,5");
    let _ = r.stop();
    assert!(r.starts.try_recv().is_err());

    // A checkpoint in the stream reads no snapshot, unless always.
    f.push_stream(tx9());
    let mut r = run_from(f, extra, recs[4].position.as_deref().unwrap());
    assert_eq!(ids(&r.take(1)), "9");
    let _ = r.stop();
    let always = r#""tables": ["shop.t"], "snapshot": "always""#;
    let mut r = run_from(f, always, recs[4].position.as_deref().unwrap());
    assert_eq!(ids(&r.take(5)), "1,2,3,4,5");
    let _ = r.stop();
    assert!(
        r.starts.try_recv().is_err(),
        "a start saved over a checkpoint"
    );
    let never = r#""tables": ["shop.t"], "snapshot": "never""#;
    f.st().streams.clear();
    f.push_stream(tx9());
    let mut r = run(f, never);
    assert_eq!(ids(&r.take(1)), "9");
    let _ = r.stop();
    let plan = source(f, never).chunks(&Ctx::new()).unwrap();
    assert!(plan.is_empty());
    assert!(source(f, never).chunker().is_some());
}

/// fit's `TestSnapshotSavesStart`: the stream's start, the snapshot not begun, is saved before
/// the first record; a run from it reads the snapshot whole, then the stream from that start. A
/// start not saved fails the run before any record.
#[test]
fn snapshot_saves_start() {
    let snap = snap_fake(&[1, 2, 3]);
    let f = &snap.f;
    let extra = r#""tables": ["shop.t"], "snapshot": "initial""#;
    let s = source(f, extra);
    let starts = Mutex::new(Vec::<String>::new());
    let n = AtomicUsize::new(0);
    let save = |p: &str| {
        starts.lock().unwrap().push(p.to_owned());
        Ok(())
    };
    let emit = |_: Record| {
        assert_eq!(
            starts.lock().unwrap().len(),
            1,
            "a record before the start was saved"
        );
        n.fetch_add(1, Ordering::SeqCst);
        Err(akit_sync::Stopped)
    };
    let e = s
        .run(
            &Ctx::new(),
            &Run::new(None, false, "p", &emit).with_start(&save),
        )
        .unwrap_err();
    let want = format!(r#"{},"snapshot":{{"table":""}}}}"#, start_pos());
    assert_eq!(e, stopped());
    assert_eq!(n.load(Ordering::SeqCst), 1);
    assert_eq!(*starts.lock().unwrap(), vec![want.clone()]);
    f.push_stream(tx9());
    let mut r = run_from(f, extra, &want);
    assert_eq!(ids(&r.take(4)), "1,2,3,9");
    let _ = r.stop();
    let refuse =
        |_: &str| Err("saving the source's start as the checkpoint: the disk is full".to_owned());
    let never = |_: Record| -> Result<(), akit_sync::Stopped> { panic!("a record") };
    let e = s
        .run(
            &Ctx::new(),
            &Run::new(None, false, "p", &never).with_start(&refuse),
        )
        .unwrap_err();
    assert!(e.contains("the disk is full"), "{e}");
}

/// The gap a snapshot that read nothing leaves, closed by the start it saves: a run whose tables
/// are empty, killed before any record, starts again from the start it saved, reads the (still
/// empty) snapshot again and streams from that start, so that what was written while it was down
/// is read, not skipped by the server's later now.
#[test]
fn empty_snapshot_then_kill() {
    let snap = snap_fake(&[]);
    let f = &snap.f;
    let extra = r#""tables": ["shop.t"], "snapshot": "initial""#;
    let mut r = run(f, extra);
    let saved = r.starts.recv_timeout(Duration::from_secs(60)).unwrap();
    assert_eq!(
        saved,
        format!(r#"{},"snapshot":{{"table":""}}}}"#, start_pos())
    );
    // The stream reached, nothing read: killed.
    until(|| !f.dumps().is_empty());
    assert_eq!(r.stop().unwrap_err(), stopped());
    assert!(r.recs.try_recv().is_err());
    // A row written while it was down; the server's now is past it.
    f.st().answers.insert(
        "SHOW BINARY LOG STATUS".to_owned(),
        vec![vec![
            text("bin.000001"),
            text("900"),
            None,
            None,
            text(&format!("{UUID_A}:1-6")),
        ]],
    );
    f.push_stream(tx9());
    let mut r = run_from(f, extra, &saved);
    let recs = r.take(1);
    let _ = r.stop();
    assert_eq!(ids(&recs), "9");
    assert_eq!(recs[0].tx.id, format!("{UUID_A}:6"));
    assert!(r.starts.try_recv().is_err());
    let d = f.dumps();
    assert_eq!(d.len(), 2);
    assert!(d[1].ends_with(&encode(&format!("{UUID_A}:1-5"))));
}

/// fit's `TestSnapshotErrors`: each failure ends the run with an error naming it, and the plan
/// of a job's chunks too, but for what only a run reads.
#[test]
fn snapshot_errors() {
    type ExecErr = Box<dyn Fn(&str) -> Option<Error> + Send>;
    struct Case {
        name: &'static str,
        params: &'static str,
        from: &'static str,
        fail: Option<FailFn>,
        exec: Option<ExecErr>,
        dial: bool,
        want: &'static str,
    }
    let case = |name, want| Case {
        name,
        params: r#""tables": ["shop.t"]"#,
        from: "",
        fail: None,
        exec: None,
        dial: false,
        want,
    };
    let cases = vec![
        Case {
            params: r#""tables": ["other.*"]"#,
            ..case("no key", "no primary key")
        },
        Case {
            params: r#""tables": ["other.x"], "keys": {"other.x": ["nope"]}"#,
            ..case("keys", r#""nope""#)
        },
        Case {
            fail: Some(err_on("TABLE_TYPE")),
            ..case("tables", "listing the tables")
        },
        Case {
            fail: Some(err_on("COLUMNS")),
            ..case("columns", "columns of")
        },
        Case {
            fail: Some(err_on("SELECT `id`, `v`")),
            ..case("page", "reading shop.t")
        },
        Case {
            exec: Some(Box::new(|q: &str| {
                q.contains("START TRANSACTION").then(cut)
            })),
            ..case("begin", "reading shop.t")
        },
        Case {
            exec: Some(Box::new(|q: &str| q.contains("SET SESSION").then(cut))),
            ..case("session", "cut")
        },
        Case {
            fail: Some(err_on("@@GLOBAL.log_bin")),
            ..case("server", "cut")
        },
        Case {
            fail: Some(err_on("SHOW BINARY LOG STATUS")),
            ..case("status", "cut")
        },
        Case {
            dial: true,
            ..case("dial", "cut")
        },
        Case {
            from: r#"{"file":"f","pos":4,"snapshot":{"table":"shop.t","key":{"map":7}}}"#,
            ..case("checkpoint", "checkpoint's key")
        },
    ];
    for c in cases {
        let s = snap_fake(&[1, 2]);
        *s.fail.lock().unwrap() = c.fail;
        s.f.st().exec_err = c.exec;
        if c.dial {
            s.f.st().dial_err = Some(Box::new(|_| Some(cut())));
        }
        let extra = format!(r#"{}, "snapshot": "initial""#, c.params);
        let mut r = if c.from.is_empty() {
            run(&s.f, &extra)
        } else {
            run_from(&s.f, &extra, c.from)
        };
        let e = r.wait().unwrap_err();
        assert!(e.contains(c.want), "{}: {e}", c.name);
        let planned = source(&s.f, &extra).chunks(&Ctx::new());
        if !["status", "page", "begin", "checkpoint"].contains(&c.name) {
            assert!(planned.is_err(), "{}: chunks planned", c.name);
        }
        assert_eq!(s.f.st().open, 0, "{}: a connection left open", c.name);
    }
}

fn chunk(lo: Option<i64>, hi: Option<i64>, rows: i64) -> Chunk {
    let key = |n: i64| format!(r#"{{"map":{{"id":{{"int":{n}}}}}}}"#);
    Chunk {
        namespace: "shop.t".to_owned(),
        lo: lo.map(key),
        hi: hi.map(key),
        rows,
    }
}

fn read(s: &MysqlSource, ch: &Chunk, from: Option<&str>) -> Result<Vec<Record>, String> {
    let mut recs = Vec::new();
    s.read_chunk(&Ctx::new(), ch, from, &mut |r| {
        recs.push(r);
        Ok(())
    })
    .map(|()| recs)
}

/// fit's `TestSnapshotChunks`: a job's snapshot split by key and its chunks read, one resumed
/// after a position; and their errors.
#[test]
fn snapshot_chunks() {
    let snap = snap_fake(&[1, 2, 3, 4, 5, 6, 7]);
    let f = &snap.f;
    let s = source(
        f,
        r#""tables": ["shop.t"], "chunk_rows": 3, "batch_size": 2, "snapshot": "initial""#,
    );
    let plan = s.chunks(&Ctx::new()).unwrap();
    assert_eq!(
        plan,
        vec![
            chunk(None, Some(4), 3),
            chunk(Some(4), Some(7), 3),
            chunk(Some(7), None, 1)
        ]
    );
    let all: Vec<String> = plan
        .iter()
        .map(|c| ids(&read(&s, c, None).unwrap()))
        .collect();
    assert_eq!(all.join("|"), "1,2,3|4,5,6|7");
    let from = r#"{"table":"shop.t","key":{"map":{"id":{"int":5}}}}"#;
    let recs = read(&s, &plan[1], Some(from)).unwrap();
    assert_eq!(ids(&recs), "6");
    assert_eq!(
        recs[0].position.as_deref(),
        Some(r#"{"table":"shop.t","key":{"map":{"id":{"int":6}}}}"#)
    );
    assert_eq!(recs[0].tx.id, "");
    let e = s
        .read_chunk(&Ctx::new(), &plan[0], None, &mut |_| {
            Err(akit_sync::Stopped)
        })
        .unwrap_err();
    assert_eq!(e, stopped());
    let bad = |lo: Option<&str>, hi: Option<&str>, ns: &str| Chunk {
        namespace: ns.to_owned(),
        lo: lo.map(str::to_owned),
        hi: hi.map(str::to_owned),
        rows: 0,
    };
    for (name, ch, from) in [
        ("lo", bad(Some("{"), None, "shop.t"), None),
        ("hi", bad(None, Some("{"), "shop.t"), None),
        ("from", bad(None, None, "shop.t"), Some("{")),
        ("key", bad(None, None, "shop.t"), Some(r#"{"key":{"x":1}}"#)),
        ("not an object", bad(None, None, "shop.t"), Some("[]")),
        ("table", bad(None, None, "shop.gone"), None),
        (
            "col",
            bad(Some(r#"{"map":{"x":{"int":1}}}"#), None, "shop.t"),
            None,
        ),
    ] {
        assert!(read(&s, &ch, from).is_err(), "{name}: no error");
    }
    assert_eq!(f.st().open, 0);
    f.st().dial_err = Some(Box::new(|_| Some(cut())));
    assert!(read(&s, &plan[0], None).unwrap_err().contains("cut"));
    f.st().dial_err = None;
    *snap.fail.lock().unwrap() = Some(err_on("TABLE_ROWS"));
    assert!(s.chunks(&Ctx::new()).unwrap_err().contains("cut"));
    *snap.fail.lock().unwrap() = Some(err_on("OFFSET"));
    assert!(s.chunks(&Ctx::new()).unwrap_err().contains("cut"));
    *snap.fail.lock().unwrap() = Some(err_on("TABLE_TYPE"));
    assert!(read(&s, &plan[0], None).unwrap_err().contains("cut"));
    *snap.fail.lock().unwrap() = None;
    // A chunk planned before the table changed reads its bounds as planned.
    snap.ids.lock().unwrap().extend([8, 9]);
    assert_eq!(ids(&read(&s, &plan[1], None).unwrap()), "4,5,6");
    // A stopped run ends a chunk's read.
    let ctx = Ctx::new();
    ctx.cancel();
    let e = s
        .read_chunk(&ctx, &plan[0], None, &mut |_| Ok(()))
        .unwrap_err();
    assert_eq!(e, stopped());
}

/// A table split at every row: a chunk a key, the last one's rows reckoned from the estimate.
#[test]
fn chunks_bounded() {
    let snap = snap_fake(&[1, 2, 3, 4, 5, 6, 7]);
    let s = source(
        &snap.f,
        r#""tables": ["shop.t"], "chunk_rows": 1, "snapshot": "initial""#,
    );
    let plan = s.chunks(&Ctx::new()).unwrap();
    assert_eq!(plan.len(), 7);
    assert_eq!(plan[6], chunk(Some(7), None, 1));
}

fn col(typ: u8, decimals: u8, collation: u16) -> Column {
    Column {
        typ,
        decimals,
        collation,
        ..Column::default()
    }
}

/// fit's `TestWireValues`: a result's values typed as the binlog's; a key's values as a
/// statement's parameters.
#[test]
fn wire_values() {
    use crate::wire::{
        TYPE_BIT, TYPE_BLOB, TYPE_DATE, TYPE_DATETIME, TYPE_DOUBLE, TYPE_FLOAT, TYPE_GEOMETRY,
        TYPE_JSON, TYPE_LONG, TYPE_NEWDECIMAL, TYPE_TIME, TYPE_TIMESTAMP, TYPE_VAR_STRING,
        TYPE_YEAR,
    };
    use wire::DateTime;
    use wire::Value as V;
    let dt = |year, month, day, hour, microsecond| DateTime {
        year,
        month,
        day,
        hour,
        microsecond,
        ..DateTime::default()
    };
    let us = |h: i64, m: i64, s: i64, ms: i64| ((h * 60 + m) * 60 + s) * 1_000_000 + ms * 1000;
    for (c, v, want) in [
        (col(TYPE_LONG, 0, 63), V::Null, "null"),
        (col(TYPE_LONG, 0, 63), V::Int(-5), "-5"),
        (col(TYPE_LONG, 0, 63), V::Uint(5), "5"),
        (col(TYPE_YEAR, 0, 63), V::Uint(2024), "2024"),
        (col(TYPE_FLOAT, 0, 63), V::Float(0.1), "0.1"),
        (col(TYPE_DOUBLE, 0, 63), V::Double(2.5), "2.5"),
        (
            col(TYPE_TIME, 3, 63),
            V::Time(-us(1, 2, 3, 250)),
            r#""-01:02:03.250""#,
        ),
        (
            col(TYPE_TIME, 0, 63),
            V::Time(us(838, 0, 0, 0)),
            r#""838:00:00""#,
        ),
        (
            col(TYPE_DATE, 0, 63),
            V::DateTime(dt(2024, 2, 29, 0, 0)),
            r#""2024-02-29""#,
        ),
        (
            col(TYPE_DATE, 0, 63),
            V::DateTime(DateTime::default()),
            r#""0000-00-00""#,
        ),
        (
            col(TYPE_DATETIME, 2, 63),
            V::DateTime(dt(2024, 0, 1, 0, 500_000)),
            r#""2024-00-01 00:00:00.50""#,
        ),
        (
            col(TYPE_TIMESTAMP, 6, 63),
            V::DateTime(dt(2024, 1, 2, 3, 7)),
            r#""2024-01-02T03:00:00.000007Z""#,
        ),
        (col(TYPE_NEWDECIMAL, 0, 63), V::Bytes(b"-1.50"), "-1.50"),
        (
            col(TYPE_JSON, 0, 63),
            V::Bytes(br#"{"a": 1}"#),
            r#"{"a":1}"#,
        ),
        (col(TYPE_BIT, 0, 63), V::Bytes(&[1, 2]), "258"),
        (col(TYPE_GEOMETRY, 0, 63), V::Bytes(&[1]), r#""AQ==""#),
        (col(TYPE_BLOB, 0, 63), V::Bytes(&[0, 255]), r#""AP8=""#),
        (
            col(TYPE_VAR_STRING, 0, 45),
            V::Bytes("é".as_bytes()),
            r#""é""#,
        ),
        // Characters that are not UTF-8 kept as bytes, as the binlog's decoder keeps them.
        (col(TYPE_VAR_STRING, 0, 8), V::Bytes(&[0xe9]), r#""6Q==""#),
    ] {
        assert_eq!(plain(&wire_value(&c, v)), want, "{v:?}");
    }
    assert_eq!(
        wire_value(&col(TYPE_DATE, 0, 63), V::DateTime(dt(2024, 2, 29, 0, 0))),
        Value::Date(Date::new(2024, 2, 29))
    );
    // 2024-01-02 03:04:05.000006 at +01:00.
    let t = Time {
        secs: 1_704_161_045,
        nanos: 6000,
        offset: 3600,
    };
    for (v, want) in [
        (Value::Int(-1), KeyArg::Int(-1)),
        (Value::Uint(1), KeyArg::Uint(1)),
        (Value::Float(1.5), KeyArg::Double(1.5)),
        (Value::Bytes(vec![1]), KeyArg::Bytes(vec![1])),
        (Value::Null, KeyArg::Null),
        (Value::String("s".into()), KeyArg::Text("s".into())),
        (
            Value::Time(t),
            KeyArg::Text("2024-01-02 02:04:05.000006".into()),
        ),
        (
            Value::Date(Date::new(2024, 1, 2)),
            KeyArg::Text("2024-01-02".into()),
        ),
        (Value::Decimal("1.5".into()), KeyArg::Text("1.5".into())),
    ] {
        assert_eq!(KeyArg::of(&v), want, "{v:?}");
    }
    assert_eq!(KeyArg::Text("x".into()).param(), Param::Str("x"));
    assert_eq!(KeyArg::Bytes(vec![2]).param(), Param::Bytes(&[2]));
    assert_eq!(KeyArg::Null.param(), Param::Null);
    assert_eq!(
        utc_text(&Time::utc(0, 120_000_000)),
        "1970-01-01 00:00:00.12"
    );
    assert_eq!(utc_text(&Time::utc(-1, 0)), "1969-12-31 23:59:59");
    assert_eq!(quote_ident("a`b"), "`a``b`");
}

/// fit's `TestAppendSnapPos`: a position made by hand is what fit's `encoding/json` writes of
/// `{"table", "key"}`, for every kind of key and table names JSON escapes; a key that does not
/// encode is left out.
#[test]
fn snap_positions() {
    let id = Value::Map(vec![Field::new("id", Value::Int(7))]);
    let two = Value::Map(vec![
        Field::new("a<b", Value::String("x&\"y\" é".into())),
        Field::new("n", Value::Decimal("1.50".into())),
    ]);
    let json = Value::Map(vec![Field::new(
        "j",
        Value::Json(r#"{"a": [1, 2]}"#.into()),
    )]);
    for (ns, key, want) in [
        (
            "shop.items",
            &Value::Null,
            r#"{"table":"shop.items","key":null}"#,
        ),
        (
            "shop.items",
            &id,
            r#"{"table":"shop.items","key":{"map":{"id":{"int":7}}}}"#,
        ),
        (
            "a<b>.c&d",
            &two,
            r#"{"table":"a\u003cb\u003e.c\u0026d","key":{"map":{"a\u003cb":"x\u0026\"y\" é","n":{"decimal":"1.50"}}}}"#,
        ),
        (
            "é.\"t\"",
            &json,
            r#"{"table":"é.\"t\"","key":{"map":{"j":{"json":{"a":[1,2]}}}}}"#,
        ),
    ] {
        assert_eq!(snap_pos(&snap_head(None, ns), key, "}"), want);
        // The same through the checkpoint's own writer.
        let sp = SnapPos {
            table: ns.to_owned(),
            key: Some(key.to_json().unwrap()),
        };
        let mut b = String::new();
        sp.append(&mut b);
        assert_eq!(b, want);
    }
    let bad = Value::Map(vec![Field::new("j", Value::Json("{".into()))]);
    assert_eq!(
        snap_pos(&snap_head(None, "t"), &bad, "}"),
        r#"{"table":"t"}"#
    );
    // A stream's position with its snapshot, and one without a file.
    let p = Position {
        file: "f".to_owned(),
        pos: 4,
        ..Position::default()
    };
    assert_eq!(
        snap_pos(&snap_head(Some(&p), "a.b"), &id, "}}"),
        r#"{"file":"f","pos":4,"snapshot":{"table":"a.b","key":{"map":{"id":{"int":7}}}}}"#
    );
    assert_eq!(
        snap_pos(&snap_head(Some(&Position::default()), "a.b"), &id, "}}"),
        r#"{"snapshot":{"table":"a.b","key":{"map":{"id":{"int":7}}}}}"#
    );
}
