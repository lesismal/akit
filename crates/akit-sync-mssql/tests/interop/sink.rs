//! fit's `mssql_sink_test.go`: the sink `mssql` against the servers: changes written again from
//! earlier records in batches of other sizes converge, with MERGE and with UPDATE then INSERT,
//! bulk loaded or not; one row refused fails its record alone; values of a type the column
//! cannot take fail theirs; `generate`'s records of every type through a pipeline killed at
//! random points end as their records leave them; SQL Server copied to SQL Server across kills;
//! and fit's `exactly_once_test.go` (I198), which fit runs into MySQL and PostgreSQL only: with
//! `checkpoint: sink`, a trigger counting every row the MERGE inserts or updates sees each record
//! written once across kills.

use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use akit_config::sync::MssqlSink as Conf;
use akit_sync::{Ctx, Field, Op, Options, Point, Record, Registry, Sink, Time, run_pipeline};
use akit_sync_mssql::sink::MssqlSink;
use akit_sync_mssql::wire::{Conn, Encrypt, Value as W};

use crate::{
    Db, DbOpts, Rand, Server, TempDir, Writer, capture, crash_runtime, exec, guard, query,
    registry, runtime, seed, servers, sync_config, table_rows, utc, wait_equal,
};

type V = akit_sync::Value;

/// The sink of `server`'s `database`, its params changed by `edit`.
fn sink(server: &Server, database: &str, edit: impl FnOnce(&mut Conf)) -> MssqlSink {
    let mut c = Conf {
        conn: server.conn(database),
        ..Conf::default()
    };
    edit(&mut c);
    MssqlSink::new(&Registry::standard(), &c).unwrap()
}

fn map(fs: Vec<(&str, V)>) -> V {
    V::Map(fs.into_iter().map(|(k, v)| Field::new(k, v)).collect())
}

/// A record of `op` on `namespace`.
fn record(namespace: &str, op: Op, key: V, after: V) -> Record {
    let mut r = Record::default();
    namespace.clone_into(&mut r.namespace);
    r.op = Some(op);
    r.key = key;
    r.after = after;
    r
}

/// The `n`-th change of a stream: `op` on `id` with the value `v`, committed at `n` seconds, its
/// position `n` (fit's `chRec`).
fn ch_rec(table: &str, n: usize, op: Op, id: i64, v: &str) -> Arc<Record> {
    let mut r = record(table, op, map(vec![("id", V::Int(id))]), V::Null);
    r.commit_time = Some(Time::utc(1_700_000_000 + n as i64, 0));
    r.position = Some(format!("{{\"n\":{n}}}"));
    let row = map(vec![("id", V::Int(id)), ("v", V::String(v.to_owned()))]);
    if op == Op::Delete {
        r.before = row;
    } else {
        r.after = row;
    }
    Arc::new(r)
}

/// Inserts, updates and deletes of 200 ids, and the rows they leave, as `[id,"v"]`, sorted
/// (fit's `changes`).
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
        .map(|(id, v)| format!("[{id},\"{v}\"]"))
        .collect();
    rows.sort();
    (recs, rows)
}

fn write_all(s: &MssqlSink, ctx: &Ctx, recs: &[Arc<Record>], size: usize) {
    for b in recs.chunks(size) {
        s.write(ctx, b).unwrap();
    }
}

/// A table of id and v, as `[id,"v"]`, sorted (fit's `mssqlIDV`).
fn id_v(c: &mut Conn, ctx: &Ctx, table: &str) -> Vec<String> {
    let mut out: Vec<String> = query(c, ctx, &format!("SELECT id, v FROM {table}"), &[])
        .iter()
        .map(|r| {
            let (W::Int(id), W::String(v)) = (&r[0], &r[1]) else {
                panic!("{r:?}")
            };
            format!("[{id},\"{v}\"]")
        })
        .collect();
    out.sort();
    out
}

/// fit's `TestMSSQLSinkConverges`: inserts, updates and deletes, written, then again from the
/// middle and from the start in batches of other sizes: the table holds each id's last state,
/// with MERGE and with UPDATE then INSERT, the snapshot's run of inserts bulk loaded or not.
#[test]
fn mssql_sink_converges() {
    let (_serial, servers) = servers("mssql_sink_converges");
    for s in servers {
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(&s, "sink_conv", DbOpts::default());
        let mut c = db.dial(&ctx, Encrypt::On);
        for (name, upsert, bulk) in [
            ("merge", "", 0),
            ("update_insert", "update_insert", 0),
            ("merge_bulk", "", 10),
            ("update_insert_bulk", "update_insert", 10),
        ] {
            eprintln!("{} {name}", s.name);
            let table = format!("dbo.sink_{name}");
            exec(
                &mut c,
                &ctx,
                &format!(
                    "CREATE TABLE {table} (id bigint NOT NULL PRIMARY KEY, v nvarchar(20) NULL)"
                ),
                &[],
            );
            let (recs, want) = changes(&table);
            let sk = sink(&s, &db.name, |p| {
                upsert.clone_into(&mut p.upsert);
                p.bulk_rows = bulk;
            });
            sk.test(&ctx).unwrap();
            write_all(&sk, &ctx, &recs, 37);
            write_all(&sk, &ctx, &recs[recs.len() / 2..], 23);
            write_all(&sk, &ctx, &recs, 101);
            write_all(&sk, &ctx, &recs[recs.len() / 3..], 37);
            let got = id_v(&mut c, &ctx, &table);
            assert!(
                got == want,
                "{name}: {} rows, want {}:\n{}",
                got.len(),
                want.len(),
                got.join("\n")
            );
        }
        c.close();
    }
}

/// fit's `TestMSSQLSinkBadRow`: a batch with one row the table refuses: only that record
/// fails, for good, the rows before it written, in statements and in a bulk load.
#[test]
fn mssql_sink_bad_row() {
    let (_serial, servers) = servers("mssql_sink_bad_row");
    for s in servers {
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(&s, "sink_bad", DbOpts::default());
        let mut c = db.dial(&ctx, Encrypt::On);
        for bulk in [1000usize, 5] {
            eprintln!("{} bulk_rows {bulk}", s.name);
            let table = format!("dbo.sink_bad_{bulk}");
            exec(
                &mut c,
                &ctx,
                &format!(
                    "CREATE TABLE {table} (id bigint NOT NULL PRIMARY KEY, v nvarchar(5) NOT NULL)"
                ),
                &[],
            );
            let recs: Vec<Arc<Record>> = (0..10i64)
                .map(|i| {
                    let v = if i == 6 {
                        "far too long".to_owned()
                    } else {
                        i.to_string()
                    };
                    Arc::new(record(
                        &table,
                        Op::Insert,
                        map(vec![("id", V::Int(i))]),
                        map(vec![("id", V::Int(i)), ("v", V::String(v))]),
                    ))
                })
                .collect();
            let r = sink(&s, &db.name, |p| p.bulk_rows = bulk).write(&ctx, &recs);
            assert!(
                matches!(&r, Err(e) if e.index == Some(6) && e.permanent),
                "bulk_rows {bulk}: {r:?}"
            );
            let got = id_v(&mut c, &ctx, &table);
            assert_eq!(got.len(), 6, "bulk_rows {bulk}: {got:?}, want 6 rows");
        }
        c.close();
    }
}

/// fit's `TestMSSQLSinkTypeRefusals`: a value of a type the column cannot take (text into
/// varbinary, 257; a time into int, 206) fails its record alone, for good, rather than the batch
/// being written again forever; a column whose type changed while the sink was connected takes
/// a NULL once the types are read again.
#[test]
fn mssql_sink_type_refusals() {
    let (_serial, servers) = servers("mssql_sink_type_refusals");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(&s, "sink_refusals", DbOpts::default());
        let mut c = db.dial(&ctx, Encrypt::On);
        let table = "dbo.sink_types";
        exec(
            &mut c,
            &ctx,
            &format!(
                "CREATE TABLE {table} (id bigint NOT NULL PRIMARY KEY, b nvarchar(10) NULL, n int NULL)"
            ),
            &[],
        );
        let row = |id: i64, b: V, n: V| {
            Arc::new(record(
                table,
                Op::Insert,
                map(vec![("id", V::Int(id))]),
                map(vec![("id", V::Int(id)), ("b", b), ("n", n)]),
            ))
        };
        let sk = sink(&s, &db.name, |_| {});
        sk.write(&ctx, &[row(1, V::Null, V::Int(1))]).unwrap();
        // b becomes varbinary while the sink is connected: its NULL, typed nvarchar as read
        // before, is refused, then sent as varbinary.
        exec(
            &mut c,
            &ctx,
            &format!("ALTER TABLE {table} DROP COLUMN b"),
            &[],
        );
        exec(
            &mut c,
            &ctx,
            &format!("ALTER TABLE {table} ADD b varbinary(8) NULL"),
            &[],
        );
        sk.write(
            &ctx,
            &[row(2, V::Null, V::Int(2)), row(3, V::Null, V::Int(3))],
        )
        .unwrap();
        for bad in [
            row(5, V::String("text".into()), V::Int(5)),
            row(5, V::Null, V::Time(Time::now())),
        ] {
            let r = sk.write(
                &ctx,
                &[row(4, V::Null, V::Int(4)), bad, row(6, V::Null, V::Int(6))],
            );
            assert!(
                matches!(&r, Err(e) if e.index == Some(1) && e.permanent),
                "{r:?}"
            );
        }
        let rows = query(&mut c, &ctx, &format!("SELECT COUNT(*) FROM {table}"), &[]);
        assert_eq!(rows, vec![vec![W::Int(4)]]);
        c.close();
    }
}

/// Runs the pipeline `p` of `cfg` again and again, killed at random points by the crash hook,
/// then once to its end; the kills (fit's `runKilled`).
fn run_killed(cfg: &akit_config::sync::Sync, rnd: &mut Rand, rounds: usize, ctx: &Ctx) -> usize {
    let mut kills = 0;
    for round in 0..rounds {
        let mut at = Point::ALL[rnd.below(Point::ALL.len() as u64) as usize];
        if round == 0 {
            at = Point::Emitted; // the first run is killed for sure
        }
        let nth = if matches!(at, Point::CheckpointWritten | Point::CheckpointSaved) {
            1 + rnd.below(3) as i32
        } else {
            1 + rnd.below(300) as i32
        };
        let seen = Arc::new(AtomicI32::new(0));
        let st = run_pipeline(
            cfg,
            "p",
            Options {
                registry: registry(),
                crash: Some(Arc::new(move |_, p| {
                    p == at && seen.fetch_add(1, Ordering::AcqRel) + 1 == nth
                })),
                ..Options::default()
            },
            &crate::cancel_after(ctx, Duration::from_secs(3 * 60)),
        )
        .unwrap();
        match st.state {
            "killed" => kills += 1,
            "finished" => break,
            _ => panic!("the pipeline is {}: {st:?}", st.state),
        }
    }
    let st = run_pipeline(
        cfg,
        "p",
        Options {
            registry: registry(),
            ..Options::default()
        },
        &crate::cancel_after(ctx, Duration::from_secs(5 * 60)),
    )
    .unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    kills
}

/// fit's `TestMSSQLSinkTypes`: `generate`'s records, of every value type, with updates and
/// deletes, through a pipeline killed at random points and started again from its checkpoint,
/// IDENTITY values written as they are: the table ends with each row as the records leave it.
#[test]
fn mssql_sink_types() {
    let (_serial, servers) = servers("mssql_sink_types");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(10 * 60));
        let seed = seed();
        eprintln!("seed {seed}");
        let mut rnd = Rand::new(seed);
        let db = Db::new(&s, "sink_types", DbOpts::default());
        let mut c = db.dial(&ctx, Encrypt::On);
        let table = "dbo.sink_types";
        exec(
            &mut c,
            &ctx,
            &format!(
                "CREATE TABLE {table} (id bigint IDENTITY(1,1) NOT NULL PRIMARY KEY, name nvarchar(40), [count] bigint, score float, \
                price decimal(20, 2), even bit, [blob] varbinary(10), [at] datetime2(3), [day] date, doc nvarchar(max), tags nvarchar(max), [none] nvarchar(10))"
            ),
            &[],
        );
        const TOTAL: usize = 2000;
        let dir = TempDir::new(&format!("sink-types-{}", s.name));
        let p = format!(
            r#"{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
            "source": {{"module": "generate", "params": {{"records": {TOTAL}, "tx_size": {}, "namespace": {table:?}}}}},
            "sinks": [{{"name": "ms", "batch": {{"max_records": {}, "max_wait": "1ms"}},
              "sink": {{"module": "mssql", "params": {}, "identity_insert": true, "transactions": {:?}, "upsert": {:?}}}}}}}]}}"#,
            1 + rnd.below(20),
            1 + rnd.below(300),
            s.conn_json(&db.name),
            ["source", "batch"][rnd.below(2) as usize],
            ["merge", "update_insert"][rnd.below(2) as usize],
        );
        let cfg = sync_config(dir.path(), &p);
        akit_sync::check(Some(&cfg), &registry()).unwrap();
        let kills = run_killed(&cfg, &mut rnd, 8, &ctx);
        let want = (0..TOTAL).filter(|n| n % 7 != 6).count() as i64;
        let rows = query(&mut c, &ctx, &format!("SELECT COUNT(*) FROM {table}"), &[]);
        assert_eq!(rows, vec![vec![W::Int(want)]], "rows");
        let rows = query(
            &mut c,
            &ctx,
            &format!(
                "SELECT name, [count], score, price, even, [blob], [at], [day], doc, tags, [none] FROM {table} WHERE id = 12"
            ),
            &[],
        );
        let st = |s: &str| W::String(s.to_owned());
        assert_eq!(
            rows,
            vec![vec![
                st("record-12"),
                W::Int(36),
                W::F64(3.0),
                W::Decimal("12.12".into()),
                W::Bool(true),
                W::Bytes(vec![12, 0, 255]),
                W::DateTime(utc(2023, 11, 14, 22, 13, 32, 12_000_000)),
                W::DateTime(utc(2026, 1, 13, 0, 0, 0, 0)),
                st("{\"n\":12}"),
                st("[\"a\",2]"),
                W::Null,
            ]],
            "the row of id 12"
        );
        eprintln!("{TOTAL} records across {kills} kills");
        c.close();
    }
}

/// fit's `TestMSSQLSinkFromMSSQL`: a table of 500 rows written to while its snapshot is read,
/// then its changes, copied from the source mssql to another table through the sink mssql, the
/// pipeline killed at random points: the copy ends equal to the table.
#[test]
fn mssql_sink_from_mssql() {
    let (_serial, servers) = servers("mssql_sink_from_mssql");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(10 * 60));
        let seed = seed();
        eprintln!("seed {seed}");
        let mut rnd = Rand::new(seed);
        let db = Db::new(
            &s,
            "sink_from_mssql",
            DbOpts {
                cdc: true,
                ..DbOpts::default()
            },
        );
        let mut c = db.dial(&ctx, Encrypt::On);
        let (src, dst) = ("ms_src", "ms_dst");
        for t in [src, dst] {
            exec(
                &mut c,
                &ctx,
                &format!("CREATE TABLE dbo.{t} {}", crate::LOAD_COLUMNS),
                &[],
            );
        }
        capture(&mut c, &ctx, src);
        let mut w = Writer::new(src, seed ^ 7);
        w.fill(&mut c, &ctx, 500);
        let dir = TempDir::new(&format!("sink-from-mssql-{}", s.name));
        let conn = s.conn_json(&db.name);
        let p = format!(
            r#"{{"name": "p", "on_error": "stop", "checkpoint_interval": "1ms",
            "retry": {{"max_attempts": 1000, "backoff": "50ms", "max_backoff": "1s"}},
            "queue": {{"max_records": {}}},
            "source": {{"module": "mssql", "params": {conn}, "poll_interval": "100ms", "tables": ["dbo.{src}"], "batch_size": 50}}}},
            "sinks": [{{"name": "ms", "batch": {{"max_records": {}, "max_wait": "1ms"}},
              "sink": {{"module": "mssql", "params": {conn}, "table": "dbo.{dst}", "bulk_rows": {}}}}}}}]}}"#,
            20 + rnd.below(300),
            1 + rnd.below(60),
            1 + rnd.below(100),
        );
        let cfg = sync_config(dir.path(), &p);
        akit_sync::check(Some(&cfg), &registry()).unwrap();

        let mut wc = db.dial(&ctx, Encrypt::Off);
        let wctx = ctx.clone();
        let writing = std::thread::spawn(move || {
            let r = w.write(&mut wc, &wctx, 300);
            wc.close();
            (w, r)
        });
        let mut kills = 0;
        for _ in 0..8 {
            if crash_runtime(&cfg, &mut rnd, Duration::from_secs(3)) {
                kills += 1;
            }
            assert!(!ctx.is_done(), "the hang guard");
        }
        let (w, r) = writing.join().unwrap();
        r.unwrap();
        let rt = runtime(&cfg);
        let started = Instant::now();
        wait_equal(dst, &rt, || {
            (table_rows(&mut c, &ctx, src), table_rows(&mut c, &ctx, dst))
        });
        rt.close(Duration::from_secs(30));
        eprintln!(
            "{} rows after {} transactions, equal across {kills} kills ({:?} after the last start)",
            w.ids.len(),
            w.n,
            started.elapsed()
        );
        c.close();
    }
}

/// fit's `TestMySQLExactlyOnce` and `TestPostgresExactlyOnce` (I198) into SQL Server: a job with
/// `checkpoint: sink`, killed at random points, writes every record once, by a trigger counting
/// each row the sink's MERGE inserts or updates (a record written again updates its row); with
/// `checkpoint: file` some twice.
#[test]
fn mssql_exactly_once() {
    let (_serial, servers) = servers("mssql_exactly_once");
    for s in servers {
        let ctx = guard(Duration::from_secs(20 * 60));
        for ck in ["sink", "file"] {
            let db = Db::new(&s, &format!("xo_{ck}"), DbOpts::default());
            let mut c = db.dial(&ctx, Encrypt::On);
            exec(
                &mut c,
                &ctx,
                "CREATE TABLE dbo.dst (id BIGINT NOT NULL PRIMARY KEY, seq BIGINT NOT NULL)",
                &[],
            );
            exec(
                &mut c,
                &ctx,
                "CREATE TABLE dbo.writes (seq BIGINT NOT NULL)",
                &[],
            );
            exec(
                &mut c,
                &ctx,
                "CREATE TRIGGER dbo.dst_writes ON dbo.dst AFTER INSERT, UPDATE AS INSERT INTO dbo.writes SELECT seq FROM inserted",
                &[],
            );
            // The counts read what is committed without waiting on the sink's locks: a kill
            // leaves the sink's open transaction open until the runtime is closed (a real
            // crash's connection would close), and a locking read waited on it until its
            // read timeout, failing the test with "i/o timeout".
            exec(
                &mut c,
                &ctx,
                "SET TRANSACTION ISOLATION LEVEL SNAPSHOT",
                &[],
            );
            let cctx = ctx.clone();
            let mut count = || {
                let rows = query(
                    &mut c,
                    &cctx,
                    "SELECT (SELECT COUNT_BIG(*) FROM dbo.dst), COUNT_BIG(*), COUNT_BIG(DISTINCT seq) FROM dbo.writes",
                    &[],
                );
                let n: Vec<i64> = rows[0]
                    .iter()
                    .map(|v| match v {
                        W::Int(n) => *n,
                        v => panic!("{v:?}"),
                    })
                    .collect();
                (n[0], n[1], n[2])
            };
            let sink = format!(
                r#"{{"module": "mssql", "params": {}, "table": "dbo.dst", "checkpoint": "{ck}"}}}}"#,
                s.conn_json(&db.name)
            );
            crate::exactly_once::exactly_once(
                &format!("{}-{ck}", s.name),
                "once",
                ck,
                ("x", 3000),
                &sink,
                &|r| akit_sync_mssql::register(r),
                &mut count,
            );
            assert!(!ctx.is_done(), "the hang guard");
        }
    }
}
