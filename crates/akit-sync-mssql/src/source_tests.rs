//! The source's tests against the fake (fit's `sync/mssql/source_test.go`, `cast_test.go`,
//! `edges_test.go` and `positions_test.go`, their source parts), and the chunks of a job.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::panic,
    clippy::type_complexity,
    clippy::cast_possible_truncation
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akit_config::sync::{MssqlAuth, MssqlEncrypt, MssqlSource as Params};
use akit_sync::{
    Chunker, Ctx, Date, Field, Op, Record, Registry, Run, Source, SourceLag, Stopped, Time,
};
use akit_sync::{Value as RValue, append_plain};

use crate::auth_tests::test_net;
use crate::snapshot::after;
use crate::source::{
    CAPTURE_START_WAIT, LogLevel, MssqlSource, NEED_SNAPSHOT, Position, Reader, SnapPos, check,
};
use crate::source::{cast_length, columns_of, lossy_collation, stopped};
use crate::source_fake::{
    DELETE, Fake, INSERT, UPDATE_AFTER, UPDATE_BEFORE, lsn_bytes, lsn_num, row2, start_time,
};
use crate::values::{Lsn, clock, param_of, value};
use crate::wire::{self, Column, TYPE_DATEN, Uuid, Value};

fn params(set: impl FnOnce(&mut Params)) -> Params {
    let mut p = Params::default();
    "sa".clone_into(&mut p.conn.username);
    "shop".clone_into(&mut p.conn.database);
    p.conn.encrypt = MssqlEncrypt::Off;
    set(&mut p);
    p
}

fn source(f: &Fake, set: impl FnOnce(&mut Params)) -> MssqlSource {
    MssqlSource::with_dialer(params(set), wire::Config::default(), f.dialer())
}

fn strs(s: &[&str]) -> Vec<String> {
    s.iter().map(|x| (*x).to_owned()).collect()
}

fn pos(lsn: &str) -> String {
    Position {
        lsn: Lsn(lsn.to_owned()),
        ..Position::default()
    }
    .marshal()
}

fn zero() -> String {
    pos(crate::values::ZERO_LSN)
}

fn lsn_of(n: u64) -> String {
    Lsn::of(&Value::Bytes(lsn_bytes(n))).0
}

/// Runs `s` on `ctx` from `from`, as a job when `once`, its records kept.
fn run_on(
    s: &MssqlSource,
    ctx: &Ctx,
    from: Option<String>,
    once: bool,
) -> (Vec<Record>, Result<(), String>) {
    let recs = Mutex::new(Vec::new());
    let emit = |r: Record| -> Result<(), Stopped> {
        recs.lock().unwrap().push(r);
        Ok(())
    };
    let run = Run::new(from, once, "p", &emit);
    let res = s.run(ctx, &run);
    (recs.into_inner().unwrap(), res)
}

/// A context cancelled after `d` at most.
fn deadline(d: Duration) -> Ctx {
    let ctx = Ctx::new();
    let c = ctx.clone();
    std::thread::spawn(move || {
        if !c.wait(d) {
            c.cancel();
        }
    });
    ctx
}

fn run(s: &MssqlSource, from: Option<String>, once: bool) -> (Vec<Record>, Result<(), String>) {
    let ctx = deadline(Duration::from_secs(10));
    let out = run_on(s, &ctx, from, once);
    ctx.cancel();
    out
}

/// Runs `s` with an emit that fails at its `after`-th call; `hook` runs before each.
fn run_failing(
    s: &MssqlSource,
    from: Option<String>,
    after: usize,
    hook: impl Fn(usize) + Sync,
) -> (usize, Result<(), String>) {
    let n = AtomicUsize::new(0);
    let emit = |_: Record| -> Result<(), Stopped> {
        let i = n.load(Ordering::SeqCst);
        hook(i);
        if i == after {
            return Err(Stopped);
        }
        n.fetch_add(1, Ordering::SeqCst);
        Ok(())
    };
    let run = Run::new(from, true, "p", &emit);
    let ctx = deadline(Duration::from_secs(10));
    let res = s.run(&ctx, &run);
    ctx.cancel();
    (n.load(Ordering::SeqCst), res)
}

/// Polls of `s` call `steps` in turn, and cancel the run at the poll after the last.
fn set_steps(s: &mut MssqlSource, steps: Vec<Box<dyn Fn() + Send + Sync>>) {
    let n = AtomicUsize::new(0);
    s.sleep = Arc::new(move |ctx: &Ctx, _| {
        let i = n.fetch_add(1, Ordering::SeqCst);
        match steps.get(i) {
            Some(f) => f(),
            None => ctx.cancel(),
        }
        if ctx.is_done() {
            Err(stopped())
        } else {
            Ok(())
        }
    });
}

/// Runs `s` from the LSN `at` until it fails, calling the n-th step at the n-th poll.
fn follow(
    s: &mut MssqlSource,
    at: &str,
    steps: Vec<Box<dyn Fn() + Send + Sync>>,
) -> (Vec<Record>, Result<(), String>) {
    set_steps(s, steps);
    run(s, Some(pos(at)), false)
}

fn plain(v: &RValue) -> String {
    let mut b = String::new();
    append_plain(&mut b, v).unwrap();
    b
}

/// A record as op ns key row tx flags, and its position.
fn rec_string(r: &Record) -> String {
    let op = r.op.unwrap();
    let row = if op == Op::Delete {
        &r.before
    } else {
        &r.after
    };
    let mut s = format!("{op} {} {} {}", r.namespace, plain(&r.key), plain(row));
    if op == Op::Update && !r.before.is_null() {
        s += &format!(" was {}", plain(&r.before));
    }
    if !r.tx.id.is_empty() {
        s += " tx";
    }
    if r.tx.first {
        s += " first";
    }
    if r.tx.last {
        s += " last";
    }
    if let Some(p) = &r.position {
        let p = Position::parse(p).unwrap();
        if let Some(sp) = &p.snapshot {
            s += &format!(
                " @snap {} {}",
                sp.table,
                sp.key.as_deref().unwrap_or("null")
            );
        } else if !p.lsn.is_empty() {
            s += &format!(" @{}", lsn_num(&Value::Bytes(p.lsn.bytes())));
        } else {
            s += &format!(" @v{}", p.version);
        }
    }
    s
}

#[track_caller]
fn check_recs(got: &[Record], want: &[&str]) {
    let g: Vec<String> = got.iter().map(rec_string).collect();
    assert_eq!(
        g.join("\n"),
        want.join("\n"),
        "records:\n{}\nwant:\n{}",
        g.join("\n"),
        want.join("\n")
    );
}

fn last_pos(recs: &[Record]) -> Option<String> {
    recs.last().and_then(|r| r.position.clone())
}

/// A table's snapshot in batches, then its changes: inserts, updates with the row before,
/// deletes, a key changed, a transaction of several rows, a DDL, an update before with no after.
#[test]
fn snapshot_then_changes() {
    let f = Fake::new();
    f.lock().tz = 60;
    let t = f.table("t", 3);
    let i = f.capture(&t, "dbo_t");
    let s = source(&f, |p| {
        p.tables = strs(&["dbo.t"]);
        p.batch_size = 2;
    });
    let (recs, res) = run(&s, None, true);
    res.unwrap();
    check_recs(
        &recs,
        &[
            r#"insert dbo.t {"id":1} {"id":1,"v":"r1"} @snap dbo.t {"map":{"id":{"int":1}}}"#,
            r#"insert dbo.t {"id":2} {"id":2,"v":"r2"} @snap dbo.t {"map":{"id":{"int":2}}}"#,
            r#"insert dbo.t {"id":3} {"id":3,"v":"r3"} @0"#,
        ],
    );
    let from = recs[2].position.clone();
    f.commit(&[(&i, INSERT, row2(4, "a"))]);
    let l = f.commit(&[
        (&i, UPDATE_BEFORE, row2(1, "r1")),
        (&i, UPDATE_AFTER, row2(1, "b")),
        (&i, DELETE, row2(2, "r2")),
        (&i, UPDATE_BEFORE, row2(3, "r3")),
        (&i, UPDATE_AFTER, row2(30, "r3")),
    ]);
    f.lock().ddls.extend([
        (l + 1, "t".to_owned(), "ALTER TABLE t ADD w int".to_owned()),
        (l + 1, "other".to_owned(), "x".to_owned()),
    ]);
    f.commit(&[(&i, UPDATE_BEFORE, row2(4, "a"))]);
    f.commit(&[(&i, UPDATE_AFTER, row2(4, "c"))]);
    let (recs, res) = run(&s, from, true);
    res.unwrap();
    check_recs(
        &recs,
        &[
            r#"insert dbo.t {"id":4} {"id":4,"v":"a"} @1"#,
            r#"update dbo.t {"id":1} {"id":1,"v":"b"} was {"id":1,"v":"r1"} tx first"#,
            r#"delete dbo.t {"id":2} {"id":2,"v":"r2"} tx"#,
            r#"update dbo.t {"id":30} {"id":30,"v":"r3"} was {"id":3,"v":"r3"} tx last @2"#,
            r#"ddl dbo.t null {"statement":"ALTER TABLE t ADD w int"}"#,
            r#"update dbo.t {"id":4} {"id":4,"v":"a"} @3"#,
            r#"update dbo.t {"id":4} {"id":4,"v":"c"} @4"#,
        ],
    );
    // The commit time is the server's, an hour east of UTC.
    assert_eq!(
        recs[0].commit_time,
        Some(Time::utc(start_time().secs - 3600 + 1, 0))
    );
    // Nothing after the end.
    let (more, res) = run(&s, last_pos(&recs), true);
    assert!(res.is_ok() && more.is_empty(), "{more:?} {res:?}");
    let txs = f.lock().txs.clone();
    assert_eq!(&txs[..2], &["begin SNAPSHOT", "commit"]);
}

/// A snapshot goes on from the checkpoint's key; a table without a key is read in one query.
#[test]
fn resume_snapshot() {
    let f = Fake::new();
    f.lock().snap_iso = false;
    let a = f.table("a", 4);
    f.capture(&a, "dbo_a");
    let b = f.table("b", 2);
    f.lock().tables.get_mut(&b).unwrap().pk.clear();
    f.capture(&b, "dbo_b");
    let s = source(&f, |p| p.batch_size = 3);
    let at = |key: &str| {
        Position {
            lsn: Lsn::zero(),
            snapshot: Some(SnapPos {
                table: "dbo.a".to_owned(),
                key: Some(key.to_owned()),
                added: false,
            }),
            ..Position::default()
        }
        .marshal()
    };
    let (recs, res) = run(&s, Some(at(r#"{"map":{"id":{"int":2}}}"#)), true);
    res.unwrap();
    check_recs(
        &recs,
        &[
            r#"insert dbo.a {"id":3} {"id":3,"v":"r3"} @snap dbo.a {"map":{"id":{"int":3}}}"#,
            r#"insert dbo.a {"id":4} {"id":4,"v":"r4"} @snap dbo.a {"map":{"id":{"int":4}}}"#,
            r#"insert dbo.b null {"id":1,"v":"r1"} @snap dbo.b null"#,
            r#"insert dbo.b null {"id":2,"v":"r2"} @0"#,
        ],
    );
    assert!(f.lock().txs.is_empty());
    // A key without the key's columns, or that is not a value's JSON.
    for key in [r#"{"x":1}"#, r#"{"int":1}"#] {
        let (_, res) = run(&s, Some(at(key)), true);
        assert!(res.is_err(), "{key}: no error");
    }
}

/// Windows of few transactions and rows: a window of too many rows is halved, a lone
/// transaction of too many is read in pages, an update's two rows never split.
#[test]
fn windows() {
    let f = Fake::new();
    let t = f.table("t", 0);
    let i = f.capture(&t, "dbo_t");
    let o = f.table("o", 0);
    let io = f.capture(&o, "dbo_o");
    f.commit(&[(&i, INSERT, row2(1, "a")), (&io, INSERT, row2(1, "x"))]);
    f.commit(&[(&i, INSERT, row2(2, "b"))]);
    let mut big: Vec<(&str, i64, Vec<Value>)> = (10..17)
        .map(|n| (i.as_str(), INSERT, row2(n, "big")))
        .collect();
    big.extend([
        (i.as_str(), UPDATE_BEFORE, row2(1, "a")),
        (i.as_str(), UPDATE_AFTER, row2(1, "A")),
        (io.as_str(), DELETE, row2(1, "x")),
    ]);
    f.commit(&big);
    f.commit(&[(&i, INSERT, row2(3, "c"))]);
    let s = source(&f, |p| {
        "never".clone_into(&mut p.snapshot);
        p.window_transactions = 3;
        p.window_rows = 3;
    });
    let (recs, res) = run(&s, Some(zero()), true);
    res.unwrap();
    check_recs(
        &recs,
        &[
            r#"insert dbo.t {"id":1} {"id":1,"v":"a"} tx first"#,
            r#"insert dbo.o {"id":1} {"id":1,"v":"x"} tx last @1"#,
            r#"insert dbo.t {"id":2} {"id":2,"v":"b"} @2"#,
            r#"delete dbo.o {"id":1} {"id":1,"v":"x"} tx first"#,
            r#"insert dbo.t {"id":10} {"id":10,"v":"big"} tx"#,
            r#"insert dbo.t {"id":11} {"id":11,"v":"big"} tx"#,
            r#"insert dbo.t {"id":12} {"id":12,"v":"big"} tx"#,
            r#"insert dbo.t {"id":13} {"id":13,"v":"big"} tx"#,
            r#"insert dbo.t {"id":14} {"id":14,"v":"big"} tx"#,
            r#"insert dbo.t {"id":15} {"id":15,"v":"big"} tx"#,
            r#"insert dbo.t {"id":16} {"id":16,"v":"big"} tx"#,
            r#"update dbo.t {"id":1} {"id":1,"v":"A"} was {"id":1,"v":"a"} tx last @3"#,
            r#"insert dbo.t {"id":3} {"id":3,"v":"c"} @4"#,
        ],
    );
}

/// A table's two capture instances, the older read up to the newer's start; a key from the
/// index CDC was enabled with.
#[test]
fn instances() {
    let f = Fake::new();
    let t = f.table("t", 0);
    f.lock().tables.get_mut(&t).unwrap().pk.clear();
    let old = f.capture(&t, "dbo_t");
    f.inst(&old, |i| "ux".clone_into(&mut i.index));
    f.commit(&[(&old, INSERT, row2(1, "a"))]);
    let nu = f.capture(&t, "dbo_t2");
    f.inst(&nu, |i| i.cols = strs(&["id"]));
    f.commit(&[
        (&old, INSERT, row2(2, "b")),
        (&nu, INSERT, vec![Value::Int(2)]),
    ]);
    let s = source(&f, |p| "never".clone_into(&mut p.snapshot));
    let (recs, res) = run(&s, Some(zero()), true);
    res.unwrap();
    check_recs(
        &recs,
        &[
            r#"insert dbo.t {"id":1} {"id":1,"v":"a"} @1"#,
            r#"insert dbo.t {"id":2} {"id":2} @2"#,
        ],
    );
}

/// Polls until changes come, picks up a table CDC begins to capture (reading it whole first),
/// and stops when its context ends.
#[test]
fn follows() {
    let f = Fake::new();
    let a = f.table("a", 1);
    let ia = f.capture(&a, "dbo_a");
    let mut s = source(&f, |p| p.tables = strs(&["dbo.*"]));
    let (f1, f2) = (f.clone(), f.clone());
    set_steps(
        &mut s,
        vec![
            Box::new(move || {
                f1.commit(&[(&ia, INSERT, row2(2, "b"))]);
            }),
            Box::new(move || {
                let b = f2.table("b", 2);
                let ib = f2.capture(&b, "dbo_b");
                f2.commit(&[(&ib, INSERT, row2(3, "c"))]);
            }),
        ],
    );
    let (recs, res) = run(&s, None, false);
    assert_eq!(res, Err(stopped()));
    check_recs(
        &recs,
        &[
            r#"insert dbo.a {"id":1} {"id":1,"v":"r1"} @0"#,
            r#"insert dbo.a {"id":2} {"id":2,"v":"b"} @1"#,
            r#"insert dbo.b {"id":1} {"id":1,"v":"r1"} @snap dbo.b {"map":{"id":{"int":1}}}"#,
            r#"insert dbo.b {"id":2} {"id":2,"v":"r2"} @snap dbo.b {"map":{"id":{"int":2}}}"#,
            r#"insert dbo.b {"id":3} {"id":3,"v":"c"} @2"#,
        ],
    );
    // b's snapshot is not read again from the last position.
    let (more, res) = run(&s, last_pos(&recs), true);
    assert!(res.is_ok() && more.is_empty(), "{more:?} {res:?}");
    // Resumed inside an added table's snapshot.
    let p = Position {
        lsn: Lsn(lsn_of(1)),
        since: Some(start_time()),
        snapshot: Some(SnapPos {
            added: true,
            ..SnapPos::default()
        }),
        ..Position::default()
    };
    let (recs, res) = run(&s, Some(p.marshal()), true);
    res.unwrap();
    check_recs(
        &recs,
        &[
            r#"insert dbo.b {"id":1} {"id":1,"v":"r1"} @snap dbo.b {"map":{"id":{"int":1}}}"#,
            r#"insert dbo.b {"id":2} {"id":2,"v":"r2"} @snap dbo.b {"map":{"id":{"int":2}}}"#,
            r#"insert dbo.b {"id":3} {"id":3,"v":"c"} @1"#,
            r#"insert dbo.b {"id":3} {"id":3,"v":"c"} @2"#,
        ],
    );
}

/// `snapshot` `never` starts from now, from zeros before CDC captured anything; `always` reads
/// the tables again.
#[test]
fn no_snapshot() {
    let f = Fake::new();
    let t = f.table("t", 2);
    let i = f.capture(&t, "dbo_t");
    let s = source(&f, |p| "never".clone_into(&mut p.snapshot));
    let (recs, res) = run(&s, None, true);
    assert!(res.is_ok() && recs.is_empty(), "{recs:?} {res:?}");
    f.commit(&[(&i, INSERT, row2(3, "c"))]);
    let s = source(&f, |p| "always".clone_into(&mut p.snapshot));
    let (recs, res) = run(&s, Some(zero()), true);
    assert!(res.is_ok() && recs.len() == 3, "{recs:?} {res:?}");
}

/// CDC's cleanup removed changes after the position: the instance's lowest LSN past the
/// transaction after it asks for a new snapshot; at that transaction, nothing was lost.
#[test]
fn cleaned_up() {
    let f = Fake::new();
    let t = f.table("t", 0);
    let i = f.capture(&t, "dbo_t");
    for n in 0..4 {
        f.commit(&[(&i, INSERT, row2(n, "a"))]);
    }
    f.inst(&i, |i| {
        i.start = 4;
        i.cleaned = true;
    });
    let s = source(&f, |_| {});
    let (_, res) = run(&s, Some(pos(&lsn_of(2))), true);
    let err = res.unwrap_err();
    assert!(
        err.contains(NEED_SNAPSHOT) && err.contains("dbo.t") && err.contains("dbo_t"),
        "{err}"
    );
    let (_, res) = run(&s, Some(pos(&lsn_of(3))), true);
    assert!(res.is_ok(), "{res:?}");
}

/// A fresh database: CDC's mapping keeps no transaction as old as the position (its capture job
/// replaced the row the position was), but the instance keeps every change after it: the source
/// resumes (decision 348).
#[test]
fn mapping_moved_on() {
    let f = Fake::new();
    let t = f.table("t", 0);
    let i = f.capture(&t, "dbo_t");
    f.commit(&[(&i, INSERT, row2(1, "a"))]);
    f.commit(&[(&i, INSERT, row2(2, "b"))]);
    f.lock().mapping.remove(0);
    let s = source(&f, |_| {});
    let (recs, res) = run(&s, Some(pos(&lsn_of(1))), true);
    assert!(res.is_ok() && recs.len() == 1, "{recs:?} {res:?}");
}

/// A table captured after the position starts past it from its making: nothing of it was lost,
/// the source resumes, with no mapping left at or before the position too; once a cleanup moved
/// its start past its making, it is refused.
#[test]
fn captured_after_the_position() {
    let f = Fake::new();
    let a = f.table("a", 0);
    let ia = f.capture(&a, "dbo_a");
    f.commit(&[(&ia, INSERT, row2(1, "a"))]);
    f.commit(&[(&ia, INSERT, row2(2, "b"))]);
    let b = f.table("b", 0);
    let ib = f.capture(&b, "dbo_b");
    f.commit(&[(&ib, INSERT, row2(1, "c"))]);
    f.commit(&[(&ib, INSERT, row2(2, "d"))]);
    let s = source(&f, |p| "never".clone_into(&mut p.snapshot));
    let (_, res) = run(&s, Some(pos(&lsn_of(1))), true);
    assert!(res.is_ok(), "{res:?}");
    f.lock().mapping.retain(|(l, _)| *l > 1);
    let (_, res) = run(&s, Some(pos(&lsn_of(1))), true);
    assert!(res.is_ok(), "{res:?}");
    // A start the mapping has no row of is no cleanup's low water mark.
    f.inst(&ib, |i| {
        i.start = 99;
        i.cleaned = true;
    });
    let (_, res) = run(&s, Some(pos(&lsn_of(1))), true);
    assert!(res.is_ok(), "{res:?}");
    f.inst(&ib, |i| i.start = 4);
    let (_, res) = run(&s, Some(pos(&lsn_of(1))), true);
    let err = res.unwrap_err();
    assert!(
        err.contains(NEED_SNAPSHOT) && err.contains("dbo_b"),
        "{err}"
    );
}

/// Until CDC's capture instances have begun, the source does not read where the changes are
/// (the capture job's row of `lsn_time_mapping` then goes when they begin); it waits for them,
/// and past CAPTURE_START_WAIT says why.
#[test]
fn capture_not_begun() {
    let f = Fake::new();
    let t = f.table("t", 2);
    f.capture(&t, "dbo_t");
    f.lock().unstarted = 3;
    let waits = Arc::new(AtomicUsize::new(0));
    let mut s = source(&f, |_| {});
    let w = waits.clone();
    s.sleep = Arc::new(move |_: &Ctx, _| {
        w.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    let (recs, res) = run(&s, None, true);
    res.unwrap();
    assert_eq!(recs.len(), 2, "{recs:?}");
    assert_eq!(waits.load(Ordering::SeqCst), 3);
    assert_eq!(f.lock().unstarted, 0);

    // They never begin: an error naming SQL Server Agent, after CAPTURE_START_WAIT.
    f.lock().unstarted = i64::MAX;
    waits.store(0, Ordering::SeqCst);
    let (_, res) = run(&s, None, true);
    let err = res.unwrap_err();
    assert!(err.contains("SQL Server Agent"), "{err}");
    let polls = CAPTURE_START_WAIT.as_millis() / s.p.poll_interval().as_millis();
    assert_eq!(waits.load(Ordering::SeqCst) as u128, polls - 1);

    // No capture instance at all: the start, not the capture job's own row.
    let f = Fake::new();
    f.lock().max = 7;
    let s = source(&f, |_| {});
    let emit = |_: Record| -> Result<(), Stopped> { Ok(()) };
    let run = Run::new(None, true, "p", &emit);
    let mut rd = Reader::new(&s, &run, f.dialer()(&Ctx::new()).unwrap());
    assert_eq!(rd.head(&Ctx::new()).unwrap().lsn, Lsn::zero());
    let t = f.table("t", 0);
    f.capture(&t, "dbo_t");
    assert_eq!(rd.head(&Ctx::new()).unwrap().lsn.0, lsn_of(7));
}

/// The connection test fails with the SQL that turns CDC or change tracking on.
#[test]
fn checks() {
    let f = Fake::new();
    let t = f.table("t", 0);
    f.capture(&t, "dbo_t");
    f.table("plain", 0);
    let ctx = Ctx::new();
    let cases: Vec<(Box<dyn Fn(&mut Params)>, Option<Box<dyn Fn()>>, &str)> = vec![
        (
            Box::new(|_| {}),
            Some(Box::new(|| f.lock().cdc = false)),
            "sp_cdc_enable_db",
        ),
        (
            Box::new(|p| p.tables = strs(&["dbo.plain", "dbo.t", "dbo.x*"])),
            Some(Box::new(|| f.lock().cdc = true)),
            "sp_cdc_enable_table @source_schema = N'dbo', @source_name = N'plain'",
        ),
        (
            Box::new(|p| p.tables = strs(&["dbo.x*"])),
            None,
            "no table to read",
        ),
        (
            Box::new(|p| "change_tracking".clone_into(&mut p.mode)),
            None,
            "CHANGE_TRACKING = ON",
        ),
        (
            Box::new(|p| {
                "change_tracking".clone_into(&mut p.mode);
                p.tables = strs(&["dbo.plain"]);
            }),
            Some(Box::new(|| f.lock().ct = true)),
            "ALTER TABLE [dbo].[plain] ENABLE CHANGE_TRACKING",
        ),
    ];
    for (set, setup, want) in cases {
        if let Some(s) = setup {
            s();
        }
        let s = source(&f, |p| set(p));
        let err = s.test(&ctx).unwrap_err();
        assert!(err.contains(want), "{err} want {want}");
    }
    let s = source(&f, |_| {});
    s.test(&ctx).unwrap();
    f.fail("dial", "refused");
    assert!(s.test(&ctx).is_err());
}

/// A snapshot then change tracking's changes: inserts, updates, deletes, a row inserted then
/// deleted before it is read.
#[test]
fn change_tracking() {
    let f = Fake::new();
    f.lock().ct = true;
    let t = f.table("t", 2);
    f.lock().tables.get_mut(&t).unwrap().ct = true;
    f.lock().ct_version = 5;
    let s = source(&f, |p| {
        "change_tracking".clone_into(&mut p.mode);
        p.batch_size = 2;
    });
    let (recs, res) = run(&s, None, true);
    res.unwrap();
    check_recs(
        &recs,
        &[
            r#"insert dbo.t {"id":1} {"id":1,"v":"r1"} @snap dbo.t {"map":{"id":{"int":1}}}"#,
            r#"insert dbo.t {"id":2} {"id":2,"v":"r2"} @v5"#,
        ],
    );
    f.ct_change(&t, "I", row2(3, "c"));
    f.ct_change(&t, "U", row2(1, "a"));
    f.ct_change(&t, "D", row2(2, "r2"));
    f.ct_change(&t, "I", row2(4, "d"));
    f.ct_change(&t, "D", row2(4, "d"));
    f.ct_change(&t, "I", row2(5, "e"));
    {
        let mut st = f.lock();
        let v = st.ct_version;
        st.tables
            .get_mut(&t)
            .unwrap()
            .ct_changes
            .insert(4, ("I".to_owned(), v));
    }
    let (recs, res) = run(&s, recs[1].position.clone(), true);
    res.unwrap();
    check_recs(
        &recs,
        &[
            r#"update dbo.t {"id":1} {"id":1,"v":"a"} tx first"#,
            r#"delete dbo.t {"id":2} null tx"#,
            r#"insert dbo.t {"id":3} {"id":3,"v":"c"} tx"#,
            r#"delete dbo.t {"id":4} null tx"#,
            r#"insert dbo.t {"id":5} {"id":5,"v":"e"} tx last @v11"#,
        ],
    );
    // A lone change is a transaction of its own.
    f.ct_change(&t, "U", row2(5, "E"));
    let (recs, res) = run(&s, recs[4].position.clone(), true);
    res.unwrap();
    check_recs(&recs, &[r#"update dbo.t {"id":5} {"id":5,"v":"E"} @v12"#]);
    // Changes cleaned up; a table without a primary key.
    f.ct_change(&t, "U", row2(5, "F"));
    f.lock().min_valid = 20;
    let (_, res) = run(&s, recs[0].position.clone(), true);
    assert!(res.unwrap_err().contains(NEED_SNAPSHOT));
    f.lock().min_valid = 0;
    f.lock().tables.get_mut(&t).unwrap().pk.clear();
    let (_, res) = run(&s, recs[0].position.clone(), true);
    assert!(res.unwrap_err().contains("no primary key"));
}

/// Change tracking polls until a change comes.
#[test]
fn change_tracking_follows() {
    let f = Fake::new();
    f.lock().ct = true;
    let t = f.table("t", 0);
    f.lock().tables.get_mut(&t).unwrap().ct = true;
    let mut s = source(&f, |p| {
        "change_tracking".clone_into(&mut p.mode);
        "never".clone_into(&mut p.snapshot);
    });
    let f1 = f.clone();
    set_steps(
        &mut s,
        vec![Box::new(move || f1.ct_change(&t, "I", row2(1, "a")))],
    );
    let (recs, res) = run(&s, None, false);
    assert_eq!(res, Err(stopped()));
    check_recs(&recs, &[r#"insert dbo.t {"id":1} {"id":1,"v":"a"} @v1"#]);
}

/// Each query's error fails the run.
#[test]
fn query_errors() {
    let snap_keys = [
        "dial",
        "SELECT is_cdc_enabled",
        "cdc.change_tables ct JOIN",
        "cdc.captured_columns",
        "FROM sys.indexes",
        "fn_cdc_get_max_lsn",
        "BEGIN",
        "COMMIT",
        "FROM [dbo].[t]",
    ];
    let stream_keys = [
        "fn_cdc_get_min_lsn",
        "lsn_time_mapping WHERE",
        "fn_cdc_get_all_changes_",
        "cdc.ddl_history",
        "SELECT capture_instance",
    ];
    for (i, k) in snap_keys.iter().chain(&stream_keys).enumerate() {
        let f = Fake::new();
        let t = f.table("t", 1);
        let inst = f.capture(&t, "dbo_t");
        f.inst(&inst, |i| "ux".clone_into(&mut i.index));
        f.commit(&[(&inst, INSERT, row2(2, "b"))]);
        f.fail(k, &format!("fake: {k}"));
        let s = source(&f, |p| p.poll_interval = Duration::from_millis(1));
        let from = (i >= snap_keys.len()).then(zero);
        let ctx = deadline(Duration::from_secs(5));
        let (_, res) = run_on(&s, &ctx, from, false);
        ctx.cancel();
        let err = res.unwrap_err();
        assert!(err.contains(&format!("fake: {k}")), "{k}: {err}");
    }
    for k in [
        "SELECT is_cdc_enabled",
        "sys.change_tracking_databases",
        "sys.change_tracking_tables",
        "FROM sys.columns",
        "CHANGE_TRACKING_CURRENT_VERSION",
        "CHANGE_TRACKING_MIN_VALID_VERSION",
        "CHANGETABLE",
        "FROM sys.indexes",
    ] {
        let f = Fake::new();
        f.lock().ct = true;
        let t = f.table("t", 1);
        f.lock().tables.get_mut(&t).unwrap().ct = true;
        f.ct_change(&t, "I", row2(2, "b"));
        f.fail(k, &format!("fake: {k}"));
        let s = source(&f, |p| {
            "change_tracking".clone_into(&mut p.mode);
            "never".clone_into(&mut p.snapshot);
        });
        let (_, res) = run(&s, Some(Position::default().marshal()), true);
        let err = res.unwrap_err();
        assert!(err.contains(&format!("fake: {k}")), "ct {k}: {err}");
    }
    // An emit that fails stops the run, wherever it is.
    for after in 0..4 {
        let f = Fake::new();
        let t = f.table("t", 2);
        let i = f.capture(&t, "dbo_t");
        f.commit(&[(&i, INSERT, row2(3, "c")), (&i, INSERT, row2(4, "d"))]);
        f.lock().ddls.push((1, "t".to_owned(), "x".to_owned()));
        let s = source(&f, |p| p.window_rows = 1);
        let (_, res) = run_failing(&s, None, after, |_| {});
        assert!(res.is_err(), "{after}: no error");
    }
    // Checkpoints that do not read.
    let f = Fake::new();
    let t = f.table("t", 0);
    f.capture(&t, "dbo_t");
    let s = source(&f, |_| {});
    for from in ["{", r#"{"lsn":"zz"}"#, r#"{"lsn":1}"#] {
        let (_, res) = run(&s, Some(from.to_owned()), true);
        assert!(res.is_err(), "{from}: no error");
    }
}

/// The params' checks.
#[test]
fn provision() {
    let bad: Vec<Box<dyn Fn(&mut Params)>> = vec![
        Box::new(|p| p.tables = strs(&["nodot"])),
        Box::new(|p| p.exclude = strs(&["a.[b"])),
        Box::new(|p| {
            p.keys.insert("t".to_owned(), strs(&["id"]));
        }),
        Box::new(|p| "nohost".clone_into(&mut p.conn.address)),
        Box::new(|p| "1bad".clone_into(&mut p.conn.password_env)),
        Box::new(|p| "AKIT_TEST_MSSQL_NONE_SET".clone_into(&mut p.conn.password_env)),
        Box::new(|p| "/nonexistent".clone_into(&mut p.conn.ca_file)),
        Box::new(|p| {
            p.conn.encrypt = MssqlEncrypt::On;
            "/nonexistent".clone_into(&mut p.conn.ca_file);
        }),
        Box::new(|p| {
            p.conn.encrypt = MssqlEncrypt::On;
            p.conn.ca_file = format!("{}/Cargo.toml", env!("CARGO_MANIFEST_DIR"));
        }),
        Box::new(|p| p.conn.username.clear()),
    ];
    for (i, set) in bad.iter().enumerate() {
        let p = params(|p| set(p));
        assert!(check(&p, &test_net()).is_err(), "{i}: no error");
        assert!(MssqlSource::new(&Registry::default(), &p).is_err(), "{i}");
    }
    // An NTLM login without its password (auth_tests has the rest of auth's).
    let p = params(|p| {
        p.conn.auth = Some(MssqlAuth {
            method: "ntlm".to_owned(),
            ..MssqlAuth::default()
        });
    });
    assert!(
        check(&p, &test_net())
            .unwrap_err()
            .contains("needs password_env")
    );
    // PATH is set wherever the tests run.
    let p = params(|p| {
        "PATH".clone_into(&mut p.conn.password_env);
        p.conn.encrypt = MssqlEncrypt::On;
        p.conn.timeout = Duration::from_secs(5);
        p.keys.insert("dbo.t".to_owned(), strs(&["a"]));
        p.exclude = strs(&["dbo.x"]);
        p.tables = strs(&["dbo.*"]);
    });
    let cfg = check(&p, &test_net()).unwrap();
    assert!(!cfg.password.is_empty() && cfg.timeout == Duration::from_secs(5));
    assert_eq!(cfg.encrypt, wire::Encrypt::On);
    let s = MssqlSource::new(&Registry::default(), &p).unwrap();
    assert!(!s.included("dbo.x") && s.included("dbo.y") && !s.included("sales.y"));
    assert!(s.chunker().is_some());
    // Nothing listens there.
    assert!(s.test(&Ctx::new()).is_err());
    // The wait between polls ends with the context.
    let ctx = Ctx::new();
    ctx.cancel();
    assert!((s.sleep)(&ctx, Duration::from_secs(3600)).is_err());
    assert!((s.sleep)(&Ctx::new(), Duration::from_millis(1)).is_ok());
}

/// Every type made a record's value, and back as a parameter.
#[test]
fn values() {
    let u = Uuid::parse("6F9619FF-8B86-D011-B42D-00C04FC964FF").unwrap();
    let at = Time::utc(1_767_323_045, 6);
    let col = |ty: u8, scale: u8| {
        let mut c = Column::new(ty, 0);
        c.scale = scale;
        c
    };
    for (c, v, want) in [
        (col(0, 0), Value::Null, "null"),
        (col(0, 0), Value::Int(-1), "-1"),
        (col(0, 0), Value::Bool(true), "true"),
        (col(0, 0), Value::F32(1.5), "1.5"),
        (col(0, 0), Value::F64(2.5), "2.5"),
        (col(0, 0), Value::Decimal("1.20".to_owned()), "1.20"),
        (
            col(TYPE_DATEN, 0),
            Value::DateTime(Time::utc(1_767_312_000, 0)),
            r#""2026-01-02""#,
        ),
        (
            col(0, 0),
            Value::DateTime(at),
            r#""2026-01-02T03:04:05.000000006Z""#,
        ),
        (
            col(0, 3),
            Value::Duration(13 * 3_600_000_000_000 + 5_000_000),
            r#""13:00:00.005""#,
        ),
        (
            col(0, 0),
            Value::Duration(3_600_000_000_000),
            r#""01:00:00""#,
        ),
        (
            col(0, 0),
            Value::Uuid(u),
            r#""6F9619FF-8B86-D011-B42D-00C04FC964FF""#,
        ),
        (col(0, 0), Value::String("s".to_owned()), r#""s""#),
        (col(0, 0), Value::Bytes(vec![1]), r#""AQ==""#),
    ] {
        assert_eq!(plain(&value(&c, v.clone())), want, "{v:?}");
    }
    assert_eq!(clock(-5, 2), "00:00:00.00");
    for (v, want) in [
        (RValue::Null, Value::Null),
        (RValue::Int(1), Value::Int(1)),
        (RValue::Bool(true), Value::Bool(true)),
        (RValue::Float(1.5), Value::F64(1.5)),
        (
            RValue::Decimal("1.5".to_owned()),
            Value::Decimal("1.5".to_owned()),
        ),
        (
            RValue::String("s".to_owned()),
            Value::String("s".to_owned()),
        ),
        (RValue::Bytes(vec![1]), Value::Bytes(vec![1])),
        (RValue::Time(at), Value::DateTime(at)),
    ] {
        assert_eq!(param_of(&v).value, want);
    }
    let d = param_of(&RValue::Date(Date::new(2026, 1, 2)));
    assert_eq!(d.ty, "date");
    assert_eq!(d.value, Value::DateTime(Time::utc(1_767_312_000, 0)));
    let l = Lsn("000000000000000000ff".to_owned());
    assert_eq!(l.next().0, "00000000000000000100");
    assert_eq!(l.next().prev(), l);
    assert!(Lsn::valid(&l.0) && !Lsn::valid("00") && !Lsn::valid("000000000000000000FF"));
    assert_eq!(crate::source::Table::default().created(), None);
    // A date key resumes with a date parameter.
    let key = RValue::Map(vec![Field::new("d", RValue::Date(Date::new(2026, 1, 2)))]);
    let (cond, args) = after("", &strs(&["d"]), &key).unwrap();
    assert_eq!(cond, "(([d] > @k1))");
    assert_eq!(
        (args[0].ty.as_str(), args[0].name.as_str()),
        ("date", "@k1")
    );
    // A composite key.
    let key = RValue::Map(vec![
        Field::new("a", RValue::Int(1)),
        Field::new("b", RValue::Int(2)),
    ]);
    let (cond, args) = after("t.", &strs(&["a", "b"]), &key).unwrap();
    assert_eq!(cond, "((t.[a] > @k1) OR (t.[a] = @k1 AND t.[b] > @k2))");
    assert_eq!(args.len(), 2);
    assert!(after("", &strs(&["x"]), &key).is_err());
}

/// The position's JSON, as fit's, read back.
#[test]
fn positions() {
    let p = Position {
        lsn: Lsn(lsn_of(1)),
        version: 0,
        since: Some(Time::utc(start_time().secs, 5_000)),
        snapshot: Some(SnapPos {
            table: "dbo.t".to_owned(),
            key: Some(r#"{"map":{"id":{"int":2}}}"#.to_owned()),
            added: true,
        }),
    };
    let j = p.marshal();
    assert_eq!(
        j,
        r#"{"lsn":"00000000000000000001","since":"2026-11-10T08:00:00.000005Z","snapshot":{"table":"dbo.t","key":{"map":{"id":{"int":2}}},"added":true}}"#
    );
    assert_eq!(Position::parse(&j).unwrap(), p);
    let start = Position {
        lsn: Lsn::zero(),
        snapshot: Some(SnapPos::default()),
        ..Position::default()
    };
    assert_eq!(
        start.marshal(),
        r#"{"lsn":"00000000000000000000","snapshot":{}}"#
    );
    assert_eq!(
        Position {
            version: 7,
            ..Position::default()
        }
        .marshal(),
        r#"{"version":7}"#
    );
    assert_eq!(
        Position::parse(r#"{"version":7,"other":1,"lsn":null}"#)
            .unwrap()
            .version,
        7
    );
    for bad in [
        r#"{"version":"x"}"#,
        r#"{"since":"x"}"#,
        "[]",
        r#"{"snapshot":{"table":1}}"#,
    ] {
        assert!(Position::parse(bad).is_err(), "{bad}");
    }
}

fn find_query(f: &Fake, pred: impl Fn(&str) -> bool) -> Vec<String> {
    f.lock()
        .queries
        .iter()
        .filter(|q| pred(q))
        .cloned()
        .collect()
}

/// The columns sys.columns says are of another code page are selected as nvarchar, under
/// their own names, in the snapshot, CDC's changes and change tracking's; the key's order and
/// conditions are on the table's own columns.
#[test]
fn casts() {
    let f = Fake::new();
    let t = f.table("t", 3);
    f.lock()
        .tables
        .get_mut(&t)
        .unwrap()
        .casts
        .insert("v".to_owned(), "20".to_owned());
    let i = f.capture(&t, "dbo_t");
    let s = source(&f, |p| {
        p.tables = strs(&["dbo.t"]);
        p.batch_size = 2;
    });
    let (recs, res) = run(&s, None, true);
    assert!(res.is_ok() && recs.len() == 3, "{recs:?} {res:?}");
    f.commit(&[(&i, INSERT, row2(4, "a"))]);
    run(&s, recs[2].position.clone(), true).1.unwrap();
    let snap = find_query(&f, |q| {
        q.starts_with("SELECT TOP (2) ") && q.contains("[id] > @k1")
    });
    assert_eq!(
        snap[0],
        "SELECT TOP (2) t.[id], CAST(t.[v] AS nvarchar(20)) AS [v] FROM [dbo].[t] AS t WHERE ((t.[id] > @k1)) ORDER BY t.[id]"
    );
    let changes = find_query(&f, |q| q.contains("fn_cdc_get_all_changes_"));
    assert!(changes[0].contains("__$operation, [id], CAST([v] AS nvarchar(20)) AS [v] FROM"));

    // Change tracking, the key cast too.
    let f = Fake::new();
    {
        let mut st = f.lock();
        st.cdc = false;
        st.ct = true;
    }
    let t = f.table("t", 1);
    {
        let mut st = f.lock();
        let tb = st.tables.get_mut(&t).unwrap();
        tb.ct = true;
        tb.casts.insert("id".to_owned(), "max".to_owned());
        tb.casts.insert("v".to_owned(), "max".to_owned());
    }
    f.ct_change(&t, "U", row2(1, "x"));
    let s = source(&f, |p| {
        "change_tracking".clone_into(&mut p.mode);
        "never".clone_into(&mut p.snapshot);
    });
    run(&s, Some(Position::default().marshal()), true)
        .1
        .unwrap();
    let ct = find_query(&f, |q| q.contains("CHANGETABLE"));
    assert!(!ct.is_empty());
    for q in ct {
        assert!(q.contains("ct.SYS_CHANGE_OPERATION, CAST(ct.[id] AS nvarchar(max)) AS [id], CAST(t.[id] AS nvarchar(max)) AS [id], CAST(t.[v] AS nvarchar(max)) AS [v] FROM"), "{q}");
        assert!(q.ends_with("ORDER BY ct.[id]"), "{q}");
    }
}

/// Names, lengths and lossy collations where there are.
#[test]
fn columns() {
    let s = |x: &str| Value::String(x.to_owned());
    let (cols, casts, lossy) = columns_of(&[
        vec![s("a"), Value::Null, Value::Null],
        vec![s("b"), s("10"), s("Latin1_General_CI_AS")],
        vec![s("c")],
    ]);
    assert_eq!(cols.join(","), "a,b,c");
    assert_eq!(casts.len(), 1);
    assert_eq!(casts["b"], "10");
    assert_eq!(lossy.len(), 1);
    assert_eq!(lossy["b"], "Latin1_General_CI_AS");
    assert!(
        cast_length("c.")
            .contains("COLLATIONPROPERTY(c.collation_name, 'CodePage') NOT IN (1252, 65001)")
    );
    let q = lossy_collation("sc.");
    assert!(q.contains("COLLATIONPROPERTY(sc.collation_name, 'CodePage') NOT IN (65001,"));
    assert!(q.contains("DATABASEPROPERTYEX(DB_NAME(), 'Collation')"));
    assert!(q.ends_with("THEN sc.collation_name END"));
}

/// A column read through CDC whose collation's code page is neither UTF-8's nor the database's
/// is warned of once per column in a run, at discovery and when a table is picked up later, and
/// in the connection test's warnings; a column CDC keeps, and change tracking, are not.
#[test]
fn lossy_collation_warned() {
    let f = Fake::new();
    "Chinese_PRC_CI_AS".clone_into(&mut f.lock().collation);
    let a = f.table("a", 1);
    {
        let mut st = f.lock();
        let t = st.tables.get_mut(&a).unwrap();
        t.lossy
            .insert("v".to_owned(), "Latin1_General_CI_AS".to_owned());
        t.lossy
            .insert("id".to_owned(), "Latin1_General_CI_AS".to_owned());
    }
    let ina = f.capture(&a, "dbo_a");
    let b = f.table("b", 1);
    f.capture(&b, "dbo_b");
    let msgs = Arc::new(Mutex::new(Vec::<String>::new()));
    let m = Arc::clone(&msgs);
    let mut s = source(&f, |p| {
        p.tables = strs(&["dbo.*"]);
        "never".clone_into(&mut p.snapshot);
    })
    .with_log(Arc::new(move |l, msg| {
        if l == LogLevel::Warn {
            m.lock().unwrap().push(msg.to_owned());
        }
    }));
    let count = |x: &str| {
        msgs.lock()
            .unwrap()
            .iter()
            .filter(|m| m.contains(x))
            .count()
    };

    let ws = s.test_warnings(&Ctx::new()).unwrap();
    assert_eq!(ws.len(), 2);
    assert!(ws[0].starts_with("the column id of dbo.a is of the collation Latin1_General_CI_AS, not the database's Chinese_PRC_CI_AS: "));
    assert!(ws[1].starts_with("the column v of dbo.a ") && ws[1].contains("reach the sinks as ?"));
    s.test(&Ctx::new()).unwrap();
    assert_eq!(count(""), 0, "a test logged");
    f.fail("dial", "fake: refused");
    assert!(s.test_warnings(&Ctx::new()).is_err());
    f.lock().fail.clear();
    f.fail("captured_columns", "fake: no columns");
    assert!(s.test(&Ctx::new()).unwrap_err().contains("no columns"));
    f.lock().fail.clear();

    // A run warns of each once, though the tables are found again; a table picked up later is
    // warned of then.
    let (f1, f2) = (f.clone(), f.clone());
    let a2 = a.clone();
    set_steps(
        &mut s,
        vec![
            Box::new(move || {
                let c = f1.table("c", 1);
                f1.lock()
                    .tables
                    .get_mut(&c)
                    .unwrap()
                    .lossy
                    .insert("v".to_owned(), "Japanese_CI_AS".to_owned());
                f1.capture(&c, "dbo_c");
            }),
            Box::new(move || {
                f2.capture(&a2, "dbo_a2");
            }),
            Box::new(|| {}),
        ],
    );
    f.commit(&[(&ina, INSERT, row2(2, "x"))]);
    let (_, res) = run(&s, None, false);
    assert_eq!(res, Err(stopped()));
    assert_eq!(count("the column v of dbo.a "), 1);
    assert_eq!(count("the column id of dbo.a "), 1);
    assert_eq!(
        count("the column v of dbo.c is of the collation Japanese_CI_AS"),
        1
    );
    assert_eq!(count("dbo.b"), 0);
    assert_eq!(
        count("sync mssql: the column"),
        3,
        "{:?}",
        msgs.lock().unwrap()
    );

    // Change tracking reads the rows themselves.
    let f = Fake::new();
    {
        let mut st = f.lock();
        st.cdc = false;
        st.ct = true;
    }
    let t = f.table("t", 1);
    {
        let mut st = f.lock();
        let tb = st.tables.get_mut(&t).unwrap();
        tb.ct = true;
        tb.lossy
            .insert("v".to_owned(), "Latin1_General_CI_AS".to_owned());
    }
    let s = source(&f, |p| "change_tracking".clone_into(&mut p.mode));
    assert!(s.test_warnings(&Ctx::new()).unwrap().is_empty());
}

/// A capture instance dropped before its changes were read fails asking for a snapshot, found
/// by its query failing or by the capture instances changing while caught up; a dropped
/// instance a remaining one covers, or a table no longer captured, goes on.
#[test]
fn dropped_instance() {
    let lsn1 = lsn_of(1);
    // Read.
    {
        let f = Fake::new();
        let t = f.table("t", 0);
        let old = f.capture(&t, "dbo_t");
        f.commit(&[(&old, INSERT, row2(1, "a"))]);
        let mut s = source(&f, |_| {});
        let g = f.clone();
        let (_, res) = follow(
            &mut s,
            &lsn1,
            vec![Box::new(move || {
                g.commit(&[(&old, INSERT, row2(2, "b"))]);
                let nu = g.capture(&t, "dbo_t2");
                g.commit(&[(&old, INSERT, row2(3, "c")), (&nu, INSERT, row2(3, "c"))]);
                g.drop_inst(&old);
            })],
        );
        let err = res.unwrap_err();
        assert!(
            err.contains(NEED_SNAPSHOT) && err.contains("dbo_t of dbo.t was dropped"),
            "{err}"
        );
    }
    // Caught up.
    {
        let f = Fake::new();
        let t = f.table("t", 0);
        let old = f.capture(&t, "dbo_t");
        f.commit(&[(&old, INSERT, row2(1, "a"))]);
        let mut s = source(&f, |_| {});
        let g = f.clone();
        let (_, res) = follow(
            &mut s,
            &lsn1,
            vec![Box::new(move || {
                // The newer instance starts past changes not yet in lsn_time_mapping.
                let nu = g.capture(&t, "dbo_t2");
                g.inst(&nu, |i| i.start += 2);
                g.drop_inst(&old);
            })],
        );
        assert!(res.unwrap_err().contains(NEED_SNAPSHOT));
    }
    // Covered.
    {
        let f = Fake::new();
        let t = f.table("t", 0);
        let old = f.capture(&t, "dbo_t");
        f.commit(&[(&old, INSERT, row2(1, "a"))]);
        let mut s = source(&f, |_| {});
        // The newer instance starts right after the position: dropping the older loses
        // nothing, and the read's failure is the error.
        let (g, t1) = (f.clone(), t.clone());
        let (_, res) = follow(
            &mut s,
            &lsn1,
            vec![Box::new(move || {
                let nu = g.capture(&t1, "dbo_t2");
                g.commit(&[(&old, INSERT, row2(2, "b")), (&nu, INSERT, row2(2, "b"))]);
                g.drop_inst(&old);
            })],
        );
        let err = res.unwrap_err();
        assert!(
            !err.contains(NEED_SNAPSHOT) && err.contains("invalid object name"),
            "{err}"
        );
        // Found while caught up, it goes on with the newer instance.
        let (g1, g2) = (f.clone(), f.clone());
        let (recs, res) = follow(
            &mut s,
            &lsn_of(2),
            vec![
                Box::new(move || {
                    g1.capture(&t, "dbo_t3");
                    let first = g1.lock().instances[0].name.clone();
                    g1.drop_inst(&first);
                }),
                Box::new(move || {
                    let first = g2.lock().instances[0].name.clone();
                    g2.commit(&[(&first, INSERT, row2(3, "c"))]);
                }),
            ],
        );
        assert_eq!(res, Err(stopped()));
        check_recs(&recs, &[r#"insert dbo.t {"id":3} {"id":3,"v":"c"} @3"#]);
    }
    // Uncaptured.
    {
        let f = Fake::new();
        let (a, b) = (f.table("a", 0), f.table("b", 0));
        let (ia, ib) = (f.capture(&a, "dbo_a"), f.capture(&b, "dbo_b"));
        f.commit(&[(&ia, INSERT, row2(1, "a"))]);
        let mut s = source(&f, |_| {});
        // b is no longer captured: logged, and a goes on.
        let (g1, g2, ia2) = (f.clone(), f.clone(), ia.clone());
        let (recs, res) = follow(
            &mut s,
            &lsn1,
            vec![
                Box::new(move || g1.drop_inst(&ib)),
                Box::new(move || {
                    g2.commit(&[(&ia2, INSERT, row2(2, "b"))]);
                }),
            ],
        );
        assert_eq!(res, Err(stopped()));
        check_recs(&recs, &[r#"insert dbo.a {"id":2} {"id":2,"v":"b"} @2"#]);
        // A failing read whose instances changed and cannot be found again is its own error.
        f.fail("FROM cdc.change_tables ct JOIN", "fake: down");
        f.lock()
            .skip
            .insert("FROM cdc.change_tables ct JOIN".to_owned(), 1);
        let g = f.clone();
        let (_, res) = follow(
            &mut s,
            &lsn_of(2),
            vec![Box::new(move || {
                let nb = g.capture(&b, "dbo_b2");
                g.commit(&[(&ia, INSERT, row2(3, "c")), (&nb, INSERT, row2(3, "c"))]);
                g.drop_inst(&ia);
            })],
        );
        let err = res.unwrap_err();
        assert!(err.contains("invalid object name"), "{err}");
    }
}

fn rich_fake() -> (Fake, String) {
    let f = Fake::new();
    let t = f.table("t", 2);
    let i = f.capture(&t, "dbo_t");
    (f, i)
}

fn rich_changes(f: &Fake, i: &str) {
    f.commit(&[(i, INSERT, row2(3, "c")), (i, INSERT, row2(4, "d"))]);
    let max = f.lock().max;
    f.lock().ddls.push((max, "t".to_owned(), "x".to_owned()));
    f.commit(&[
        (i, UPDATE_BEFORE, row2(3, "c")),
        (i, UPDATE_AFTER, row2(3, "C")),
        (i, DELETE, row2(4, "d")),
    ]);
    f.commit(&[(i, INSERT, row2(5, "e"))]);
}

/// An emit's error stops the run at each record, in a window and in a lone transaction's pages,
/// and with change tracking.
#[test]
fn emit_errors() {
    for rows in [1000, 1] {
        for after in 0..12 {
            let (f, i) = rich_fake();
            let s = source(&f, |p| p.window_rows = rows);
            let (n, res) = run_failing(&s, None, after, |n| {
                if n == 2 && f.lock().max == 0 {
                    rich_changes(&f, &i);
                }
            });
            assert!(res.is_err() || after >= n, "{rows} {after}: no error");
        }
    }
    for after in 0..4 {
        let f = Fake::new();
        f.lock().ct = true;
        let t = f.table("t", 0);
        f.lock().tables.get_mut(&t).unwrap().ct = true;
        f.ct_change(&t, "I", row2(1, "a"));
        f.ct_change(&t, "I", row2(2, "b"));
        let s = source(&f, |p| {
            "change_tracking".clone_into(&mut p.mode);
            "never".clone_into(&mut p.snapshot);
        });
        let (_, res) = run_failing(&s, Some(Position::default().marshal()), after, |_| {});
        assert!(res.is_err() || after >= 2, "{after}: no error");
    }
}

/// Queries failing after their first calls.
#[test]
fn later_errors() {
    for (key, skip, once, mode) in [
        ("fn_cdc_get_max_lsn", 1, true, ""),
        ("fn_cdc_get_max_lsn", 1, false, ""),
        ("fn_cdc_get_max_lsn", 2, true, ""),
        ("SELECT capture_instance", 1, false, ""),
        ("fn_cdc_get_all_changes_", 1, true, ""),
        (
            "CHANGE_TRACKING_CURRENT_VERSION",
            1,
            true,
            "change_tracking",
        ),
        (
            "CHANGE_TRACKING_CURRENT_VERSION",
            1,
            false,
            "change_tracking",
        ),
    ] {
        let (f, i) = rich_fake();
        f.lock().ct = true;
        f.lock().tables.get_mut("dbo.t").unwrap().ct = true;
        rich_changes(&f, &i);
        f.ct_change("dbo.t", "I", row2(9, "z"));
        f.fail(key, &format!("fake: {key}"));
        f.lock().skip.insert(key.to_owned(), skip);
        let s = source(&f, |p| {
            p.window_rows = 1;
            "never".clone_into(&mut p.snapshot);
            mode.clone_into(&mut p.mode);
        });
        let from = if mode.is_empty() {
            zero()
        } else {
            Position::default().marshal()
        };
        let ctx = deadline(Duration::from_secs(5));
        let (_, res) = run_on(&s, &ctx, Some(from), once);
        ctx.cancel();
        let err = res.unwrap_err();
        assert!(err.contains("fake: "), "{key}: {err}");
    }
    // Finding the tables again fails; so does an added table's snapshot.
    for key in ["SELECT is_cdc_enabled", "FROM [dbo].[b]"] {
        let f = Fake::new();
        let a = f.table("a", 0);
        f.capture(&a, "dbo_a");
        let mut s = source(&f, |p| "never".clone_into(&mut p.snapshot));
        let g = f.clone();
        set_steps(
            &mut s,
            vec![Box::new(move || {
                {
                    let mut st = g.lock();
                    st.now = Time::utc(st.now.secs + 60, 0);
                }
                let b = g.table("b", 1);
                g.capture(&b, "dbo_b");
                g.fail(key, "fake: rediscover");
            })],
        );
        let now = f.lock().now;
        let from = Position {
            lsn: Lsn::zero(),
            since: Some(now),
            ..Position::default()
        };
        let (_, res) = run(&s, Some(from.marshal()), false);
        let err = res.unwrap_err();
        assert!(err.contains("rediscover"), "{key}: {err}");
    }
}

/// A job stops at the highest LSN there was when it started, changes committed while it reads
/// left to the next run.
#[test]
fn job_end() {
    let (f, i) = rich_fake();
    let s = source(&f, |p| "never".clone_into(&mut p.snapshot));
    f.commit(&[(&i, INSERT, row2(7, "g"))]);
    let n = AtomicUsize::new(0);
    let emit = |_: Record| -> Result<(), Stopped> {
        let k = n.fetch_add(1, Ordering::SeqCst) + 1;
        f.commit(&[(&i, INSERT, row2(100 + k as i64, "late"))]);
        Ok(())
    };
    let run = Run::new(Some(zero()), true, "p", &emit);
    s.run(&Ctx::new(), &run).unwrap();
    assert_eq!(n.load(Ordering::SeqCst), 1);
}

/// The keys param, a key column CDC does not capture, a snapshot resumed past its first tables,
/// an instance younger than the head, no row in sys.databases, a tracked table left out.
#[test]
fn keys_and_tables() {
    let f = Fake::new();
    let a = f.table("a", 2);
    f.capture(&a, "dbo_a");
    let b = f.table("b", 2);
    let ib = f.capture(&b, "dbo_b");
    let later = Time::utc(f.lock().now.secs + 3600, 0);
    f.inst(&ib, |i| i.created = later);
    let s = source(&f, |p| {
        p.keys.insert("dbo.a".to_owned(), strs(&["v"]));
        p.keys.insert("dbo.b".to_owned(), strs(&["missing"]));
    });
    let (recs, res) = run(&s, None, true);
    res.unwrap();
    check_recs(
        &recs,
        &[
            r#"insert dbo.a {"v":"r1"} {"id":1,"v":"r1"} @snap dbo.a {"map":{"v":"r1"}}"#,
            r#"insert dbo.a {"v":"r2"} {"id":2,"v":"r2"} @snap dbo.a {"map":{"v":"r2"}}"#,
            r#"insert dbo.b null {"id":1,"v":"r1"} @snap dbo.b null"#,
            r#"insert dbo.b null {"id":2,"v":"r2"} @0"#,
        ],
    );
    // The head's time moved to the young instance's.
    assert!(recs[3].position.as_ref().unwrap().contains("09:00"));
    let from = Position {
        lsn: Lsn::zero(),
        snapshot: Some(SnapPos {
            table: "dbo.b".to_owned(),
            ..SnapPos::default()
        }),
        ..Position::default()
    };
    let (recs, res) = run(&s, Some(from.marshal()), true);
    assert!(res.is_ok() && recs.len() == 2, "{recs:?} {res:?}");
    f.lock().no_db = true;
    let (_, res) = run(&s, None, true);
    assert!(res.unwrap_err().contains("sys.databases"));

    let g = Fake::new();
    g.lock().ct = true;
    for name in ["in", "out"] {
        let ns = g.table(name, 0);
        g.lock().tables.get_mut(&ns).unwrap().ct = true;
    }
    g.ct_change("dbo.out", "I", row2(1, "x"));
    let s = source(&g, |p| {
        "change_tracking".clone_into(&mut p.mode);
        "never".clone_into(&mut p.snapshot);
        p.exclude = strs(&["dbo.out"]);
    });
    let (recs, res) = run(&s, Some(Position::default().marshal()), true);
    assert!(res.is_ok() && recs.is_empty(), "{recs:?} {res:?}");
}

/// A job's snapshot in chunks of key ranges, each read alone and resumed inside; a table without
/// a key one chunk; none with `snapshot` `never`.
#[test]
fn chunks() {
    let f = Fake::new();
    let t = f.table("t", 5);
    f.capture(&t, "dbo_t");
    let u = f.table("u", 2);
    f.lock().tables.get_mut(&u).unwrap().pk.clear();
    f.capture(&u, "dbo_u");
    let mut s = source(&f, |_| {});
    s.chunk_rows = 2;
    let ctx = Ctx::new();
    let plan = s.chunks(&ctx).unwrap();
    let k = |n: i64| format!(r#"{{"map":{{"id":{{"int":{n}}}}}}}"#);
    let got: Vec<(String, Option<String>, Option<String>, i64)> = plan
        .iter()
        .map(|c| (c.namespace.clone(), c.lo.clone(), c.hi.clone(), c.rows))
        .collect();
    assert_eq!(
        got,
        vec![
            ("dbo.t".to_owned(), None, Some(k(3)), 2),
            ("dbo.t".to_owned(), Some(k(3)), Some(k(5)), 2),
            ("dbo.t".to_owned(), Some(k(5)), None, 1),
            ("dbo.u".to_owned(), None, None, 2),
        ]
    );
    let read = |c: &akit_sync::Chunk, from: Option<&str>| {
        let mut recs = Vec::new();
        s.read_chunk(&ctx, c, from, &mut |r| {
            recs.push(r);
            Ok(())
        })
        .unwrap();
        recs
    };
    let ids = |recs: &[Record]| -> Vec<String> { recs.iter().map(|r| plain(&r.key)).collect() };
    assert_eq!(ids(&read(&plan[0], None)), [r#"{"id":1}"#, r#"{"id":2}"#]);
    let second = read(&plan[1], None);
    assert_eq!(ids(&second), [r#"{"id":3}"#, r#"{"id":4}"#]);
    assert_eq!(
        second[0].position.as_deref(),
        Some(r#"{"table":"dbo.t","key":{"map":{"id":{"int":3}}}}"#)
    );
    assert_eq!(
        ids(&read(&plan[1], second[0].position.as_deref())),
        [r#"{"id":4}"#]
    );
    assert_eq!(ids(&read(&plan[2], None)), [r#"{"id":5}"#]);
    assert_eq!(read(&plan[3], None).len(), 2);
    // A table no longer read, a bound that is not a key, an emit that stops.
    let gone = akit_sync::Chunk {
        namespace: "dbo.gone".to_owned(),
        ..akit_sync::Chunk::default()
    };
    assert!(s.read_chunk(&ctx, &gone, None, &mut |_| Ok(())).is_err());
    let bad = akit_sync::Chunk {
        lo: Some("{".to_owned()),
        ..plan[0].clone()
    };
    assert!(s.read_chunk(&ctx, &bad, None, &mut |_| Ok(())).is_err());
    assert!(
        s.read_chunk(&ctx, &plan[0], Some("{"), &mut |_| Ok(()))
            .is_err()
    );
    assert!(
        s.read_chunk(&ctx, &plan[0], None, &mut |_| Err(Stopped))
            .is_err()
    );
    let s = source(&f, |p| "never".clone_into(&mut p.snapshot));
    assert!(s.chunks(&ctx).unwrap().is_empty());
    f.fail("dial", "fake: down");
    let s = source(&f, |_| {});
    assert!(s.chunks(&ctx).is_err());
}

/// A server time without a datetime is none; the reader's commit times are moved by the
/// server's offset.
#[test]
fn server_times() {
    let f = Fake::new();
    let s = source(&f, |_| {});
    let emit = |_: Record| -> Result<(), Stopped> { Ok(()) };
    let run = Run::new(None, true, "p", &emit);
    let mut rd = Reader::new(&s, &run, f.dialer()(&Ctx::new()).unwrap());
    assert_eq!(rd.server_time(Some(&Value::String("x".to_owned()))), None);
    rd.srv.offset = 3600;
    assert_eq!(
        rd.server_time(Some(&Value::DateTime(Time::utc(7200, 0)))),
        Some(Time::utc(3600, 0))
    );
}

/// Queries through the client against a server that answers them in TDS (fit's `TestWireConn`).
#[test]
fn wire_conn() {
    use std::io::{Read, Write};
    let ln = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap().to_string();
    let server = std::thread::spawn(move || {
        let Ok((mut nc, _)) = ln.accept() else {
            return;
        };
        let mut rd = nc.try_clone().unwrap();
        let mut send = |b: &[u8]| {
            let mut h = vec![4u8, 1, 0, 0, 0, 0, 1, 0];
            h[2..4].copy_from_slice(&((b.len() + 8) as u16).to_be_bytes());
            h.extend_from_slice(b);
            let _ = nc.write_all(&h);
        };
        let mut read = move || -> u8 {
            let mut h = [0u8; 8];
            if rd.read_exact(&mut h).is_err() {
                return 0;
            }
            let n = u16::from_be_bytes([h[2], h[3]]) as usize - 8;
            let mut b = vec![0u8; n];
            if rd.read_exact(&mut b).is_err() {
                return 0;
            }
            h[0]
        };
        let done = |status: u8, n: u8| vec![0xfd, status, 0, 0xc1, 0, n, 0, 0, 0, 0, 0, 0, 0];
        read();
        send(&[0, 0, 11, 0, 6, 1, 0, 17, 0, 1, 0xff, 16, 0, 0, 0, 0, 0, 2]);
        read();
        let mut login = vec![0xad, 10, 0, 1, 0x74, 0, 0, 4, 0, 16, 0, 0, 0];
        login.extend(done(0, 0));
        send(&login);
        let mut result = vec![
            0x81, 1, 0, 0, 0, 0, 0, 0, 0, 0x26, 4, 1, b'n', 0, 0xd1, 4, 7, 0, 0, 0, 0xd1, 4, 8, 0,
            0, 0,
        ];
        result.extend(done(0x10, 2));
        loop {
            match read() {
                0 => return,
                6 => send(&done(0x20, 0)),
                _ => send(&result),
            }
        }
    });
    let cfg = wire::Config {
        address: addr,
        user: "sa".to_owned(),
        encrypt: wire::Encrypt::Off,
        timeout: Duration::from_secs(5),
        ..wire::Config::default()
    };
    let net = crate::conn::net(&Registry::default()).unwrap();
    let ctx = Ctx::new();
    let conn = crate::conn::dial(&net, &cfg, &ctx).unwrap();
    let mut c: Box<dyn crate::source::Db> = Box::new(conn);
    let mut got = Vec::new();
    c.each(&ctx, "SELECT n", &[], &mut |_, v| {
        got.push(v[0].clone());
        Ok(())
    })
    .unwrap();
    assert_eq!(got, [Value::Int(7), Value::Int(8)]);
    let err = c.each(&ctx, "SELECT n", &[], &mut |_, _| Err("enough".to_owned()));
    assert_eq!(err, Err("enough".to_owned()));
    let (cols, rows) = c.query_all(&ctx, "SELECT n", &[]).unwrap();
    assert_eq!((cols.len(), rows.len()), (1, 2));
    c.begin(&ctx, "SNAPSHOT").unwrap_err();
    drop(c);
    server.join().unwrap();
}

/// What a run handed its pipeline's hooks: the starts it saved, its position-only records'
/// positions, its lags as `behind unit`.
#[derive(Debug, Default)]
struct Hooks {
    starts: Vec<String>,
    positions: Vec<Position>,
    lags: Vec<String>,
}

/// Runs `s` from `from`, as a job when `once`, with the pipeline's hooks, which keep what they
/// are handed (every position-only record: the pipeline's gate is not here).
fn run_hooked(
    s: &MssqlSource,
    from: Option<String>,
    once: bool,
) -> (Vec<Record>, Hooks, Result<(), String>) {
    let recs = Mutex::new(Vec::new());
    let hooks = Mutex::new(Hooks::default());
    let emit = |r: Record| -> Result<(), Stopped> {
        recs.lock().unwrap().push(r);
        Ok(())
    };
    let start = |p: &str| -> Result<(), String> {
        hooks.lock().unwrap().starts.push(p.to_owned());
        Ok(())
    };
    let positions = |f: &mut dyn FnMut() -> String| -> Result<(), Stopped> {
        let p = Position::parse(&f()).unwrap();
        hooks.lock().unwrap().positions.push(p);
        Ok(())
    };
    let lag = |l: SourceLag| {
        hooks
            .lock()
            .unwrap()
            .lags
            .push(format!("{} {}", l.behind, l.unit));
    };
    let run = Run::new(from, once, "p", &emit)
        .with_start(&start)
        .with_positions(&positions)
        .with_lag(&lag);
    let ctx = deadline(Duration::from_secs(10));
    let res = s.run(&ctx, &run);
    ctx.cancel();
    (recs.into_inner().unwrap(), hooks.into_inner().unwrap(), res)
}

/// The start the source saves before its first record (akit-sync's `save_start`; fit's
/// `TestFollow` and `TestErrors`, their start parts): the changes' start with the snapshot not
/// begun, or with none the changes' start. A run of an empty snapshot (or of none) killed
/// before its first record starts again from it and reads the change made while it was down,
/// which a start from the server's now skips. None is saved over a checkpoint; a start that
/// cannot be saved fails the run before any record.
#[test]
fn saved_start() {
    for mode in ["initial", "never"] {
        let f = Fake::new();
        let t = f.table("t", 0);
        let i = f.capture(&t, "dbo_t");
        f.commit(&[]);
        let mut s = source(&f, |p| mode.clone_into(&mut p.snapshot));
        // Killed at its first poll, with nothing read.
        set_steps(&mut s, Vec::new());
        let (recs, hooks, res) = run_hooked(&s, None, false);
        assert_eq!(res, Err(stopped()), "{mode}");
        assert!(recs.is_empty(), "{mode}: {recs:?}");
        assert_eq!(hooks.starts.len(), 1, "{mode}: {hooks:?}");
        let saved = hooks.starts[0].clone();
        let p = Position::parse(&saved).unwrap();
        assert_eq!(p.lsn, Lsn(lsn_of(1)), "{mode}: {saved}");
        assert!(p.since.is_some(), "{mode}: {saved}");
        if mode == "initial" {
            assert!(saved.contains(r#""snapshot":{}"#), "{saved}");
        } else {
            assert_eq!(p.snapshot, None, "{saved}");
        }
        // A change made while the run was down; the server's now is past it.
        f.commit(&[(&i, INSERT, row2(1, "a"))]);
        let (recs, hooks, res) = run_hooked(&s, Some(saved), true);
        res.unwrap();
        assert!(
            hooks.starts.is_empty(),
            "{mode}: a start saved over a checkpoint"
        );
        let change = r#"insert dbo.t {"id":1} {"id":1,"v":"a"} @2"#;
        if mode == "initial" {
            // The snapshot read again, then the changes from the start saved.
            check_recs(
                &recs,
                &[r#"insert dbo.t {"id":1} {"id":1,"v":"a"} @1"#, change],
            );
        } else {
            check_recs(&recs, &[change]);
            // From the server's now, the change is lost.
            let (recs, _, res) = run_hooked(&s, None, true);
            assert!(res.is_ok() && recs.is_empty(), "{recs:?} {res:?}");
        }
    }
    // Change tracking's start is its version.
    let f = Fake::new();
    f.lock().ct = true;
    let t = f.table("t", 0);
    f.lock().tables.get_mut(&t).unwrap().ct = true;
    f.ct_change(&t, "I", row2(1, "a"));
    let s = source(&f, |p| {
        "change_tracking".clone_into(&mut p.mode);
        "never".clone_into(&mut p.snapshot);
    });
    let (_, hooks, res) = run_hooked(&s, None, true);
    res.unwrap();
    assert_eq!(hooks.starts.len(), 1, "{hooks:?}");
    assert_eq!(Position::parse(&hooks.starts[0]).unwrap().version, 1);
    // A start that cannot be saved.
    let f = Fake::new();
    let t = f.table("t", 1);
    f.capture(&t, "dbo_t");
    for mode in ["initial", "never"] {
        let s = source(&f, |p| mode.clone_into(&mut p.snapshot));
        let n = AtomicUsize::new(0);
        let emit = |_: Record| -> Result<(), Stopped> {
            n.fetch_add(1, Ordering::SeqCst);
            Ok(())
        };
        let save = |_: &str| Err("saving the source's start as the checkpoint: no disk".to_owned());
        let res = s.run(
            &deadline(Duration::from_secs(10)),
            &Run::new(None, false, "p", &emit).with_start(&save),
        );
        assert!(res.unwrap_err().contains("no disk"), "{mode}");
        assert_eq!(n.load(Ordering::SeqCst), 0, "{mode}");
    }
}

/// fit's `TestPositionOnlyCDC`: windows of none of the read tables' changes, of tables CDC
/// captures and the source does not read and of tables CDC does not capture, hand on their end
/// as a position-only record (fit's I216 decision 12), so that a quiet table's checkpoint
/// follows the log.
#[test]
fn position_only_cdc() {
    let f = Fake::new();
    let a = f.table("a", 1);
    let ia = f.capture(&a, "dbo_a");
    let b = f.table("b", 0);
    let ib = f.capture(&b, "dbo_b");
    let s = source(&f, |p| {
        p.tables = strs(&["dbo.a"]);
        "never".clone_into(&mut p.snapshot);
    });
    let from = pos(&lsn_of(f.commit(&[(&ia, INSERT, row2(2, "b"))])));
    f.commit(&[(&ib, INSERT, row2(1, "x"))]);
    let last = f.commit(&[]);
    let (recs, hooks, res) = run_hooked(&s, Some(from.clone()), true);
    res.unwrap();
    assert!(recs.is_empty(), "{recs:?}");
    assert_eq!(hooks.positions.len(), 1, "{hooks:?}");
    assert_eq!(hooks.positions[0].lsn, Lsn(lsn_of(last)));
    // Its error is the run's.
    f.commit(&[]);
    let emit = |_: Record| -> Result<(), Stopped> { Ok(()) };
    let positions = |_: &mut dyn FnMut() -> String| -> Result<(), Stopped> { Err(Stopped) };
    let res = s.run(
        &deadline(Duration::from_secs(10)),
        &Run::new(Some(from), true, "p", &emit).with_positions(&positions),
    );
    assert_eq!(res, Err(stopped()));
}

/// fit's `TestPositionOnlyChangeTracking`: versions of none of the read tables' changes hand on
/// the version as a position-only record.
#[test]
fn position_only_change_tracking() {
    let f = Fake::new();
    f.lock().ct = true;
    let t = f.table("t", 0);
    f.lock().tables.get_mut(&t).unwrap().ct = true;
    let u = f.table("u", 0);
    f.lock().tables.get_mut(&u).unwrap().ct = true;
    let s = source(&f, |p| {
        "change_tracking".clone_into(&mut p.mode);
        "never".clone_into(&mut p.snapshot);
        p.tables = strs(&["dbo.t"]);
    });
    f.ct_change(&u, "I", row2(1, "a"));
    f.ct_change(&u, "I", row2(2, "b"));
    let (recs, hooks, res) = run_hooked(&s, Some(Position::default().marshal()), true);
    res.unwrap();
    assert!(recs.is_empty(), "{recs:?}");
    assert_eq!(hooks.positions.len(), 1, "{hooks:?}");
    assert_eq!(hooks.positions[0].version, 2);
}

/// fit's `TestLag`: the transactions behind CDC's head, counted when a window is full, and
/// change tracking's versions behind.
#[test]
fn lag() {
    let f = Fake::new();
    let t = f.table("t", 0);
    let i = f.capture(&t, "dbo_t");
    for n in 1..=5 {
        f.commit(&[(&i, INSERT, row2(n, "a"))]);
    }
    let s = source(&f, |p| {
        "never".clone_into(&mut p.snapshot);
        p.window_transactions = 2;
    });
    let (recs, hooks, res) = run_hooked(&s, Some(zero()), true);
    res.unwrap();
    assert_eq!(recs.len(), 5);
    // Counted once (then not again within a second), then the windows'.
    assert_eq!(
        hooks.lags.join(","),
        "5 transactions,1 transactions,0 transactions"
    );
    f.fail("SELECT COUNT_BIG(*)", "fake: down");
    let (_, _, res) = run_hooked(&s, Some(zero()), true);
    assert!(res.unwrap_err().contains("fake: down"));

    let f = Fake::new();
    f.lock().ct = true;
    let t = f.table("t", 1);
    f.lock().tables.get_mut(&t).unwrap().ct = true;
    f.lock().ct_version = 5;
    let s = source(&f, |p| {
        "change_tracking".clone_into(&mut p.mode);
        "never".clone_into(&mut p.snapshot);
    });
    let (_, hooks, res) = run_hooked(
        &s,
        Some(
            Position {
                version: 3,
                ..Position::default()
            }
            .marshal(),
        ),
        true,
    );
    res.unwrap();
    assert_eq!(hooks.lags.join(","), "2 versions,0 versions");
}
