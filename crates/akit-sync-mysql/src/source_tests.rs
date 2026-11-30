//! The source's tests (fit's `source_test.go`, `source_more_test.go`, `positions_test.go` and
//! `cover_test.go`, their binlog parts; the snapshot's are `snapshot_tests.rs`'), against the in-process fake
//! of `source_fake.rs`; and the start a source saves before its first record (akit-sync's
//! `save_start`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::type_complexity
)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use akit_sync::{Ctx, Kind, LAG_BYTES, Op, Record, Run, Source, Stopped, Time, append_plain};
use akit_sync_net::Net;

use crate::binlog::{EventType, MARIA_FLAG_STANDALONE, TYPE_ENUM, TYPE_SET, TYPE_STRING};
use crate::source::{MysqlSource, Position, SrcConn, included, includes_db, stopped};
use crate::source_fake::*;
use crate::source_gtid::{GtidSet, MariaPos};
use crate::source_schema::{MAX_TABLES, ddl_table, enum_values, first_word};
use crate::wire::{self, COM_BINLOG_DUMP, COM_BINLOG_DUMP_GTID, COM_REGISTER_SLAVE, Error};

const FULL: &[&str] = &["id", "v"];
const W: EventType = EventType::WRITE_ROWS_V2;
const U: EventType = EventType::UPDATE_ROWS_V2;
const D: EventType = EventType::DELETE_ROWS_V2;

fn plain(v: &akit_sync::Value) -> String {
    let mut b = String::new();
    append_plain(&mut b, v).unwrap();
    b
}

/// A record as `op ns key row tx`, its transaction's flags and its position.
fn rec_string(r: &Record) -> String {
    let row = if r.op == Some(Op::Delete) {
        &r.before
    } else {
        &r.after
    };
    let mut s = format!(
        "{} {} {} {} {}",
        r.op.map_or("", Op::name),
        r.namespace,
        plain(&r.key),
        plain(row),
        r.tx.id
    );
    if r.tx.first {
        s.push_str(" first");
    }
    if r.tx.last {
        s.push_str(" last ");
        s.push_str(r.position.as_deref().unwrap_or_default());
    }
    s
}

fn rec_strings(recs: &[Record]) -> Vec<String> {
    recs.iter().map(rec_string).collect()
}

fn check_recs(got: &[Record], want: &[String]) {
    assert_eq!(rec_strings(got).join("\n"), want.join("\n"));
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

fn encode(set: &str) -> Vec<u8> {
    GtidSet::parse(set).unwrap().encode()
}

fn s(v: &str) -> Option<&str> {
    Some(v)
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

/// fit's `TestSourceStreamGTID`: inserts, updates, a key changed and deletes, a DDL, a table
/// without a key, another database's transaction and a heartbeat, by GTIDs.
#[test]
fn stream_gtid() {
    let f = Fake::new();
    let st = Stream::new("bin.000001", 157, "8.4.3-log")
        .gtid(UUID_A, 6)
        .query("shop", "BEGIN")
        .table(10, "shop", "t", Some(FULL), &[0])
        .rows(W, 10, &[img(1, s("a")), img(2, s("b"))])
        .xid()
        .gtid(UUID_A, 7)
        .query("shop", "ALTER TABLE t ADD COLUMN w INT")
        .gtid(UUID_A, 8)
        .query("shop", "BEGIN")
        .table(10, "shop", "t", Some(FULL), &[0])
        .rows(
            U,
            10,
            &[
                img(1, s("a")),
                img(1, s("A")),
                img(2, s("b")),
                img(3, s("b")),
            ],
        )
        .rows(D, 10, &[img(3, s("b"))])
        .xid()
        .gtid(UUID_A, 9)
        .query("other", "BEGIN")
        .table(11, "other", "x", Some(FULL), &[0])
        .rows(W, 11, &[img(1, s("x"))])
        .xid()
        .gtid(UUID_A, 10)
        .query("other", "CREATE DATABASE other2")
        .gtid(UUID_A, 11)
        .query("shop", "BEGIN")
        .table(12, "shop", "nokey", Some(FULL), &[])
        .rows(W, 12, &[img(5, None)])
        .query("shop", "COMMIT")
        .heartbeat();
    f.push_stream(st.items);
    let mut r = run(&f, r#""tables": ["shop.*"]"#);
    let recs = r.take(8);
    let got = rec_strings(&recs);
    let want = [
        format!(r#"insert shop.t {{"id":1}} {{"id":1,"v":"a"}} {UUID_A}:6 first"#),
        format!(r#"insert shop.t {{"id":2}} {{"id":2,"v":"b"}} {UUID_A}:6 last"#),
        format!(
            r#"ddl shop.t null {{"statement":"ALTER TABLE t ADD COLUMN w INT","database":"shop"}} {UUID_A}:7 first last"#
        ),
        format!(r#"update shop.t {{"id":1}} {{"id":1,"v":"A"}} {UUID_A}:8 first"#),
        format!(r#"delete shop.t {{"id":2}} {{"id":2,"v":"b"}} {UUID_A}:8"#),
        format!(r#"insert shop.t {{"id":3}} {{"id":3,"v":"b"}} {UUID_A}:8"#),
        format!(r#"delete shop.t {{"id":3}} {{"id":3,"v":"b"}} {UUID_A}:8 last"#),
        format!(r#"insert shop.nokey null {{"id":5,"v":null}} {UUID_A}:11 first last"#),
    ];
    for (i, w) in want.iter().enumerate() {
        assert!(
            got[i].starts_with(w.as_str()),
            "record {i}: {}\nwant {w}",
            got[i]
        );
    }
    for (i, gtids) in [(1, "1-6"), (2, "1-7"), (6, "1-8"), (7, "1-11")] {
        let p = recs[i].position.as_deref().unwrap();
        assert!(
            p.contains(&format!(r#""gtids":"{UUID_A}:{gtids}""#))
                && p.contains(r#""file":"bin.000001""#),
            "record {i}'s position {p}"
        );
    }
    assert_eq!(
        recs[0].commit_time,
        Some(Time::utc(1_700_000_000, 123_456_000))
    );
    assert_eq!(recs[0].source, "mysql");
    assert_eq!(recs[4].origin.stream, format!("{UUID_A}:8"));
    assert_eq!(recs[4].origin.n, [2, 0, 0, 0]);
    let l = r
        .lags
        .recv_timeout(Duration::from_secs(60))
        .expect("no lag after a heartbeat");
    assert_eq!((l.behind, l.unit.as_str()), (0, LAG_BYTES));
    assert_eq!(r.stop().unwrap_err(), stopped());
    // The start, saved before the first record: the server's position when the source began.
    assert_eq!(
        r.starts.try_recv().unwrap(),
        format!(r#"{{"gtids":"{UUID_A}:1-5","file":"bin.000001","pos":157}}"#)
    );
    let d = f.dumps();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0][0], COM_BINLOG_DUMP_GTID);
    assert_eq!(u16_at(&d[0], 1), 0x04, "BINLOG_THROUGH_GTID");
    assert_eq!(u32_at(&d[0], 3), 4101);
    assert!(d[0].ends_with(&encode(&format!("{UUID_A}:1-5"))));
    let st = f.st();
    assert_eq!(st.cmds[0][0], COM_REGISTER_SLAVE);
    assert_eq!(u32_at(&st.cmds[0], 1), 4101);
    assert!(
        st.execs[0].contains("@master_heartbeat_period = 10000000000"),
        "{:?}",
        st.execs
    );
    assert_eq!(st.open, 0, "connections left open");
}

/// fit's `TestSourceInformationSchema`: names, signedness, character sets and keys read from
/// `information_schema` for table maps without them, and again after a DDL.
#[test]
fn information_schema() {
    let f = Fake::new();
    let reads = Arc::new(AtomicUsize::new(0));
    let r2 = Arc::clone(&reads);
    f.st().query = Some(Box::new(move |q: &str, _: &[&str]| {
        let cols = vec![
            vec![text("id"), text("int"), text("int(10) unsigned"), None],
            vec![text("v"), text("varbinary"), text("varbinary(20)"), None],
        ];
        if q.contains("information_schema.COLUMNS") {
            let n = r2.fetch_add(1, Ordering::SeqCst) + 1;
            return Some(Ok(if n == 2 { cols[..1].to_vec() } else { cols }));
        }
        if q.contains("information_schema.STATISTICS") {
            return Some(Ok(vec![vec![text("ID")]]));
        }
        None
    }));
    let st = Stream::new("bin.000001", 157, "8.0.40")
        .gtid(UUID_A, 6)
        .query("shop", "BEGIN")
        .table(10, "shop", "t", None, &[])
        .rows(W, 10, &[img(1, s("a"))])
        .xid()
        .gtid(UUID_A, 7)
        .query("shop", "BEGIN")
        .table(10, "shop", "t", None, &[])
        .rows(W, 10, &[img(2, s("b"))])
        .xid()
        .gtid(UUID_A, 8)
        .query("", "DROP TABLE `shop`.`t`")
        .gtid(UUID_A, 9)
        .query("shop", "BEGIN")
        .table(10, "shop", "t", None, &[])
        .rows(W, 10, &[img(3, s("c"))])
        .xid();
    f.push_stream(st.items);
    let mut r = run(&f, "");
    let recs = r.take(4);
    let _ = r.stop();
    assert_eq!(recs[0].after.get("id").unwrap().kind(), Kind::Uint);
    assert_eq!(recs[0].after.get("v").unwrap().kind(), Kind::Bytes);
    assert_eq!(plain(&recs[1].key), r#"{"id":2}"#);
    assert_eq!(
        (recs[2].op, recs[2].namespace.as_str()),
        (Some(Op::Ddl), "shop.t")
    );
    assert!(
        recs[3].after.get("@2").is_some(),
        "{}",
        rec_string(&recs[3])
    );
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

/// fit's `TestSourceInformationSchemaErrors`.
#[test]
fn information_schema_errors() {
    for which in ["COLUMNS", "STATISTICS"] {
        let f = Fake::new();
        f.st().query = Some(Box::new(move |q: &str, _: &[&str]| {
            if !q.contains("information_schema") {
                return None;
            }
            Some(if q.contains(which) {
                Err(cut())
            } else {
                Ok(Vec::new())
            })
        }));
        f.push_stream(
            Stream::new("bin.000001", 157, "8.0.40")
                .gtid(UUID_A, 6)
                .query("shop", "BEGIN")
                .table(10, "shop", "t", None, &[])
                .items,
        );
        let e = run(&f, "").wait().unwrap_err();
        assert!(e.contains("connection cut"), "{which}: {e}");
    }
    // The second connection cannot be made.
    let f = Fake::new();
    f.st().dial_err = Some(Box::new(|n| (n == 2).then(cut)));
    f.push_stream(
        Stream::new("bin.000001", 157, "8.0.40")
            .gtid(UUID_A, 6)
            .query("shop", "BEGIN")
            .table(10, "shop", "t", None, &[])
            .items,
    );
    let e = run(&f, "").wait().unwrap_err();
    assert!(e.contains("connection cut"), "{e}");
}

/// fit's `TestSourceKeysParam`.
#[test]
fn keys_param() {
    let f = Fake::new();
    f.push_stream(
        Stream::new("bin.000001", 157, "8.4.3")
            .gtid(UUID_A, 6)
            .query("shop", "BEGIN")
            .table(10, "shop", "t", Some(FULL), &[0])
            .rows(W, 10, &[img(1, s("a"))])
            .xid()
            .gtid(UUID_A, 7)
            .query("shop", "BEGIN")
            .table(11, "shop", "u", Some(FULL), &[0])
            .items,
    );
    let mut r = run(&f, r#""keys": {"shop.t": ["v"], "shop.u": ["nope"]}"#);
    let recs = r.take(1);
    assert_eq!(plain(&recs[0].key), r#"{"v":"a"}"#);
    let e = r.wait().unwrap_err();
    assert!(e.contains(r#""nope""#), "{e}");
}

/// fit's `TestSourceFileResume`: a server without GTIDs resumed from a file and offset, in a
/// job, whose stream ends at the binlog's end.
#[test]
fn file_resume() {
    let f = Fake::new();
    f.st().version = "5.7.44-log".to_owned();
    f.st().answers.insert(
        "SELECT @@GLOBAL.gtid_mode".to_owned(),
        vec![vec![text("OFF")]],
    );
    let st = Stream::new("bin.000002", 400, "5.7.44-log")
        .add(EventType::ANONYMOUS_GTID, &cat(&[&[0], &[0; 24]]))
        .query("shop", "BEGIN")
        .table(10, "shop", "t", Some(FULL), &[0])
        .rows(W, 10, &[img(1, s("a"))])
        .xid()
        .fail(Error::Eof);
    let end = st.pos;
    f.push_stream(st.items);
    let mut r = start(
        source(&f, ""),
        Opts {
            from: Some(r#"{"file":"bin.000002","pos":400}"#.to_owned()),
            once: true,
            ..Opts::default()
        },
    );
    let recs = r.take(1);
    r.wait().unwrap();
    assert_eq!(
        recs[0].position.as_deref(),
        Some(format!(r#"{{"file":"bin.000002","pos":{end}}}"#).as_str())
    );
    assert!(
        recs[0].tx.id.starts_with("bin.000002:400"),
        "{}",
        recs[0].tx.id
    );
    let d = &f.dumps()[0];
    assert_eq!(d[0], COM_BINLOG_DUMP);
    assert_eq!((u32_at(d, 1), u16_at(d, 5)), (400, 0x01));
    assert_eq!(&d[11..], b"bin.000002");
    // A run with a checkpoint saves no start.
    assert!(r.starts.try_recv().is_err());
}

/// fit's `TestSourceMariaDB`: MariaDB followed by its GTID position, across domains.
#[test]
fn mariadb() {
    let f = Fake::new();
    f.st().version = "11.4.2-MariaDB-log".to_owned();
    f.st().mariadb = true;
    let st = Stream::new("bin.000001", 300, "11.4.2-MariaDB-log")
        .maria_gtid(6, 0, 0)
        .table(10, "shop", "t", Some(FULL), &[0])
        .rows(W, 10, &[img(1, s("a"))])
        .xid()
        .maria_gtid(7, 0, MARIA_FLAG_STANDALONE)
        .query("shop", "CREATE TABLE u (id INT)")
        .maria_gtid(3, 1, 0)
        .table(10, "shop", "t", Some(FULL), &[0])
        .rows(W, 10, &[img(2, s("b"))])
        .xid();
    f.push_stream(st.items);
    let mut r = run_from(&f, "", r#"{"gtids":"0-1-5","file":"bin.000001","pos":4}"#);
    let recs = r.take(3);
    let _ = r.stop();
    for (i, (tx, gtids)) in [
        ("0-1-6", "0-1-6"),
        ("0-1-7", "0-1-7"),
        ("1-1-3", "0-1-7,1-1-3"),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            recs[i].tx.id == tx
                && recs[i]
                    .position
                    .as_deref()
                    .unwrap()
                    .contains(&format!(r#""gtids":"{gtids}""#)),
            "record {i}: {}",
            rec_string(&recs[i])
        );
    }
    assert_eq!(
        (recs[1].op, recs[1].namespace.as_str()),
        (Some(Op::Ddl), "shop.u")
    );
    let e = f.execs();
    assert!(e[0].contains("@mariadb_slave_capability = 4"), "{e:?}");
    assert!(e[1].contains("@slave_connect_state = '0-1-5'"), "{e:?}");
    let d = &f.dumps()[0];
    assert_eq!((d[0], d.len()), (COM_BINLOG_DUMP, 11));
}

/// fit's `TestSourceProvisionErrors`, what the source reads (the params' checks are
/// akit-config's, in its `mysql_source` test).
#[test]
fn tables_read() {
    let p = params(r#""tables": ["shop.*", "crm.users"], "exclude": ["shop.tmp_*"]"#).unwrap();
    for (ns, want) in [
        ("shop.a", true),
        ("shop.tmp_x", false),
        ("crm.users", true),
        ("crm.x", false),
        ("mysql.user", false),
    ] {
        assert_eq!(included(&p, ns), want, "included({ns})");
    }
    for (db, want) in [("shop", true), ("crm", true), ("x", false), ("", false)] {
        assert_eq!(includes_db(&p, db), want, "includes_db({db})");
    }
    let all = params("").unwrap();
    assert!(!included(&all, "mysql.user") && included(&all, "a.b"));
    assert!(!includes_db(&all, "sys") && includes_db(&all, "a"));
    // A source made of params that ask for a snapshot (I182).
    let mut snap = all.clone();
    snap.snapshot = "initial".to_owned();
    assert!(MysqlSource::new_with_env(&akit_sync::Registry::standard(), &snap, &|_| None).is_ok());
}

/// The connection's params as the client's config: the password from the environment, the
/// address checked, the files read.
#[test]
fn wire_config() {
    let mut p = params(r#""address": "db:3307", "password_env": "PW", "timeout": "50s""#)
        .unwrap()
        .conn;
    let c = crate::conn::wire_config(&p, &|n| (n == "PW").then(|| "secret".to_owned())).unwrap();
    assert_eq!(
        (c.address.as_str(), c.user.as_str(), c.password.as_str()),
        ("db:3307", "repl", "secret")
    );
    assert_eq!(c.timeout, Duration::from_secs(50));
    assert!(c.tls.is_none());
    let e = crate::conn::wire_config(&p, &|_| None).unwrap_err();
    assert!(e.contains("PW is not set"), "{e}");
    p.address = "nohost".to_owned();
    p.server_public_key_file = "/nonexistent/rsa.pem".to_owned();
    p.tls = true;
    p.ca_file = "/nonexistent/ca.pem".to_owned();
    let e = crate::conn::wire_config(&p, &|_| Some("x".to_owned())).unwrap_err();
    for want in ["address", "server_public_key_file", "tls"] {
        assert!(e.contains(want), "{want}: {e}");
    }
}

/// fit's `TestSourceTest`: the connection test checks the binlog's settings.
#[test]
fn connection_test() {
    let q = "SELECT @@GLOBAL.log_bin, @@GLOBAL.binlog_format, @@GLOBAL.binlog_row_image, @@GLOBAL.binlog_checksum";
    for (name, row, gtid, want) in [
        ("ok", Some(["1", "ROW", "FULL", "NONE"]), true, ""),
        (
            "log_bin",
            Some(["0", "ROW", "FULL", "NONE"]),
            true,
            "log_bin",
        ),
        (
            "format",
            Some(["1", "MIXED", "FULL", "NONE"]),
            true,
            "MIXED",
        ),
        (
            "image",
            Some(["1", "ROW", "MINIMAL", "NONE"]),
            true,
            "MINIMAL",
        ),
        (
            "gtid",
            Some(["1", "ROW", "FULL", "NONE"]),
            false,
            "gtid_mode",
        ),
        ("none", None, true, "no row"),
    ] {
        let f = Fake::new();
        {
            let mut st = f.st();
            let rows = row.map_or_else(Vec::new, |r| vec![r.iter().map(|v| text(v)).collect()]);
            st.answers.insert(q.to_owned(), rows);
            if !gtid {
                st.answers.remove("SELECT @@GLOBAL.gtid_mode");
            }
        }
        let r = source(&f, "").test(&Ctx::new());
        match r {
            Ok(()) => assert!(want.is_empty(), "{name}: no error"),
            Err(e) => assert!(!want.is_empty() && e.contains(want), "{name}: {e}"),
        }
        assert_eq!(f.st().open, 0, "{name}: left open");
    }
    let f = Fake::new();
    f.st().dial_err = Some(Box::new(|_| Some(cut())));
    let e = source(&f, "").test(&Ctx::new()).unwrap_err();
    assert!(e.contains("connection cut"), "{e}");
}

fn tx6(st: Stream) -> Stream {
    st.gtid(UUID_A, 6)
        .query("shop", "BEGIN")
        .table(10, "shop", "t", Some(FULL), &[0])
        .rows(W, 10, &[img(1, s("a")), img(2, s("b")), img(3, s("c"))])
}

/// fit's `TestSourceReconnect`: a transaction read again after the stream is cut inside it,
/// the records handed on already passed over, then given up after five failed connections.
#[test]
fn reconnect() {
    let f = Fake::new();
    let new = || Stream::new("bin.000001", 157, "8.4.3");
    f.push_stream(tx6(new()).fail(cut()).items);
    f.push_stream(tx6(new()).fail(cut()).items);
    f.push_stream(tx6(new()).xid().fail(cut()).items);
    f.st().dial_err = Some(Box::new(|n| (n > 3).then(cut)));
    let mut r = run(&f, "");
    let end = tx6(new()).xid().pos;
    check_recs(
        &r.take(3),
        &[
            format!(r#"insert shop.t {{"id":1}} {{"id":1,"v":"a"}} {UUID_A}:6 first"#),
            format!(r#"insert shop.t {{"id":2}} {{"id":2,"v":"b"}} {UUID_A}:6"#),
            format!(
                r#"insert shop.t {{"id":3}} {{"id":3,"v":"c"}} {UUID_A}:6 last {{"gtids":"{UUID_A}:1-6","file":"bin.000001","pos":{end}}}"#
            ),
        ],
    );
    let e = r.wait().unwrap_err();
    assert!(e.contains("connection cut"), "{e}");
    let d = f.dumps();
    assert_eq!(d.len(), 3);
    assert!(d[2].ends_with(&encode(&format!("{UUID_A}:1-5"))));
    // The stream's three, the lag's, and five failed.
    assert_eq!(f.st().dials, 4 + 5);
}

/// fit's `TestSourceStreamErrors`: refusals stop rather than lose.
#[test]
fn stream_errors() {
    let base = || {
        Stream::new("bin.000001", 157, "8.4.3")
            .gtid(UUID_A, 6)
            .query("shop", "BEGIN")
            .table(10, "shop", "t", Some(FULL), &[0])
    };
    let partial = cat(&[
        &le(10, 6),
        &le(u64::from(crate::binlog::ROWS_STMT_END), 2),
        &le(2, 2),
        &lenenc(2),
        &[1],
        &[0],
        &le(1, 4),
    ]);
    let head = || Stream::new("bin.000001", 157, "8.4.3");
    let cases: Vec<(&str, Vec<Item>, &str)> = vec![
        (
            "purged",
            head().fail(server_err(1236, "purged")).items,
            "new snapshot",
        ),
        (
            "refused",
            head().fail(server_err(1045, "denied")).items,
            "denied",
        ),
        (
            "malformed",
            {
                let mut i = head().items;
                i.push(Ok(vec![1, 2, 3]));
                i
            },
            "malformed",
        ),
        (
            "statement",
            base().query("shop", "INSERT INTO t VALUES (1)").items,
            "statement-based",
        ),
        ("partial", base().add(W, &partial).items, "binlog_row_image"),
        (
            "outside",
            base().xid().rows(W, 10, &[img(1, s("a"))]).items,
            "outside a transaction",
        ),
        ("eof", base().fail(Error::Eof).items, "inside a transaction"),
    ];
    for (name, items, want) in cases {
        let f = Fake::new();
        f.push_stream(items);
        let e = run(&f, "").wait().unwrap_err();
        assert!(e.contains(want), "{name}: {e}");
        // None is read again: the server's refusals and the stream's contents are the run's.
        // (A transaction ended asks the second connection for the lag.)
        let want = if name == "outside" { 2 } else { 1 };
        assert_eq!(f.st().dials, want, "{name}: dials");
    }
}

/// fit's `TestSourceStatements`: statements that are neither DDL nor a transaction's bounds
/// passed over; transactions ended at COMMIT and ROLLBACK.
#[test]
fn statements() {
    let f = Fake::new();
    let dummy = cat(&[
        &le((1 << 48) - 1, 6),
        &le(u64::from(crate::binlog::ROWS_STMT_END), 2),
        &le(2, 2),
        &lenenc(0),
    ]);
    let st = Stream::new("bin.000001", 157, "8.4.3")
        .gtid(UUID_A, 6)
        .query("shop", "BEGIN")
        .query("shop", "SAVEPOINT a")
        .table(10, "shop", "t", Some(FULL), &[0])
        .rows(W, 10, &[img(1, s("a"))])
        .query("shop", "ROLLBACK TO SAVEPOINT a")
        .query("shop", "XA END 'x'")
        .query("shop", "# a comment")
        .query("shop", "GRANT ALL ON *.* TO u")
        .query("mysql", "INSERT INTO x VALUES (1)")
        .add(W, &dummy)
        .table(11, "mysql", "x", Some(FULL), &[0])
        .rows(W, 11, &[img(1, s("a"))])
        .query("shop", "COMMIT")
        .query("shop", "BEGIN")
        .rows(W, 10, &[img(2, s("b"))])
        .query("shop", "ROLLBACK")
        .query("shop", "TRUNCATE TABLE t")
        .query("shop", "CREATE DATABASE x")
        .query("", "CREATE INDEX i ON shop.t (v)");
    f.push_stream(st.items);
    let mut r = run(&f, "");
    let recs = r.take(5);
    let _ = r.stop();
    assert!(
        recs[0].op == Some(Op::Insert)
            && recs[0].tx.last
            && recs[1].op == Some(Op::Insert)
            && recs[1].tx.last,
        "{:?}",
        rec_strings(&recs)
    );
    for (i, ns) in ["shop.t", "shop", "shop.t"].into_iter().enumerate() {
        let r = &recs[2 + i];
        assert!(
            r.op == Some(Op::Ddl)
                && r.namespace == ns
                && r.tx.first
                && r.tx.last
                && r.position.is_some(),
            "{}",
            rec_string(r)
        );
    }
}

fn payload_tx() -> Vec<u8> {
    payload(
        &Stream::inner()
            .query("shop", "BEGIN")
            .table(10, "shop", "t", Some(FULL), &[0])
            .rows(W, 10, &[img(1, s("a"))])
            .xid()
            .bytes(),
    )
}

/// fit's `TestSourcePayload`: a transaction compressed in a payload, and how far behind the
/// binlog's end the source is; `SHOW BINARY LOGS` refused, or its connection, reports none.
#[test]
fn payload_and_lag() {
    let f = Fake::new();
    f.st().answers.insert(
        "SHOW BINARY LOGS".to_owned(),
        vec![
            vec![text("bin.000000"), text("10")],
            vec![text("bin.000001"), text("5000")],
            vec![text("bin.000002"), text("100")],
            vec![],
        ],
    );
    let body = payload_tx();
    let st = Stream::new("bin.000001", 157, "8.4.3")
        .gtid(UUID_A, 6)
        .add(EventType::TRANSACTION_PAYLOAD, &body);
    let end = st.pos;
    f.push_stream(st.items);
    let mut src = source(&f, "");
    src.lag_interval = Duration::ZERO;
    let mut r = start(src, Opts::default());
    check_recs(
        &r.take(1),
        &[format!(
            r#"insert shop.t {{"id":1}} {{"id":1,"v":"a"}} {UUID_A}:6 first last {{"gtids":"{UUID_A}:1-6","file":"bin.000001","pos":{end}}}"#
        )],
    );
    let l = r.lags.recv_timeout(Duration::from_secs(60)).unwrap();
    assert_eq!(l.behind, i64::from(5000 - end + 100));
    let _ = r.stop();

    // SHOW BINARY LOGS refused: no lag, the source goes on.
    let f = Fake::new();
    f.push_stream(
        Stream::new("bin.000001", 157, "8.4.3")
            .gtid(UUID_A, 6)
            .add(EventType::TRANSACTION_PAYLOAD, &body)
            .gtid(UUID_A, 7)
            .add(EventType::TRANSACTION_PAYLOAD, &body)
            .items,
    );
    f.st().query = Some(Box::new(|q: &str, _: &[&str]| {
        (q == "SHOW BINARY LOGS").then(|| Err(cut()))
    }));
    let mut r = run(&f, "");
    r.take(2);
    let _ = r.stop();
    assert!(r.lags.try_recv().is_err());
    // Its connection cannot be made.
    let f = Fake::new();
    f.st().dial_err = Some(Box::new(|n| (n > 1).then(cut)));
    f.push_stream(
        Stream::new("bin.000001", 157, "8.4.3")
            .gtid(UUID_A, 6)
            .add(EventType::TRANSACTION_PAYLOAD, &body)
            .items,
    );
    let mut r = run(&f, "");
    r.take(1);
    let _ = r.stop();
}

/// fit's `TestSourceStartPositions`: where a stream starts, and the starts refused.
#[test]
fn start_positions() {
    // MySQL 8.0's status, a set over two lines.
    let f = Fake::new();
    f.st().version = "8.0.40".to_owned();
    f.st().answers.insert(
        "SHOW MASTER STATUS".to_owned(),
        vec![vec![
            text("bin.000003"),
            text("9"),
            None,
            None,
            text(&format!("{UUID_B}:1-3,\n{UUID_A}:1-2")),
        ]],
    );
    let mut r = run(&f, "");
    until(|| !f.dumps().is_empty());
    let _ = r.stop();
    assert!(f.dumps()[0].ends_with(&encode(&format!("{UUID_A}:1-2,{UUID_B}:1-3"))));
    // MariaDB with no GTIDs yet: by file and offset.
    let f = Fake::new();
    f.st().version = "10.11.6-MariaDB".to_owned();
    f.st().mariadb = true;
    f.st().answers.insert(
        "SELECT @@GLOBAL.gtid_binlog_pos".to_owned(),
        vec![vec![text("")]],
    );
    let mut r = run(&f, "");
    until(|| !f.dumps().is_empty());
    let _ = r.stop();
    let d = &f.dumps()[0];
    assert_eq!((d[0], u32_at(d, 1)), (COM_BINLOG_DUMP, 157));
    assert_eq!(&d[11..], b"bin.000001");
    // Tagged GTIDs: by file and offset.
    let f = Fake::new();
    let mut r = run_from(
        &f,
        "",
        &format!(r#"{{"gtids":"{UUID_A}:tag:1-3","file":"bin.000004","pos":200}}"#),
    );
    until(|| !f.dumps().is_empty());
    let _ = r.stop();
    let d = &f.dumps()[0];
    assert_eq!((d[0], &d[11..]), (COM_BINLOG_DUMP, &b"bin.000004"[..]));

    let status = |f: &Fake, gtids: &str| {
        f.st().answers.insert(
            "SHOW BINARY LOG STATUS".to_owned(),
            vec![vec![text("f"), text("4"), None, None, text(gtids)]],
        );
    };
    let maria = |f: &Fake| {
        f.st().mariadb = true;
    };
    let none = |_: &Fake| {};
    let cases: Vec<(&str, String, Box<dyn Fn(&Fake)>, &str)> = vec![
        ("json", "{".to_owned(), Box::new(none), "checkpoint"),
        ("empty", "{}".to_owned(), Box::new(none), "neither"),
        (
            "gtids",
            r#"{"gtids":"zzz"}"#.to_owned(),
            Box::new(none),
            "not a GTID set",
        ),
        (
            "maria",
            r#"{"gtids":"0-x"}"#.to_owned(),
            Box::new(maria),
            "not a MariaDB GTID position",
        ),
        (
            "no file",
            format!(r#"{{"gtids":"{UUID_A}:1"}}"#),
            Box::new(|f: &Fake| {
                f.st().answers.insert(
                    "SELECT @@GLOBAL.gtid_mode".to_owned(),
                    vec![vec![text("OFF")]],
                );
            }),
            "names no binlog file",
        ),
        (
            "status",
            String::new(),
            Box::new(|f: &Fake| {
                f.st().answers.remove("SHOW BINARY LOG STATUS");
            }),
            "SHOW BINARY LOG STATUS",
        ),
        (
            "bad set",
            String::new(),
            Box::new(move |f: &Fake| status(f, "x")),
            "not a GTID set",
        ),
        (
            "maria pos",
            String::new(),
            Box::new(|f: &Fake| {
                f.st().mariadb = true;
                f.st().answers.insert(
                    "SELECT @@GLOBAL.gtid_binlog_pos".to_owned(),
                    vec![vec![text("1-2")]],
                );
            }),
            "MariaDB",
        ),
        (
            "maria gone",
            String::new(),
            Box::new(|f: &Fake| {
                f.st().mariadb = true;
                f.st().answers.remove("SELECT @@GLOBAL.gtid_binlog_pos");
            }),
            "gtid_binlog_pos",
        ),
        (
            "exec",
            String::new(),
            Box::new(|f: &Fake| f.st().exec_err = Some(Box::new(|_: &str| Some(cut())))),
            "cut",
        ),
        (
            "exec gtid",
            r#"{"gtids":"0-1-1"}"#.to_owned(),
            Box::new(|f: &Fake| {
                f.st().mariadb = true;
                f.st().exec_err = Some(Box::new(|q: &str| {
                    q.contains("slave_connect_state").then(cut)
                }));
            }),
            "cut",
        ),
        (
            "server",
            String::new(),
            Box::new(|f: &Fake| {
                f.st().answers.remove("SELECT @@GLOBAL.gtid_mode");
            }),
            "gtid_mode",
        ),
    ];
    for (name, from, setup, want) in cases {
        let f = Fake::new();
        setup(&f);
        let mut r = if from.is_empty() {
            run(&f, "")
        } else {
            run_from(&f, "", &from)
        };
        let e = r.wait().unwrap_err();
        assert!(e.contains(want), "{name}: {e}");
    }
}

/// fit's `TestGTIDSets`.
#[test]
fn gtid_sets() {
    let mut g = GtidSet::parse(&format!(
        " {}:1-3:7:5,\n{UUID_A}:4:tag:1-2:3,\t{UUID_A}:1-3",
        UUID_B.to_uppercase()
    ))
    .unwrap();
    assert_eq!(
        g.to_string(),
        format!("{UUID_A}:1-4,{UUID_A}:tag:1-3,{UUID_B}:1-3:5:7")
    );
    assert!(g.tagged());
    g.add(UUID_B, 4);
    g.add(UUID_B, 6);
    assert!(g.to_string().ends_with(&format!("{UUID_B}:1-7")), "{g}");
    let e = GtidSet::parse("").unwrap();
    assert!(e.to_string().is_empty() && !e.tagged() && e == GtidSet::default());
    let enc = encode(&format!("{UUID_A}:1-2:5"));
    let u64_at = |i: usize| u64::from_le_bytes(enc[i..i + 8].try_into().unwrap());
    assert_eq!(
        (u64_at(0), u64_at(24), u64_at(32), u64_at(40), u64_at(48)),
        (1, 2, 1, 3, 5)
    );
    for bad in [
        "x:1".to_owned(),
        format!("{UUID_A}:0"),
        format!("{UUID_A}:3-2"),
        format!("{UUID_A}:a-b"),
        format!("{UUID_A}::1"),
        format!("{UUID_A}:{}:1", "t".repeat(33)),
        format!("{UUID_A}:1-9223372036854775807"),
        "3e11fa47-71ca-11e1-9e33-c80aa942956z:1".to_owned(),
    ] {
        assert!(GtidSet::parse(&bad).is_err(), "{bad:?} parsed");
    }
    let m = MariaPos::parse("1-2-3, 0-1-9,").unwrap();
    assert_eq!(m.to_string(), "0-1-9,1-2-3");
    for bad in ["1-2", "a-1-2", "4294967296-1-1"] {
        assert!(MariaPos::parse(bad).is_err(), "{bad:?} parsed");
    }
}

/// fit's `TestDDLTables`.
#[test]
fn ddl_tables() {
    for (sql, want) in [
        ("CREATE TABLE t (id INT)", "db.t"),
        ("create table if not exists `a b`.`c``d` (x int)", "a b.c`d"),
        ("ALTER ONLINE TABLE x.y ADD z INT", "x.y"),
        ("DROP TEMPORARY TABLE IF EXISTS t1, t2", "db.t1"),
        ("RENAME TABLE a TO b", "db.a"),
        ("TRUNCATE TABLE  s . t", "s.t"),
        ("CREATE UNIQUE INDEX i ON t (a)", "db.t"),
        ("DROP INDEX `i` ON `s`.`t`", "s.t"),
        ("CREATE DATABASE x", ""),
        ("CREATE VIEW v AS SELECT 1", ""),
        ("DROP TABLE IF x", "db.IF"),
        ("CREATE TABLE ``", ""),
    ] {
        assert_eq!(ddl_table(sql, "db").unwrap_or_default(), want, "{sql:?}");
    }
    assert!(ddl_table("CREATE TABLE t (x INT)", "").is_none());
    for (ct, want) in [
        ("enum('a','b''c','d\\\\e')", "a|b'c|d\\e"),
        ("set('x')", "x"),
        ("enum", ""),
        ("enum(x)", ""),
        ("enum('a'", "a"),
        ("enum('a'x)", "a"),
    ] {
        assert_eq!(enum_values(ct).join("|"), want, "{ct}");
    }
    assert_eq!(first_word("BEGIN"), "BEGIN");
    assert_eq!(first_word("/* x */ ALTER"), "#");
    assert_eq!(first_word("ALTER TABLE"), "ALTER");
}

/// fit's `TestSourceEnumsFromInformationSchema`: ENUM and SET columns completed.
#[test]
fn enums_from_information_schema() {
    let f = Fake::new();
    f.st().query = Some(Box::new(|q: &str, _: &[&str]| {
        if q.contains("COLUMNS") {
            return Some(Ok(vec![
                vec![
                    text("e"),
                    text("enum"),
                    text("enum('a','b')"),
                    text("utf8mb4_bin"),
                ],
                vec![
                    text("s"),
                    text("set"),
                    text("set('x','y')"),
                    text("utf8mb4_bin"),
                ],
            ]));
        }
        q.contains("STATISTICS").then(|| Ok(Vec::new()))
    }));
    let types = [TYPE_STRING, TYPE_STRING];
    let meta = [TYPE_ENUM, 1, TYPE_SET, 1];
    let tm = cat(&[
        &le(10, 6),
        &le(1, 2),
        &[4],
        b"shop",
        &[0],
        &[1],
        b"t",
        &[0],
        &lenenc(2),
        &types,
        &lenenc(meta.len()),
        &meta,
        &[0],
    ]);
    let rows = cat(&[
        &le(10, 6),
        &le(u64::from(crate::binlog::ROWS_STMT_END), 2),
        &le(2, 2),
        &lenenc(2),
        &[3],
        &[0, 2, 3],
    ]);
    f.push_stream(
        Stream::new("bin.000001", 157, "5.7.44")
            .gtid(UUID_A, 6)
            .query("shop", "BEGIN")
            .add(EventType::TABLE_MAP, &tm)
            .add(W, &rows)
            .xid()
            .items,
    );
    let mut r = run(&f, "");
    let recs = r.take(1);
    let _ = r.stop();
    assert_eq!(plain(&recs[0].after), r#"{"e":"b","s":"x,y"}"#);
    assert!(recs[0].key.is_null());
}

/// fit's `TestSourcePositionOnly`: a transaction of none of the tables read hands on the
/// stream's position as a position-only record; one of the tables read carries it itself. The
/// hook's error is the run's.
#[test]
fn position_only() {
    let st = || {
        Stream::new("bin.000001", 157, "8.4.3-log")
            .gtid(UUID_A, 6)
            .query("shop", "BEGIN")
            .table(10, "shop", "t", Some(FULL), &[0])
            .rows(W, 10, &[img(1, s("a"))])
            .xid()
            .gtid(UUID_A, 7)
            .query("other", "BEGIN")
            .table(11, "other", "x", Some(FULL), &[0])
            .rows(W, 11, &[img(1, s("x"))])
            .xid()
            .gtid(UUID_A, 8)
            .query("other", "CREATE TABLE y (id INT)")
            .heartbeat()
    };
    let f = Fake::new();
    f.push_stream(st().items);
    let mut r = run(&f, r#""tables": ["shop.*"]"#);
    let recs = r.take(1);
    let p1 = r.positions.recv_timeout(Duration::from_secs(60)).unwrap();
    let p2 = r.positions.recv_timeout(Duration::from_secs(60)).unwrap();
    assert_eq!(r.stop().unwrap_err(), stopped());
    assert!(
        recs[0]
            .position
            .as_deref()
            .unwrap()
            .contains(&format!("{UUID_A}:1-6"))
    );
    assert!(p1.contains(&format!(r#""gtids":"{UUID_A}:1-7""#)), "{p1}");
    assert!(p2.contains(&format!(r#""gtids":"{UUID_A}:1-8""#)), "{p2}");
    assert!(r.recs.try_recv().is_err(), "a record of a table not read");

    let f = Fake::new();
    f.push_stream(st().items);
    let mut r = start(
        source(&f, r#""tables": ["shop.*"]"#),
        Opts {
            positions_fail: true,
            ..Opts::default()
        },
    );
    assert_eq!(r.wait().unwrap_err(), stopped());
}

/// Runs `s` until its `n`-th record (from 1), which the pipeline refuses: the source's error
/// and the records it handed on.
fn run_failing(s: &MysqlSource, n: usize) -> (Vec<Record>, Result<(), String>) {
    let got = Mutex::new(Vec::new());
    let ctx = Ctx::new();
    let guard = ctx.clone();
    let watchdog = std::thread::spawn(move || {
        let _ = guard.wait(Duration::from_secs(60));
        guard.cancel();
    });
    let emit = |r: Record| {
        let mut g = got.lock().unwrap();
        g.push(r);
        if g.len() == n { Err(Stopped) } else { Ok(()) }
    };
    let r = s.run(&ctx, &Run::new(None, false, "p", &emit));
    ctx.cancel();
    watchdog.join().unwrap();
    (got.into_inner().unwrap(), r)
}

/// fit's `TestSourceEmitRefused`: the pipeline refusing a record ends the source with its
/// error, wherever the record is handed on.
#[test]
fn emit_refused() {
    let tx = |s: Stream| {
        s.gtid(UUID_A, 6)
            .query("shop", "BEGIN")
            .table(10, "shop", "t", Some(FULL), &[0])
    };
    let new = || Stream::new("bin.000001", 157, "8.4.3");
    let inner = Stream::inner()
        .query("shop", "BEGIN")
        .table(10, "shop", "t", Some(FULL), &[0])
        .rows(W, 10, &[img(1, s("a")), img(2, s("b"))])
        .xid();
    for (name, st) in [
        // The first of two rows, handed on when the second is read.
        (
            "held",
            tx(new())
                .rows(W, 10, &[img(1, s("a")), img(2, s("b"))])
                .xid(),
        ),
        // The last row, handed on at the transaction's end.
        ("last", tx(new()).rows(W, 10, &[img(1, s("a"))]).xid()),
        // A row handed on when a DDL inside the transaction is read.
        (
            "ddl",
            tx(new())
                .rows(W, 10, &[img(1, s("a"))])
                .query("shop", "ALTER TABLE t ADD COLUMN w INT")
                .xid(),
        ),
        // A row of a compressed transaction.
        (
            "payload",
            new()
                .gtid(UUID_A, 6)
                .add(EventType::TRANSACTION_PAYLOAD, &payload(&inner.bytes())),
        ),
    ] {
        let f = Fake::new();
        f.push_stream(st.items);
        let (got, r) = run_failing(&source(&f, ""), 1);
        assert_eq!(r.unwrap_err(), stopped(), "{name}");
        assert_eq!(got.len(), 1, "{name}");
        assert_eq!(
            (got[0].op, got[0].namespace.as_str()),
            (Some(Op::Insert), "shop.t"),
            "{name}"
        );
    }
    // The DDL inside a transaction is held, not ended there: the transaction's last record.
    let f = Fake::new();
    f.push_stream(
        tx(new())
            .rows(W, 10, &[img(1, s("a"))])
            .query("shop", "ALTER TABLE t ADD COLUMN w INT")
            .xid()
            .items,
    );
    let mut r = run(&f, "");
    let recs = r.take(2);
    let _ = r.stop();
    assert!(
        !recs[0].tx.last
            && recs[1].op == Some(Op::Ddl)
            && recs[1].tx.last
            && recs[1].tx.id == recs[0].tx.id,
        "{:?}",
        rec_strings(&recs)
    );
}

/// fit's `TestSourceMariaDBFromNow`: a MariaDB stream started at the server's GTID position.
#[test]
fn mariadb_from_now() {
    let maria = |f: &Fake, pos: &str| {
        let mut st = f.st();
        st.version = "11.4.2-MariaDB-log".to_owned();
        st.mariadb = true;
        st.answers.insert(
            "SELECT @@GLOBAL.gtid_binlog_pos".to_owned(),
            vec![vec![text(pos)]],
        );
    };
    let f = Fake::new();
    maria(&f, "1-1-9,0-1-5");
    f.push_stream(
        Stream::new("bin.000001", 300, "11.4.2-MariaDB-log")
            .maria_gtid(6, 0, 0)
            .table(10, "shop", "t", Some(FULL), &[0])
            .rows(W, 10, &[img(1, s("a"))])
            .xid()
            .items,
    );
    let mut r = run(&f, "");
    let recs = r.take(1);
    let _ = r.stop();
    assert!(
        recs[0]
            .position
            .as_deref()
            .unwrap()
            .contains(r#""gtids":"0-1-6,1-1-9""#),
        "{}",
        rec_string(&recs[0])
    );
    let e = f.execs();
    assert!(
        e.len() >= 2 && e[1].contains("@slave_connect_state = '0-1-5,1-1-9'"),
        "{e:?}"
    );
    // A position that does not parse.
    let f = Fake::new();
    maria(&f, "not-a-gtid");
    assert!(run(&f, "").wait().is_err());
}

/// fit's `TestSourceStartErrors`: a checkpoint inside a snapshot whose connection fails, and a
/// registration the server refuses, end the source; a cut one is read again, then given up.
#[test]
fn start_errors() {
    let f = Fake::new();
    f.st().dial_err = Some(Box::new(|_| Some(cut())));
    let e = run_from(
        &f,
        "",
        r#"{"file":"bin.000001","pos":4,"snapshot":{"table":"shop.t"}}"#,
    )
    .wait()
    .unwrap_err();
    assert!(e.contains("connection cut"), "{e}");
    assert_eq!(f.st().dials, 1);

    let f = Fake::new();
    f.st().cmd_err = Some(server_err(1045, "denied"));
    let e = run(&f, "").wait().unwrap_err();
    assert!(e.contains("error 1045") && e.contains("denied"), "{e}");
    assert!(f.st().dials <= 2, "{} dials", f.st().dials);

    let f = Fake::new();
    f.st().cmd_err = Some(cut());
    let e = run(&f, "").wait().unwrap_err();
    assert!(e.contains("connection cut"), "{e}");
    assert!(f.st().dials > 5, "{} dials", f.st().dials);
}

/// The start a source saves before its first record (akit-sync's `save_start`): a run that
/// read nothing and was killed starts again from where the first began, so that what was
/// written while it was down is read, not skipped by a later "now".
#[test]
fn empty_then_kill() {
    let f = Fake::new();
    let mut r = run(&f, "");
    let saved = r.starts.recv_timeout(Duration::from_secs(60)).unwrap();
    assert_eq!(
        saved,
        format!(r#"{{"gtids":"{UUID_A}:1-5","file":"bin.000001","pos":157}}"#)
    );
    // Killed with nothing read.
    assert_eq!(r.stop().unwrap_err(), stopped());
    assert!(r.recs.try_recv().is_err());
    // A transaction written while it was down; the server's now is past it.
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
    f.push_stream(
        Stream::new("bin.000001", 157, "8.4.3")
            .gtid(UUID_A, 6)
            .query("shop", "BEGIN")
            .table(10, "shop", "t", Some(FULL), &[0])
            .rows(W, 10, &[img(1, s("a"))])
            .xid()
            .items,
    );
    let mut r = run_from(&f, "", &saved);
    let recs = r.take(1);
    let _ = r.stop();
    assert_eq!(recs[0].tx.id, format!("{UUID_A}:6"));
    assert!(
        r.starts.try_recv().is_err(),
        "a start saved over a checkpoint"
    );
    let d = f.dumps();
    assert!(d[1].ends_with(&encode(&format!("{UUID_A}:1-5"))));
    // A start that cannot be saved ends the run before any record.
    let f = Fake::new();
    f.push_stream(
        Stream::new("bin.000001", 157, "8.4.3")
            .gtid(UUID_A, 6)
            .items,
    );
    let src = source(&f, "");
    let emit = |_: Record| Ok(());
    let save = |_: &str| Err("saving the source's start as the checkpoint: disk full".to_owned());
    let e = src
        .run(
            &Ctx::new(),
            &Run::new(None, false, "p", &emit).with_start(&save),
        )
        .unwrap_err();
    assert!(e.contains("disk full"), "{e}");
    assert!(
        f.dumps().is_empty(),
        "the stream started before the start was saved"
    );
}

/// The bounds: the tables' columns and keys kept, forgotten past [`MAX_TABLES`] at a
/// transaction's start.
#[test]
fn tables_bounded() {
    let f = Fake::new();
    let mut st = Stream::new("bin.000001", 157, "8.4.3");
    let n = MAX_TABLES as u64 + 2;
    st = st.gtid(UUID_A, 6).query("shop", "BEGIN");
    for id in 0..n {
        st = st.table(id + 100, "shop", &format!("t{id}"), Some(FULL), &[0]);
    }
    // The decoder keeps the last table maps only, past its own bound: the last table's rows.
    st = st.rows(W, 100 + n - 1, &[img(1, s("a"))]).xid();
    st = st
        .gtid(UUID_A, 7)
        .query("shop", "BEGIN")
        .table(100, "shop", "t0", Some(FULL), &[0])
        .rows(W, 100, &[img(2, s("b"))])
        .xid();
    f.push_stream(st.items);
    let mut r = run(&f, "");
    // Past the bound inside one transaction, its keys are all kept until it ends.
    let recs = r.take(2);
    let _ = r.stop();
    assert_eq!(
        (recs[0].namespace.as_str(), recs[1].namespace.as_str()),
        (format!("shop.t{}", n - 1).as_str(), "shop.t0")
    );
}

/// fit's `TestWireSrc`: the source's connection through the real client to a fake server, a
/// result's columns and rows copied, none for a statement answered by OK, and errors once
/// closed or with nothing listening.
#[test]
fn wire_src() {
    static NET: OnceLock<Net> = OnceLock::new();
    let net = NET.get_or_init(|| Net::own().unwrap());
    let addr = serve_fake("8.4.3");
    let cfg = wire::Config {
        address: addr,
        user: "u".to_owned(),
        timeout: Duration::from_secs(30),
        ..wire::Config::default()
    };
    let ctx = Ctx::new();
    let mut c: Box<dyn SrcConn> = Box::new(wire::Conn::dial(net, cfg.clone(), &ctx).unwrap());
    assert_eq!(c.server_version(), "8.4.3");
    assert!(!c.is_mariadb());
    let rows = c.query_all("SELECT 'row'", &[]).unwrap();
    assert_eq!(rows, vec![vec![text("row")]]);
    // Again: the first rows were copies.
    assert_eq!(c.query_all("SELECT 'row'", &[]).unwrap(), rows);
    assert!(c.query_all("DO 1", &[]).unwrap().is_empty());
    c.exec("SET @x = 1").unwrap();
    c.close();
    assert!(c.query_all("SELECT 'row'", &[]).is_err());
    let bad = wire::Config {
        address: "127.0.0.1:1".to_owned(),
        ..cfg
    };
    assert!(wire::Conn::dial(net, bad, &ctx).is_err());
}

/// A server on loopback that logs a client in with `mysql_native_password` and answers every
/// command OK, but `SELECT 'row'` with a row (fit's `fakeServer`); it serves one connection.
pub(crate) fn serve_fake(version: &'static str) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        let Ok((mut c, _)) = l.accept() else { return };
        c.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let mut c2 = c.try_clone().unwrap();
        let mut write = |seq: u8, p: &[u8]| {
            let n = p.len();
            let mut b = vec![n as u8, (n >> 8) as u8, (n >> 16) as u8, seq];
            b.extend_from_slice(p);
            c.write_all(&b)
        };
        let caps: u32 =
            1 | 1 << 2 | 1 << 9 | 1 << 13 | 1 << 15 | 1 << 17 | 1 << 18 | 1 << 19 | 1 << 21;
        let scramble = b"abcdefghij0123456789";
        let mut g = vec![10];
        g.extend_from_slice(version.as_bytes());
        g.push(0);
        g.extend_from_slice(&7u32.to_le_bytes());
        g.extend_from_slice(&scramble[..8]);
        g.push(0);
        g.extend_from_slice(&((caps & 0xffff) as u16).to_le_bytes());
        g.push(45);
        g.extend_from_slice(&2u16.to_le_bytes());
        g.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
        g.push(21);
        g.extend_from_slice(&[0; 10]);
        g.extend_from_slice(&scramble[8..]);
        g.push(0);
        g.extend_from_slice(b"mysql_native_password");
        g.push(0);
        if write(0, &g).is_err() {
            return;
        }
        let mut read = move || -> Option<Vec<u8>> {
            let mut h = [0u8; 4];
            c2.read_exact(&mut h).ok()?;
            let n = usize::from(h[0]) | usize::from(h[1]) << 8 | usize::from(h[2]) << 16;
            let mut b = vec![0; n];
            c2.read_exact(&mut b).ok()?;
            Some(b)
        };
        if read().is_none() {
            return;
        }
        let ok = [0u8, 0, 0, 2, 0, 0, 0];
        let _ = write(2, &ok);
        while let Some(p) = read() {
            if p.is_empty() || p[0] == 1 {
                return;
            }
            if p[0] == 3 && &p[1..] == b"SELECT 'row'" {
                let lenenc = |mut b: Vec<u8>, v: &str| {
                    b.push(v.len() as u8);
                    b.extend_from_slice(v.as_bytes());
                    b
                };
                let mut col = lenenc(
                    lenenc(
                        lenenc(lenenc(lenenc(lenenc(Vec::new(), "def"), ""), ""), ""),
                        "c",
                    ),
                    "",
                );
                col.extend_from_slice(&[0x0c, 45, 0, 64, 0, 0, 0, 0xfd, 0, 0, 0, 0, 0]);
                let eof = [0xfe, 0, 0, 2, 0];
                let _ = write(1, &[1]);
                let _ = write(2, &col);
                let _ = write(3, &eof);
                let _ = write(4, &lenenc(Vec::new(), "row"));
                let _ = write(5, &eof);
                continue;
            }
            let _ = write(1, &ok);
        }
    });
    addr
}

/// A position's JSON, both ways, as fit's.
#[test]
fn positions() {
    let p = Position {
        gtids: format!("{UUID_A}:1-5"),
        file: "bin.000001".to_owned(),
        pos: 157,
        snapshot: None,
    };
    let j = p.marshal();
    assert_eq!(
        j,
        format!(r#"{{"gtids":"{UUID_A}:1-5","file":"bin.000001","pos":157}}"#)
    );
    assert_eq!(Position::parse(&j).unwrap(), p);
    assert_eq!(Position::default().marshal(), "{}");
    assert_eq!(
        Position {
            pos: 4,
            ..Position::default()
        }
        .marshal(),
        r#"{"pos":4}"#
    );
    assert!(Position::parse(r#"{"pos":"x"}"#).is_err());
    assert!(Position::parse(r#"{"pos":-1}"#).is_err());
    assert!(Position::parse("[]").is_err());
    let s = Position::parse(r#"{"file":"f","snapshot":{"table":"a.b"},"other":1}"#).unwrap();
    assert!(s.file == "f");
    assert_eq!(s.snapshot.as_ref().map(|s| s.table.as_str()), Some("a.b"));
    assert_eq!(s.marshal(), r#"{"file":"f","snapshot":{"table":"a.b"}}"#);
    // A snapshot's key kept compact, null as none, and a snapshot of the wrong type refused.
    let k = Position::parse(
        r#"{"file":"f","pos":4,"snapshot":{"key": {"map": {"id": {"int": 3}}}, "table":"a.b"}}"#,
    )
    .unwrap();
    assert_eq!(
        k.marshal(),
        r#"{"file":"f","pos":4,"snapshot":{"table":"a.b","key":{"map":{"id":{"int":3}}}}}"#
    );
    let n = Position::parse(r#"{"file":"f","snapshot":{"table":"","key":null}}"#).unwrap();
    assert_eq!(n.marshal(), r#"{"file":"f","snapshot":{"table":""}}"#);
    assert!(
        Position::parse(r#"{"file":"f","snapshot":null}"#)
            .unwrap()
            .snapshot
            .is_none()
    );
    assert!(Position::parse(r#"{"file":"f","snapshot":1}"#).is_err());
    assert!(Position::parse(r#"{"file":"f","snapshot":{"table":1}}"#).is_err());
}
