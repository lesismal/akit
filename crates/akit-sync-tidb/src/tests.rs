//! fit's `sync/tidb` tests (`tidb_test.go`, `cover_test.go`), ported: the source against a fake
//! TiDB and a fake stream of changes, and the MySQL client against a loopback server.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::panic
)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akit_config::sync::{Source as SourceConf, TidbSource as Conf};
use akit_sync::cdc::{MysqlType, TicdcSimpleCodec};
use akit_sync::{Codec, Ctx, Field, Op, Record, Registry, Run, Source, Stopped, Tx, Value};
use akit_sync_mysql::wire::{self, DateTime};
use akit_sync_net::Net;

use crate::snapshot::{Arg, Cell, Column, Db, Page, Table, WireDb, elements, quote, value};
use crate::source::{Stream, TidbSource};

const KAFKA: &str = r#""kafka": {"brokers": ["b:9092"], "topics": ["cdc"]}"#;

fn conf(params: &str) -> Result<Conf, String> {
    let p = if params.contains("\"kafka\"") {
        params.to_owned()
    } else if params.is_empty() {
        KAFKA.to_owned()
    } else {
        format!("{params}, {KAFKA}")
    };
    let src = format!(
        r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "tidb", "params": {{{p}}}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#
    );
    let c = akit_config::from_json(&src, None).map_err(|e| e.to_string())?;
    match &c.sync.unwrap().pipelines[0].source {
        SourceConf::Tidb(t) => Ok((**t).clone()),
        other => panic!("{other:?}"),
    }
}

/// TiDB as the snapshot sees it: one table of the columns below.
#[derive(Default)]
struct FakeDb {
    rows: Vec<Vec<Cell>>,
    ts: String,
    no_key: bool,
    /// Errors by a query's prefix.
    fail: Vec<(&'static str, &'static str)>,
    queries: Vec<String>,
    closed: usize,
}

fn b(s: &str) -> Cell {
    Cell::Bytes(s.as_bytes().to_vec())
}

fn fake_columns() -> Vec<Vec<Cell>> {
    [
        ("id", "bigint(20)"),
        ("e", "enum('a','b','c')"),
        ("s", "set('x','y')"),
        ("bt", "bit(10)"),
        ("d", "date"),
        ("at", "datetime(6)"),
        ("tm", "time"),
        ("f", "float"),
        ("dbl", "double"),
        ("n", "decimal(5,2)"),
        ("b", "varbinary(4)"),
        ("u", "bigint unsigned"),
        ("o", "other"),
    ]
    .iter()
    .map(|(n, t)| vec![b(n), b(t)])
    .collect()
}

impl FakeDb {
    fn failing(&self, q: &str) -> Result<(), String> {
        match self.fail.iter().find(|(p, _)| q.starts_with(p)) {
            Some((_, e)) => Err((*e).to_owned()),
            None => Ok(()),
        }
    }
}

/// A [`FakeDb`] shared by the test and the source's connections.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<FakeDb>>);

impl Db for Shared {
    fn exec(&mut self, q: &str, _args: &[Arg]) -> Result<(), String> {
        let mut f = self.0.lock().unwrap();
        f.queries.push(q.to_owned());
        f.failing(q)
    }

    fn query(&mut self, q: &str, args: &[Arg], _max_bytes: usize) -> Result<Page, String> {
        let mut f = self.0.lock().unwrap();
        f.queries.push(q.to_owned());
        f.failing(q)?;
        let page = |rows| Ok(Page { rows, cut: false });
        if q.starts_with("SELECT COLUMN_NAME, COLUMN_TYPE") {
            if args[1] == Arg::Str("none".into()) {
                return page(Vec::new());
            }
            return page(fake_columns());
        }
        if q.starts_with("SELECT COLUMN_NAME FROM") {
            if f.no_key {
                return page(Vec::new());
            }
            return page(vec![vec![b("id")]]);
        }
        if q.starts_with("SELECT @@tidb_current_ts") {
            if f.ts == "two" {
                return page(vec![vec![b("1")], vec![b("2")]]);
            }
            return page(vec![vec![b(&f.ts)]]);
        }
        let limit: usize = q.rsplit(' ').next().unwrap().parse().unwrap();
        let after = match args.first() {
            Some(Arg::Int(i)) => Some(*i),
            _ => None,
        };
        let rows = f
            .rows
            .iter()
            .filter(|r| match (after, &r[0]) {
                (Some(a), Cell::Int(id)) => *id > a,
                _ => true,
            })
            .take(limit)
            .cloned()
            .collect();
        page(rows)
    }

    fn close(&mut self) {
        self.0.lock().unwrap().closed += 1;
    }
}

/// The changes: records handed to the run, then the end.
#[derive(Default)]
struct FakeStream {
    recs: Vec<Record>,
    from: Mutex<Option<String>>,
    err: Option<String>,
    tests: Option<String>,
}

impl Stream for FakeStream {
    fn run(&self, _ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        *self.from.lock().unwrap() = run.from.clone();
        for r in &self.recs {
            run.emit(r.clone()).map_err(|e| e.to_string())?;
        }
        match &self.err {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }

    fn test(&self, _ctx: &Ctx) -> Result<(), String> {
        match &self.tests {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }
}

fn row(id: i64) -> Vec<Cell> {
    vec![
        Cell::Int(id),
        b("b"),
        b("x,y"),
        Cell::Bytes(vec![0x02, 0xaa]),
        Cell::DateTime(DateTime {
            year: 2024,
            month: 2,
            day: 3,
            ..DateTime::default()
        }),
        Cell::DateTime(DateTime {
            year: 2024,
            month: 2,
            day: 3,
            hour: 4,
            minute: 5,
            second: 6,
            microsecond: 7,
        }),
        Cell::Time(-((12 * 3600 + 34 * 60 + 56) * 1_000_000 + 5)),
        Cell::Float(1.1),
        Cell::Double(2.5),
        b("1.25"),
        Cell::Bytes(vec![0, 1]),
        Cell::Uint(9),
        b("true"),
    ]
}

fn source(params: &str, db: &Shared, st: Arc<FakeStream>) -> TidbSource {
    let c = conf(params).unwrap();
    let simple = c.simple().then(|| Arc::new(TicdcSimpleCodec::default()));
    let db = db.clone();
    TidbSource::with(
        &c,
        Box::new(move |_: &Ctx| Ok(Box::new(db.clone()) as Box<dyn Db>)),
        st,
        simple,
    )
}

/// Runs `s` from `from` as a job, stopping it after `stop` records (0: never); a stop is not an
/// error.
fn run(s: &TidbSource, from: Option<&str>, stop: usize) -> Result<Vec<Record>, String> {
    let out = Mutex::new(Vec::new());
    let emit = |r: Record| {
        let mut o = out.lock().unwrap();
        o.push(r);
        if stop > 0 && o.len() == stop {
            Err(Stopped)
        } else {
            Ok(())
        }
    };
    let r = s.run(
        &Ctx::new(),
        &Run::new(from.map(str::to_owned), true, "p", &emit),
    );
    let out = out.into_inner().unwrap();
    match r {
        Err(e) if e == Stopped.to_string() && stop > 0 && out.len() == stop => Ok(out),
        Err(e) => Err(e),
        Ok(()) => Ok(out),
    }
}

fn js(v: &Value) -> String {
    v.to_json().unwrap()
}

fn change(op: Op, ns: &str, tx: &str, after: Value, pos: &str) -> Record {
    let mut r = Record::default();
    r.op = Some(op);
    r.namespace = ns.to_owned();
    r.after = after;
    r.tx.id = tx.to_owned();
    r.position = (!pos.is_empty()).then(|| pos.to_owned());
    r
}

fn rec(ns: &str, after: Value, before: Value) -> Record {
    let mut r = Record::default();
    r.namespace = ns.to_owned();
    r.after = after;
    r.before = before;
    r
}

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

fn queries(db: &Shared) -> String {
    db.0.lock().unwrap().queries.join(";")
}

/// fit's `TestSnapshotThenChanges`.
#[test]
fn snapshot_then_changes() {
    let db = Shared::default();
    {
        let mut f = db.0.lock().unwrap();
        f.ts = "1000".into();
        f.rows = (1..=5).map(row).collect();
    }
    let enum_row = Value::Map(vec![
        Field::new("id", Value::Int(9)),
        Field::new("e", s("3")),
        Field::new("s", s("2")),
        Field::new("x", s("z")),
        Field::new("e2", Value::Int(1)),
    ]);
    let st = Arc::new(FakeStream {
        recs: vec![
            // Before the snapshot; of a table not kept; kept; kept, its row not a row.
            change(
                Op::Insert,
                "d.t",
                "999",
                enum_row.clone(),
                r#"{"offsets":{}}"#,
            ),
            change(
                Op::Insert,
                "d.other",
                "2000",
                enum_row.clone(),
                r#"{"offsets":{}}"#,
            ),
            change(
                Op::Update,
                "d.t",
                "2000",
                enum_row,
                r#"{"offsets":{"cdc":{"0":3}}}"#,
            ),
            change(Op::Update, "d.t", "x", s("not a row"), ""),
        ],
        ..FakeStream::default()
    });
    let src = source(
        r#""tables": ["d.t"], "page_rows": 2, "time_zone": "UTC""#,
        &db,
        st.clone(),
    );
    let recs = run(&src, None, 0).unwrap();
    assert_eq!(recs.len(), 7);
    let first = &recs[0];
    assert_eq!(
        js(&first.after),
        r#"{"map":{"id":{"int":1},"e":"b","s":"x,y","bt":{"uint":682},"d":{"date":"2024-02-03"},"at":{"time":"2024-02-03T04:05:06.000007Z"},"tm":"-12:34:56.000005","f":{"float":1.1},"dbl":{"float":2.5},"n":{"decimal":"1.25"},"b":{"bytes":"AAE="},"u":{"uint":9},"o":"true"}}"#
    );
    assert_eq!(first.source, "tidb");
    assert_eq!(first.op, Some(Op::Insert));
    assert_eq!(js(&first.key), r#"{"map":{"id":{"int":1}}}"#);
    assert_eq!(first.commit_time, Some(akit_sync::Time::utc(0, 0)));
    assert_eq!(
        recs[4].position.as_deref(),
        Some(r#"{"ts":1000,"snapshot":{"table":0,"after":{"map":{"id":{"int":5}}}}}"#)
    );
    let ch = &recs[5];
    assert_eq!(ch.source, "tidb");
    assert_eq!(
        js(&ch.after),
        r#"{"map":{"id":{"int":9},"e":"c","s":"y","x":"z","e2":{"int":1}}}"#
    );
    assert_eq!(
        ch.position.as_deref(),
        Some(r#"{"ts":1000,"kafka":{"offsets":{"cdc":{"0":3}}}}"#)
    );
    assert!(queries(&db).contains("SET @@tidb_snapshot = '1000'"));
    assert!(queries(&db).contains(
        "SELECT `id`, `e`, `s`, `bt`, `d`, `at`, `tm`, `f`, `dbl`, `n`, `b`, `u`, `o` FROM `d`.`t` WHERE (`id`) > (?) ORDER BY `id` LIMIT 2"
    ));

    // Resumed in the snapshot: from after its key; resumed in the changes: the kafka source
    // from its position.
    let recs = run(
        &src,
        Some(r#"{"ts":1000,"snapshot":{"table":0,"after":{"map":{"id":{"int":3}}}}}"#),
        0,
    )
    .unwrap();
    assert_eq!(js(&recs[0].key), r#"{"map":{"id":{"int":4}}}"#);
    let recs = run(
        &src,
        Some(r#"{"ts":1000,"kafka":{"offsets":{"cdc":{"0":3}}}}"#),
        0,
    )
    .unwrap();
    assert_eq!(recs.len(), 2);
    assert_eq!(
        st.from.lock().unwrap().as_deref(),
        Some(r#"{"offsets":{"cdc":{"0":3}}}"#)
    );
    // A stop in the snapshot.
    assert_eq!(run(&src, None, 2).unwrap().len(), 2);
}

/// fit's `TestSnapshotSavesStart`: the snapshot's timestamp, none of it read, is saved before
/// the first record; a run from it reads the snapshot again at that timestamp. A start not saved
/// fails the run.
#[test]
fn snapshot_saves_start() {
    let db = Shared::default();
    {
        let mut f = db.0.lock().unwrap();
        f.ts = "1000".into();
        f.rows = (1..=3).map(row).collect();
    }
    let src = source(
        r#""tables": ["d.t"], "time_zone": "UTC""#,
        &db,
        Arc::new(FakeStream::default()),
    );
    let starts = Mutex::new(Vec::<String>::new());
    let start = |p: &str| {
        starts.lock().unwrap().push(p.to_owned());
        Ok(())
    };
    let bad = AtomicBool::new(false);
    let emit = |_: Record| {
        if starts.lock().unwrap().len() != 1 {
            bad.store(true, Ordering::SeqCst);
        }
        Err(Stopped)
    };
    let e = src
        .run(
            &Ctx::new(),
            &Run::new(None, false, "p", &emit).with_start(&start),
        )
        .unwrap_err();
    assert_eq!(e, Stopped.to_string());
    assert!(
        !bad.load(Ordering::SeqCst),
        "a record before the start was saved"
    );
    let starts = starts.into_inner().unwrap();
    assert_eq!(starts, [r#"{"ts":1000,"snapshot":{"table":0}}"#]);
    {
        let mut f = db.0.lock().unwrap();
        f.ts = "2000".into();
        f.queries.clear();
    }
    let recs = run(&src, Some(&starts[0]), 0).unwrap();
    assert_eq!(recs.len(), 3);
    assert!(queries(&db).contains("SET @@tidb_snapshot = '1000'"));
    let broke = |_: &str| Err("the disk is full".to_owned());
    let none = |_: Record| -> Result<(), Stopped> { panic!("a record") };
    let e = src
        .run(
            &Ctx::new(),
            &Run::new(None, false, "p", &none).with_start(&broke),
        )
        .unwrap_err();
    assert_eq!(e, "the disk is full");
}

/// fit's `TestSimpleAndNever`.
#[test]
fn simple_and_never() {
    let db = Shared::default();
    db.0.lock().unwrap().ts = "5".into();
    let src = source(
        r#""tables": ["d.t"], "protocol": "simple", "snapshot": "never""#,
        &db,
        Arc::new(FakeStream::default()),
    );
    run(&src, None, 0).unwrap();
    assert!(!queries(&db).contains("tidb_snapshot"), "a snapshot read");
    // The simple codec has the table: a row decodes with its key.
    let mut got = Vec::new();
    src.simple_codec()
        .unwrap()
        .decode(
            br#"{"type":"INSERT","database":"d","table":"t","commitTs":7,"data":{"id":"4","e":"1"}}"#,
            &mut |r| got.push(r),
        )
        .unwrap();
    assert_eq!(js(&got[0].key), r#"{"map":{"id":{"int":4}}}"#);
    assert_eq!(js(&got[0].after), r#"{"map":{"id":{"int":4},"e":"a"}}"#);
    // No tables: no connection; every table's changes.
    let db2 = Shared::default();
    let st2 = Arc::new(FakeStream {
        recs: vec![change(Op::Insert, "x.y", "1", Value::Map(Vec::new()), "")],
        ..FakeStream::default()
    });
    let src2 = source(r#""snapshot": "never""#, &db2, st2);
    let recs = run(&src2, None, 0).unwrap();
    assert_eq!(recs.len(), 1);
    assert!(db2.0.lock().unwrap().queries.is_empty());
    assert!(run(&src2, Some("["), 0).is_err(), "a bad checkpoint read");
}

/// fit's `TestErrors`, the runs' cases (the config's are akit-config's `tidb_source`).
#[test]
fn errors() {
    // The real dial fails, and the test with it.
    let c = conf(r#""tables": ["d.t"], "address": "127.0.0.1:1", "timeout": "1s""#).unwrap();
    let cfg = crate::source::wire_cfg(&c).unwrap();
    assert_eq!(
        (cfg.user.as_str(), cfg.address.as_str()),
        ("root", "127.0.0.1:1")
    );
    let s = TidbSource::new(&c, &Registry::standard()).unwrap();
    assert!(run(&s, None, 0).is_err(), "ran without TiDB");
    assert!(s.test(&Ctx::new()).is_err(), "tested without TiDB");
    let bad_zone = conf(r#""tables": ["d.t"], "time_zone": "Nowhere/Never""#).unwrap();
    assert!(TidbSource::new(&bad_zone, &Registry::standard()).is_err());
    let no_pw = conf(r#""tables": ["d.t"], "password_env": "AKIT_TIDB_TEST_UNSET_PW""#).unwrap();
    let e = TidbSource::new(&no_pw, &Registry::standard()).unwrap_err();
    assert!(e.starts_with("tidb: password_env"), "{e}");

    let cases: Vec<(FakeDb, &str)> = vec![
        (
            FakeDb {
                fail: vec![("SET time_zone", "tz")],
                ..FakeDb::default()
            },
            "tz",
        ),
        (
            FakeDb {
                fail: vec![("BEGIN", "begin")],
                ..FakeDb::default()
            },
            "begin",
        ),
        (
            FakeDb {
                fail: vec![("SELECT @@", "cur")],
                ..FakeDb::default()
            },
            "cur",
        ),
        (
            FakeDb {
                ts: "two".into(),
                ..FakeDb::default()
            },
            "2 rows",
        ),
        (
            FakeDb {
                ts: "0".into(),
                ..FakeDb::default()
            },
            "is the server TiDB",
        ),
        (
            FakeDb {
                ts: "1".into(),
                fail: vec![("SET @@tidb_snapshot", "gc")],
                ..FakeDb::default()
            },
            "GC safe point",
        ),
        (
            FakeDb {
                ts: "1".into(),
                fail: vec![("SELECT COLUMN_NAME, COLUMN_TYPE", "cols")],
                ..FakeDb::default()
            },
            "cols",
        ),
        (
            FakeDb {
                ts: "1".into(),
                fail: vec![("SELECT COLUMN_NAME FROM", "keys")],
                ..FakeDb::default()
            },
            "keys",
        ),
        (
            FakeDb {
                ts: "1".into(),
                no_key: true,
                ..FakeDb::default()
            },
            "no primary key",
        ),
        (
            FakeDb {
                ts: "1".into(),
                fail: vec![("SELECT `id`", "page")],
                ..FakeDb::default()
            },
            "page",
        ),
    ];
    for (f, want) in cases {
        let db = Shared(Arc::new(Mutex::new(f)));
        let s = source(r#""tables": ["d.t"]"#, &db, Arc::new(FakeStream::default()));
        let e = run(&s, None, 0).unwrap_err();
        assert!(e.contains(want), "{e}, want {want}");
    }
    let db = Shared::default();
    db.0.lock().unwrap().ts = "1".into();
    let s = source(
        r#""tables": ["d.none"]"#,
        &db,
        Arc::new(FakeStream::default()),
    );
    let e = run(&s, None, 0).unwrap_err();
    assert!(e.contains("no table"), "{e}");
    let s = source(r#""tables": ["d.t"]"#, &db, Arc::new(FakeStream::default()));
    for bad in [
        r#"{"ts":1,"snapshot":{"table":0,"after":[}}"#,
        r#"{"ts":1,"snapshot":{"table":0,"after":{"x":1}}}"#,
        r#"{"ts":1,"snapshot":{"table":-1}}"#,
        r#"{"ts":-1}"#,
        r#"{"ts":"1"}"#,
        r#"[]"#,
    ] {
        assert!(run(&s, Some(bad), 0).is_err(), "{bad} read");
    }
    let dial_fails = TidbSource::with(
        &conf(r#""tables": ["d.t"]"#).unwrap(),
        Box::new(|_: &Ctx| Err("dial".to_owned())),
        Arc::new(FakeStream::default()),
        None,
    );
    assert!(
        run(&dial_fails, None, 0).is_err(),
        "ran without a connection"
    );
    // Test: TiDB, then Kafka.
    let db = Shared::default();
    let s = source(
        r#""tables": ["d.t"]"#,
        &db,
        Arc::new(FakeStream {
            tests: Some("kafka".into()),
            ..FakeStream::default()
        }),
    );
    assert_eq!(s.test(&Ctx::new()).unwrap_err(), "kafka");
    assert_eq!(db.0.lock().unwrap().closed, 1);
    db.0.lock().unwrap().fail = vec![("SELECT 1", "select")];
    assert_eq!(s.test(&Ctx::new()).unwrap_err(), "select");
    // The stream's error ends the run.
    let s = source(
        r#""snapshot": "never""#,
        &db,
        Arc::new(FakeStream {
            err: Some("broker".into()),
            ..FakeStream::default()
        }),
    );
    assert_eq!(run(&s, None, 0).unwrap_err(), "broker");
}

/// Changes left out move the checkpoint by position-only records (akit's; fit's leaves the
/// position to the next record kept); a message of one record goes on without the transaction
/// the kafka source kept for it.
#[test]
fn left_out_positions() {
    let db = Shared::default();
    let mut single = change(
        Op::Insert,
        "d.t",
        "2000",
        Value::Map(Vec::new()),
        r#"{"offsets":{"c":{"0":2}}}"#,
    );
    single.tx.first = true;
    single.tx.last = true;
    let st = Arc::new(FakeStream {
        recs: vec![
            change(
                Op::Insert,
                "d.other",
                "2000",
                Value::Map(Vec::new()),
                r#"{"offsets":{"c":{"0":1}}}"#,
            ),
            single,
        ],
        ..FakeStream::default()
    });
    let src = source(r#""tables": ["d.t"], "snapshot": "never""#, &db, st);
    let out = Mutex::new(Vec::new());
    let positions = Mutex::new(Vec::new());
    let emit = |r: Record| {
        out.lock().unwrap().push(r);
        Ok(())
    };
    let pos = |p: &mut dyn FnMut() -> String| {
        positions.lock().unwrap().push(p());
        Ok(())
    };
    src.run(
        &Ctx::new(),
        &Run::new(
            Some(r#"{"ts":1000,"kafka":{"offsets":{"c":{"0":0}}}}"#.into()),
            true,
            "p",
            &emit,
        )
        .with_positions(&pos),
    )
    .unwrap();
    assert_eq!(
        positions.into_inner().unwrap(),
        [r#"{"ts":1000,"kafka":{"offsets":{"c":{"0":1}}}}"#]
    );
    let out = out.into_inner().unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].tx, Tx::default());
}

/// fit's `TestHelpers`.
#[test]
fn helpers() {
    assert_eq!(
        elements("enum('a','it''s','c')").unwrap(),
        ["a", "it's", "c"]
    );
    assert_eq!(elements("SET('x')").unwrap(), ["x"]);
    assert!(elements("int").is_none());
    assert_eq!(
        elements("enum('a'").unwrap(),
        ["a"],
        "no panic without the parenthesis"
    );
    let col = Column {
        name: "c".into(),
        typ: MysqlType::parse("int"),
        elements: None,
    };
    assert_eq!(js(&value(&col, Cell::Null)), "null");
    assert_eq!(b("s").text(), "s");
    assert_eq!(Cell::Null.text(), "");
    assert_eq!(Cell::Int(5).text(), "5");
    for v in [
        Value::Uint(1),
        Value::Float(1.0),
        Value::Bytes(b"b".to_vec()),
        Value::Date(akit_sync::Date::new(2024, 1, 1)),
        Value::Null,
        s("s"),
    ] {
        let _ = Arg::of(&v);
    }
    assert_eq!(
        Arg::of(&Value::Time(akit_sync::Time::utc(86_400 + 1, 5_000))),
        Arg::DateTime(DateTime {
            year: 1970,
            month: 1,
            day: 2,
            second: 1,
            microsecond: 5,
            ..DateTime::default()
        })
    );
    assert_eq!(quote("a`b"), "`a``b`");
}

/// fit's `TestLabels`: canal-json's `ENUM` and `SET` numbers become the snapshot's labels; what
/// is not a number, or not of such a column, is left as it is, and the simple protocol, which
/// sends labels, is never changed.
#[test]
fn labels() {
    let db = Shared::default();
    db.0.lock().unwrap().ts = "1".into();
    let t = Table {
        db: "d".into(),
        name: "t".into(),
        cols: vec![
            Column {
                name: "id".into(),
                typ: MysqlType::parse("bigint"),
                elements: None,
            },
            Column {
                name: "e".into(),
                typ: MysqlType::parse("enum('a','b')"),
                elements: Some(vec!["a".into(), "b".into()]),
            },
            Column {
                name: "s".into(),
                typ: MysqlType::parse("set('x','y')"),
                elements: Some(vec!["x".into(), "y".into()]),
            },
        ],
        key: vec!["id".into()],
    };
    let m =
        |fs: &[(&str, &str)]| Value::Map(fs.iter().map(|(n, v)| Field::new(*n, s(v))).collect());
    let run_one = |simple: bool, rec: Record| {
        let st = Arc::new(FakeStream {
            recs: vec![rec],
            ..FakeStream::default()
        });
        let params = if simple {
            r#""snapshot": "never", "protocol": "simple""#
        } else {
            r#""snapshot": "never""#
        };
        let src = source(params, &db, st);
        src.schemas_insert("d.t", t.clone());
        run(&src, None, 0).unwrap().remove(0)
    };
    let r = run_one(
        false,
        rec(
            "d.t",
            m(&[("id", "1"), ("e", "2"), ("s", "3")]),
            m(&[("id", "1"), ("e", "b")]),
        ),
    );
    assert_eq!(js(&r.after), r#"{"map":{"id":"1","e":"b","s":"x,y"}}"#);
    assert_eq!(js(&r.before), r#"{"map":{"id":"1","e":"b"}}"#);
    let r = run_one(
        false,
        rec("d.t", m(&[("id", "1"), ("e", "9")]), Value::Null),
    );
    assert_eq!(js(&r.after), r#"{"map":{"id":"1","e":""}}"#);
    let r = run_one(true, rec("d.t", m(&[("e", "2")]), Value::Null));
    assert_eq!(js(&r.after), r#"{"map":{"e":"2"}}"#);
    let r = run_one(false, rec("none", m(&[("e", "2")]), Value::Null));
    assert_eq!(js(&r.after), r#"{"map":{"e":"2"}}"#);
}

/// A page past the bytes a page may hold ends early, and the next goes on after its last key.
#[test]
fn pages_cut_by_bytes() {
    #[derive(Clone)]
    struct Cutting(Shared);
    impl Db for Cutting {
        fn exec(&mut self, q: &str, a: &[Arg]) -> Result<(), String> {
            self.0.exec(q, a)
        }
        fn query(&mut self, q: &str, a: &[Arg], m: usize) -> Result<Page, String> {
            let mut p = self.0.query(q, a, m)?;
            if q.starts_with("SELECT `id`") && p.rows.len() > 1 {
                p.rows.truncate(1);
                p.cut = true;
            }
            Ok(p)
        }
        fn close(&mut self) {}
    }
    let db = Shared::default();
    {
        let mut f = db.0.lock().unwrap();
        f.ts = "1".into();
        f.rows = (1..=4).map(row).collect();
    }
    let c = conf(r#""tables": ["d.t"], "page_rows": 3"#).unwrap();
    let cut = Cutting(db.clone());
    let src = TidbSource::with(
        &c,
        Box::new(move |_: &Ctx| Ok(Box::new(cut.clone()) as Box<dyn Db>)),
        Arc::new(FakeStream::default()),
        None,
    );
    let recs = run(&src, None, 0).unwrap();
    let ids: Vec<String> = recs.iter().map(|r| js(&r.key)).collect();
    assert_eq!(ids.len(), 4, "{ids:?}");
}

// ---- The MySQL client against a loopback server (fit's `cover_test.go`).

/// A MySQL server on loopback that logs a client in with `mysql_native_password`, answers
/// `SELECT 'row'` with two text rows and every other command OK (fit's `miniServer`).
struct Mini {
    addr: String,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Mini {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.addr);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn mini() -> Mini {
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap().to_string();
    let stop = Arc::new(AtomicBool::new(false));
    let st = stop.clone();
    let thread = std::thread::spawn(move || {
        for c in ln.incoming() {
            if st.load(Ordering::SeqCst) {
                return;
            }
            if let Ok(c) = c {
                std::thread::spawn(move || serve_mini(c));
            }
        }
    });
    Mini {
        addr,
        stop,
        thread: Some(thread),
    }
}

fn serve_mini(mut nc: TcpStream) {
    nc.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let write = |nc: &mut TcpStream, seq: u8, p: &[u8]| {
        let n = p.len();
        let mut h = vec![n as u8, (n >> 8) as u8, (n >> 16) as u8, seq];
        h.extend_from_slice(p);
        let _ = nc.write_all(&h);
    };
    let read = |nc: &mut TcpStream| -> Option<Vec<u8>> {
        let mut h = [0u8; 4];
        nc.read_exact(&mut h).ok()?;
        let n = usize::from(h[0]) | usize::from(h[1]) << 8 | usize::from(h[2]) << 16;
        let mut b = vec![0; n];
        nc.read_exact(&mut b).ok()?;
        Some(b)
    };
    const CAPS: u32 =
        1 | 1 << 2 | 1 << 9 | 1 << 13 | 1 << 15 | 1 << 17 | 1 << 18 | 1 << 19 | 1 << 21;
    let scramble = b"abcdefghij0123456789";
    let mut g = vec![10u8];
    g.extend_from_slice(b"8.0.11-TiDB-v8.5.0\0");
    g.extend_from_slice(&7u32.to_le_bytes());
    g.extend_from_slice(&scramble[..8]);
    g.push(0);
    g.extend_from_slice(&((CAPS & 0xffff) as u16).to_le_bytes());
    g.push(45);
    g.extend_from_slice(&2u16.to_le_bytes());
    g.extend_from_slice(&((CAPS >> 16) as u16).to_le_bytes());
    g.push(21);
    g.extend_from_slice(&[0; 10]);
    g.extend_from_slice(&scramble[8..]);
    g.push(0);
    g.extend_from_slice(b"mysql_native_password\0");
    write(&mut nc, 0, &g);
    if read(&mut nc).is_none() {
        return;
    }
    let ok = [0u8, 0, 0, 2, 0, 0, 0];
    write(&mut nc, 2, &ok);
    loop {
        let Some(p) = read(&mut nc) else { return };
        if p.is_empty() || p[0] == 1 {
            return;
        }
        if p[0] == 3 && &p[1..] == b"SELECT 'row'" {
            let lenenc = |mut b: Vec<u8>, v: &str| {
                b.push(v.len() as u8);
                b.extend_from_slice(v.as_bytes());
                b
            };
            let mut col = ["def", "", "", "", "c", ""]
                .iter()
                .fold(Vec::new(), |b, v| lenenc(b, v));
            col.extend_from_slice(&[0x0c, 45, 0, 64, 0, 0, 0, 0xfd, 0, 0, 0, 0, 0]);
            let eof = [0xfe, 0, 0, 2, 0];
            write(&mut nc, 1, &[1]);
            write(&mut nc, 2, &col);
            write(&mut nc, 3, &eof);
            write(&mut nc, 4, &lenenc(Vec::new(), "row"));
            write(&mut nc, 5, &lenenc(Vec::new(), "two"));
            write(&mut nc, 6, &eof);
            continue;
        }
        write(&mut nc, 1, &ok);
    }
}

/// fit's `TestWireDB`: a query's rows through the real client, and the errors of a closed
/// connection and of nothing listening.
#[test]
fn wire_db() {
    let srv = mini();
    let net = Net::own().unwrap();
    let ctx = Ctx::new();
    let cfg = wire::Config {
        address: srv.addr.clone(),
        user: "u".into(),
        timeout: Duration::from_secs(30),
        ..wire::Config::default()
    };
    let mut c = WireDb::dial(&net, &cfg, &ctx).unwrap();
    let page = c.query("SELECT 'row'", &[], usize::MAX).unwrap();
    assert_eq!(page.rows.len(), 2);
    assert_eq!(page.rows[0][0].text(), "row");
    assert_eq!(page.rows[1][0].text(), "two");
    assert!(!page.cut);
    // A page past its bytes: the first row, the rest read and left.
    let page = c.query("SELECT 'row'", &[], 1).unwrap();
    assert_eq!(page.rows.len(), 1);
    assert!(page.cut);
    c.exec("SET x = 1", &[]).unwrap();
    c.close();
    assert!(c.query("SELECT 'row'", &[], usize::MAX).is_err());
    let nothing = wire::Config {
        address: "127.0.0.1:1".into(),
        ..cfg
    };
    assert!(WireDb::dial(&net, &nothing, &ctx).is_err());
}
