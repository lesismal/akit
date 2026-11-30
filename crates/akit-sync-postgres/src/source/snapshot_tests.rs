//! fit's snapshot tests (`source_snapshot_test.go`, and `edges_test.go`'s
//! `TestSnapshotMoreErrors`) against fakes in the process, as fit's: a fake server's tables
//! answering the snapshot's SQL, beside the replication fakes of `tests.rs` (the run's
//! connection, and the temporary slots' connections, each exporting a snapshot).

use std::collections::{HashMap, HashSet};

use akit_sync::{Chunk, Chunker};

use super::super::snapshot::{
    Exporter, PubTable, SnapChunk, SnapTable, SnapshotState, TableInfo, format_ranges, parse_ranges,
};
use super::super::{SqlDialer, parse_source_position};
use super::*;
use crate::wire::{Field, OID_INT4, OID_JSONB, OID_TEXT, ServerError};

type Edit = Arc<dyn Fn(&str, &mut Result<Vec<QueryResult>, Error>) + Send + Sync>;

/// A fake server's tables for the snapshot (fit's `snapDB`): `public.t` keyed by an int id, the
/// first column; `public.f` with no key (`REPLICA IDENTITY FULL`). Rows are text.
struct DbState {
    cat: Catalog,
    rows: HashMap<String, Vec<Vec<Option<String>>>>,
    snaps: HashSet<String>,
    sqls: Vec<String>,
    /// A query containing it fails; `dial` and `export` refuse those dials.
    fail: String,
    /// The `fail_at`-th FETCH fails, from 1.
    fail_at: usize,
    /// A query that is it fails.
    fail_is: String,
    fetch_n: usize,
    open: usize,
    edit: Option<Edit>,
    /// The snapshots are forgotten once the plan is made: the readers find them gone.
    forget_after_plan: bool,
    /// The temporary slots' connections refuse to make one.
    export_slot_err: bool,
    /// The exports' fakes, those of the last [`Fakes::main`].
    exports: Vec<Arc<Fake>>,
    main: Option<Arc<Fake>>,
    first: bool,
}

struct SnapDb {
    m: Mutex<DbState>,
}

fn new_db(n: usize) -> Arc<SnapDb> {
    let mut rows: HashMap<String, Vec<Vec<Option<String>>>> = HashMap::new();
    for i in 1..=n {
        rows.entry("public.t".into()).or_default().push(vec![
            Some(i.to_string()),
            Some(format!("v{i}")),
            None,
        ]);
    }
    for i in 1..=3 {
        rows.entry("public.f".into()).or_default().push(vec![
            Some((100 + i).to_string()),
            Some("f".into()),
            Some(r#"{"x": 1}"#.into()),
        ]);
    }
    Arc::new(SnapDb {
        m: Mutex::new(DbState {
            cat: Catalog::new(),
            rows,
            snaps: HashSet::new(),
            sqls: Vec::new(),
            fail: String::new(),
            fail_at: 0,
            fail_is: String::new(),
            fetch_n: 0,
            open: 0,
            edit: None,
            forget_after_plan: false,
            export_slot_err: false,
            exports: Vec::new(),
            main: None,
            first: true,
        }),
    })
}

fn snap_fields() -> Vec<Field> {
    [("id", OID_INT4), ("v", OID_TEXT), ("doc", OID_JSONB)]
        .iter()
        .map(|(n, o)| Field {
            name: (*n).into(),
            type_oid: *o,
            ..Field::default()
        })
        .collect()
}

/// What follows `pre` in `s`, up to `end`.
fn between<'a>(s: &'a str, pre: &str, end: char) -> Option<&'a str> {
    let i = s.find(pre)? + pre.len();
    let rest = &s[i..];
    Some(&rest[..rest.find(end)?])
}

impl SnapDb {
    fn st(&self) -> std::sync::MutexGuard<'_, DbState> {
        self.m.lock().unwrap()
    }

    fn queries(&self) -> String {
        self.st().sqls.join("\n")
    }

    /// A fake run connection answering from the catalog, its exports told to this db.
    fn main(self: &Arc<SnapDb>) -> Arc<Fake> {
        let db = Arc::clone(self);
        let f = Fake::new(move |sql| db.st().cat.answer(sql));
        let db = Arc::clone(self);
        f.st().on_export = Some(Arc::new(move |id: &str| {
            db.st().snaps.insert(id.to_owned());
        }));
        f
    }

    /// The fakes the source dials next: `main` first, then a temporary slot's for each
    /// export (fit's `useFakes`).
    fn use_main(&self, main: &Arc<Fake>) {
        let mut s = self.st();
        s.main = Some(Arc::clone(main));
        s.first = true;
        s.exports.clear();
    }

    fn exports(&self) -> usize {
        self.st().exports.len()
    }

    fn dialer(self: &Arc<SnapDb>) -> Dialer {
        let db = Arc::clone(self);
        Arc::new(move |_: &Ctx| {
            let mut s = db.st();
            if s.first {
                s.first = false;
                let f = Arc::clone(s.main.as_ref().unwrap());
                return Ok(Box::new(FakeConn { f, cur: Vec::new() }) as Box<dyn ReplConn>);
            }
            if s.fail == "export" {
                return Err("export refused".into());
            }
            let f = Fake::new(|sql| Err(Error::Other(format!("unexpected {sql}"))));
            f.st().point = 0x50 + 0x10 * s.exports.len() as u64;
            if s.export_slot_err {
                f.st().slot_err = Some(Error::Other("no slots left".into()));
            }
            let db2 = Arc::clone(&db);
            f.st().on_export = Some(Arc::new(move |id: &str| {
                db2.st().snaps.insert(id.to_owned());
            }));
            s.exports.push(Arc::clone(&f));
            Ok(Box::new(FakeConn { f, cur: Vec::new() }) as Box<dyn ReplConn>)
        })
    }

    fn sql_dialer(self: &Arc<SnapDb>) -> SqlDialer {
        let db = Arc::clone(self);
        Arc::new(move |_: &Ctx| {
            let mut s = db.st();
            if s.fail == "dial" {
                return Err("dial refused".into());
            }
            if s.forget_after_plan && s.sqls.iter().any(|q| q.contains("count(*)")) {
                s.snaps.clear();
            }
            s.open += 1;
            Ok(Box::new(SqlFake {
                db: Arc::clone(&db),
                cursor: Vec::new(),
            }) as Box<dyn SqlConn>)
        })
    }

    /// The source of `extra`'s params on this db's fakes, `main` its run's connection.
    fn source(self: &Arc<SnapDb>, extra: &[(&str, &str)], main: &Arc<Fake>) -> Arc<PgSource> {
        self.use_main(main);
        Arc::new(
            PgSource::with_dials(
                &conf(&params(extra)).unwrap(),
                self.dialer(),
                self.sql_dialer(),
            )
            .unwrap(),
        )
    }
}

/// A connection to a [`SnapDb`] (fit's `sqlFake`).
struct SqlFake {
    db: Arc<SnapDb>,
    cursor: Vec<Vec<Option<String>>>,
}

impl Drop for SqlFake {
    fn drop(&mut self) {
        self.db.st().open -= 1;
    }
}

fn text_rows(rs: &[Vec<Option<String>>]) -> Vec<QueryResult> {
    vec![QueryResult {
        rows: rs
            .iter()
            .map(|r| {
                r.iter()
                    .map(|v| v.as_ref().map(|s| s.as_bytes().to_vec()))
                    .collect()
            })
            .collect(),
        ..QueryResult::default()
    }]
}

impl SqlFake {
    fn answer(&mut self, sql: &str) -> Result<Vec<QueryResult>, Error> {
        let mut db = self.db.st();
        db.sqls.push(sql.to_owned());
        if !db.fail.is_empty() && sql.contains(&db.fail) || sql == db.fail_is {
            return Err(Error::Other(format!("query failed: {}", db.fail)));
        }
        if let Some(id) = between(sql, "SET TRANSACTION SNAPSHOT '", '\'') {
            if !db.snaps.contains(id) {
                return Err(Error::Server(Box::new(ServerError {
                    severity: "ERROR".into(),
                    code: "22023".into(),
                    message: "invalid snapshot identifier".into(),
                    ..ServerError::default()
                })));
            }
        }
        let table = between(sql, "FROM \"public\".\"", '"')
            .map(|t| format!("public.{t}"))
            .unwrap_or_default();
        let rows = db.rows.get(&table).cloned().unwrap_or_default();
        if sql.starts_with("BEGIN") || sql == "COMMIT" || sql.starts_with("SET TRANSACTION") {
            return Ok(Vec::new());
        }
        if sql.starts_with("SELECT count(*)") {
            return Ok(rows_of(&[&[Some(&rows.len().to_string())]]));
        }
        if let Some(every) = between(sql, "akit_rn % ", ' ') {
            let every: usize = every.parse().unwrap();
            let out: Vec<Vec<Option<String>>> = rows
                .iter()
                .enumerate()
                .filter(|(i, _)| (i + 1) % every == 1 && *i > 0)
                .map(|(_, r)| vec![r[0].clone()])
                .collect();
            return Ok(text_rows(&out));
        }
        if sql.starts_with("DECLARE akit_snapshot") {
            let mut conds = Vec::new();
            let mut rest = sql;
            while let Some(i) = rest.find("(\"id\") ") {
                rest = &rest[i + 7..];
                let (op, r) = rest.split_once(' ').unwrap();
                let b: i64 = between(r, "('", '\'').unwrap().parse().unwrap();
                conds.push((op.to_owned(), b));
            }
            self.cursor = rows
                .into_iter()
                .filter(|r| {
                    let id: i64 = r[0].as_deref().unwrap().parse().unwrap();
                    conds.iter().all(|(op, b)| match op.as_str() {
                        ">=" => id >= *b,
                        "<" => id < *b,
                        ">" => id > *b,
                        _ => false,
                    })
                })
                .collect();
            return Ok(Vec::new());
        }
        if let Some(n) = sql
            .strip_prefix("FETCH ")
            .and_then(|r| r.strip_suffix(" FROM akit_snapshot"))
        {
            db.fetch_n += 1;
            if db.fail_at > 0 && db.fetch_n == db.fail_at {
                return Err(Error::Other("fetch failed".into()));
            }
            let n: usize = n.parse().unwrap();
            let n = n.min(self.cursor.len());
            let mut res = text_rows(&self.cursor[..n]);
            res[0].fields = snap_fields();
            self.cursor.drain(..n);
            return Ok(res);
        }
        db.cat.answer(sql)
    }
}

/// A result of text rows; `None` is NULL.
fn rows_of(rs: &[&[Option<&str>]]) -> Vec<QueryResult> {
    rows(rs)
}

impl SqlConn for SqlFake {
    fn server_version(&self) -> u32 {
        160_000
    }

    fn simple_query(&mut self, sql: &str) -> Result<Vec<QueryResult>, Error> {
        let mut res = self.answer(sql);
        let edit = self.db.st().edit.clone();
        if let Some(e) = edit {
            e(sql, &mut res);
        }
        res
    }
}

/// A record as the snapshot's tests compare it (fit's `snapRec`).
fn snap_rec(r: &Record) -> String {
    let mut s = format!(
        "{} {} {} {}",
        r.namespace,
        r.op.map_or("", Op::name),
        json(&r.key),
        json(&r.after)
    );
    if !r.tx.id.is_empty() {
        s += &format!(" tx {}", r.tx.id);
    }
    s
}

/// What a run gives: its result, its records, and the starts it saved.
struct Ran {
    res: Result<(), String>,
    recs: Vec<Record>,
    starts: Vec<String>,
}

/// Runs `s` from `from` to its end, emitting `n` records at most (the next refused), the
/// starts saved with `save`'s answer.
fn run_n(
    s: &PgSource,
    from: Option<&str>,
    n: usize,
    save: impl Fn(&str) -> Result<(), String> + Sync,
) -> Ran {
    let recs: Mutex<Vec<Record>> = Mutex::new(Vec::new());
    let starts: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let emit = |r: Record| {
        let mut g = recs.lock().unwrap();
        if g.len() == n {
            return Err(Stopped);
        }
        g.push(r);
        Ok(())
    };
    let start = |p: &str| {
        assert!(
            recs.lock().unwrap().is_empty(),
            "a start saved after a record"
        );
        starts.lock().unwrap().push(p.to_owned());
        save(p)
    };
    let run = Run::new(from.map(str::to_owned), false, "p", &emit).with_start(&start);
    let res = s.run(&Ctx::new(), &run);
    Ran {
        res,
        recs: recs.into_inner().unwrap(),
        starts: starts.into_inner().unwrap(),
    }
}

fn assert_stream_broke(res: Result<(), String>) {
    let e = res.unwrap_err();
    assert!(e.ends_with("the stream broke"), "{e}");
}

fn ok_save(_: &str) -> Result<(), String> {
    Ok(())
}

fn broke(f: &Fake) {
    f.push(Msg::Err("the stream broke".into()));
}

fn held_id(s: &PgSource) -> Option<String> {
    s.held.m.lock().unwrap().0.as_ref().map(|e| e.id.clone())
}

/// The last position among `recs`.
fn last_position(recs: &[Record]) -> String {
    recs.iter()
        .rev()
        .find_map(|r| r.position.clone())
        .expect("no position")
}

fn snap_of(p: &str) -> (Lsn, Option<SnapshotState>) {
    parse_source_position(Some(p)).unwrap()
}

/// fit's `TestSnapshotNewSlot`: the snapshot of a slot just made, read in chunks in parallel,
/// then the stream from its consistent point.
#[test]
fn snapshot_new_slot() {
    let db = new_db(25);
    {
        let mut st = db.st();
        st.cat.slot = false;
        st.cat.publ = false;
    }
    let main = db.main();
    main.st().point = 0x40;
    let s = db.source(
        &[
            ("snapshot", r#""initial""#),
            ("create", "true"),
            ("tables", r#"["t", "f"]"#),
            ("chunk_rows", "10"),
            ("snapshot_parallel", "2"),
        ],
        &main,
    );
    for m in [
        rel(1, "t", b'd', &["id"]),
        begin(0x100, 10),
        ins(1, &[Some("26"), Some("new"), None]),
        commit(0x110),
    ] {
        main.data(&m.0);
    }
    let run = start(&s, None, false);
    run.wait(29);
    let recs = run.recs.lock().unwrap().clone();
    let starts = run.starts.lock().unwrap().clone();
    assert_eq!(run.end().unwrap_err(), Stopped.to_string());
    {
        let st = main.st();
        assert_eq!(st.created.len(), 1);
        assert_eq!(st.created[0].snapshot, Snapshot::Export);
        assert_eq!(st.start, Some(Lsn(0x40)));
    }
    let mut seen = HashSet::new();
    let mut last = None;
    for (i, r) in recs[..28].iter().enumerate() {
        assert!(
            r.tx.id.is_empty() && r.source == "postgres" && r.op == Some(Op::Insert),
            "record {i}: {r:?}"
        );
        seen.insert(snap_rec(r));
        if let Some(p) = &r.position {
            last = Some(snap_of(p));
        }
    }
    assert_eq!(seen.len(), 28);
    assert!(seen.contains(
        r#"public.t insert {"map":{"id":{"int":7}}} {"map":{"id":{"int":7},"v":"v7","doc":null}}"#
    ));
    assert!(seen.contains(
        r#"public.f insert {"map":{"id":{"int":101},"v":"f","doc":{"json":{"x":1}}}} {"map":{"id":{"int":101},"v":"f","doc":{"json":{"x":1}}}}"#
    ));
    assert_eq!(recs[27].position.as_deref(), Some(r#"{"lsn":"0/40"}"#));
    assert!(last.unwrap().1.is_none());
    assert_eq!(
        snap_rec(&recs[28]),
        r#"public.t insert {"map":{"id":{"int":26}}} {"map":{"id":{"int":26},"v":"new","doc":null}} tx 10"#
    );
    // The start saved: the snapshot's, none of it read.
    assert_eq!(
        starts,
        [
            r#"{"lsn":"0/40","snapshot":{"id":"snap-slot","tables":[{"name":"public.f","chunks":1},{"name":"public.t","chunks":3}]}}"#
        ]
    );
    let q = db.queries();
    // public.f (keyless) whole, public.t in three chunks, each in the snapshot exported, and
    // the plan.
    assert_eq!(
        q.matches("SET TRANSACTION SNAPSHOT 'snap-slot'").count(),
        5,
        "{q}"
    );
    assert!(q.contains(r#"("id") >= ('11') AND ("id") < ('21')"#), "{q}");
    assert_eq!(db.st().open, 0, "connections left open");
}

/// fit's `TestSnapshotResume`: a snapshot of a temporary slot failed half way; the next run
/// resumes in the snapshot held, and one after the exporter is gone reads the unfinished tables
/// again from a new one.
#[test]
fn snapshot_resume() {
    let db = new_db(30);
    let main = db.main();
    let s = db.source(
        &[
            ("snapshot", r#""initial""#),
            ("chunk_rows", "10"),
            ("snapshot_parallel", "1"),
        ],
        &main,
    );
    // public.f's 3, then 12 of public.t: two chunks, the second under way.
    let r = run_n(&s, None, 15, ok_save);
    assert_eq!(r.res.unwrap_err(), Stopped.to_string());
    assert_eq!(db.exports(), 1);
    let id = held_id(&s).expect("no exporter held");
    assert!(id.starts_with("snap-akit_snapshot_"), "{id}");
    let from = last_position(&r.recs);
    let (lsn, st) = snap_of(&from);
    let st = st.unwrap();
    assert_eq!(
        (lsn, st.id.as_str(), st.tables.len()),
        (Lsn(0x50), id.as_str(), 2)
    );
    assert_eq!(st.done, "0-1");

    // Resumed in the snapshot held: on after the last position's.
    let main2 = db.main();
    db.use_main(&main2);
    let r = run_n(&s, Some(&from), 5, ok_save);
    assert_eq!(r.res.unwrap_err(), Stopped.to_string());
    assert_eq!(db.exports(), 0, "a new export");
    assert_eq!(r.recs[0].key.get("id").map(Value::as_int), Some(11));
    assert!(r.starts.is_empty());

    // The exporter gone: public.f is done, public.t read again whole from a new snapshot; the
    // stream starts at the first one's point.
    s.drop_held();
    let main3 = db.main();
    db.use_main(&main3);
    broke(&main3);
    let r = run_n(&s, Some(&from), 1000, ok_save);
    assert_stream_broke(r.res);
    assert_eq!(db.exports(), 1);
    assert_eq!(r.recs.len(), 30);
    assert_eq!(main3.st().start, Some(Lsn(0x50)));
    assert!(r.recs.iter().all(|r| r.namespace == "public.t"));
    assert_eq!(r.recs[29].position.as_deref(), Some(r#"{"lsn":"0/50"}"#));

    // A checkpoint whose snapshot has every table done starts the stream.
    let main4 = db.main();
    db.use_main(&main4);
    broke(&main4);
    let done = r#"{"lsn":"0/50","snapshot":{"id":"x","tables":[{"name":"public.t","chunks":2}],"done":"0-1"}}"#;
    let r = run_n(&s, Some(done), 1000, ok_save);
    assert!(r.res.is_err());
    assert_eq!(db.exports(), 0);
    assert_eq!(main4.st().start, Some(Lsn(0x50)));
    assert_eq!(db.st().open, 0, "connections left open");
}

/// fit's `TestSnapshotSavesStart`: a new snapshot's start, none of it read, is saved before its
/// first record; a run from it, the exporter gone, reads every table again from a new snapshot
/// and streams from the first one's point. A start that cannot be saved fails the run before
/// any record.
#[test]
fn snapshot_saves_start() {
    let db = new_db(30);
    let main = db.main();
    let s = db.source(
        &[
            ("snapshot", r#""initial""#),
            ("chunk_rows", "10"),
            ("snapshot_parallel", "1"),
        ],
        &main,
    );
    let r = run_n(&s, None, 0, ok_save);
    assert_eq!(r.res.unwrap_err(), Stopped.to_string());
    assert_eq!((r.starts.len(), db.exports()), (1, 1));
    let (lsn, st) = snap_of(&r.starts[0]);
    let st = st.unwrap();
    assert_eq!(lsn, Lsn(0x50));
    assert!(st.done.is_empty() && st.at.is_empty());
    assert_eq!(
        st.tables,
        [
            SnapTable {
                name: "public.f".into(),
                chunks: 1
            },
            SnapTable {
                name: "public.t".into(),
                chunks: 3
            }
        ]
    );
    // Killed then: no exporter held by another process.
    s.drop_held();
    let main2 = db.main();
    db.use_main(&main2);
    broke(&main2);
    let r2 = run_n(&s, Some(&r.starts[0]), 1000, |p| {
        panic!("a start saved again: {p}")
    });
    assert_stream_broke(r2.res);
    assert_eq!((db.exports(), r2.recs.len()), (1, 33));
    assert_eq!(main2.st().start, Some(Lsn(0x50)));

    // The start not saved.
    let main3 = db.main();
    db.use_main(&main3);
    let r3 = run_n(&s, None, 1000, |_| Err("the disk is full".into()));
    assert_eq!(r3.res.unwrap_err(), "the disk is full");
    assert!(r3.recs.is_empty());
    assert!(held_id(&s).is_none());
    assert_eq!(db.st().open, 0, "connections left open");
}

/// The gap of an empty snapshot (I186): a snapshot that reads no row emits no record, and
/// one of no table reads nothing at all; either saves its start before the stream, so a run
/// killed before its first checkpoint neither snapshots again into a later stream nor starts
/// from wherever the slot is by then.
#[test]
fn snapshot_empty_saves_start() {
    // Tables with no rows: the snapshot's own start, read again from a new snapshot by the next
    // run, which streams from the first one's point.
    let db = new_db(0);
    db.st().rows.clear();
    let main = db.main();
    broke(&main);
    let s = db.source(&[("snapshot", r#""initial""#)], &main);
    let r = run_n(&s, None, 1000, ok_save);
    assert_stream_broke(r.res);
    assert!(r.recs.is_empty());
    assert_eq!(r.starts.len(), 1);
    let (l, st) = snap_of(&r.starts[0]);
    let st = st.unwrap();
    assert_eq!(l, Lsn(0x50));
    assert!(st.id.starts_with("snap-akit_snapshot_"), "{}", st.id);
    assert_eq!(
        st.tables,
        [
            SnapTable {
                name: "public.f".into(),
                chunks: 1
            },
            SnapTable {
                name: "public.t".into(),
                chunks: 1
            }
        ]
    );
    assert_eq!(main.st().start, Some(Lsn(0x50)));
    let main2 = db.main();
    db.use_main(&main2);
    broke(&main2);
    let r2 = run_n(&s, Some(&r.starts[0]), 1000, |p| panic!("saved {p}"));
    assert_stream_broke(r2.res);
    assert_eq!(db.exports(), 1);
    assert_eq!(main2.st().start, Some(Lsn(0x50)));

    // No table at all: the stream's start, the slot's confirmed position, saved before it.
    let db = new_db(0);
    let main = {
        let db2 = Arc::clone(&db);
        let f = Fake::new(move |sql| {
            if sql.starts_with("SELECT schemaname") {
                return Ok(rows(&[]));
            }
            db2.st().cat.answer(sql)
        });
        f.st().on_export = None;
        f
    };
    db.st().cat.slot_row.push("0/1A0".into());
    broke(&main);
    let s = db.source(&[("snapshot", r#""initial""#)], &main);
    let r = run_n(&s, None, 1000, ok_save);
    assert_stream_broke(r.res);
    assert_eq!(r.starts, [r#"{"lsn":"0/1A0"}"#]);
    assert_eq!(db.exports(), 0);
    assert_eq!(main.st().start, Some(Lsn(0)));
}

/// fit's `TestSnapshotErrors`: what fails while a snapshot is read, and whether the exporter is
/// kept for the next run.
#[test]
fn snapshot_errors() {
    let p: &[(&str, &str)] = &[("snapshot", r#""initial""#), ("chunk_rows", "10")];
    type Change = fn(&mut DbState);
    let cases: &[(&str, Option<Change>, Option<&str>, &str, bool)] = &[
        (
            "export refused",
            Some(|d| d.fail = "export".into()),
            None,
            "export refused",
            false,
        ),
        (
            "dial refused",
            Some(|d| d.fail = "dial".into()),
            None,
            "dial refused",
            false,
        ),
        (
            "count fails",
            Some(|d| d.fail = "count(*)".into()),
            None,
            "counting public.f",
            false,
        ),
        (
            "split fails",
            Some(|d| d.fail = "akit_rn".into()),
            None,
            "splitting public.t",
            false,
        ),
        (
            "declare fails",
            Some(|d| d.fail = "DECLARE".into()),
            None,
            "reading public.",
            true,
        ),
        (
            "fetch fails",
            Some(|d| d.fail_at = 1),
            None,
            "fetch failed",
            true,
        ),
        (
            "begin fails",
            Some(|d| d.fail_is = "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY".into()),
            None,
            "query failed",
            true,
        ),
        (
            "commit fails",
            Some(|d| d.fail = "COMMIT".into()),
            None,
            "COMMIT",
            false,
        ),
        (
            "bad done",
            None,
            Some(
                r#"{"lsn":"0/1","snapshot":{"id":"x","tables":[{"name":"public.t","chunks":1}],"done":"5"}}"#,
            ),
            "chunks done",
            false,
        ),
    ];
    for (name, edit, from, want, held) in cases {
        let db = new_db(30);
        if let Some(e) = edit {
            e(&mut db.st());
        }
        let main = db.main();
        broke(&main);
        let s = db.source(p, &main);
        let r = run_n(&s, *from, 1000, ok_save);
        let e = r.res.unwrap_err();
        assert!(e.contains(want), "{name}: {e}, want {want:?}");
        assert_eq!(held_id(&s).is_some(), *held, "{name}: held");
        s.drop_held();
    }

    // An exporter whose snapshot is gone is not held.
    let db = new_db(5);
    db.st().forget_after_plan = true;
    let main = db.main();
    let s = db.source(p, &main);
    let r = run_n(&s, None, 1000, ok_save);
    let e = r.res.unwrap_err();
    assert!(e.starts_with(super::super::snapshot::GONE), "{e}");
    assert!(held_id(&s).is_none());

    // A held exporter expires; one held after it closes it.
    let mut s =
        PgSource::with_dial(&conf(&params(&[])).unwrap(), Catalog::new().fake().dialer()).unwrap();
    s.hold_for = Duration::from_millis(1);
    let f = Catalog::new().fake();
    let b = Catalog::new().fake();
    s.hold(Exporter::with_conn("a", (f.dialer())(&Ctx::new()).unwrap()));
    s.hold(Exporter::with_conn("b", (b.dialer())(&Ctx::new()).unwrap()));
    wait_for("the first closed", || f.st().closed == 1);
    wait_for("the second expired", || held_id(&s).is_none());
    assert_eq!(b.st().closed, 1);
    // Taken before it expires, it is not closed by its timer.
    s.hold_for = Duration::from_millis(20);
    let c = Catalog::new().fake();
    s.hold(Exporter::with_conn("c", (c.dialer())(&Ctx::new()).unwrap()));
    let e = s.take_held().unwrap();
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(c.st().closed, 0);
    drop(e);
    assert_eq!(c.st().closed, 1);
    // A source dropped closes the exporter it holds.
    s.hold_for = Duration::from_secs(3600);
    let d = Catalog::new().fake();
    s.hold(Exporter::with_conn("d", (d.dialer())(&Ctx::new()).unwrap()));
    drop(s);
    assert_eq!(d.st().closed, 1);
}

/// fit's `TestSnapshotMoreErrors`: a reader's `SET TRANSACTION` refused for another reason
/// than a snapshot gone, rows of the wrong width, the plan's transaction refused, the
/// temporary slot refused; a held exporter not the checkpoint's; one whose chunks done do not
/// fit its plan.
#[test]
fn snapshot_more_errors() {
    let p: &[(&str, &str)] = &[("snapshot", r#""initial""#), ("chunk_rows", "10")];
    let set_refused: Edit = Arc::new(|sql, res| {
        if sql.starts_with("SET TRANSACTION SNAPSHOT") {
            *res = Err(Error::Server(Box::new(ServerError {
                severity: "ERROR".into(),
                code: "25001".into(),
                message: "a transaction is under way".into(),
                ..ServerError::default()
            })));
        }
    });
    let row_width: Edit = Arc::new(|sql, res| {
        if sql.starts_with("FETCH") {
            if let Ok(r) = res {
                if let Some(r) = r.first_mut() {
                    r.fields.truncate(2);
                }
            }
        }
    });
    for (name, edit, fail, slot_err, want) in [
        (
            "set refused",
            Some(set_refused),
            "",
            false,
            "a transaction is under way",
        ),
        ("row width", Some(row_width), "", false, "columns for 3"),
        (
            "plan begin",
            None,
            "; SET TRANSACTION SNAPSHOT",
            false,
            "query failed",
        ),
        (
            "export slot",
            None,
            "",
            true,
            "a temporary slot for the snapshot: postgres: no slots left",
        ),
    ] {
        let db = new_db(30);
        db.st().edit = edit;
        fail.clone_into(&mut db.st().fail);
        let main = db.main();
        broke(&main);
        db.st().export_slot_err = slot_err;
        let s = db.source(p, &main);
        let r = run_n(&s, None, 1000, ok_save);
        let e = r.res.unwrap_err();
        assert!(e.contains(want), "{name}: {e}, want {want:?}");
        assert!(!e.starts_with(super::super::snapshot::GONE), "{name}: {e}");
        s.drop_held();
    }

    // A held exporter that is not the checkpoint's goes; a new snapshot is read.
    let db = new_db(3);
    let main = db.main();
    broke(&main);
    let s = db.source(p, &main);
    let other = Catalog::new().fake();
    s.hold(Exporter::with_conn(
        "other",
        (other.dialer())(&Ctx::new()).unwrap(),
    ));
    let r = run_n(&s, None, 1000, ok_save);
    assert_stream_broke(r.res);
    assert_eq!(r.recs.len(), 6);
    assert_eq!(other.st().closed, 1);

    // The held exporter is the checkpoint's, but its chunks done do not fit its plan: the run
    // fails and the exporter goes.
    let db = new_db(5);
    let main = db.main();
    let s = db.source(p, &main);
    let held = Catalog::new().fake();
    let mut e = Exporter::with_conn("x", (held.dialer())(&Ctx::new()).unwrap());
    e.plan = vec![SnapChunk {
        t: Arc::new(TableInfo::default()),
        lo: None,
        hi: None,
    }];
    s.hold(e);
    let from = r#"{"lsn":"0/1","snapshot":{"id":"x","tables":[{"name":"public.t","chunks":1}],"done":"5"}}"#;
    let r = run_n(&s, Some(from), 1000, ok_save);
    assert!(r.res.unwrap_err().contains("chunks done"));
    assert_eq!(held.st().closed, 1);
    assert!(held_id(&s).is_none());
}

/// fit's `TestSnapshotJob`: a job's chunks planned and read, each in a transaction of its own.
#[test]
fn snapshot_job() {
    let ctx = Ctx::new();
    let db = new_db(25);
    let main = db.main();
    let s = db.source(&[("snapshot", r#""initial""#), ("chunk_rows", "10")], &main);
    let plan = s.chunks(&ctx).unwrap();
    let ch = |lo: Option<&str>, hi: Option<&str>, ns: &str, rows: i64| Chunk {
        namespace: ns.into(),
        lo: lo.map(str::to_owned),
        hi: hi.map(str::to_owned),
        rows,
    };
    assert_eq!(
        plan,
        [
            ch(None, None, "public.f", 3),
            ch(None, Some(r#"["11"]"#), "public.t", 10),
            ch(Some(r#"["11"]"#), Some(r#"["21"]"#), "public.t", 10),
            ch(Some(r#"["21"]"#), None, "public.t", 5),
        ]
    );
    let got: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let last: Mutex<Option<String>> = Mutex::new(None);
    let mut emit = |r: Record| {
        got.lock().unwrap().push(snap_rec(&r));
        last.lock().unwrap().clone_from(&r.position);
        Ok(())
    };
    let got = || got.lock().unwrap().clone();
    let last = || last.lock().unwrap().clone();
    s.read_chunk(&ctx, &plan[2], Some(r#"{"key":["15"]}"#), &mut emit)
        .unwrap();
    assert_eq!(got().len(), 5);
    assert!(
        got()[0].starts_with(r#"public.t insert {"map":{"id":{"int":16}}}"#),
        "{:?}",
        got()
    );
    assert_eq!(last().as_deref(), Some(r#"{"key":["20"]}"#));
    // A keyless table's chunk is read whole, from wherever.
    s.read_chunk(&ctx, &plan[0], Some(r#"{"key":["1"]}"#), &mut emit)
        .unwrap();
    assert_eq!(got().len(), 8);
    assert!(last().is_none());
    assert!(
        !db.queries().contains("SET TRANSACTION SNAPSHOT"),
        "a job's chunk took a snapshot"
    );
    for (c, from, want) in [
        (&plan[1], Some("x"), "the chunk's position"),
        (&plan[1], Some(r#"{"key":[1]}"#), "is not a key of public.t"),
        (
            &ch(None, None, "public.gone", 0),
            None,
            "no longer to be read",
        ),
    ] {
        let e = s.read_chunk(&ctx, c, from, &mut emit).unwrap_err();
        assert!(e.contains(want), "{c:?}: {e}, want {want:?}");
    }
    db.st().fail = "dial".into();
    assert!(s.read_chunk(&ctx, &plan[1], None, &mut emit).is_err());
    assert!(s.chunks(&ctx).is_err());
    db.st().fail = "count(*)".into();
    assert!(s.chunks(&ctx).is_err());
    db.st().fail = "SELECT pubupdate".into();
    assert!(s.chunks(&ctx).is_err());
    s.forget_job_tables();
    assert!(s.read_chunk(&ctx, &plan[1], None, &mut emit).is_err());
    db.st().fail.clear();
    assert_eq!(db.st().open, 0, "connections left open");

    // With no publication, tables; snapshot never plans none.
    {
        let mut st = db.st();
        st.cat.publ = false;
        st.cat.idents.truncate(1);
    }
    let s = db.source(
        &[("snapshot", r#""initial""#), ("tables", r#"["t"]"#)],
        &main,
    );
    assert_eq!(s.chunks(&ctx).unwrap(), [ch(None, None, "public.t", 25)]);
    let s = db.source(&[], &main);
    assert!(s.chunks(&ctx).unwrap().is_empty());
    assert!(s.chunker().is_some());
}

/// fit's `TestSnapshotTables`: how tables are read: keys, column lists, row filters and the
/// progress's ranges.
#[test]
fn snapshot_tables() {
    let v = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();
    let publ = PubTable {
        cols: v(&["a", "b", "id"]),
        filter: "a > 1".into(),
    };
    let ti = TableInfo::new(
        "s.u",
        "i",
        &v(&["id"]),
        &v(&["b", "a"]),
        &v(&["a", "b", "c", "id"]),
        Some(&publ),
    );
    assert_eq!(
        (ti.cols.clone(), ti.key.clone(), ti.order.clone()),
        (v(&["a", "b", "id"]), vec![0, 1], vec![1, 0])
    );
    assert_eq!(
        ti.where_(Some(&v(&["1", "2"])), None, None).unwrap(),
        r#" WHERE (a > 1) AND ("b", "a") >= ('1', '2')"#
    );
    assert!(ti.where_(Some(&v(&["1"])), None, None).is_err());
    let ti = TableInfo::new("public.f", "f", &[], &[], &v(&["a", "b"]), None);
    assert_eq!((ti.key.clone(), ti.order.clone()), (vec![0, 1], vec![]));
    let ti = TableInfo::new("public.d", "d", &[], &[], &v(&["a"]), None);
    assert!(ti.key.is_empty() && ti.order.is_empty());
    let ti = TableInfo::new("public.k", "d", &v(&["x"]), &[], &v(&["a"]), None);
    assert!(ti.key.is_empty(), "a key of a column not read");
    let ti = TableInfo::new("public.d", "d", &[], &[], &v(&["a"]), None);
    let (rec, key) = ti.record(&snap_fields()[..1], &[None]);
    assert!(rec.key.is_null() && key.is_none());
    assert_eq!(snap_rec(&rec), r#"public.d insert null {"map":{"a":null}}"#);

    for (set, want) in [
        (vec![], ""),
        (vec![true, true, false, true], "0-1,3"),
        (vec![false, true, true, true], "1-3"),
    ] {
        assert_eq!(format_ranges(&set), want, "{set:?}");
        let back = parse_ranges(want, set.len()).unwrap();
        assert_eq!(format_ranges(&back), want);
    }
    for bad in ["x", "1-x", "3-1", "9", "-1", ","] {
        assert!(parse_ranges(bad, 5).is_err(), "{bad:?} read");
    }
    let t = |n: &str, c: i64| SnapTable {
        name: n.into(),
        chunks: c,
    };
    let mut st = SnapshotState {
        tables: vec![t("a", 2), t("b", 1), t("c", 0)],
        done: "0-1".into(),
        ..SnapshotState::default()
    };
    assert_eq!(st.unfinished().unwrap(), ["b", "c"]);
    st.done = "1,0,2".into();
    assert_eq!(st.unfinished().unwrap(), ["c"]);
    st.done = "x".into();
    assert!(st.unfinished().is_err());
    // A count of chunks no plan has is not allocated.
    let huge = SnapshotState {
        tables: vec![t("a", i64::MAX), t("b", 1)],
        done: "0-5".into(),
        ..SnapshotState::default()
    };
    assert_eq!(huge.unfinished().unwrap(), ["a", "b"]);

    // The position, byte for byte fit's, read back.
    let full = r#"{"lsn":"0/50","snapshot":{"id":"s<1>","tables":[{"name":"public.t","chunks":3}],"done":"0","at":[{"chunk":1,"key":["a\u0026b"]}]}}"#;
    let (l, st) = parse_source_position(Some(full)).unwrap();
    let st = st.unwrap();
    assert_eq!(
        (l, st.id.as_str(), st.at.clone()),
        (Lsn(0x50), "s<1>", vec![(1, v(&["a&b"]))])
    );
    assert_eq!(
        super::super::snapshot::position(l, Some(&st)),
        r#"{"lsn":"0/50","snapshot":{"id":"s\u003c1\u003e","tables":[{"name":"public.t","chunks":3}],"done":"0","at":[{"chunk":1,"key":["a\u0026b"]}]}}"#
    );
    for bad in [
        r#"{"lsn":"0/1","snapshot":5}"#,
        r#"{"lsn":"0/1","snapshot":{"tables":5}}"#,
        r#"{"lsn":"0/1","snapshot":{"tables":[{"chunks":"x"}]}}"#,
        r#"{"lsn":"0/1","snapshot":{"at":[{"key":[1]}]}}"#,
        r#"{"lsn":"0/1","snapshot":{"at":[5]}}"#,
        r#"{"lsn":"0/1","snapshot":{"id":5}}"#,
        r#"{"lsn":"0/1","snapshot":{"done":5}}"#,
        r#"{"lsn":"0/1","snapshot":{"tables":[{"chunks":1.5}]}}"#,
    ] {
        assert!(parse_source_position(Some(bad)).is_err(), "{bad}");
    }
    assert!(
        parse_source_position(Some(r#"{"lsn":"0/1","snapshot":null}"#))
            .unwrap()
            .1
            .is_none()
    );

    // The publication's column lists and row filters, from 15.
    let cat = Catalog::new();
    let f = Fake::new(move |sql| {
        if sql.starts_with("SELECT schemaname, tablename, attnames, rowfilter") {
            return Ok(rows(&[
                &[Some("public"), Some("t"), Some("{id,v}"), Some("(id > 5)")],
                &[Some("public"), Some("f"), None, None],
            ]));
        }
        cat.answer(sql)
    });
    let s = source(&[], f.dialer());
    let mut c = (f.dialer())(&Ctx::new()).unwrap();
    let setup = s.publication(&mut *c, false, false).unwrap();
    let tt = &setup.tables["public.t"];
    assert_eq!(
        (tt.cols.clone(), tt.filter.as_str()),
        (v(&["id", "v"]), "(id > 5)")
    );
    assert_eq!(
        setup.tables.keys().cloned().collect::<Vec<_>>(),
        ["public.f", "public.t"]
    );
    // Before 15, neither.
    f.st().version = 140_000;
    let setup = s.publication(&mut *c, false, false).unwrap();
    assert_eq!(setup.tables["public.t"].cols, v(&["id", "v", "doc"]));
    assert!(f.queries().contains("SELECT schemaname, tablename FROM"));
    let mut cat = Catalog::new();
    cat.idents[0][4] = s_("[");
    let f = cat.fake();
    let e = s
        .publication(&mut *(f.dialer())(&Ctx::new()).unwrap(), false, false)
        .unwrap_err();
    assert!(e.contains("replica identity"), "{e}");
}

fn s_(v: &str) -> Option<String> {
    Some(v.to_owned())
}
