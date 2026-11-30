//! The sink's tests (fit's `sink_test.go` and the sink's parts of `cover_test.go`), against the
//! in-process fake of `sink_fake.rs`, and through the real client to a fake server.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_wrap,
    clippy::type_complexity
)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use akit_config::sync::{
    DEFAULT_MYSQL_TRANSACTION_BYTES, DEFAULT_TIDB_TRANSACTION_BYTES, MysqlConn, MysqlSink as Conf,
};
use akit_sync::{Ctx, Date, Field, Op, Record, Sink, Time, Tx, Value as RValue, WriteError};
use akit_sync_net::Net;

use crate::sink::{Arg, MAX_DELETE_KEYS, MysqlSink, SinkConn, arg, permanent, quote_name};
use crate::sink_fake::{Fake, broken, server};
use crate::source_tests::serve_fake;
use crate::wire::{self, DateTime, Error, Param};

fn net() -> &'static Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap())
}

fn conf(set: impl FnOnce(&mut Conf)) -> Conf {
    let mut c = Conf {
        conn: MysqlConn {
            username: "u".to_owned(),
            ..MysqlConn::default()
        },
        ..Conf::default()
    };
    set(&mut c);
    c
}

fn sink(f: &Fake, set: impl FnOnce(&mut Conf)) -> MysqlSink {
    MysqlSink::with_dial(&conf(set), f.dial()).unwrap()
}

fn id_key(id: i64) -> RValue {
    RValue::Map(vec![Field::new("id", RValue::Int(id))])
}

fn row(id: i64, v: &str) -> RValue {
    RValue::Map(vec![
        Field::new("id", RValue::Int(id)),
        Field::new("v", RValue::String(v.to_owned())),
    ])
}

/// A record of `op` on `table`'s row `id`, `v` its value.
fn rec(table: &str, op: Op, id: i64, v: &str) -> Record {
    let mut r = Record::default();
    table.clone_into(&mut r.namespace);
    r.op = Some(op);
    r.key = id_key(id);
    if op == Op::Delete {
        r.before = row(id, v);
    } else {
        r.after = row(id, v);
    }
    r
}

/// `recs` as one source transaction.
fn in_tx(id: &str, mut recs: Vec<Record>) -> Vec<Record> {
    let n = recs.len();
    for (i, r) in recs.iter_mut().enumerate() {
        r.tx = Tx {
            id: id.to_owned(),
            first: i == 0,
            last: i + 1 == n,
        };
    }
    recs
}

fn arcs(recs: &[Record]) -> Vec<Arc<Record>> {
    recs.iter().cloned().map(Arc::new).collect()
}

fn write(s: &MysqlSink, recs: &[Record]) -> Result<(), WriteError> {
    s.write(&Ctx::new(), &arcs(recs))
}

fn write_all(s: &MysqlSink, recs: &[Record], size: usize) {
    for chunk in recs.chunks(size) {
        if let Err(e) = write(s, chunk) {
            panic!("{e}");
        }
    }
}

fn want(f: &Fake, table: &str, rows: &[&str]) {
    let got = f.rows(table);
    assert_eq!(got, rows, "{table}");
}

fn assert_refused(r: Result<(), WriteError>, index: usize, what: &str) {
    match r {
        Err(e) if e.index == Some(index) && e.permanent && e.error.contains(what) => {}
        other => panic!("not refused at {index} with {what:?}: {other:?}"),
    }
}

fn assert_retried(r: Result<(), WriteError>, what: &str) {
    match r {
        Err(e) if e.index.is_none() && !e.permanent && e.error.contains(what) => {}
        other => panic!("not to be written again whole with {what:?}: {other:?}"),
    }
}

fn boom() -> Error {
    Error::Io("boom".to_owned())
}

/// A stream of transactions over two tables: inserts, updates, an update of a key, deletes, and
/// the rows it leaves in db.t (fit's `changes`).
fn changes() -> (Vec<Record>, Vec<String>) {
    let mut recs = Vec::new();
    let mut state: BTreeMap<i64, &str> = BTreeMap::new();
    for i in 0..60 {
        recs.extend(in_tx(
            &format!("a{i}"),
            vec![
                rec("db.t", Op::Insert, i, "v1"),
                rec("db.u", Op::Insert, i, "u"),
            ],
        ));
        state.insert(i, "v1");
    }
    for i in 0..60 {
        let tx = if i % 10 == 0 {
            state.insert(i, "v3");
            vec![
                rec("db.t", Op::Delete, i, "v1"),
                rec("db.t", Op::Insert, i, "v3"),
            ]
        } else if i % 7 == 0 {
            // The key changes from i to 1000+i.
            let mut r = rec("db.t", Op::Update, 1000 + i, "moved");
            r.before = row(i, "v1");
            state.remove(&i);
            state.insert(1000 + i, "moved");
            vec![r]
        } else if i % 5 == 0 {
            state.remove(&i);
            vec![rec("db.t", Op::Delete, i, "v1")]
        } else if i % 2 == 0 {
            state.insert(i, "v2");
            vec![
                rec("db.t", Op::Update, i, "v2"),
                rec("db.u", Op::Delete, i, "u"),
            ]
        } else {
            continue;
        };
        recs.extend(in_tx(&format!("b{i}"), tx));
    }
    let mut rows: Vec<String> = state
        .iter()
        .map(|(id, v)| format!("id={id},v={v}"))
        .collect();
    rows.sort();
    (recs, rows)
}

/// fit's `TestConverges`: a stream written in batches of several sizes, then replayed from its
/// middle and its start: the tables hold each key's last state, in either mode.
#[test]
fn converges() {
    for mode in ["source", "batch"] {
        let f = Fake::new(&[("db.t", &["id"]), ("db.u", &["id"])]);
        let s = sink(&f, |c| mode.clone_into(&mut c.transactions));
        let (recs, rows) = changes();
        write_all(&s, &recs, 7);
        write_all(&s, &recs[recs.len() / 2..], 13);
        write_all(&s, &recs, 50);
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        want(&f, "db.t", &rows);
        assert_eq!(f.rows("db.u").len(), 40, "{mode}");
        assert_eq!(f.dials(), 1, "{mode}");
    }
}

/// fit's `TestSourceTransactions`: a source transaction across two batches is committed once
/// its last record is written, and records without one are committed at the batch's end.
#[test]
fn source_transactions() {
    let f = Fake::new(&[("t", &["id"])]);
    let s = sink(&f, |_| {});
    let tx = in_tx(
        "x",
        vec![
            rec("t", Op::Insert, 1, "a"),
            rec("t", Op::Insert, 2, "b"),
            rec("t", Op::Insert, 3, "c"),
        ],
    );
    let plain = rec("t", Op::Insert, 9, "z");
    write(&s, &[plain, tx[0].clone(), tx[1].clone()]).unwrap();
    want(&f, "t", &["id=9,v=z"]);
    write(&s, &tx[2..]).unwrap();
    want(&f, "t", &["id=1,v=a", "id=2,v=b", "id=3,v=c", "id=9,v=z"]);
    // Records without a transaction at a batch's end.
    write(
        &s,
        &[rec("t", Op::Delete, 9, "z"), rec("t", Op::Update, 1, "A")],
    )
    .unwrap();
    want(&f, "t", &["id=1,v=A", "id=2,v=b", "id=3,v=c"]);
    let st = f.statements();
    assert_eq!(st.matches("COMMIT").count(), 3, "{st}");
    assert_eq!(st.matches("START TRANSACTION").count(), 3, "{st}");
}

/// fit's `TestBatchTransactions`: with transactions batch, a batch's transactions go in one of
/// the server's, committed at the last record that ends one; the part of a transaction after it
/// is held open into the next batch.
#[test]
fn batch_transactions() {
    let f = Fake::new(&[("t", &["id"])]);
    let s = sink(&f, |c| "batch".clone_into(&mut c.transactions));
    let a = in_tx("a", vec![rec("t", Op::Insert, 1, "a")]);
    let b = in_tx(
        "b",
        vec![rec("t", Op::Insert, 2, "b"), rec("t", Op::Insert, 3, "b")],
    );
    let c = in_tx(
        "c",
        vec![rec("t", Op::Insert, 4, "c"), rec("t", Op::Insert, 5, "c")],
    );
    write(
        &s,
        &[a[0].clone(), b[0].clone(), b[1].clone(), c[0].clone()],
    )
    .unwrap();
    want(&f, "t", &["id=1,v=a", "id=2,v=b", "id=3,v=b"]);
    write(&s, &c[1..]).unwrap();
    want(
        &f,
        "t",
        &["id=1,v=a", "id=2,v=b", "id=3,v=b", "id=4,v=c", "id=5,v=c"],
    );
    assert_eq!(f.statements().matches("COMMIT").count(), 2);
}

/// fit's `TestParallelWriters`: a job's batches written from several threads at once, each on a
/// connection of its own, the idle ones kept for the next; every row written, and the sink
/// dropped closing them all.
#[test]
fn parallel_writers() {
    for mode in ["source", "batch"] {
        let f = Fake::new(&[("t", &["id"])]);
        let s = Arc::new(sink(&f, |c| mode.clone_into(&mut c.transactions)));
        assert!(s.parallel_writes());
        const WRITERS: i64 = 4;
        const BATCHES: i64 = 25;
        const SIZE: i64 = 20;
        std::thread::scope(|sc| {
            for w in 0..WRITERS {
                let s = Arc::clone(&s);
                sc.spawn(move || {
                    for b in 0..BATCHES {
                        let batch: Vec<Record> = (0..SIZE)
                            .map(|i| rec("t", Op::Insert, (w * BATCHES + b) * SIZE + i, "v"))
                            .collect();
                        write(&s, &batch).unwrap();
                    }
                });
            }
        });
        assert_eq!(f.rows("t").len() as i64, WRITERS * BATCHES * SIZE, "{mode}");
        let dials = f.dials() as i64;
        assert!((1..=WRITERS).contains(&dials), "{mode}: {dials} dials");
        assert_eq!(
            f.statements().matches("COMMIT").count() as i64,
            WRITERS * BATCHES,
            "{mode}"
        );
        drop(s);
        assert!(f.all_closed(), "{mode}: a connection left open");
    }
}

/// fit's `TestReconnectWritesOpenAgain`: the connection broken while a source transaction is
/// open across batches; the next write connects again and writes the acknowledged part again
/// before going on, so that nothing the pipeline was told is written is lost.
#[test]
fn reconnect_writes_open_again() {
    let f = Fake::new(&[("t", &["id"])]);
    let s = sink(&f, |_| {});
    let tx = in_tx(
        "x",
        vec![
            rec("t", Op::Insert, 1, "a"),
            rec("t", Op::Insert, 2, "b"),
            rec("t", Op::Delete, 1, "a"),
            rec("t", Op::Insert, 3, "c"),
        ],
    );
    write(&s, &tx[..2]).unwrap();
    assert_eq!(s.writers()[0].acked_rows(), 2);
    let broke = Arc::new(AtomicBool::new(false));
    let b = Arc::clone(&broke);
    f.fail(move |q, _| (q.starts_with("DELETE") && !b.swap(true, Ordering::SeqCst)).then(broken));
    assert_retried(write(&s, &tx[2..]), "connection broken");
    want(&f, "t", &[]);
    write(&s, &tx[2..]).unwrap();
    want(&f, "t", &["id=2,v=b", "id=3,v=c"]);
    assert_eq!(f.dials(), 2);
}

/// A connection whose `Ctx` is done (the pipeline's run it was made in ended) is made again.
#[test]
fn new_run_new_connection() {
    let f = Fake::new(&[("t", &["id"])]);
    let s = sink(&f, |_| {});
    let ctx = Ctx::new();
    s.write(&ctx, &arcs(&[rec("t", Op::Insert, 1, "a")]))
        .unwrap();
    s.write(&ctx, &arcs(&[rec("t", Op::Insert, 2, "b")]))
        .unwrap();
    assert_eq!(f.dials(), 1);
    ctx.cancel();
    write(&s, &[rec("t", Op::Insert, 3, "c")]).unwrap();
    assert_eq!(f.dials(), 2);
    want(&f, "t", &["id=1,v=a", "id=2,v=b", "id=3,v=c"]);
}

/// fit's `TestBadRecord`: a row the server refuses for good in a multi-row INSERT fails that
/// record alone, permanently; those before it are committed.
#[test]
fn bad_record() {
    let f = Fake::new(&[("t", &["id"])]);
    let s = sink(&f, |_| {});
    let recs = in_tx(
        "x",
        vec![
            rec("t", Op::Insert, 1, "a"),
            rec("t", Op::Insert, 2, "b"),
            rec("t", Op::Insert, 3, "BAD"),
            rec("t", Op::Insert, 4, "d"),
        ],
    );
    assert_refused(write(&s, &recs), 2, "Incorrect value");
    want(&f, "t", &["id=1,v=a", "id=2,v=b"]);
    write(&s, &recs[3..]).unwrap();
    want(&f, "t", &["id=1,v=a", "id=2,v=b", "id=4,v=d"]);
    // Alone in its statement, and with nothing open.
    assert_refused(write(&s, &[rec("t", Op::Insert, 5, "BAD")]), 0, "Incorrect");
    // A table that is not there.
    assert_refused(write(&s, &[rec("none", Op::Insert, 5, "x")]), 0, "no table");
}

/// fit's `TestRefusedThenPasses`: a statement refused whose rows all go in one at a time is
/// written; a passing error while finding the record at fault is the batch's.
#[test]
fn refused_then_passes() {
    let f = Fake::new(&[("t", &["id"])]);
    let s = sink(&f, |_| {});
    let once = Arc::new(AtomicBool::new(false));
    let o = Arc::clone(&once);
    f.fail(move |q, args| {
        (q.starts_with("INSERT") && args.len() > 2 && !o.swap(true, Ordering::SeqCst))
            .then(|| server(1406, "22001", "too long"))
    });
    write(
        &s,
        &[rec("t", Op::Insert, 1, "a"), rec("t", Op::Insert, 2, "b")],
    )
    .unwrap();
    want(&f, "t", &["id=1,v=a", "id=2,v=b"]);
    f.fail(|q, args| {
        if !q.starts_with("INSERT") {
            return None;
        }
        Some(if args.len() > 2 {
            server(1406, "22001", "too long")
        } else {
            broken()
        })
    });
    assert_retried(
        write(
            &s,
            &[rec("t", Op::Insert, 3, "a"), rec("t", Op::Insert, 4, "b")],
        ),
        "connection broken",
    );
}

/// fit's `TestRecordErrors`: records the sink cannot write fail for good, at their index, those
/// before them committed.
#[test]
fn record_errors() {
    let nan = RValue::Float(f64::NAN);
    let mut cases: Vec<(Record, &str)> = Vec::new();
    let mut r = Record::default();
    r.namespace = "t".to_owned();
    r.op = Some(Op::Delete);
    r.key = RValue::Int(1);
    cases.push((r.clone(), "not a map"));
    r.key = RValue::Map(vec![Field::new("id", RValue::Null)]);
    cases.push((r.clone(), "is null"));
    r.key = RValue::Map(vec![Field::new("id", nan.clone())]);
    cases.push((r.clone(), "no column type"));
    let mut r = Record::default();
    r.namespace = "t".to_owned();
    r.op = Some(Op::Insert);
    cases.push((r.clone(), "not a map of columns"));
    r.after = RValue::Map(vec![Field::new("f", RValue::Float(f64::INFINITY))]);
    cases.push((r.clone(), "column f"));
    let mut r = rec("", Op::Insert, 1, "a");
    cases.push((r.clone(), "table is empty"));
    r.namespace = "t".to_owned();
    r.op = None;
    cases.push((r, "operation"));
    let mut r = rec("t", Op::Update, 2, "b");
    r.before = RValue::Map(vec![Field::new("id", nan)]);
    cases.push((r, "key as it was"));
    for (r, what) in cases {
        let f = Fake::new(&[("t", &["id"])]);
        let s = sink(&f, |_| {});
        assert_refused(write(&s, &[rec("t", Op::Insert, 1, "a"), r]), 1, what);
        want(&f, "t", &["id=1,v=a"]);
    }
}

/// fit's `TestDDL`: reported and skipped, or failed for good with ddl stop.
#[test]
fn ddl() {
    let mut ddl = Record::default();
    ddl.namespace = "db.t".to_owned();
    ddl.op = Some(Op::Ddl);
    ddl.after = RValue::String(format!("ALTER TABLE t ADD c INT{}", " ".repeat(300)));
    let f = Fake::new(&[("t", &["id"])]);
    let logged = Arc::new(std::sync::Mutex::new(Vec::new()));
    let l = Arc::clone(&logged);
    let s = sink(&f, |_| {}).with_log(Arc::new(move |_, m: &str| {
        l.lock().unwrap().push(m.to_owned());
    }));
    write(&s, &in_tx("x", vec![rec("t", Op::Insert, 1, "a"), ddl])).unwrap();
    want(&f, "t", &["id=1,v=a"]);
    let msgs = logged.lock().unwrap().clone();
    assert!(
        msgs.len() == 1 && msgs[0].contains("db.t") && msgs[0].ends_with("..."),
        "{msgs:?}"
    );
    let s = sink(&f, |c| "stop".clone_into(&mut c.ddl));
    let mut drop = Record::default();
    drop.namespace = "db.t".to_owned();
    drop.op = Some(Op::Ddl);
    drop.after = RValue::String("DROP".to_owned());
    assert_refused(write(&s, &[rec("t", Op::Insert, 2, "b"), drop]), 1, "DROP");
    want(&f, "t", &["id=1,v=a", "id=2,v=b"]);
}

/// fit's `TestTiDB`: against TiDB, AUTO_RANDOM columns take the source's values, and a
/// transaction past max_transaction_bytes is committed in parts.
#[test]
fn tidb() {
    let f = Fake::new(&[("t", &["id"])]);
    f.db().version = "8.0.11-TiDB-v8.5.0".to_owned();
    let s = sink(&f, |_| {});
    write(&s, &[rec("t", Op::Insert, 1, "a")]).unwrap();
    assert!(f.statements().contains("allow_auto_random_explicit_insert"));
    assert_eq!(s.writers()[0].max_tx(), DEFAULT_TIDB_TRANSACTION_BYTES);
    let warned = Arc::new(AtomicUsize::new(0));
    let w = Arc::clone(&warned);
    let s = sink(&f, |c| c.max_transaction_bytes = 20).with_log(Arc::new(move |_, m: &str| {
        assert!(m.contains("committed in parts"), "{m}");
        w.fetch_add(1, Ordering::SeqCst);
    }));
    let big = in_tx(
        "big",
        vec![
            rec("t", Op::Insert, 2, "bbbbbbbbbbbbbbbbbbbb"),
            rec("t", Op::Insert, 3, "c"),
            rec("t", Op::Insert, 4, "d"),
        ],
    );
    write(&s, &big[..2]).unwrap();
    // The first record alone passed the bound: committed in part.
    want(&f, "t", &["id=1,v=a", "id=2,v=bbbbbbbbbbbbbbbbbbbb"]);
    assert_eq!(warned.load(Ordering::SeqCst), 1);
    write(&s, &big[2..]).unwrap();
    want(
        &f,
        "t",
        &[
            "id=1,v=a",
            "id=2,v=bbbbbbbbbbbbbbbbbbbb",
            "id=3,v=c",
            "id=4,v=d",
        ],
    );
    // With transactions batch, at a transaction's end past the bound.
    let s = sink(&f, |c| {
        c.max_transaction_bytes = 30;
        "batch".clone_into(&mut c.transactions);
    });
    let mut recs = in_tx(
        "p",
        vec![rec("t", Op::Insert, 5, "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee")],
    );
    recs.extend(in_tx(
        "q",
        vec![rec("t", Op::Insert, 6, "f"), rec("t", Op::Insert, 7, "g")],
    ));
    write(&s, &recs[..2]).unwrap();
    assert_eq!(f.rows("t").len(), 5);
    // Against MySQL, its own bound when left out.
    let m = Fake::new(&[("t", &["id"])]);
    let s = sink(&m, |_| {});
    write(&s, &[rec("t", Op::Insert, 1, "a")]).unwrap();
    assert_eq!(s.writers()[0].max_tx(), DEFAULT_MYSQL_TRANSACTION_BYTES);
    assert!(!m.statements().contains("auto_random"));
}

/// Against MySQL and MariaDB, a source transaction held open is bounded by default too (akit's,
/// rule 11; fit's is unbounded): past the default it is committed in parts, with a warning, and
/// a transaction within it is committed whole. The default is made small here.
#[test]
fn mysql_default_bound() {
    let f = Fake::new(&[("t", &["id"])]);
    let warned = Arc::new(AtomicUsize::new(0));
    let w = Arc::clone(&warned);
    let s = sink(&f, |_| {})
        .with_mysql_default_tx(30)
        .with_log(Arc::new(move |_, m: &str| {
            assert!(m.contains("committed in parts"), "{m}");
            w.fetch_add(1, Ordering::SeqCst);
        }));
    let small = in_tx(
        "s",
        vec![rec("t", Op::Insert, 1, "a"), rec("t", Op::Insert, 2, "b")],
    );
    write(&s, &small[..1]).unwrap();
    // 1 is held open, within the bound.
    want(&f, "t", &[]);
    write(&s, &small[1..]).unwrap();
    want(&f, "t", &["id=1,v=a", "id=2,v=b"]);
    assert_eq!(warned.load(Ordering::SeqCst), 0);
    let big = in_tx(
        "big",
        vec![
            rec("t", Op::Insert, 3, "cccccccccccccccccccccccccccccc"),
            rec("t", Op::Insert, 4, "d"),
            rec("t", Op::Insert, 5, "e"),
        ],
    );
    write(&s, &big[..2]).unwrap();
    // 3 alone passed the bound: committed in part, and 4 held open.
    want(
        &f,
        "t",
        &[
            "id=1,v=a",
            "id=2,v=b",
            "id=3,v=cccccccccccccccccccccccccccccc",
        ],
    );
    assert_eq!(warned.load(Ordering::SeqCst), 1);
    assert_eq!(s.writers()[0].acked_rows(), 1);
    write(&s, &big[2..]).unwrap();
    assert_eq!(f.rows("t").len(), 5);
    // A bound set wins over the default.
    let s = sink(&f, |c| c.max_transaction_bytes = 1000).with_mysql_default_tx(30);
    write(&s, &[rec("t", Op::Insert, 6, "f")]).unwrap();
    assert_eq!(s.writers()[0].max_tx(), 1000);
}

/// fit's `TestFailures`: errors of the connection, its setup and the transaction's statements
/// are passing ones, the batch written again whole.
#[test]
fn failures() {
    for at in [
        "dial",
        "SET time_zone = '+00:00'",
        "START TRANSACTION",
        "COMMIT",
        "INSERT",
        "DELETE",
    ] {
        let f = Fake::new(&[("t", &["id"])]);
        let s = sink(&f, |_| {});
        f.fail(move |q, _| q.starts_with(at).then(boom));
        let mut recs = in_tx(
            "x",
            vec![rec("t", Op::Insert, 1, "a"), rec("t", Op::Delete, 2, "a")],
        );
        recs.push(rec("t", Op::Insert, 3, "c"));
        assert_retried(write(&s, &recs), "boom");
        f.no_fail();
        write(&s, &recs).unwrap();
        want(&f, "t", &["id=1,v=a", "id=3,v=c"]);
    }
}

/// fit's `TestFailuresOpen`: errors while a transaction is open across batches, at the replay,
/// at the commit of a run and at a refusal's commit.
#[test]
fn failures_open() {
    let tx = in_tx(
        "x",
        vec![rec("t", Op::Insert, 1, "a"), rec("t", Op::Insert, 2, "b")],
    );
    let plain = rec("t", Op::Insert, 3, "c");
    let mut bad = Record::default();
    bad.namespace = "t".to_owned();
    for at in ["START TRANSACTION", "INSERT", "COMMIT", "refuse"] {
        let f = Fake::new(&[("t", &["id"])]);
        let s = sink(&f, |_| {});
        write(&s, &tx[..1]).unwrap();
        f.break_all();
        let n = Arc::new(AtomicUsize::new(0));
        f.fail(move |q, _| {
            (at == "refuse" && q == "COMMIT"
                || q.starts_with(at) && n.fetch_add(1, Ordering::SeqCst) == 0)
                .then(boom)
        });
        let batch = if at == "refuse" {
            vec![bad.clone()]
        } else {
            vec![plain.clone(), tx[1].clone()]
        };
        assert_retried(write(&s, &batch), "boom");
        f.no_fail();
        if at == "refuse" {
            continue;
        }
        write(&s, &batch).unwrap();
        want(&f, "t", &["id=1,v=a", "id=2,v=b", "id=3,v=c"]);
    }
    // A record without a transaction after an open one commits it first, and a commit failing
    // there is a passing error.
    let f = Fake::new(&[("t", &["id"])]);
    let s = sink(&f, |_| {});
    write(&s, &tx[..1]).unwrap();
    f.fail(|q, _| (q == "COMMIT").then(boom));
    assert_retried(write(&s, std::slice::from_ref(&plain)), "boom");
    // A refusal's flush failing.
    f.fail(|q, _| q.starts_with("INSERT").then(boom));
    assert_retried(write(&s, &[plain, bad]), "boom");
}

/// fit's `TestSinkFlushFails`: the statements before a bad record, or before the next source
/// transaction, fail to run: the error is the connection's, not the record's, and the batch
/// passes once the server does.
#[test]
fn flush_fails() {
    let mut bad = Record::default();
    bad.namespace = "t".to_owned();
    let mut next = in_tx("x", vec![rec("t", Op::Insert, 1, "a")]);
    next.extend(in_tx("y", vec![rec("t", Op::Insert, 2, "b")]));
    for (name, recs) in [
        ("bad record", vec![rec("t", Op::Insert, 1, "a"), bad]),
        ("next transaction", next),
    ] {
        let f = Fake::new(&[("t", &["id"])]);
        let s = sink(&f, |_| {});
        f.fail(|q, _| q.starts_with("INSERT").then(boom));
        assert_retried(write(&s, &recs), "boom");
        f.no_fail();
        let r = write(&s, &recs);
        if name == "bad record" {
            assert_refused(r, 1, "operation");
            want(&f, "t", &["id=1,v=a"]);
        } else {
            r.unwrap();
            want(&f, "t", &["id=1,v=a", "id=2,v=b"]);
        }
    }
}

/// fit's `TestSinkUpdateBeforeWithoutKey`: an update whose row before lacks the key's columns is
/// written as the row it is, nothing deleted.
#[test]
fn update_before_without_key() {
    let f = Fake::new(&[("t", &["id"])]);
    let s = sink(&f, |_| {});
    write(&s, &[rec("t", Op::Insert, 1, "a")]).unwrap();
    let mut up = rec("t", Op::Update, 2, "b");
    up.before = RValue::Map(vec![Field::new("v", RValue::String("a".to_owned()))]);
    write(&s, &[up]).unwrap();
    want(&f, "t", &["id=1,v=a", "id=2,v=b"]);
    assert!(!f.statements().contains("DELETE"));
}

/// fit's `TestKeys`: composite keys delete through row constructors, and a delete of many keys
/// goes in several statements.
#[test]
fn keys() {
    let f = Fake::new(&[("db.k", &["a", "b"]), ("db.m", &["id"])]);
    let s = sink(&f, |c| "db.{$namespace}".clone_into(&mut c.table));
    let key = |a: i64, b: i64| {
        RValue::Map(vec![
            Field::new("a", RValue::Int(a)),
            Field::new("b", RValue::Int(b)),
        ])
    };
    let mut recs = Vec::new();
    for i in 0..3 {
        let mut r = Record::default();
        r.namespace = "k".to_owned();
        r.op = Some(Op::Insert);
        r.key = key(i, i);
        r.after = key(i, i);
        recs.push(r);
    }
    for i in 1..3 {
        let mut r = Record::default();
        r.namespace = "k".to_owned();
        r.op = Some(Op::Delete);
        r.key = key(i, i);
        recs.push(r);
    }
    for i in 0..2500 {
        recs.push(rec("m", Op::Insert, i, "x"));
    }
    for i in 0..2499 {
        recs.push(rec("m", Op::Delete, i, "x"));
    }
    write(&s, &recs).unwrap();
    want(&f, "db.k", &["a=0,b=0"]);
    want(&f, "db.m", &["id=2499,v=x"]);
    let st = f.statements();
    assert!(
        st.contains("DELETE FROM `db`.`k` WHERE (`a`,`b`) IN ((?,?),(?,?))"),
        "{st}"
    );
    assert_eq!(
        st.matches("DELETE FROM `db`.`m`").count(),
        2499usize.div_ceil(MAX_DELETE_KEYS)
    );
}

/// The checkpoint kept in the sink's table (`checkpoint: sink`): made and read, then written
/// in each commit, in the transaction of the records it covers.
#[test]
fn checkpoint_in_sink() {
    let f = Fake::new(&[("t", &["id"])]);
    let s = sink(&f, |c| {
        "sink".clone_into(&mut c.checkpoint);
        "db".clone_into(&mut c.conn.database);
    });
    assert!(s.keeps_checkpoint());
    let ctx = Ctx::new();
    assert_eq!(s.read_checkpoint(&ctx, "p", "L1"), Ok(None));
    let mut recs = in_tx(
        "x",
        vec![rec("t", Op::Insert, 1, "a"), rec("t", Op::Insert, 2, "b")],
    );
    recs[1].position = Some(r#"{"n":2}"#.to_owned());
    write(&s, &recs).unwrap();
    assert_eq!(
        s.read_checkpoint(&ctx, "p", "L2"),
        Ok(Some((r#"{"n":2}"#.to_owned(), "L1".to_owned())))
    );
    // Not kept: nothing read.
    let plain = sink(&f, |_| {});
    assert!(!plain.keeps_checkpoint());
    assert_eq!(plain.read_checkpoint(&ctx, "p", "L"), Ok(None));
    // A table that cannot be made.
    f.fail(|q, _| q.starts_with("CREATE").then(boom));
    assert!(s.read_checkpoint(&ctx, "p", "L2").is_err());
}

/// fit's `TestArgs`.
#[test]
fn args() {
    // 2026-11-08T01:02:03.000004+01:00.
    let at = Time {
        secs: 1_794_096_123,
        nanos: 4000,
        offset: 3600,
    };
    let utc = DateTime {
        year: 2026,
        month: 11,
        day: 8,
        hour: 0,
        minute: 2,
        second: 3,
        microsecond: 4,
    };
    for (v, want) in [
        (RValue::Null, Arg::Null),
        (RValue::Bool(true), Arg::Bool(true)),
        (RValue::Int(-1), Arg::Int(-1)),
        (RValue::Uint(1), Arg::Uint(1)),
        (RValue::Float(1.5), Arg::Double(1.5)),
        (
            RValue::Decimal("1.50".to_owned()),
            Arg::Text("1.50".to_owned()),
        ),
        (RValue::String("s".to_owned()), Arg::Text("s".to_owned())),
        (RValue::Bytes(Vec::new()), Arg::Bytes(Vec::new())),
        (RValue::Time(at), Arg::DateTime(utc)),
        (
            RValue::Date(Date::new(2026, 1, 2)),
            Arg::DateTime(DateTime {
                year: 2026,
                month: 1,
                day: 2,
                ..DateTime::default()
            }),
        ),
        (
            RValue::Json(r#"{"a":1}"#.to_owned()),
            Arg::Text(r#"{"a":1}"#.to_owned()),
        ),
        (
            RValue::Array(vec![RValue::Int(1), RValue::String("x".to_owned())]),
            Arg::Text(r#"[1,"x"]"#.to_owned()),
        ),
        (
            RValue::Map(vec![Field::new("a", RValue::Bool(false))]),
            Arg::Text(r#"{"a":false}"#.to_owned()),
        ),
    ] {
        assert_eq!(arg(&v), Ok(want.clone()), "{v:?}");
        // An empty value is not NULL.
        assert!(want == Arg::Null || want.param() != Param::Null);
    }
    for v in [
        RValue::Float(f64::NAN),
        RValue::Time(Time {
            secs: 400_000_000_000,
            nanos: 0,
            offset: 0,
        }),
        RValue::Date(Date {
            year: 10_000,
            month: 1,
            day: 1,
        }),
        RValue::Date(Date {
            year: -1,
            month: 1,
            day: 1,
        }),
    ] {
        assert!(arg(&v).is_err(), "{v:?}");
    }
    assert_eq!(
        (
            Arg::Text("ab".to_owned()).size(),
            Arg::Bytes(b"a".to_vec()).size(),
            Arg::Int(1).size()
        ),
        (3, 2, 8)
    );
    assert_eq!(quote_name("a`b"), "`a``b`");
    assert_eq!(quote_name("d.t"), "`d`.`t`");
}

/// fit's `TestPermanent`.
#[test]
fn permanents() {
    for (e, want) in [
        (boom(), false),
        (broken(), false),
        (server(1213, "40001", ""), false),
        (server(1205, "HY000", ""), false),
        (server(9007, "HY000", ""), false),
        (server(8002, "HY000", ""), false),
        (server(1366, "HY000", ""), true),
        (server(1062, "23000", ""), true),
        (server(1146, "42S02", ""), true),
        (server(1264, "22003", ""), true),
        (server(1040, "08004", ""), false),
        (server(1048, "23000", ""), true),
    ] {
        assert_eq!(permanent(&e), want, "{e}");
    }
}

/// fit's `TestDialAndTest`: through the client to a fake server, the connection test and a
/// write's connection and its setup; the client's text inserts ask the server's
/// `max_allowed_packet` first; nothing listening; a test whose query fails.
#[test]
fn dial_and_test() {
    let net = net();
    let env = |_: &str| None;
    let at = |addr: String| {
        conf(|c| {
            c.conn.address = addr;
            c.conn.timeout = Duration::from_secs(30);
        })
    };
    let s = MysqlSink::new_with_env(net, &at(serve_fake("8.4.3")), &env).unwrap();
    s.test(&Ctx::new()).unwrap();
    let s = MysqlSink::new_with_env(net, &at(serve_fake("8.4.3")), &env).unwrap();
    // An empty batch: the connection made and set up, nothing written.
    write(&s, &[]).unwrap();
    write(&s, &[]).unwrap();
    // The client's own: a text insert asks for max_allowed_packet, which this server answers
    // with OK, not a row; a query's first row read as text.
    let cfg = wire::Config {
        address: serve_fake("8.4.3"),
        user: "u".to_owned(),
        timeout: Duration::from_secs(30),
        ..wire::Config::default()
    };
    let mut c: Box<dyn SinkConn> = Box::new(wire::Conn::dial(net, cfg, &Ctx::new()).unwrap());
    assert_eq!(c.server_version(), "8.4.3");
    assert_eq!(
        c.query_row("SELECT 'row'", &[]).unwrap(),
        Some(vec!["row".to_owned()])
    );
    assert_eq!(c.query_row("DO 1", &[]).unwrap(), None);
    let e = c
        .insert_rows("INSERT INTO t (a) VALUES", &[vec![Param::Int(1)]], "")
        .unwrap_err();
    assert!(e.to_string().contains("max_allowed_packet"), "{e}");
    assert!(!c.broken());
    c.close();
    assert!(c.broken());
    // Nothing listening.
    let s = MysqlSink::new_with_env(net, &at("127.0.0.1:1".to_owned()), &env).unwrap();
    assert!(s.test(&Ctx::new()).is_err());
    assert_retried(write(&s, &[rec("t", Op::Insert, 1, "a")]), "mysql");
    // A test whose query fails.
    let f = Fake::new(&[]);
    let s = sink(&f, |_| {});
    f.fail(|q, _| (q == "SELECT 1").then(broken));
    assert!(s.test(&Ctx::new()).unwrap_err().contains("broken"));
}

/// fit's `TestProvision`, the sink's own: the connection's params read when the sink is made
/// (akit-config checks the rest), and the table's template.
#[test]
fn provision() {
    let net = net();
    let e = MysqlSink::new_with_env(
        net,
        &conf(|c| "MYSQL_PW".clone_into(&mut c.conn.password_env)),
        &|_| None,
    )
    .unwrap_err();
    assert!(e.contains("not set"), "{e}");
    let s = MysqlSink::new_with_env(
        net,
        &conf(|c| "MYSQL_PW".clone_into(&mut c.conn.password_env)),
        &|_| Some("pw".to_owned()),
    )
    .unwrap();
    assert!(format!("{s:?}").contains("Namespace"));
    let f = Fake::new(&[]);
    for t in ["{db}.t", "a}"] {
        let e = MysqlSink::with_dial(&conf(|c| t.clone_into(&mut c.table)), f.dial()).unwrap_err();
        assert!(e.contains("brace"), "{t}: {e}");
    }
}
