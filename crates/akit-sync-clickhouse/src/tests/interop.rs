//! fit's interop tests (`test/sync/clickhouse_test.go`), against a real server: ClickHouse as
//! fit's `test/sync/run.sh` starts it (`clickhouse/clickhouse-server:25.8`, a user with a
//! password, over HTTP).
//!
//! They are `#[ignore]`d, and run with `cargo test -p akit-sync-clickhouse -- --ignored` when
//! the environment names the server: `AKIT_SYNC_CH_URL`, `AKIT_SYNC_CH_USER` (`default` when
//! unset) and `AKIT_SYNC_CH_PASSWORD`; without the URL they are skipped, unless
//! `AKIT_SYNC_INTEROP=required`, which fails instead.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akit_sync::{
    Ctx, Field, Op, Options, Record, Registry, Run, Sink, Source as _, Stopped, Time, Value,
    run_pipeline,
};

use super::{TempDir, lock, sink_conf, source_conf};
use crate::conn::{Conn, Query};
use crate::{ClickHouseSink, ClickHouseSource, register};

/// The server the tests use.
struct Server {
    url: String,
    user: String,
    password: String,
    db: &'static str,
    admin: Conn,
}

fn server() -> Option<Server> {
    let var = |k: &str| std::env::var(format!("AKIT_SYNC_CH_{k}")).unwrap_or_default();
    let url = var("URL");
    if url.is_empty() {
        assert!(
            std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
            "AKIT_SYNC_CH_URL is not set"
        );
        eprintln!("skipped: no ClickHouse, AKIT_SYNC_CH_URL is not set");
        return None;
    }
    let mut user = var("USER");
    if user.is_empty() {
        user = "default".into();
    }
    let password = var("PASSWORD");
    let p = akit_config::sync::ClickHouseConn {
        urls: vec![url.trim_end_matches('/').to_owned()],
        username: user.clone(),
        password_env: if password.is_empty() {
            String::new()
        } else {
            "PASSWORD".into()
        },
        timeout: Duration::from_secs(60),
        ..Default::default()
    };
    let pw = password.clone();
    let admin = Conn::with_env(&p, None, &move |_| Some(pw.clone())).unwrap();
    let s = Server {
        url,
        user,
        password,
        db: "akit_sync_test",
        admin,
    };
    s.exec(&format!("CREATE DATABASE IF NOT EXISTS {}", s.db));
    Some(s)
}

impl Server {
    /// Runs `sql` and returns the answer, failing the test on an error.
    fn exec(&self, sql: &str) -> String {
        let mut q = Query::new();
        q.insert("date_time_output_format".into(), "iso".into());
        match self.admin.send(&Ctx::new(), &q, sql.as_bytes()) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => panic!("{sql}: {e}"),
        }
    }

    /// Makes `db.name` afresh with the columns and engine given.
    fn table(&self, name: &str, def: &str) -> String {
        let full = format!("{}.{name}", self.db);
        self.exec(&format!("DROP TABLE IF EXISTS {full} SYNC"));
        self.exec(&format!("CREATE TABLE {full} {def}"));
        full
    }

    /// The rows of `sql`, one line each, sorted.
    fn rows(&self, sql: &str) -> Vec<String> {
        let out = self.exec(&format!("{sql} FORMAT JSONCompactEachRow"));
        let mut v: Vec<String> = out
            .trim()
            .replace(", ", ",")
            .split('\n')
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        v.sort();
        v
    }

    /// `extra` with the server's URL and credentials.
    fn params(&self, extra: &str) -> String {
        let mut p = format!(r#""urls": [{:?}], "username": {:?}"#, self.url, self.user);
        if !self.password.is_empty() {
            p.push_str(r#", "password_env": "AKIT_TEST_SYNC_CH_PASSWORD""#);
        }
        if !extra.trim().is_empty() {
            p.push_str(", ");
            p.push_str(extra);
        }
        format!("{{{p}}}")
    }

    fn env(&self) -> impl Fn(&str) -> Option<String> + use<> {
        let pw = self.password.clone();
        move |_| Some(pw.clone())
    }

    fn sink(&self, extra: &str) -> ClickHouseSink {
        let c = sink_conf(&self.params(extra)).unwrap();
        ClickHouseSink::with_env(&c, &Registry::standard(), &self.env()).unwrap()
    }

    fn source(&self, extra: &str) -> ClickHouseSource {
        let c = source_conf(&self.params(extra)).unwrap();
        ClickHouseSource::with_env(&c, &Registry::standard(), &self.env()).unwrap()
    }
}

/// The n-th change of a stream: an op on id with value v, committed at n seconds, its position
/// n (fit's `chRec`).
fn ch_rec(table: &str, n: usize, op: Op, id: i64, v: &str) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = table.into();
    r.op = Some(op);
    r.key = Value::Map(vec![Field::new("id", Value::Int(id))]);
    r.commit_time = Some(Time::utc(1_700_000_000 + i64::try_from(n).unwrap(), 0));
    r.position = Some(format!(r#"{{"n":{n}}}"#));
    let row = Value::Map(vec![
        Field::new("id", Value::Int(id)),
        Field::new("v", Value::String(v.into())),
    ]);
    if op == Op::Delete {
        r.before = row;
    } else {
        r.after = row;
    }
    Arc::new(r)
}

/// A stream of inserts, updates and deletes of 200 ids, and the rows it leaves, as
/// `JSONCompactEachRow` lines of id and v (fit's `changes`).
fn changes(table: &str) -> (Vec<Arc<Record>>, Vec<String>) {
    let mut recs = Vec::new();
    let mut want = std::collections::BTreeMap::new();
    let mut add = |op: Op, id: i64, v: &str| {
        recs.push(ch_rec(table, recs.len() + 1, op, id, v));
        if op == Op::Delete {
            want.remove(&id);
        } else {
            want.insert(id, v.to_owned());
        }
    };
    for i in 0..200 {
        add(Op::Insert, i, "v1");
    }
    for i in 0..200 {
        if i % 10 == 0 {
            add(Op::Delete, i, "v1");
            add(Op::Insert, i, "v3");
        } else if i % 5 == 0 {
            add(Op::Delete, i, "v1");
        } else if i % 2 == 0 {
            add(Op::Update, i, "v2");
        }
    }
    let mut rows: Vec<String> = want
        .iter()
        .map(|(id, v)| format!(r#"[{id},"{v}"]"#))
        .collect();
    rows.sort();
    (recs, rows)
}

fn write_all(s: &ClickHouseSink, recs: &[Arc<Record>], size: usize) {
    for chunk in recs.chunks(size) {
        s.write(&Ctx::new(), chunk).unwrap();
    }
}

const REPLACING: &str = "(id Int64, v String, _version UInt64, _deleted UInt8) ENGINE = ReplacingMergeTree(_version, _deleted) ORDER BY id SETTINGS non_replicated_deduplication_window = 1000";

/// fit's `TestClickHouseDedup`: a batch written twice, as a pipeline does when it crashes after
/// the write and before the checkpoint, is stored once; a batch cut differently is a new insert.
#[test]
#[ignore = "needs ClickHouse: AKIT_SYNC_CH_URL"]
fn interop_dedup() {
    let Some(c) = server() else { return };
    let table = c.table("dedup", REPLACING);
    let (recs, _) = changes(&table);
    let recs = &recs[..100];
    let s = c.sink("");
    write_all(&s, recs, 100);
    write_all(&s, recs, 100);
    assert_eq!(c.rows(&format!("SELECT count() FROM {table}")), ["[100]"]);
    write_all(&s, &recs[..50], 50);
    assert_eq!(
        c.rows(&format!("SELECT count() FROM {table}")),
        ["[150]"],
        "a batch cut differently"
    );
}

/// fit's `TestClickHouseConverges`: inserts, updates and deletes replayed from the middle and
/// from the start in batches of other sizes: read with `FINAL`, the table holds each id's last
/// state, for flagged deletes and for lightweight ones.
#[test]
#[ignore = "needs ClickHouse: AKIT_SYNC_CH_URL"]
fn interop_converges() {
    let Some(c) = server() else { return };
    for mode in ["flag", "delete"] {
        let table = c.table(&format!("converge_{mode}"), REPLACING);
        let (recs, want) = changes(&table);
        let s = c.sink(&format!(r#""deletes": {mode:?}"#));
        write_all(&s, &recs, 37);
        write_all(&s, &recs[recs.len() / 2..], 23);
        write_all(&s, &recs, 101);
        write_all(&s, &recs[recs.len() / 3..], 37);
        let got = c.rows(&format!("SELECT id, v FROM {table} FINAL"));
        assert_eq!(got, want, "{mode}: {} rows, want {}", got.len(), want.len());
    }
}

/// fit's `TestClickHouseBadRow`: a batch with one row the table cannot take: only that record
/// fails, for good, the rows before it written.
#[test]
#[ignore = "needs ClickHouse: AKIT_SYNC_CH_URL"]
fn interop_bad_row() {
    let Some(c) = server() else { return };
    let table = c.table(
        "bad",
        "(id Int64, v UInt32, _version UInt64, _deleted UInt8) ENGINE = ReplacingMergeTree(_version, _deleted) ORDER BY id SETTINGS non_replicated_deduplication_window = 1000",
    );
    let recs: Vec<Arc<Record>> = (0..10)
        .map(|i| {
            let v = if i == 4 {
                "not a number".to_owned()
            } else {
                i.to_string()
            };
            ch_rec(&table, usize::try_from(i).unwrap() + 1, Op::Insert, i, &v)
        })
        .collect();
    let err = c.sink("").write(&Ctx::new(), &recs).unwrap_err();
    assert_eq!(err.index, Some(4), "{err}");
    assert!(err.permanent, "{err}");
    assert_eq!(c.rows(&format!("SELECT count() FROM {table}")), ["[4]"]);
}

/// A guard that cancels `ctx` after `d` unless it is done before (fit's 3-minute context): a
/// hang fails the test rather than holding it.
fn hang_guard(ctx: &Ctx, d: Duration) {
    let c = ctx.clone();
    std::thread::spawn(move || {
        if !c.wait(d) {
            c.cancel();
        }
    });
}

/// Runs `src` until it has emitted `n` records (0: all), or ends, and returns them (fit's
/// `collect`).
fn collect(src: &ClickHouseSource, from: Option<&str>, once: bool, n: usize) -> Vec<Record> {
    let ctx = Ctx::new();
    hang_guard(&ctx, Duration::from_secs(180));
    let got = Mutex::new(Vec::new());
    let emit = |r: Record| {
        let mut g = lock(&got);
        g.push(r);
        if g.len() == n { Err(Stopped) } else { Ok(()) }
    };
    let res = src.run(&ctx, &Run::new(from.map(str::to_owned), once, "p", &emit));
    let got = got.into_inner().unwrap();
    let stopped_by_us = n > 0 && got.len() == n;
    ctx.cancel();
    if let Err(e) = res {
        assert!(stopped_by_us, "after {} records: {e}", got.len());
    }
    got
}

fn ids(recs: &[Record]) -> Vec<String> {
    recs.iter()
        .map(|r| {
            let id = match r.key.get("id") {
                Some(Value::Int(i)) => *i,
                other => panic!("{other:?}"),
            };
            format!("{}:{id}", r.op.unwrap())
        })
        .collect()
}

/// fit's `TestClickHouseSourceResumes`: a table read by a cursor with many rows on each cursor
/// value, in small pages, stopped half way and resumed from the last record's position without
/// a gap or a repeat; then rows written since polled, deletes among them.
#[test]
#[ignore = "needs ClickHouse: AKIT_SYNC_CH_URL"]
fn interop_source_resumes() {
    let Some(c) = server() else { return };
    let table = c.table(
        "src",
        "(id Int64, at DateTime64(3, 'UTC'), v String, gone Bool) ENGINE = MergeTree ORDER BY id",
    );
    c.exec(&format!("INSERT INTO {table} SELECT number, toDateTime64('2026-01-01 00:00:00', 3, 'UTC') + intDiv(number, 7), toString(number), false FROM numbers(1000)"));
    let src = c.source(&format!(
        r#""table": {table:?}, "key": ["id"], "cursor": "at", "deleted_column": "gone", "page_rows": 33, "poll_interval": "50ms""#
    ));
    let first = collect(&src, None, false, 500);
    let rest = collect(&src, first[499].position.as_deref(), true, 0);
    let all: Vec<Record> = first.into_iter().chain(rest).collect();
    assert_eq!(all.len(), 1000);
    for (i, r) in all.iter().enumerate() {
        assert_eq!(
            (r.key.get("id"), r.op),
            (
                Some(&Value::Int(i64::try_from(i).unwrap())),
                Some(Op::Insert)
            ),
            "record {i}"
        );
    }
    let want = Time::utc(
        akit_observe::time::days_from_civil(2026, 1, 1) * 86_400 + 2 * 60 + 22,
        0,
    );
    assert_eq!(
        all[999].commit_time,
        Some(want),
        "the commit time, not the cursor's"
    );
    assert_eq!(all[3].after.get("v"), Some(&Value::String("3".into())));
    // Rows written later, one of them on the last cursor value read, and one a delete.
    c.exec(&format!("INSERT INTO {table} VALUES (1000, toDateTime64('2026-01-01 00:02:22', 3, 'UTC'), 'late', false), (1001, now64(3), 'new', false), (5, now64(3), 'gone', true)"));
    let more = collect(&src, all[999].position.as_deref(), false, 3);
    let got = ids(&more).join(",");
    assert!(
        got == "insert:1000,delete:5,insert:1001" || got == "insert:1000,insert:1001,delete:5",
        "polled {got}"
    );
}

/// fit's `TestClickHouseSnapshotNever`: it starts past the rows there are.
#[test]
#[ignore = "needs ClickHouse: AKIT_SYNC_CH_URL"]
fn interop_snapshot_never() {
    let Some(c) = server() else { return };
    let table = c.table(
        "never",
        "(id Int64, at UInt64) ENGINE = MergeTree ORDER BY id",
    );
    c.exec(&format!(
        "INSERT INTO {table} SELECT number, number FROM numbers(10)"
    ));
    let src = Arc::new(c.source(&format!(
        r#""table": {table:?}, "key": ["id"], "cursor": "at", "snapshot": "never", "poll_interval": "50ms""#
    )));
    let (tx, rx) = mpsc::channel();
    let s2 = Arc::clone(&src);
    let reader = std::thread::spawn(move || {
        let _ = tx.send(collect(&s2, None, false, 1));
    });
    // Rows are written until the source reads one, as it may read the greatest cursor after the
    // first of them: none of the first ten. A bounded wait on the reader each time.
    let mut got = None;
    for id in 10..1000 {
        c.exec(&format!("INSERT INTO {table} VALUES ({id}, {id})"));
        if let Ok(r) = rx.recv_timeout(Duration::from_millis(100)) {
            got = Some(r);
            break;
        }
    }
    let got = got.expect("the source read nothing");
    reader.join().unwrap();
    assert_eq!(got.len(), 1);
    match got[0].key.get("id") {
        Some(Value::Int(id)) => assert!(*id >= 10, "read {:?}", ids(&got)),
        other => panic!("{other:?}"),
    }
}

/// fit's `TestClickHouseJob`: a table copied through a job of chunks, a query its source, into a
/// `ReplacingMergeTree` with deletes flagged: the copy holds every row once.
#[test]
#[ignore = "needs ClickHouse: AKIT_SYNC_CH_URL"]
fn interop_job() {
    let Some(c) = server() else { return };
    let from = c.table(
        "job_from",
        "(id Int64, k String, v String) ENGINE = MergeTree ORDER BY (k, id)",
    );
    let to = c.table(
        "job_to",
        "(id Int64, k String, v String, _version UInt64, _deleted UInt8) ENGINE = ReplacingMergeTree(_version, _deleted) ORDER BY (k, id) SETTINGS non_replicated_deduplication_window = 1000",
    );
    c.exec(&format!("INSERT INTO {from} SELECT number, toString(number % 13), concat('v', toString(number)) FROM numbers(25000)"));
    let dir = TempDir::new();
    let src_params = c.params(&format!(
        r#""query": "SELECT * FROM {from} WHERE id % 1000 != 999", "key": ["k", "id"], "chunk_rows": 2000, "page_rows": 500, "namespace": "job""#
    ));
    let sink_params = c.params(&format!(r#""table": {to:?}"#));
    let cfg = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once", "on_error": "stop", "job": {{"max_parallel": 4}},
		"source": {{"module": "clickhouse", "params": {src_params}}},
		"sinks": [{{"name": "ch", "batch": {{"max_records": 300, "max_wait": "10ms"}}, "sink": {{"module": "clickhouse", "params": {sink_params}}}}}]}}]}}}}"#,
        dir.join("state")
    );
    if !c.password.is_empty() {
        // The pipeline's modules read the password from the process's environment: the test
        // needs AKIT_TEST_SYNC_CH_PASSWORD set to it.
        assert_eq!(
            std::env::var("AKIT_TEST_SYNC_CH_PASSWORD").as_deref(),
            Ok(c.password.as_str()),
            "set AKIT_TEST_SYNC_CH_PASSWORD to AKIT_SYNC_CH_PASSWORD for the job"
        );
    }
    let conf = akit_config::from_json(&cfg, None).unwrap();
    let opts = Options {
        registry: register(Registry::standard()),
        ..Options::default()
    };
    let ctx = Ctx::new();
    hang_guard(&ctx, Duration::from_secs(600));
    let st = run_pipeline(conf.sync.as_ref().unwrap(), "p", opts, &ctx).unwrap();
    ctx.cancel();
    assert_eq!(st.state, "finished", "{st:?}");
    let job = st.job.unwrap();
    assert_eq!(job.failed, 0, "{job:?}");
    assert_eq!(job.chunks.len(), 13, "{job:?}");
    assert_eq!(
        c.rows(&format!(
            "SELECT count(), uniqExact(id), sum(id) FROM {to} FINAL"
        )),
        ["[24975,24975,312162525]"]
    );
}
