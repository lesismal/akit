//! The sink's tests against the fake (fit's `sink_test.go`, its fake-based tests).
#![allow(
    clippy::arithmetic_side_effects,
    clippy::panic,
    clippy::type_complexity
)]

use std::collections::BTreeMap;
use std::sync::Arc;

use akit_config::sync::MssqlSink as Conf;
use akit_sync::{Ctx, Date, Field, Op, Record, Sink, Time, Tx, Value as RValue, WriteError};

use crate::sink::{
    MssqlSink, arg, delete_sql, merge_sql, permanent, quote_table, update_insert_sql, values_of,
};
use crate::sink_fake::{Fake, server};
use crate::wire::{Collation, Column, Error, Value, parse_type};

const T: &str = "[dbo].[t]";

fn sink(f: &Fake, set: impl FnOnce(&mut Conf)) -> MssqlSink {
    let mut c = Conf::default();
    set(&mut c);
    match MssqlSink::with_dial(&c, f.dial()) {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    }
}

fn map(fields: &[(&str, RValue)]) -> RValue {
    RValue::Map(
        fields
            .iter()
            .map(|(n, v)| Field::new(*n, v.clone()))
            .collect(),
    )
}

/// A record of `op` in `ns`.
fn rec(op: Option<Op>, ns: &str, key: RValue, after: RValue, before: RValue) -> Record {
    let mut r = Record::default();
    r.op = op;
    ns.clone_into(&mut r.namespace);
    r.key = key;
    r.after = after;
    r.before = before;
    r
}

/// The `n`-th change of `id`: `op` with value `v`, at position `n`, in transaction `tx` when
/// it is not empty (`last` ending it).
fn chg(n: usize, op: Op, id: i64, v: &str, tx: &str, last: bool) -> Record {
    let row = map(&[("id", RValue::Int(id)), ("v", RValue::String(v.to_owned()))]);
    let mut r = rec(
        Some(op),
        "dbo.t",
        map(&[("id", RValue::Int(id))]),
        RValue::Null,
        RValue::Null,
    );
    r.position = Some(format!(r#"{{"n":{n}}}"#));
    if !tx.is_empty() {
        r.tx = Tx {
            id: tx.to_owned(),
            first: false,
            last,
        };
    }
    if op == Op::Delete {
        r.before = row;
    } else {
        r.after = row;
    }
    r
}

fn arcs(recs: Vec<Record>) -> Vec<Arc<Record>> {
    recs.into_iter().map(Arc::new).collect()
}

fn write(s: &MssqlSink, recs: Vec<Record>) -> Result<(), WriteError> {
    s.write(&Ctx::new(), &arcs(recs))
}

/// Inserts of 0..29 without transactions, then transactions of updates, deletes and inserts
/// again; and the rows they leave.
fn load() -> (Vec<Arc<Record>>, Vec<String>) {
    let mut recs = Vec::new();
    let mut want = BTreeMap::new();
    let mut add = |op: Op, id: i64, v: &str, tx: &str, last: bool| {
        recs.push(Arc::new(chg(recs.len() + 1, op, id, v, tx, last)));
        if op == Op::Delete {
            want.remove(&id);
        } else {
            want.insert(id, v.to_owned());
        }
    };
    for i in 0..30 {
        add(Op::Insert, i, "v1", "", false);
    }
    for i in 0..30 {
        let tx = format!("tx{i}");
        if i % 5 == 0 {
            add(Op::Delete, i, "", &tx, false);
            add(Op::Insert, i, "v3", &tx, true);
        } else if i % 3 == 0 {
            add(Op::Delete, i, "", &tx, true);
        } else {
            add(Op::Update, i, "v2", &tx, false);
            add(Op::Update, i, "v2b", &tx, true);
        }
    }
    let mut out: Vec<String> = want
        .iter()
        .map(|(id, v)| format!("[id]:{id},[v]:{v}"))
        .collect();
    out.sort();
    (recs, out)
}

fn write_all(s: &MssqlSink, recs: &[Arc<Record>], size: usize) {
    for chunk in recs.chunks(size) {
        if let Err(e) = s.write(&Ctx::new(), chunk) {
            panic!("{e}");
        }
    }
}

fn assert_refused(r: Result<(), WriteError>, index: usize) {
    match r {
        Err(e) if e.index == Some(index) && e.permanent => {}
        other => panic!("not refused at {index}: {other:?}"),
    }
}

fn assert_retried(r: Result<(), WriteError>) {
    match r {
        Err(e) if e.index.is_none() && !e.permanent => {}
        other => panic!("not to be written again whole: {other:?}"),
    }
}

fn transient() -> Error {
    server(1205, 13, "deadlock")
}

#[test]
fn converges() {
    let cases: Vec<(&str, fn(&mut Conf))> = vec![
        ("default", |_| {}),
        ("update_insert", |c| c.upsert = "update_insert".to_owned()),
        ("bulk", |c| c.bulk_rows = 5),
        ("bulk update_insert", |c| {
            c.bulk_rows = 5;
            c.upsert = "update_insert".to_owned();
        }),
        ("batch", |c| c.transactions = "batch".to_owned()),
        ("identity_insert", |c| c.identity_insert = true),
    ];
    for (name, set) in cases {
        let f = Fake::new();
        let s = sink(&f, set);
        let (recs, want) = load();
        write_all(&s, &recs, 7);
        write_all(&s, &recs[recs.len() / 2..], 11);
        write_all(&s, &recs, 50);
        assert_eq!(f.rows(T), want, "{name}");
        let path = match name {
            "update_insert" => "UPDATE [dbo]",
            "bulk" | "bulk update_insert" => "BULK #akit_stage",
            "identity_insert" => "SET IDENTITY_INSERT [dbo].[t] ON; MERGE",
            _ => "MERGE",
        };
        assert!(f.logged(path) > 0, "{name}");
        assert!(s.test(&Ctx::new()).is_ok(), "{name}");
    }
}

/// A source transaction is never committed in part, and one left open at a batch's end is
/// written again on a new connection after the old one broke.
#[test]
fn transactions() {
    let f = Fake::new();
    let s = sink(&f, |_| {});
    let recs = vec![
        chg(1, Op::Insert, 1, "a", "t1", false),
        chg(2, Op::Insert, 2, "b", "t1", false),
    ];
    assert!(write(&s, recs).is_ok());
    assert!(f.st().in_tx);
    assert_eq!(f.rows(T).len(), 2);
    // The connection broke between batches.
    f.break_conns();
    assert!(write(&s, vec![chg(3, Op::Insert, 3, "c", "t1", true)]).is_ok());
    assert!(!f.st().in_tx);
    assert_eq!(f.rows(T).len(), 3);
    assert_eq!(f.st().dials, 2);
    // A broken connection mid-batch fails it; the next write connects again and writes what
    // was acknowledged.
    f.st().broken = "MERGE".to_owned();
    assert_retried(write(&s, vec![chg(4, Op::Insert, 4, "d", "t2", false)]));
    assert!(write(&s, vec![chg(4, Op::Insert, 4, "d", "t2", true)]).is_ok());
    assert_eq!(f.rows(T).len(), 4);
    // The same key twice in a run is written as two statements.
    f.st().log.clear();
    assert!(
        write(
            &s,
            vec![
                chg(5, Op::Update, 4, "x", "", false),
                chg(6, Op::Update, 4, "y", "", false)
            ]
        )
        .is_ok()
    );
    assert_eq!(f.logged("MERGE"), 2);
    assert!(f.rows(T).join(" ").contains("[v]:y"));
}

/// The checkpoint is kept in the sink's transaction, and read back.
#[test]
fn checkpoint() {
    let ctx = Ctx::new();
    let f = Fake::new();
    let s = sink(&f, |c| {
        c.checkpoint = "sink".to_owned();
        c.checkpoint_table = "akit.ck".to_owned();
    });
    assert!(s.keeps_checkpoint());
    assert_eq!(s.read_checkpoint(&ctx, "p", "L1"), Ok(None));
    let recs = vec![
        chg(1, Op::Insert, 1, "a", "t1", false),
        chg(2, Op::Insert, 2, "b", "t1", true),
        chg(3, Op::Insert, 3, "c", "t2", false),
    ];
    assert!(write(&s, recs).is_ok());
    assert_eq!(
        s.read_checkpoint(&ctx, "p", "L2"),
        Ok(Some((r#"{"n":2}"#.to_owned(), "L1".to_owned())))
    );
    // The open transaction was dropped with the connection.
    assert_eq!(f.rows(T).len(), 2);
    f.fail_on("SELECT [lineage]", Error::Broken("no read".to_owned()), 1);
    assert!(s.read_checkpoint(&ctx, "p", "L2").is_err());
    f.fail_on("IF OBJECT_ID(@p1", Error::Broken("no create".to_owned()), 1);
    assert!(s.read_checkpoint(&ctx, "p", "L2").is_err());
    f.st().dial_err = Some(Error::Broken("no dial".to_owned()));
    assert!(s.read_checkpoint(&ctx, "p", "L2").is_err());
    let plain = sink(&Fake::new(), |_| {});
    assert!(!plain.keeps_checkpoint());
    assert_eq!(plain.read_checkpoint(&ctx, "p", "L"), Ok(None));
}

/// The record the server refuses is found, the records before it committed, whether the error
/// dooms the transaction or not, in statements and in a bulk load.
#[test]
fn bad_record() {
    let cases: Vec<fn(&mut Conf)> = vec![|_| {}, |c| c.bulk_rows = 3, |c| {
        c.upsert = "update_insert".to_owned();
    }];
    for doom in [false, true] {
        for set in &cases {
            let f = Fake::new();
            f.st().doom = doom;
            let s = sink(&f, set);
            let recs = (0..8)
                .map(|i| {
                    let v = if i == 5 {
                        "bad".to_owned()
                    } else {
                        format!("v{i}")
                    };
                    chg(
                        usize::try_from(i).unwrap_or(0) + 1,
                        Op::Insert,
                        i,
                        &v,
                        "",
                        false,
                    )
                })
                .collect();
            assert_refused(write(&s, recs), 5);
            assert_eq!(f.rows(T).len(), 5, "doom {doom}");
            assert!(!f.st().in_tx);
        }
    }
    // A value the bulk load cannot send: the statements take it, and wrote all three.
    let f = Fake::new();
    let s = sink(&f, |c| c.bulk_rows = 2);
    let recs = vec![
        chg(1, Op::Insert, 1, "a", "", false),
        chg(2, Op::Insert, 2, "toolong", "", false),
        chg(3, Op::Insert, 3, "c", "", false),
    ];
    assert!(write(&s, recs).is_ok());
    assert_eq!(f.rows(T).len(), 3);
    // A bad key of a delete.
    let mut del = chg(4, Op::Delete, 0, "", "", false);
    del.key = map(&[("id", RValue::String("bad".to_owned()))]);
    assert_refused(write(&s, vec![del]), 0);
}

/// What fails a batch to be written again, and what is refused at once.
#[test]
fn errors() {
    for key in [
        "BEGIN",
        "MERGE",
        "COMMIT",
        "SET XACT_ABORT",
        "SELECT XACT_STATE",
    ] {
        let f = Fake::new();
        let s = sink(&f, |_| {});
        f.fail_on(key, transient(), 1);
        if key == "SELECT XACT_STATE" {
            f.fail_on("MERGE", server(245, 16, "bad"), 1);
        }
        assert_retried(write(&s, vec![chg(1, Op::Insert, 1, "a", "", false)]));
        assert!(
            write(&s, vec![chg(1, Op::Insert, 1, "a", "", false)]).is_ok(),
            "{key}"
        );
    }
    let f = Fake::new();
    let s = sink(&f, |c| {
        c.ddl = "stop".to_owned();
        c.table = "x.{$namespace}".to_owned();
    });
    let id1 = || map(&[("id", RValue::Int(1))]);
    let n = RValue::Null;
    for r in [
        rec(
            Some(Op::Ddl),
            "dbo.t",
            n.clone(),
            RValue::String("x".repeat(300)),
            n.clone(),
        ),
        rec(None, "dbo.t", n.clone(), n.clone(), n.clone()),
        rec(Some(Op::Insert), "a.b.c", id1(), n.clone(), n.clone()),
        rec(Some(Op::Insert), "t", RValue::Int(1), n.clone(), n.clone()),
        rec(Some(Op::Insert), "t", id1(), RValue::Int(1), n.clone()),
        rec(
            Some(Op::Insert),
            "t",
            id1(),
            map(&[("v", RValue::Int(1))]),
            n.clone(),
        ),
        rec(
            Some(Op::Insert),
            "t",
            id1(),
            map(&[("id", RValue::Null)]),
            n.clone(),
        ),
        rec(
            Some(Op::Insert),
            "t",
            id1(),
            map(&[("id", RValue::Float(f64::NAN))]),
            n.clone(),
        ),
        rec(
            Some(Op::Delete),
            "t",
            map(&[("id", RValue::Null)]),
            n.clone(),
            n.clone(),
        ),
        rec(
            Some(Op::Delete),
            "t",
            map(&[("id", RValue::Float(f64::INFINITY))]),
            n.clone(),
            n.clone(),
        ),
        rec(
            Some(Op::Update),
            "t",
            id1(),
            id1(),
            map(&[("id", RValue::Float(f64::NAN))]),
        ),
    ] {
        let what = format!("{r:?}");
        let res = write(&s, vec![r]);
        assert!(
            matches!(&res, Err(e) if e.index == Some(0) && e.permanent),
            "{what}: {res:?}"
        );
    }
    // ddl report acknowledges it and goes on.
    let rep = sink(&f, |_| {});
    let ddl = rec(
        Some(Op::Ddl),
        "dbo.t",
        n.clone(),
        RValue::String("ALTER".to_owned()),
        n.clone(),
    );
    assert!(write(&rep, vec![ddl]).is_ok());
    f.st().dial_err = Some(Error::Broken("no dial".to_owned()));
    f.break_conns();
    assert_retried(write(&rep, vec![chg(1, Op::Insert, 1, "a", "", false)]));
    assert!(rep.test(&Ctx::new()).is_err());
    // A commit that fails while refusing a record.
    let g = Fake::new();
    let s2 = sink(&g, |_| {});
    g.fail_on("COMMIT", transient(), 1);
    let bad = vec![
        chg(1, Op::Insert, 1, "a", "", false),
        chg(2, Op::Insert, 2, "bad", "", false),
    ];
    assert_retried(write(&s2, bad));
    // A transient error while finding the bad record, and while making the transaction whole
    // again.
    for key in ["@p1, @p2)) AS", "SELECT XACT_STATE"] {
        let h = Fake::new();
        h.st().doom = true;
        let s3 = sink(&h, |_| {});
        h.fail_on(key, transient(), -1);
        let recs = vec![
            chg(1, Op::Insert, 1, "v1", "", false),
            chg(2, Op::Insert, 2, "bad", "", false),
        ];
        assert_retried(write(&s3, recs));
    }
    // A refused record while it is written again on a new connection.
    let k = Fake::new();
    let s4 = sink(&k, |_| {});
    assert!(write(&s4, vec![chg(1, Op::Insert, 1, "a", "t", false)]).is_ok());
    k.break_conns();
    k.fail_on("MERGE", transient(), 1);
    assert_retried(write(&s4, vec![chg(2, Op::Insert, 2, "b", "t", true)]));
    // A bulk load that cannot start, or end.
    for key in ["BULK", "IF OBJECT_ID(N'tempdb", "BULKCLOSE"] {
        let b = Fake::new();
        let s5 = sink(&b, |c| c.bulk_rows = 1);
        if key == "BULKCLOSE" {
            b.st().broken = key.to_owned();
        } else {
            b.fail_on(key, transient(), 1);
        }
        assert_retried(write(&s5, vec![chg(1, Op::Insert, 1, "a", "", false)]));
    }
}

fn col(name: &str, ty: &str) -> Column {
    let mut c = parse_type(ty, Collation::default()).unwrap_or_default();
    c.name = name.to_owned();
    c
}

/// A NULL is sent as its column's type, read once.
#[test]
fn typed_nulls() {
    let ctx = Ctx::new();
    let f = Fake::new();
    f.st().types.insert(
        T.to_owned(),
        vec![col("id", "bigint"), col("B", "varbinary(16)")],
    );
    let s = sink(&f, |_| {});
    let r = |ns: &str, n: i64, extra: bool| {
        let mut fields = vec![("id", RValue::Int(n)), ("b", RValue::Null)];
        if extra {
            fields.push(("x", RValue::Null));
        }
        rec(
            Some(Op::Insert),
            ns,
            map(&[("id", RValue::Int(n))]),
            map(&fields),
            RValue::Null,
        )
    };
    assert!(write(&s, vec![r("dbo.t", 1, true), r("dbo.t", 2, true)]).is_ok());
    assert_eq!(f.logged("SELECT TOP 0"), 1);
    assert_eq!(f.rows(T).len(), 2);
    {
        let mut ws = s.writers();
        let Some(w) = ws.first_mut() else {
            panic!("no writer")
        };
        assert_eq!(
            w.type_of(&ctx, T, "b").ok().as_deref(),
            Some("varbinary(16)")
        );
        assert_eq!(w.type_of(&ctx, T, "x").ok().as_deref(), Some("nvarchar(1)"));
        f.fail_on("SELECT TOP 0", Error::Broken("no table".to_owned()), 1);
        assert!(w.type_of(&ctx, "[dbo].[u]", "b").is_err());
    }
    assert!(write(&s, vec![r("dbo.v", 1, false)]).is_ok());
    f.fail_on("SELECT TOP 0", Error::Broken("no table".to_owned()), 1);
    assert!(write(&s, vec![r("dbo.w", 1, false)]).is_err());
}

/// A column's type changed while connected refuses a NULL sent as the old one; the types are
/// read again and the record written, alone or in a run, and one the new type refuses too
/// fails.
#[test]
fn types_changed() {
    let f = Fake::new();
    f.st()
        .types
        .insert(T.to_owned(), vec![col("id", "bigint"), col("b", "int")]);
    let s = sink(&f, |_| {});
    let r = |n: i64| {
        rec(
            Some(Op::Insert),
            "dbo.t",
            map(&[("id", RValue::Int(n))]),
            map(&[("id", RValue::Int(n)), ("b", RValue::Null)]),
            RValue::Null,
        )
    };
    assert!(write(&s, vec![r(1)]).is_ok());
    // ALTER COLUMN b varbinary(8), on another connection.
    {
        let mut st = f.st();
        st.types.insert(
            T.to_owned(),
            vec![col("id", "bigint"), col("b", "varbinary(8)")],
        );
        st.null_refused = "int".to_owned();
    }
    assert!(write(&s, vec![r(2)]).is_ok());
    {
        let mut st = f.st();
        st.types
            .insert(T.to_owned(), vec![col("id", "bigint"), col("b", "int")]);
        st.null_refused = "varbinary(8)".to_owned();
    }
    assert!(write(&s, vec![r(3), r(4), r(5)]).is_ok());
    assert_eq!(f.rows(T).len(), 5);
    // A type the column refuses whatever it is read as fails its record.
    f.st().null_refused = "int".to_owned();
    assert_refused(write(&s, vec![r(6)]), 0);
    for n in [206, 257, 4815, 4864, 8102] {
        assert!(permanent(&server(n, 16, "")), "{n}");
    }
    assert!(!permanent(&server(1205, 13, "")));
}

/// A source transaction over many batches keeps each row once, acknowledged ones written again
/// on a new connection.
#[test]
fn long_transaction() {
    let f = Fake::new();
    let s = sink(&f, |c| c.transactions = "batch".to_owned());
    for i in 0..50 {
        assert!(
            write(
                &s,
                vec![chg(
                    i + 1,
                    Op::Insert,
                    i64::try_from(i).unwrap_or(0),
                    "v",
                    "big",
                    false
                )]
            )
            .is_ok()
        );
        let ws = s.writers();
        assert_eq!(ws.first().map(|w| w.acked_rows()), Some(i + 1));
    }
    f.break_conns();
    assert!(write(&s, vec![chg(51, Op::Insert, 50, "v", "big", true)]).is_ok());
    assert_eq!(f.rows(T).len(), 51);
    assert!(!f.st().in_tx);
}

/// The row of a key an update changed is deleted.
#[test]
fn key_change() {
    let f = Fake::new();
    let s = sink(&f, |_| {});
    assert!(write(&s, vec![chg(1, Op::Insert, 1, "a", "", false)]).is_ok());
    let mut up = chg(2, Op::Update, 2, "a", "", false);
    up.before = map(&[
        ("id", RValue::Int(1)),
        ("v", RValue::String("a".to_owned())),
    ]);
    assert!(write(&s, vec![up]).is_ok());
    assert_eq!(f.rows(T), vec!["[id]:2,[v]:a".to_owned()]);
    // A before without the key's column deletes nothing.
    let mut up = chg(3, Op::Update, 3, "b", "", false);
    up.before = map(&[("v", RValue::String("a".to_owned()))]);
    assert!(write(&s, vec![up]).is_ok());
    assert_eq!(f.rows(T).len(), 2);
}

#[test]
fn args() {
    let at = Time {
        secs: 1_767_323_045,
        nanos: 5,
        offset: 3600,
    };
    for (v, want) in [
        (RValue::Null, Value::Null),
        (RValue::Bool(true), Value::Bool(true)),
        (RValue::Int(-1), Value::Int(-1)),
        (RValue::Uint(5), Value::Int(5)),
        (
            RValue::Uint(u64::MAX),
            Value::Decimal("18446744073709551615".to_owned()),
        ),
        (RValue::Float(1.5), Value::F64(1.5)),
        (
            RValue::Decimal("1.50".to_owned()),
            Value::Decimal("1.50".to_owned()),
        ),
        (
            RValue::String("s".to_owned()),
            Value::String("s".to_owned()),
        ),
        (RValue::Bytes(vec![1]), Value::Bytes(vec![1])),
        (
            RValue::Time(at),
            Value::DateTime(Time::utc(1_767_323_045, 5)),
        ),
        (
            RValue::Json(r#"{"a": 1}"#.to_owned()),
            Value::String(r#"{"a":1}"#.to_owned()),
        ),
        (
            RValue::Array(vec![RValue::Int(1)]),
            Value::String("[1]".to_owned()),
        ),
    ] {
        let p = arg(&v);
        assert_eq!(p.as_ref().map(|p| &p.value), Ok(&want), "{v:?}");
        assert_eq!(p.map(|p| p.ty), Ok(String::new()));
    }
    let d = arg(&RValue::Date(Date::new(2026, 1, 2)));
    assert_eq!(d.as_ref().map(|p| p.ty.as_str()), Ok("date"));
    assert_eq!(
        d.map(|p| p.value),
        Ok(Value::DateTime(Time::utc(1_767_312_000, 0)))
    );
    assert_eq!(
        arg(&RValue::Date(Date::new(1969, 12, 31))).map(|p| p.value),
        Ok(Value::DateTime(Time::utc(-86_400, 0)))
    );
    assert!(arg(&RValue::Float(f64::NAN)).is_err());
    assert!(!permanent(&Error::Broken("x".to_owned())));
    assert!(permanent(&Error::Refused("x".to_owned())));
    assert!(!permanent(&transient()));
    assert!(permanent(&server(547, 16, "")));
    assert_eq!(quote_table("a.b.c"), Ok("[a].[b].[c]".to_owned()));
    assert_eq!(quote_table("a]b"), Ok("[a]]b]".to_owned()));
    assert!(quote_table("a..b").is_err());
    assert!(quote_table("a.b.c.d").is_err());
}

#[test]
fn provision() {
    let f = Fake::new();
    for set in [
        (|c: &mut Conf| c.table = "{x}".to_owned()) as fn(&mut Conf),
        |c| {
            c.checkpoint = "sink".to_owned();
            c.checkpoint_table = "a.b.c.d".to_owned();
        },
    ] {
        let mut c = Conf::default();
        set(&mut c);
        assert!(MssqlSink::with_dial(&c, f.dial()).is_err());
    }
    let s = sink(&f, |c| c.table = "dbo.{namespace}_copy".to_owned());
    assert!(s.parallel_writes());
    let r = rec(
        Some(Op::Insert),
        "t",
        map(&[("id", RValue::Int(1))]),
        map(&[("id", RValue::Int(1))]),
        RValue::Null,
    );
    assert!(write(&s, vec![r]).is_ok());
    assert_eq!(f.rows("[dbo].[t_copy]"), vec!["[id]:1".to_owned()]);
}

/// The statements as SQL Server reads them.
#[test]
fn statements() {
    let cols = vec!["id".to_owned(), "v".to_owned()];
    let keys = vec!["id".to_owned()];
    assert_eq!(values_of(2, 2), "(VALUES (@p1, @p2), (@p3, @p4))");
    assert_eq!(
        merge_sql(T, &cols, &keys, &values_of(2, 1)),
        "MERGE INTO [dbo].[t] WITH (HOLDLOCK) AS [t] USING (VALUES (@p1, @p2)) AS [s] ([id], [v]) \
         ON [t].[id] = [s].[id] WHEN MATCHED THEN UPDATE SET [t].[v] = [s].[v] \
         WHEN NOT MATCHED THEN INSERT ([id], [v]) VALUES ([s].[id], [s].[v]);"
    );
    assert_eq!(
        merge_sql(T, &keys, &keys, "#akit_stage"),
        "MERGE INTO [dbo].[t] WITH (HOLDLOCK) AS [t] USING #akit_stage AS [s] ON [t].[id] = [s].[id] \
         WHEN NOT MATCHED THEN INSERT ([id]) VALUES ([s].[id]);"
    );
    assert_eq!(
        update_insert_sql(T, &cols, &keys, 1),
        "UPDATE [dbo].[t] SET [v] = @p2 WHERE [id] = @p1; IF @@ROWCOUNT = 0 INSERT INTO [dbo].[t] ([id], [v]) VALUES (@p1, @p2);"
    );
    assert_eq!(
        update_insert_sql(T, &keys, &keys, 1),
        "IF NOT EXISTS (SELECT 1 FROM [dbo].[t] WHERE [id] = @p1) INSERT INTO [dbo].[t] ([id]) VALUES (@p1);"
    );
    assert_eq!(
        delete_sql(T, &cols, 2),
        "DELETE FROM [dbo].[t] WHERE ([id] = @p1 AND [v] = @p2) OR ([id] = @p3 AND [v] = @p4)"
    );
}

/// A run past a statement's parameters is cut into statements of at most 2,000.
#[test]
fn statement_bounds() {
    let f = Fake::new();
    let s = sink(&f, |_| {});
    let recs: Vec<Record> = (0..1500)
        .map(|i| chg(1, Op::Update, i, "v", "", false))
        .collect();
    assert!(write(&s, recs).is_ok());
    assert_eq!(f.logged("MERGE"), 2);
    assert_eq!(f.rows(T).len(), 1500);
}
