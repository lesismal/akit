//! fit's `mssql_source_test.go`: the source `mssql` against the servers: a table written to
//! while its snapshot and changes are read, the pipeline killed at random points, with CDC and
//! with change tracking; a table captured while the pipeline runs read whole and followed, and a
//! column added a DDL record; a table CDC does not capture failing the connection test; a
//! capture instance dropped before its changes were read failing the source.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use akit_config::sync::MssqlSource as Conf;
use akit_sync::{Ctx, Op, Record, Registry, Run, Source, Stopped, testconn};
use akit_sync_mssql::source::MssqlSource;
use akit_sync_mssql::wire::{Encrypt, Value};

use crate::{
    Db, DbOpts, Rand, Server, TempDir, Writer, arg, capture, crash_runtime, exec, guard, query,
    replay, runtime, seed, servers, sync_config, table_rows, wait_equal,
};

/// The source of `server`'s `database`, its params changed by `edit`.
pub(crate) fn source(server: &Server, database: &str, edit: impl FnOnce(&mut Conf)) -> MssqlSource {
    let mut c = Conf {
        conn: server.conn(database),
        poll_interval: Duration::from_millis(100),
        ..Conf::default()
    };
    edit(&mut c);
    MssqlSource::new(&Registry::standard(), &c).unwrap()
}

/// A pipeline from the source `mssql` to the memory store `store` (fit's `mssqlCopyConfig`),
/// `src_extra` the source's params past the connection's (`, "tables": ...`).
fn copy_config(
    dir: &TempDir,
    server: &Server,
    db: &Db,
    rnd: &mut Rand,
    store: &str,
    src_extra: &str,
) -> akit_config::sync::Sync {
    let p = format!(
        r#"{{"name": "p", "on_error": "stop", "checkpoint_interval": "1ms",
        "retry": {{"max_attempts": 1000, "backoff": "50ms", "max_backoff": "1s"}},
        "queue": {{"max_records": {}}},
        "source": {{"module": "mssql", "params": {}, "poll_interval": "100ms"{src_extra}}}}},
        "sinks": [{{"name": "mem", "batch": {{"max_records": {}, "max_wait": "1ms"}},
          "sink": {{"module": "memory", "params": {{"store": {store:?}, "max_records": 10000000}}}}}}]}}"#,
        20 + rnd.below(300),
        server.conn_json(&db.name),
        1 + rnd.below(60),
    );
    let cfg = sync_config(dir.path(), &p);
    akit_sync::check(Some(&cfg), &crate::registry()).unwrap();
    cfg
}

/// fit's `TestMSSQLSourceAcrossKills`: a table of 500 rows written to by 300 transactions of
/// inserts, updates, deletes and key changes while its snapshot is read, a page of 50 at a
/// time, then its changes, the pipeline killed at random points again and again: the records
/// replayed end equal to the table, with CDC and with change tracking.
#[test]
fn mssql_source_across_kills() {
    let (_serial, servers) = servers("mssql_source_across_kills");
    for s in servers {
        let db = Db::new(
            &s,
            "src_kills",
            DbOpts {
                cdc: true,
                ct: true,
                ..DbOpts::default()
            },
        );
        for mode in ["cdc", "change_tracking"] {
            eprintln!("{} {mode}", s.name);
            let ctx = guard(Duration::from_secs(10 * 60));
            let seed = seed();
            eprintln!("seed {seed}");
            let mut rnd = Rand::new(seed);
            let mut c = db.dial(&ctx, Encrypt::On);
            let table = format!("kills_{mode}");
            exec(
                &mut c,
                &ctx,
                &format!("CREATE TABLE dbo.{table} {}", crate::LOAD_COLUMNS),
                &[],
            );
            if mode == "cdc" {
                capture(&mut c, &ctx, &table);
            } else {
                exec(
                    &mut c,
                    &ctx,
                    &format!("ALTER TABLE dbo.{table} ENABLE CHANGE_TRACKING"),
                    &[],
                );
            }
            let mut w = Writer::new(&table, seed ^ 7);
            w.fill(&mut c, &ctx, 500);
            let store = format!("mssql-kills-{}-{}-{mode}", std::process::id(), s.name);
            let mem = testconn::memory_store(&store);
            mem.reset();
            let dir = TempDir::new(&format!("src-kills-{}-{mode}", s.name));
            let extra = format!(
                r#", "tables": ["dbo.{table}"], "batch_size": 50, "mode": "{mode}", "window_transactions": {}, "window_rows": {}"#,
                1 + rnd.below(20),
                2 + rnd.below(30)
            );
            let cfg = copy_config(&dir, &s, &db, &mut rnd, &store, &extra);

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
            wait_equal(&table, &rt, || {
                (
                    table_rows(&mut c, &ctx, &table),
                    replay(&mem.records(), &table),
                )
            });
            rt.close(Duration::from_secs(30));
            eprintln!(
                "{} rows after {} transactions, equal across {kills} kills",
                w.ids.len(),
                w.n
            );
            mem.reset();
            c.close();
        }
    }
}

/// fit's `TestMSSQLSourceAddedTable`: the tables of a glob, one captured when the pipeline
/// starts, a second captured while it runs, with rows already in it: the second is read whole,
/// then followed; a column added to the first is a DDL record.
#[test]
fn mssql_source_added_table() {
    let (_serial, servers) = servers("mssql_source_added_table");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(10 * 60));
        let mut rnd = Rand::new(seed());
        let db = Db::new(
            &s,
            "src_added",
            DbOpts {
                cdc: true,
                ..DbOpts::default()
            },
        );
        let mut c = db.dial(&ctx, Encrypt::On);
        let (first, second) = ("added_a", "added_b");
        for t in [first, second] {
            exec(
                &mut c,
                &ctx,
                &format!("CREATE TABLE dbo.{t} {}", crate::LOAD_COLUMNS),
                &[],
            );
        }
        capture(&mut c, &ctx, first);
        let mut w1 = Writer::new(first, 1);
        w1.fill(&mut c, &ctx, 20);
        let store = format!("mssql-added-{}-{}", std::process::id(), s.name);
        let mem = testconn::memory_store(&store);
        mem.reset();
        let dir = TempDir::new(&format!("src-added-{}", s.name));
        let cfg = copy_config(
            &dir,
            &s,
            &db,
            &mut rnd,
            &store,
            r#", "tables": ["dbo.added_*"]"#,
        );
        let rt = runtime(&cfg);
        let equal = |c: &mut crate::Conn, t: &str| {
            wait_equal(t, &rt, || {
                (table_rows(c, &ctx, t), replay(&mem.records(), t))
            });
        };
        equal(&mut c, first);

        let mut w2 = Writer::new(second, 3);
        w2.fill(&mut c, &ctx, 30);
        capture(&mut c, &ctx, second);
        w2.write(&mut c, &ctx, 20).unwrap();
        w1.write(&mut c, &ctx, 20).unwrap();
        equal(&mut c, second);
        equal(&mut c, first);
        exec(
            &mut c,
            &ctx,
            &format!("ALTER TABLE dbo.{first} ADD extra int NULL"),
            &[],
        );
        w1.write(&mut c, &ctx, 1).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2 * 60);
        let ns = format!("dbo.{first}");
        loop {
            let found = mem.records().iter().any(|r| {
                r.op == Some(Op::Ddl)
                    && r.namespace == ns
                    && r.after
                        .get("statement")
                        .is_some_and(|st| st.text().contains("extra"))
            });
            if found {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "no DDL record; {:?}",
                rt.status()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        rt.close(Duration::from_secs(30));
        mem.reset();
        c.close();
    }
}

/// fit's `TestMSSQLSourceChecks`: a table named that CDC does not capture fails the connection
/// test, saying how to turn it on.
#[test]
fn mssql_source_checks() {
    let (_serial, servers) = servers("mssql_source_checks");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(
            &s,
            "src_checks",
            DbOpts {
                cdc: true,
                ..DbOpts::default()
            },
        );
        let mut c = db.dial(&ctx, Encrypt::On);
        exec(
            &mut c,
            &ctx,
            &format!("CREATE TABLE dbo.plain {}", crate::LOAD_COLUMNS),
            &[],
        );
        c.close();
        let src = source(&s, &db.name, |p| p.tables = vec!["dbo.plain".into()]);
        let r = src.test(&ctx);
        assert!(
            matches!(&r, Err(e) if e.contains("sp_cdc_enable_table")),
            "the connection test: {r:?}"
        );
    }
}

enum Msg {
    Rec(Box<Record>),
    Done(Result<(), String>),
}

/// A source run on a thread of its own, its records on a channel.
pub(crate) struct Running {
    rx: Receiver<Msg>,
    ctx: Ctx,
    thread: Option<JoinHandle<()>>,
    pub(crate) done: Option<Result<(), String>>,
}

impl std::fmt::Debug for Running {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Running")
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.ctx.cancel();
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

/// Runs `src` from the start until `parent` (the hang guard) or the run's stop, `hook` called
/// with each record before it is handed on.
pub(crate) fn run_source(
    src: Arc<MssqlSource>,
    parent: &Ctx,
    hook: Arc<dyn Fn(&Record) + Send + Sync>,
) -> Running {
    run_source_started(src, parent, hook, None)
}

/// [`run_source`], `started` sent to once the source saved its start (akit-sync's
/// `save_start`): where its changes begin is then read.
pub(crate) fn run_source_started(
    src: Arc<MssqlSource>,
    parent: &Ctx,
    hook: Arc<dyn Fn(&Record) + Send + Sync>,
    started: Option<mpsc::Sender<()>>,
) -> Running {
    let (tx, rx) = mpsc::channel();
    let ctx = parent.child();
    let c = ctx.clone();
    let thread = std::thread::spawn(move || {
        let t = Mutex::new(tx.clone());
        let emit = move |r: Record| {
            hook(&r);
            t.lock()
                .unwrap()
                .send(Msg::Rec(Box::new(r)))
                .map_err(|_| Stopped)
        };
        let start = move |_: &str| -> Result<(), String> {
            if let Some(s) = &started {
                let _ = s.send(());
            }
            Ok(())
        };
        let run = Run::new(None, false, "p", &emit).with_start(&start);
        let r = src.run(&c, &run);
        let _ = tx.send(Msg::Done(r));
    });
    Running {
        rx,
        ctx,
        thread: Some(thread),
        done: None,
    }
}

impl Running {
    /// The next record, `None` once the source stopped (its result in `done`) or after `until`.
    pub(crate) fn next(&mut self, until: Instant) -> Option<Record> {
        if self.done.is_some() {
            return None;
        }
        match self
            .rx
            .recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            Ok(Msg::Rec(r)) => Some(*r),
            Ok(Msg::Done(r)) => {
                self.done = Some(r);
                None
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                self.done = Some(Err("the source's thread is gone".to_owned()));
                None
            }
        }
    }

    /// Stops the run.
    pub(crate) fn stop(&mut self) {
        self.ctx.cancel();
        if let Some(h) = self.thread.take() {
            h.join().unwrap();
        }
    }
}

/// fit's `TestMSSQLSourceDroppedInstance`: an older capture instance dropped, while the source
/// runs, before it read that instance's changes up to the newer one's start, fails the source
/// asking for a new snapshot, rather than losing them unnoticed.
#[test]
fn mssql_source_dropped_instance() {
    let (_serial, servers) = servers("mssql_source_dropped_instance");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(
            &s,
            "src_dropped",
            DbOpts {
                cdc: true,
                ..DbOpts::default()
            },
        );
        let mut c = db.dial(&ctx, Encrypt::On);
        let table = "dropped";
        exec(
            &mut c,
            &ctx,
            &format!("CREATE TABLE dbo.{table} {}", crate::LOAD_COLUMNS),
            &[],
        );
        capture(&mut c, &ctx, table);
        let (older, newer) = (format!("dbo_{table}"), format!("{table}_2"));
        let src = Arc::new(source(&s, &db.name, |p| {
            p.tables = vec![format!("dbo.{table}")];
            "never".clone_into(&mut p.snapshot);
        }));
        // The source holds its first record until the older instance is dropped: the changes
        // after it are then unread.
        let (held_tx, held_rx) = mpsc::channel::<()>();
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let once = AtomicBool::new(false);
        let (held_tx, gate_rx) = (Mutex::new(held_tx), Mutex::new(gate_rx));
        let hook = Arc::new(move |_: &Record| {
            if !once.swap(true, Ordering::AcqRel) {
                let _ = held_tx.lock().unwrap().send(());
                let _ = gate_rx.lock().unwrap().recv();
            }
        });
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let mut r = run_source_started(src, &ctx, hook, Some(started_tx));
        assert!(
            started_rx.recv_timeout(Duration::from_secs(2 * 60)).is_ok(),
            "not started; {:?}",
            r.next(Instant::now())
        );
        exec(
            &mut c,
            &ctx,
            &format!("INSERT INTO dbo.{table} (id, v) VALUES (1, N'a')"),
            &[],
        );
        assert!(
            held_rx.recv_timeout(Duration::from_secs(2 * 60)).is_ok(),
            "no record; {:?}",
            r.next(Instant::now())
        );
        exec(
            &mut c,
            &ctx,
            &format!("INSERT INTO dbo.{table} (id, v) VALUES (2, N'b')"),
            &[],
        );
        exec(
            &mut c,
            &ctx,
            "EXEC sys.sp_cdc_enable_table @source_schema = N'dbo', @source_name = @p1, @role_name = NULL, @capture_instance = @p2",
            &[
                arg(Value::String(table.into())),
                arg(Value::String(newer.clone())),
            ],
        );
        exec(
            &mut c,
            &ctx,
            &format!("INSERT INTO dbo.{table} (id, v) VALUES (3, N'c')"),
            &[],
        );
        // Both instances have row 3 once the capture job read it.
        loop {
            let rows = query(
                &mut c,
                &ctx,
                &format!("SELECT COUNT(*) FROM cdc.{newer}_CT"),
                &[],
            );
            if rows[0][0] == Value::Int(1) {
                break;
            }
            assert!(!ctx.is_done(), "the capture job did not read row 3");
            std::thread::sleep(Duration::from_millis(200));
        }
        exec(
            &mut c,
            &ctx,
            "EXEC sys.sp_cdc_disable_table @source_schema = N'dbo', @source_name = @p1, @capture_instance = @p2",
            &[
                arg(Value::String(table.into())),
                arg(Value::String(older.clone())),
            ],
        );
        gate_tx.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(2 * 60);
        while r.next(until).is_some() {}
        let want = format!("capture instance {older} of dbo.{table} was dropped");
        assert!(
            matches!(&r.done, Some(Err(e)) if e.contains(&want)),
            "the source: {:?}, want an error with {want:?}",
            r.done
        );
        r.stop();
        c.close();
    }
}

/// CDC's highest LSN, as the source's positions write it.
fn max_lsn(c: &mut crate::Conn, ctx: &Ctx) -> String {
    let rows = query(
        c,
        ctx,
        "SELECT LOWER(CONVERT(varchar(30), sys.fn_cdc_get_max_lsn(), 2))",
        &[],
    );
    match &rows[0][0] {
        Value::String(s) => s.clone(),
        v => panic!("max lsn {v:?}"),
    }
}

/// Waits until the capture job put `n` rows in `instance`'s change table.
fn captured_rows(c: &mut crate::Conn, ctx: &Ctx, instance: &str, n: i64) {
    loop {
        let rows = query(
            c,
            ctx,
            &format!("SELECT COUNT_BIG(*) FROM cdc.{instance}_CT"),
            &[],
        );
        if rows[0][0] == Value::Int(n) {
            return;
        }
        assert!(!ctx.is_done(), "the capture job did not read {n} rows");
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Runs `src` once from the position `lsn`: its records' rows' ids, or its error.
fn run_once_from(src: &MssqlSource, ctx: &Ctx, lsn: &str) -> Result<Vec<String>, String> {
    let got = Mutex::new(Vec::new());
    let emit = |r: Record| {
        got.lock().unwrap().push(format!("{:?}", r.key));
        Ok(())
    };
    let run = Run::new(Some(format!(r#"{{"lsn":"{lsn}"}}"#)), true, "p", &emit);
    src.run(ctx, &run)?;
    Ok(got.into_inner().unwrap())
}

/// A fresh database whose `cdc.lsn_time_mapping` no longer has the position's row (the capture
/// job replaces the rows of its scans that found no change, as I213's matrix met) resumes from
/// it: nothing was cleaned up, the capture instance keeps every change after it (decision 348).
/// CDC's own cleanup past the position, `sys.sp_cdc_cleanup_change_table`, still fails the
/// source asking for a new snapshot.
#[test]
fn mssql_source_cleanup_and_mapping() {
    let (_serial, servers) = servers("mssql_source_cleanup_and_mapping");
    for s in servers {
        eprintln!("{}", s.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let db = Db::new(
            &s,
            "src_cleanup",
            DbOpts {
                cdc: true,
                ..DbOpts::default()
            },
        );
        let mut c = db.dial(&ctx, Encrypt::On);
        let table = "kept";
        let inst = format!("dbo_{table}");
        exec(
            &mut c,
            &ctx,
            &format!("CREATE TABLE dbo.{table} {}", crate::LOAD_COLUMNS),
            &[],
        );
        capture(&mut c, &ctx, table);
        let insert = |c: &mut crate::Conn, id: i64| {
            exec(
                c,
                &ctx,
                &format!("INSERT INTO dbo.{table} (id, v) VALUES ({id}, N'x')"),
                &[],
            );
        };
        insert(&mut c, 1);
        captured_rows(&mut c, &ctx, &inst, 1);
        let at = max_lsn(&mut c, &ctx);
        insert(&mut c, 2);
        insert(&mut c, 3);
        captured_rows(&mut c, &ctx, &inst, 3);
        let src = source(&s, &db.name, |p| {
            p.tables = vec![format!("dbo.{table}")];
            "never".clone_into(&mut p.snapshot);
        });

        // The mapping's rows up to the position gone, as CDC's capture job replaces them.
        exec(
            &mut c,
            &ctx,
            "DELETE FROM cdc.lsn_time_mapping WHERE start_lsn <= CONVERT(binary(10), @p1, 2)",
            &[arg(Value::String(at.clone()))],
        );
        let got = run_once_from(&src, &ctx, &at);
        assert!(
            matches!(&got, Ok(keys) if keys.len() == 2),
            "from {at} with the mapping moved on: {got:?}"
        );

        // A cleanup to row 3's transaction removed row 2's change, after the position.
        let low = query(
            &mut c,
            &ctx,
            &format!("SELECT MAX(__$start_lsn) FROM cdc.{inst}_CT"),
            &[],
        );
        exec(
            &mut c,
            &ctx,
            "EXEC sys.sp_cdc_cleanup_change_table @capture_instance = @p1, @low_water_mark = @p2, @threshold = 5000",
            &[arg(Value::String(inst.clone())), arg(low[0][0].clone())],
        );
        let got = run_once_from(&src, &ctx, &at);
        assert!(
            matches!(&got, Err(e) if e.contains("a new snapshot is needed") && e.contains(&inst)),
            "from {at} after a cleanup past it: {got:?}"
        );
        c.close();
    }
}
