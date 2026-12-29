//! fit's `sync/postgres` source tests (`source_test.go`, `edges_test.go`; the snapshot's are
//! `snapshot_tests.rs`) against a fake replication connection in the process, as fit's: catalog
//! answers by query, a stream of messages, and the standby statuses sent. Every wait has a
//! deadline.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::type_complexity
)]

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use akit_sync::{Ctx, Op, Record, Registry, Run, Source, Stopped, Time, Value};

use super::pgoutput::{Decoder, pg_time};
use super::values::decode_text;
use super::{Dialer, PgSource, ReplConn, SqlConn, Wake, lsn_position, parse_position};
use crate::wire::{
    Error, Lsn, OID_BOOL, OID_BYTEA, OID_DATE, OID_FLOAT4, OID_FLOAT8, OID_INT2, OID_INT4,
    OID_INT8, OID_INTERVAL, OID_JSONB, OID_NUMERIC, OID_OID, OID_TEXT, OID_TIMESTAMP,
    OID_TIMESTAMPTZ, QueryResult, ReplicationMessage, Slot, SlotOptions, Snapshot, StandbyStatus,
    System, XLogData,
};

#[path = "snapshot_tests.rs"]
mod snapshot_tests;

/// The longest a test waits for anything.
const T: Duration = Duration::from_secs(60);

/// A directory of the test's own, removed when it goes.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-pg-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn s(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }

    fn files(&self) -> usize {
        std::fs::read_dir(&self.0).unwrap().count()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The source's params: the base ones, `extra`'s (raw JSON values) in their place.
fn params(extra: &[(&str, &str)]) -> String {
    let mut p: Vec<(String, String)> = [
        ("user", r#""u""#),
        ("database", r#""db""#),
        ("publication", r#""pub""#),
        ("slot", r#""slot""#),
        ("sslmode", r#""disable""#),
        ("snapshot", r#""never""#),
    ]
    .iter()
    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
    .collect();
    for (k, v) in extra {
        match p.iter_mut().find(|(n, _)| n == k) {
            Some(e) => e.1 = (*v).to_owned(),
            None => p.push(((*k).to_owned(), (*v).to_owned())),
        }
    }
    let p: Vec<String> = p
        .into_iter()
        .filter(|(_, v)| v != "-")
        .map(|(k, v)| format!("{k:?}: {v}"))
        .collect();
    format!("{{{}}}", p.join(", "))
}

/// The source's config of `params`, as akit-config reads it, or its errors.
fn conf(params: &str) -> Result<akit_config::sync::PostgresSource, String> {
    let src = format!(
        r#"{{"sync": {{"state_dir": "/tmp/x", "pipelines": [{{"name": "p", "source": {{"module": "postgres", "params": {params}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#
    );
    let c = akit_config::from_json(&src, None).map_err(|e| e.to_string())?;
    match &c.sync.unwrap().pipelines[0].source {
        akit_config::sync::Source::Postgres(p) => Ok((**p).clone()),
        other => panic!("{other:?}"),
    }
}

/// The source of `extra`'s params, its connections `dial`'s.
fn source(extra: &[(&str, &str)], dial: Dialer) -> Arc<PgSource> {
    Arc::new(PgSource::with_dial(&conf(&params(extra)).unwrap(), dial).unwrap())
}

/// The source as the registry makes it, or the errors of the config or of its loading.
fn load(extra: &[(&str, &str)]) -> Result<PgSource, String> {
    PgSource::new(&conf(&params(extra))?, &Registry::standard())
}

// ---------------------------------------------------------------------------------------------
// The fake replication connection.

/// A message the fake's stream holds.
#[derive(Debug, Clone)]
enum Msg {
    Data(Lsn, Vec<u8>),
    Keepalive(Lsn, bool),
    Err(String),
}

type Answer = Arc<dyn Fn(&str) -> Result<Vec<QueryResult>, Error> + Send + Sync>;

/// What the test and the fake's connections share.
struct FakeState {
    version: u32,
    answer: Answer,
    sys: Result<System, Error>,
    slot_err: Option<Error>,
    start_err: Option<Error>,
    sqls: Vec<String>,
    created: Vec<SlotOptions>,
    start: Option<Lsn>,
    opts: String,
    msgs: VecDeque<Msg>,
    statuses: VecDeque<StandbyStatus>,
    woken: bool,
    closed: usize,
    /// A status asking for a reply gets a keepalive, as a server's does.
    replies: bool,
    /// The slot's consistent point, 5 when 0.
    pub(super) point: u64,
    /// Told of a snapshot exported.
    pub(super) on_export: Option<Arc<dyn Fn(&str) + Send + Sync>>,
}

struct Fake {
    m: Mutex<FakeState>,
    cv: Condvar,
}

impl Fake {
    fn new(
        answer: impl Fn(&str) -> Result<Vec<QueryResult>, Error> + Send + Sync + 'static,
    ) -> Arc<Fake> {
        Arc::new(Fake {
            m: Mutex::new(FakeState {
                version: 160_000,
                answer: Arc::new(answer),
                sys: Ok(System::default()),
                slot_err: None,
                start_err: None,
                sqls: Vec::new(),
                created: Vec::new(),
                start: None,
                opts: String::new(),
                msgs: VecDeque::new(),
                statuses: VecDeque::new(),
                woken: false,
                closed: 0,
                replies: false,
                point: 0,
                on_export: None,
            }),
            cv: Condvar::new(),
        })
    }

    fn st(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.m.lock().unwrap()
    }

    fn push(&self, m: Msg) {
        self.st().msgs.push_back(m);
        self.cv.notify_all();
    }

    fn data(&self, m: &[u8]) {
        self.push(Msg::Data(Lsn(1 << 20), m.to_vec()));
    }

    fn keepalive(&self, end: u64, reply: bool) {
        self.push(Msg::Keepalive(Lsn(end), reply));
    }

    fn queries(&self) -> String {
        self.st().sqls.join("\n")
    }

    /// A dialer of connections to this fake.
    fn dialer(self: &Arc<Fake>) -> Dialer {
        let f = Arc::clone(self);
        Arc::new(move |_: &Ctx| {
            Ok(Box::new(FakeConn {
                f: Arc::clone(&f),
                cur: Vec::new(),
            }) as Box<dyn ReplConn>)
        })
    }

    /// Waits for a status flushing `want` (fit's `waitStatus`).
    fn wait_status(&self, want: u64) -> StandbyStatus {
        let until = Instant::now() + T;
        let mut s = self.st();
        loop {
            while let Some(st) = s.statuses.pop_front() {
                if st.flush.0 == want && st.write.0 == want && st.apply.0 == want {
                    return st;
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "no status flushing {want:X}");
            s = self.cv.wait_timeout(s, left).unwrap().0;
        }
    }
}

fn dial_err(why: &str) -> Dialer {
    let why = why.to_owned();
    Arc::new(move |_: &Ctx| Err(why.clone()))
}

/// One connection of the fake.
struct FakeConn {
    f: Arc<Fake>,
    cur: Vec<u8>,
}

impl Drop for FakeConn {
    fn drop(&mut self) {
        self.f.st().closed += 1;
        self.f.cv.notify_all();
    }
}

impl SqlConn for FakeConn {
    fn server_version(&self) -> u32 {
        self.f.st().version
    }

    fn simple_query(&mut self, sql: &str) -> Result<Vec<QueryResult>, Error> {
        let answer = {
            let mut s = self.f.st();
            s.sqls.push(sql.to_owned());
            Arc::clone(&s.answer)
        };
        answer(sql)
    }
}

impl ReplConn for FakeConn {
    fn identify_system(&mut self) -> Result<System, Error> {
        self.f.st().sys.clone()
    }

    fn create_replication_slot(&mut self, name: &str, o: &SlotOptions) -> Result<Slot, Error> {
        let mut s = self.f.st();
        s.created.push(o.clone());
        if let Some(e) = &s.slot_err {
            return Err(e.clone());
        }
        let mut slot = Slot {
            name: name.into(),
            consistent_point: Lsn(if s.point == 0 { 5 } else { s.point }),
            ..Slot::default()
        };
        if o.snapshot == Snapshot::Export {
            slot.snapshot_name = format!("snap-{name}");
            let hook = s.on_export.clone();
            drop(s);
            if let Some(h) = hook {
                h(&slot.snapshot_name);
            }
        }
        Ok(slot)
    }

    fn start_replication(
        &mut self,
        _slot: &str,
        start: Lsn,
        options: &[(&str, &str)],
    ) -> Result<(), Error> {
        let mut s = self.f.st();
        s.start = Some(start);
        s.opts = options
            .iter()
            .map(|(k, v)| format!("{k} {v}"))
            .collect::<Vec<_>>()
            .join(" ");
        match &s.start_err {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }

    fn wait_replication(&mut self, until: Instant) -> Result<bool, Error> {
        let mut s = self.f.st();
        loop {
            if !s.msgs.is_empty() {
                return Ok(true);
            }
            if std::mem::take(&mut s.woken) {
                return Ok(false);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            s = self.f.cv.wait_timeout(s, left).unwrap().0;
        }
    }

    fn receive_replication(&mut self) -> Result<ReplicationMessage<'_>, Error> {
        let m = self.f.st().msgs.pop_front();
        match m {
            Some(Msg::Data(end, data)) => {
                self.cur = data;
                Ok(ReplicationMessage::XLogData(XLogData {
                    wal_start: Lsn(0),
                    server_end: end,
                    server_time: Time::default(),
                    data: &self.cur,
                }))
            }
            Some(Msg::Keepalive(end, reply)) => {
                Ok(ReplicationMessage::Keepalive(crate::wire::Keepalive {
                    server_end: end,
                    server_time: Time::default(),
                    reply_requested: reply,
                }))
            }
            Some(Msg::Err(e)) => Err(Error::Broken(e)),
            None => Err(Error::Other("nothing to receive".into())),
        }
    }

    fn send_standby_status(&mut self, st: StandbyStatus) -> Result<(), Error> {
        let mut s = self.f.st();
        if s.statuses.len() < 10_000 {
            s.statuses.push_back(st);
        }
        if s.replies && st.reply_requested {
            s.msgs.push_back(Msg::Keepalive(Lsn(1 << 20), false));
        }
        drop(s);
        self.f.cv.notify_all();
        Ok(())
    }

    fn waker(&self) -> Wake {
        let f = Arc::clone(&self.f);
        Arc::new(move || {
            f.st().woken = true;
            f.cv.notify_all();
        })
    }
}

/// A result of text rows; `None` is NULL.
fn rows(rs: &[&[Option<&str>]]) -> Vec<QueryResult> {
    vec![QueryResult {
        rows: rs
            .iter()
            .map(|r| r.iter().map(|v| v.map(|s| s.as_bytes().to_vec())).collect())
            .collect(),
        ..QueryResult::default()
    }]
}

/// The catalog a fake answers prepare's queries from (fit's `srcCatalog`): a server of
/// `wal_level` logical, a publication of `public.t` (keyed by `id`) and `public.f` (`REPLICA
/// IDENTITY FULL`, no key), and the slot.
#[derive(Clone)]
struct Catalog {
    wal_level: String,
    publ: bool,
    slot: bool,
    slot_row: Vec<String>,
    idents: Vec<Vec<Option<String>>>,
    /// A query starting so fails.
    fail: String,
    pub_keyless: bool,
}

fn s(v: &str) -> Option<String> {
    Some(v.to_owned())
}

impl Catalog {
    fn new() -> Catalog {
        Catalog {
            wal_level: "logical".into(),
            publ: true,
            slot: true,
            slot_row: vec!["pgoutput".into(), "logical".into(), "db".into()],
            idents: vec![
                vec![
                    s("public"),
                    s("t"),
                    s("d"),
                    s(r#"["id"]"#),
                    None,
                    s(r#"["id","v","doc"]"#),
                ],
                vec![
                    s("public"),
                    s("f"),
                    s("f"),
                    None,
                    None,
                    s(r#"["id","v","doc"]"#),
                ],
            ],
            fail: String::new(),
            pub_keyless: false,
        }
    }

    fn answer(&self, sql: &str) -> Result<Vec<QueryResult>, Error> {
        if !self.fail.is_empty() && sql.starts_with(&self.fail) {
            return Err(Error::Other(format!("query failed: {}", self.fail)));
        }
        let own = |r: &[Vec<Option<String>>]| -> Vec<QueryResult> {
            vec![QueryResult {
                rows: r
                    .iter()
                    .map(|r| {
                        r.iter()
                            .map(|v| v.as_ref().map(|s| s.as_bytes().to_vec()))
                            .collect()
                    })
                    .collect(),
                ..QueryResult::default()
            }]
        };
        if sql == "SHOW wal_level" {
            return Ok(rows(&[&[Some(&self.wal_level)]]));
        }
        if sql.starts_with("SELECT pubupdate") {
            return Ok(match (self.publ, self.pub_keyless) {
                (false, _) => rows(&[]),
                (true, true) => rows(&[&[Some("f"), Some("f")]]),
                (true, false) => rows(&[&[Some("t"), Some("t")]]),
            });
        }
        if sql.starts_with("SELECT schemaname") {
            return Ok(rows(&[
                &[Some("public"), Some("t")],
                &[Some("public"), Some("f")],
            ]));
        }
        if sql.starts_with("SELECT n.nspname") {
            return Ok(own(&self.idents));
        }
        if sql.starts_with("SELECT plugin") {
            if !self.slot {
                return Ok(rows(&[]));
            }
            let r: Vec<Option<String>> = self.slot_row.iter().map(|v| s(v)).collect();
            return Ok(own(&[r]));
        }
        if sql.starts_with("CREATE PUBLICATION") {
            return Ok(Vec::new());
        }
        Err(Error::Other(format!("unexpected {sql}")))
    }

    fn fake(self) -> Arc<Fake> {
        Fake::new(move |sql| self.answer(sql))
    }
}

// ---------------------------------------------------------------------------------------------
// pgoutput's messages.

#[derive(Clone, Default)]
struct M(Vec<u8>);

fn msg(t: u8) -> M {
    M(vec![t])
}

impl M {
    fn u8(mut self, v: u8) -> M {
        self.0.push(v);
        self
    }
    fn u16(mut self, v: u16) -> M {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(mut self, v: u32) -> M {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u64(mut self, v: u64) -> M {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn str(mut self, s: &str) -> M {
        self.0.extend_from_slice(s.as_bytes());
        self.0.push(0);
        self
    }
    /// A streamed message's xid.
    fn xid(self, x: u32) -> M {
        self.u32(x)
    }
    /// A tuple: `None` null, [`UNCHANGED`] a TOASTed value not sent, the rest text.
    fn tuple(mut self, vals: &[Option<&str>]) -> M {
        self = self.u16(vals.len() as u16);
        for v in vals {
            self = match v {
                None => self.u8(b'n'),
                Some(v) if *v == UNCHANGED => self.u8(b'u'),
                Some(v) => {
                    let mut m = self.u8(b't').u32(v.len() as u32);
                    m.0.extend_from_slice(v.as_bytes());
                    m
                }
            };
        }
        self
    }
}

/// An unchanged TOASTed value.
const UNCHANGED: &str = "\u{1}unchanged";

/// 2025-11-09 10:40:00 UTC, in microseconds since 2000.
const TS: u64 = 816_000_000_000_000;

fn begin(fin: u64, xid: u32) -> M {
    msg(b'B').u64(fin).u64(TS).u32(xid)
}

fn commit(end: u64) -> M {
    msg(b'C').u8(0).u64(end.wrapping_sub(8)).u64(end).u64(TS)
}

/// Relation `oid` `public.name`: columns `id` (int4), `v` (text) and `doc` (jsonb), those of
/// `key` the identity's.
fn rel(oid: u32, name: &str, ident: u8, key: &[&str]) -> M {
    let mut m = msg(b'R').u32(oid).str("public").str(name).u8(ident).u16(3);
    for (c, o) in [("id", OID_INT4), ("v", OID_TEXT), ("doc", OID_JSONB)] {
        let flags = u8::from(key.contains(&c));
        m = m.u8(flags).str(c).u32(o).u32(0xFFFF_FFFF);
    }
    m
}

fn ins(oid: u32, vals: &[Option<&str>]) -> M {
    msg(b'I').u32(oid).u8(b'N').tuple(vals)
}

fn json(v: &Value) -> String {
    v.to_json().unwrap()
}

/// A record as fit's tests show one.
fn rec_string(r: &Record) -> String {
    let mut s = format!(
        "{} {} {}",
        r.namespace,
        r.op.map_or("", Op::name),
        json(&r.key)
    );
    if !r.before.is_null() {
        s += &format!(" before {}", json(&r.before));
    }
    if !r.after.is_null() {
        s += &format!(" after {}", json(&r.after));
    }
    s += &format!(" tx {}", r.tx.id);
    if r.tx.first {
        s += " first";
    }
    if r.tx.last {
        s += &format!(" last {}", r.position.as_deref().unwrap_or(""));
    }
    s
}

// ---------------------------------------------------------------------------------------------
// Running a source.

/// A source run on a thread of its own, keeping what it emits (fit's `srcCollect`).
struct Collect {
    recs: Arc<Mutex<Vec<Record>>>,
    /// The position-only records, the starts saved and the lags reported.
    pos: Arc<Mutex<Vec<String>>>,
    starts: Arc<Mutex<Vec<String>>>,
    lags: Arc<Mutex<Vec<i64>>>,
    ctx: Ctx,
    done: std::sync::mpsc::Receiver<Result<(), String>>,
}

fn start(s: &Arc<PgSource>, from: Option<String>, once: bool) -> Collect {
    let recs: Arc<Mutex<Vec<Record>>> = Arc::default();
    let (pos, starts, lags): (
        Arc<Mutex<Vec<String>>>,
        Arc<Mutex<Vec<String>>>,
        Arc<Mutex<Vec<i64>>>,
    ) = Default::default();
    let ctx = Ctx::new();
    let (tx, done) = std::sync::mpsc::channel();
    let (s2, r2, c2) = (Arc::clone(s), Arc::clone(&recs), ctx.clone());
    let (p2, st2, l2) = (Arc::clone(&pos), Arc::clone(&starts), Arc::clone(&lags));
    std::thread::spawn(move || {
        let emit = move |r: Record| {
            r2.lock().unwrap().push(r);
            Ok(())
        };
        let positions = move |p: &mut dyn FnMut() -> String| {
            p2.lock().unwrap().push(p());
            Ok(())
        };
        let save = move |p: &str| {
            st2.lock().unwrap().push(p.to_owned());
            Ok(())
        };
        let lag = move |l: akit_sync::SourceLag| {
            assert_eq!(l.unit, akit_sync::LAG_BYTES);
            l2.lock().unwrap().push(l.behind);
        };
        let run = Run::new(from, once, "p", &emit)
            .with_positions(&positions)
            .with_start(&save)
            .with_lag(&lag);
        let _ = tx.send(s2.run(&c2, &run));
    });
    Collect {
        recs,
        pos,
        starts,
        lags,
        ctx,
        done,
    }
}

impl Collect {
    fn wait(&self, n: usize) -> Vec<String> {
        let until = Instant::now() + T;
        loop {
            {
                let r = self.recs.lock().unwrap();
                if r.len() >= n {
                    return r.iter().map(rec_string).collect();
                }
                assert!(Instant::now() < until, "{} of {n} records", r.len());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn result(&self) -> Result<(), String> {
        self.done.recv_timeout(T).expect("the run did not end")
    }

    fn end(self) -> Result<(), String> {
        self.ctx.cancel();
        self.result()
    }
}

fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
    let until = Instant::now() + T;
    while !cond() {
        assert!(Instant::now() < until, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Runs `s` once to its end, every record emitted refused with `emit`'s answer.
fn run_once(s: &PgSource, from: Option<&str>, once: bool) -> Result<(), String> {
    let emit = |_: Record| Ok::<(), Stopped>(());
    s.run(
        &Ctx::new(),
        &Run::new(from.map(str::to_owned), once, "p", &emit),
    )
}

// ---------------------------------------------------------------------------------------------
// The tests.

fn pem(label: &str, der: &[u8]) -> String {
    let b = akio_crypto::base64::STANDARD.encode(der);
    let mut s = format!("-----BEGIN {label}-----\n");
    for c in b.as_bytes().chunks(64) {
        s.push_str(std::str::from_utf8(c).unwrap());
        s.push('\n');
    }
    s + &format!("-----END {label}-----\n")
}

/// A client certificate and its key, in files.
fn cert_files(dir: &Path) -> (String, String) {
    let (cert, key) = akio_x509::generate_simple_self_signed(["c"]).unwrap();
    let (c, k) = (dir.join("c.pem"), dir.join("k.pem"));
    std::fs::write(&c, cert.to_pem()).unwrap();
    std::fs::write(&k, pem("PRIVATE KEY", &key.to_pkcs8_der())).unwrap();
    (c.to_string_lossy().into(), k.to_string_lossy().into())
}

/// fit's `TestSourceProvision`: the params' checks, in akit-config and when the module loads.
#[test]
fn provision() {
    let dir = TempDir::new();
    let (cert, key) = cert_files(dir.path());
    let not_pem = dir.path().join("x");
    std::fs::write(&not_pem, "x").unwrap();
    let not_pem = not_pem.to_string_lossy().into_owned();
    let q = |s: &str| format!("{s:?}");
    // A variable the process has: setting one is unsafe in this edition.
    let pw = std::env::var("PATH").unwrap();
    let spool = TempDir::new();
    let c = conf(&params(&[
        ("sslmode", r#""verify-full""#),
        ("ca_file", &q(&cert)),
        ("cert_file", &q(&cert)),
        ("key_file", &q(&key)),
        ("password_env", r#""PATH""#),
        ("address", r#""db.example:6432""#),
        ("spool_dir", &q(&spool.s())),
        ("tables", r#"["t", "s.u"]"#),
        ("create", "true"),
    ]))
    .unwrap();
    let cfg = super::wire_config(&c).unwrap();
    assert_eq!(cfg.password, pw);
    assert_eq!(cfg.address, "db.example:6432");
    assert!(cfg.replication);
    assert!(cfg.tls.client_cert.is_some() && cfg.tls.roots.is_some());
    assert!(cfg.params.contains(&("TimeZone".into(), "UTC".into())));
    assert_eq!(
        c.table_names(),
        [("public".into(), "t".into()), ("s".into(), "u".into())]
    );
    assert!(load(&[("spool_dir", &q(&spool.s()))]).is_ok());

    let c = conf(&params(&[])).unwrap();
    let cfg = super::wire_config(&c).unwrap();
    assert_eq!(cfg.address, "127.0.0.1:5432");
    assert!(cfg.tls.roots.is_none() && cfg.tls.client_cert.is_none());
    assert_eq!(cfg.connect_timeout, Duration::from_secs(10));
    assert_eq!(c.status_interval(), Duration::from_secs(10));
    assert_eq!(c.lag_warning(), 1 << 30);
    assert!(!c.streaming_off());
    assert!(c.snapshot_never());
    // The snapshot's: initial when left out (fit's default), 4 chunks at once, 100,000 rows each.
    let c = conf(&params(&[("snapshot", "-")])).unwrap();
    assert!(!c.snapshot_never());
    assert_eq!((c.snapshot_parallel(), c.chunk_rows()), (4, 100_000));
    let c = conf(&params(&[
        ("snapshot", r#""initial""#),
        ("snapshot_parallel", "64"),
        ("chunk_rows", "7"),
    ]))
    .unwrap();
    assert!(!c.snapshot_never());
    assert_eq!((c.snapshot_parallel(), c.chunk_rows()), (64, 7));
    let c = conf(&params(&[
        ("address", r#""db.example""#),
        ("status_interval", r#""1s""#),
        ("lag_warning", "5"),
        ("connect_timeout", r#""2s""#),
        ("streaming", r#""off""#),
    ]))
    .unwrap();
    assert_eq!(c.conn.address(), "db.example");
    assert_eq!(c.status_interval(), Duration::from_secs(1));
    assert_eq!(c.lag_warning(), 5);
    assert_eq!(c.connect_timeout(), Duration::from_secs(2));
    assert!(c.streaming_off());

    for (extra, want) in [
        (vec![("address", r#""a:b:c""#)], "not a host and port"),
        (vec![("address", r#""h:x""#)], "not a host and port"),
        (
            vec![("password_env", r#""1x""#)],
            "not an environment variable's name",
        ),
        (
            vec![("password_env", r#""AKIT_TEST_PG_SRC_UNSET""#)],
            "is not set",
        ),
        (vec![("ca_file", &q(&cert) as &str)], "needs TLS"),
        (vec![("server_name", r#""x""#)], "needs TLS"),
        (
            vec![("channel_binding", r#""require""#)],
            "channel binding needs TLS",
        ),
        (vec![("channel_binding", r#""maybe""#)], "is not one of"),
        (vec![("sslmode", r#""prefer""#)], "is not one of"),
        (
            vec![
                ("sslmode", r#""require""#),
                ("ca_file", r#""/nonexistent/ca.pem""#),
            ],
            "No such file",
        ),
        (
            vec![("sslmode", r#""require""#), ("ca_file", &q(&not_pem))],
            "holds no PEM certificate",
        ),
        (
            vec![("sslmode", r#""require""#), ("cert_file", &q(&cert))],
            "go together",
        ),
        (
            vec![
                ("sslmode", r#""require""#),
                ("cert_file", &q(&not_pem)),
                ("key_file", &q(&not_pem)),
            ],
            "cert_file",
        ),
        (vec![("slot", r#""Bad-Slot""#)], "not a slot's name"),
        (
            vec![("publication", &q(&"p".repeat(64)))],
            "not a publication's name",
        ),
        (vec![("tables", r#"["a", "public.a"]"#)], "named twice"),
        (vec![("tables", r#"[".a"]"#)], "not schema.table"),
        (vec![("create", "true")], "create needs the tables"),
        (vec![("spool_dir", &q(&not_pem))], "not a directory"),
        (vec![("user", "-")], "user"),
        (vec![("database", "-")], "database"),
        (vec![("snapshot_parallel", "65")], "snapshot_parallel"),
        (vec![("snapshot_parallel", "-1")], "snapshot_parallel"),
        (vec![("chunk_rows", "-1")], "chunk_rows"),
        (vec![("streaming", r#""on""#)], "is not one of"),
        (vec![("nope", "1")], "nope"),
        (vec![("snapshot", r#""always""#)], "is not one of"),
        (vec![("snapshot", r#""sometimes""#)], "is not one of"),
    ] {
        match load(&extra) {
            Ok(_) => panic!("{extra:?}: loaded, want {want:?}"),
            Err(e) => assert!(e.contains(want), "{extra:?}: {e}, want {want:?}"),
        }
    }
}

/// fit's `TestDecodeText`.
#[test]
fn text_values() {
    let t = |secs: i64, nanos: u32, offset: i32| {
        Value::Time(Time {
            secs,
            nanos,
            offset,
        })
    };
    // 2026-11-08 10:00:00 UTC.
    let at = 1_794_132_000;
    let arr = |v: Vec<Value>| Value::Array(v);
    let st = |s: &str| Value::String(s.into());
    let cases: Vec<(u32, &str, Value)> = vec![
        (OID_BOOL, "t", Value::Bool(true)),
        (OID_BOOL, "f", Value::Bool(false)),
        (OID_BOOL, "x", st("x")),
        (OID_INT2, "-5", Value::Int(-5)),
        (OID_INT8, "9223372036854775807", Value::Int(i64::MAX)),
        (OID_INT4, "x", st("x")),
        (OID_OID, "4000000000", Value::Int(4_000_000_000)),
        (OID_OID, "-1", st("-1")),
        (OID_FLOAT8, "1.5", Value::Float(1.5)),
        (OID_FLOAT4, "Infinity", Value::Float(f64::INFINITY)),
        (OID_FLOAT4, "-Infinity", Value::Float(f64::NEG_INFINITY)),
        (OID_FLOAT8, "nope", st("nope")),
        (OID_NUMERIC, "12.50", Value::Decimal("12.50".into())),
        (OID_BYTEA, "\\x00ff", Value::Bytes(vec![0, 0xff])),
        (OID_BYTEA, "\\x0", st("\\x0")),
        (OID_JSONB, r#"{"a": 1}"#, Value::Json(r#"{"a": 1}"#.into())),
        (
            OID_DATE,
            "2026-11-08",
            Value::Date(akit_sync::Date::new(2026, 11, 8)),
        ),
        (OID_DATE, "2026-02-29", st("2026-02-29")),
        (OID_DATE, "infinity", st("infinity")),
        (
            OID_TIMESTAMP,
            "2026-11-08 10:00:00.25",
            t(at, 250_000_000, 0),
        ),
        (OID_TIMESTAMP, "2026-11-08 10:00:00", t(at, 0, 0)),
        (
            OID_TIMESTAMP,
            "2026-11-08 24:00:00",
            st("2026-11-08 24:00:00"),
        ),
        (OID_TIMESTAMPTZ, "2026-11-08 10:00:00+00", t(at, 0, 0)),
        (
            OID_TIMESTAMPTZ,
            "2026-11-08 10:00:00+05:30",
            t(at - 5 * 3600 - 30 * 60, 0, 5 * 3600 + 30 * 60),
        ),
        (
            OID_TIMESTAMPTZ,
            "2026-11-08 10:00:00-00:00:30",
            t(at + 30, 0, -30),
        ),
        (
            OID_TIMESTAMPTZ,
            "0001-01-01 00:00:00+00 BC",
            st("0001-01-01 00:00:00+00 BC"),
        ),
        (OID_TIMESTAMPTZ, "infinity", st("infinity")),
        (
            OID_TIMESTAMPTZ,
            "2026-11-08 10:00:00+5",
            st("2026-11-08 10:00:00+5"),
        ),
        (
            OID_TIMESTAMPTZ,
            "2026-11-08 10:00:00+05:00:00:00",
            st("2026-11-08 10:00:00+05:00:00:00"),
        ),
        (
            OID_TIMESTAMPTZ,
            "2026-11-08 1x:00:00+05",
            st("2026-11-08 1x:00:00+05"),
        ),
        (OID_TEXT, "hi", st("hi")),
        (OID_INTERVAL, "1 day", st("1 day")),
        (
            1007,
            "{1,NULL,3}",
            arr(vec![Value::Int(1), Value::Null, Value::Int(3)]),
        ),
        (1007, "[0:1]={1,2}", arr(vec![Value::Int(1), Value::Int(2)])),
        (
            1007,
            "{{1,2},{3,4}}",
            arr(vec![
                arr(vec![Value::Int(1), Value::Int(2)]),
                arr(vec![Value::Int(3), Value::Int(4)]),
            ]),
        ),
        (
            1009,
            r#"{"a,b","q\"\\",NULL,"NULL",x}"#,
            arr(vec![
                st("a,b"),
                st("q\"\\"),
                Value::Null,
                st("NULL"),
                st("x"),
            ]),
        ),
        (1009, "{}", arr(vec![])),
        (1007, "[0:1]{1,2}", st("[0:1]{1,2}")),
        (1007, "{1,2", st("{1,2")),
        (1007, "{1,2}x", st("{1,2}x")),
        (1007, "{{1}x}", st("{{1}x}")),
        (1007, "{{1", st("{{1")),
        (1009, r#"{"a"#, st(r#"{"a"#)),
        (1009, r#"{"a\"#, st(r#"{"a\"#)),
        (1009, r#"{"a"x}"#, st(r#"{"a"x}"#)),
        (1007, "1", st("1")),
        (1007, "{", st("{")),
        // Six dimensions at most, as PostgreSQL's.
        (1007, "{{{{{{1}}}}}}", st("x")),
        (1007, "{{{{{{{1}}}}}}}", st("{{{{{{{1}}}}}}}")),
    ];
    for (oid, input, want) in cases {
        let got = decode_text(oid, input);
        if input == "{{{{{{1}}}}}}" {
            assert_eq!(got.kind(), akit_sync::Kind::Array, "{input}");
            continue;
        }
        assert!(
            got == want && got.kind() == want.kind(),
            "{oid} {input:?}: {got:?}, want {want:?}"
        );
    }
    assert!(decode_text(OID_FLOAT8, "NaN").as_float().is_nan());
}

/// fit's `TestSourceRun`: transactions across two tables made into records; the slot told only
/// what is confirmed, the quiet positions once everything handed on is, a keepalive answered.
#[test]
fn run_and_confirm() {
    let f = Catalog::new().fake();
    let spool = TempDir::new();
    let s = source(
        &[
            ("status_interval", r#""5ms""#),
            ("spool_dir", &format!("{:?}", spool.s())),
        ],
        f.dialer(),
    );
    for m in [
        rel(1, "t", b'd', &["id"]),
        rel(2, "f", b'f', &["id", "v", "doc"]),
        // A transaction committed before the checkpoint: skipped.
        begin(0x50, 9),
        ins(1, &[Some("0"), Some("old"), None]),
        commit(0x60),
        // Two inserts, an origin, a type.
        begin(0x100, 10),
        msg(b'O').u64(1).str("origin"),
        msg(b'Y').u32(99).str("public").str("mood"),
        ins(1, &[Some("1"), Some("one"), Some(r#"{"a": 1}"#)]),
        ins(2, &[Some("7"), Some("x"), None]),
        commit(0x110),
        // An update keeping its key, a TOASTed value unchanged; one changing it; one of FULL
        // identity filling the TOASTed value from before.
        begin(0x200, 11),
        msg(b'U')
            .u32(1)
            .u8(b'N')
            .tuple(&[Some("1"), Some("uno"), Some(UNCHANGED)]),
        msg(b'U')
            .u32(1)
            .u8(b'K')
            .tuple(&[Some("1"), None, None])
            .u8(b'N')
            .tuple(&[Some("2"), Some("uno"), None]),
        msg(b'U')
            .u32(2)
            .u8(b'O')
            .tuple(&[Some("7"), Some("x"), Some(r#"{"b": 2}"#)])
            .u8(b'N')
            .tuple(&[Some("7"), Some("y"), Some(UNCHANGED)]),
        commit(0x210),
        // Deletes by key and by the whole row, a truncate.
        begin(0x300, 12),
        msg(b'D').u32(1).u8(b'K').tuple(&[Some("2"), None, None]),
        msg(b'D')
            .u32(2)
            .u8(b'O')
            .tuple(&[Some("7"), Some("x"), None]),
        msg(b'T').u32(2).u8(3).u32(1).u32(2),
        commit(0x310),
        // A transaction with no records.
        begin(0x400, 13),
        commit(0x410),
    ] {
        f.data(&m.0);
    }
    let run = start(&s, Some(lsn_position(Lsn(0x60))), false);
    let got = run.wait(11);
    let want = [
        r#"public.t insert {"map":{"id":{"int":1}}} after {"map":{"id":{"int":1},"v":"one","doc":{"json":{"a":1}}}} tx 10 first"#,
        r#"public.f insert {"map":{"id":{"int":7},"v":"x","doc":null}} after {"map":{"id":{"int":7},"v":"x","doc":null}} tx 10 last {"lsn":"0/110"}"#,
        r#"public.t update {"map":{"id":{"int":1}}} after {"map":{"id":{"int":1},"v":"uno"}} tx 11 first"#,
        r#"public.t delete {"map":{"id":{"int":1}}} before {"map":{"id":{"int":1}}} tx 11"#,
        r#"public.t insert {"map":{"id":{"int":2}}} after {"map":{"id":{"int":2},"v":"uno","doc":null}} tx 11"#,
        r#"public.f delete {"map":{"id":{"int":7},"v":"x","doc":{"json":{"b":2}}}} before {"map":{"id":{"int":7},"v":"x","doc":{"json":{"b":2}}}} tx 11"#,
        r#"public.f insert {"map":{"id":{"int":7},"v":"y","doc":{"json":{"b":2}}}} after {"map":{"id":{"int":7},"v":"y","doc":{"json":{"b":2}}}} tx 11 last {"lsn":"0/210"}"#,
        r#"public.t delete {"map":{"id":{"int":2}}} before {"map":{"id":{"int":2}}} tx 12 first"#,
        r#"public.f delete {"map":{"id":{"int":7},"v":"x","doc":null}} before {"map":{"id":{"int":7},"v":"x","doc":null}} tx 12"#,
        r#"public.t ddl null after {"map":{"statement":"TRUNCATE public.t RESTART IDENTITY CASCADE","truncate":true}} tx 12"#,
        r#"public.f ddl null after {"map":{"statement":"TRUNCATE public.f RESTART IDENTITY CASCADE","truncate":true}} tx 12 last {"lsn":"0/310"}"#,
    ];
    for (i, w) in want.iter().enumerate() {
        assert_eq!(got[i], *w, "record {i}");
    }
    {
        let st = f.st();
        assert_eq!(st.start, Some(Lsn(0x60)));
        assert_eq!(
            st.opts,
            r#"proto_version 2 publication_names "pub" streaming on"#
        );
    }
    {
        let r = run.recs.lock().unwrap();
        assert_eq!(
            r[0].commit_time,
            Some(Time::utc(946_684_800 + 816_000_000, 0))
        );
        assert_eq!(r[0].source, "postgres");
    }

    // Nothing confirmed past the checkpoint: the slot is told it.
    f.wait_status(0x60);
    wait_for("the lag", || s.lag() == (1 << 20) - 0x60);
    s.confirm(&lsn_position(Lsn(0x110)));
    f.wait_status(0x110);
    s.confirm("garbage"); // ignored
    s.confirm(&lsn_position(Lsn(0x310)));
    // Everything confirmed: the empty transaction after it is let go too, then a keepalive's
    // position, which is answered at once when asked.
    f.wait_status(0x410);
    f.keepalive(0x500, true);
    f.wait_status(0x500);
    // Mid-transaction, a keepalive does not move what is let go.
    f.data(&begin(0x600, 14).0);
    f.data(&ins(1, &[Some("3"), Some("three"), None]).0);
    f.keepalive(0x700, true);
    f.wait_status(0x500);
    f.data(&commit(0x610).0);
    run.wait(12);
    // Handed on and not confirmed: the slot is told the checkpoint.
    wait_for("the lag", || s.lag() == (1 << 20) - 0x310);
    // The lag reported as it was learnt; no start saved, the run had a checkpoint.
    assert_eq!(run.lags.lock().unwrap().last(), Some(&((1 << 20) - 0x310)));
    assert!(run.starts.lock().unwrap().is_empty());
    let e = run.end().unwrap_err();
    assert!(e.contains("stopping"), "{e}");
    assert_eq!(f.st().closed, 1, "the connection was not closed");
    let q = f.queries();
    assert!(
        q.contains("pg_publication_tables WHERE pubname = 'pub'") && !q.contains("CREATE"),
        "{q}"
    );
}

/// fit's `TestSourceProtocol1`: protocol 1 on 13, and with streaming off.
#[test]
fn protocol_1() {
    let f = Catalog::new().fake();
    f.st().version = 130_000;
    let s = source(&[], f.dialer());
    f.push(Msg::Err("the connection broke".into()));
    let e = run_once(&s, None, false).unwrap_err();
    assert!(e.contains("the connection broke"), "{e}");
    assert_eq!(f.st().opts, r#"proto_version 1 publication_names "pub""#);
    assert_eq!(f.st().start, Some(Lsn(0)));
    f.st().version = 170_000;
    let s = source(&[("streaming", r#""off""#)], f.dialer());
    f.push(Msg::Err("the connection broke".into()));
    assert!(run_once(&s, None, false).is_err());
    assert_eq!(f.st().opts, r#"proto_version 1 publication_names "pub""#);
}

/// fit's `TestSourceStreamed`: streamed transactions spooled until their commit, a
/// subtransaction's and a whole transaction's aborts, files left removed.
#[test]
fn streamed() {
    let f = Catalog::new().fake();
    let dir = TempDir::new();
    let s = source(&[("spool_dir", &format!("{:?}", dir.s()))], f.dialer());
    // Transaction 20 streamed in two segments, its subtransaction 21 aborted; transaction 30
    // streamed and aborted whole; a transaction in between not streamed. A relation in a stream
    // carries its xid.
    let mut srel = msg(b'R').xid(20);
    srel.0.extend_from_slice(&rel(1, "t", b'd', &["id"]).0[1..]);
    let sins = |xid: u32, id: &str| {
        msg(b'I')
            .xid(xid)
            .u32(1)
            .u8(b'N')
            .tuple(&[Some(id), Some("s"), None])
    };
    for m in [
        msg(b'S').u32(20).u8(1),
        srel,
        sins(20, "1"),
        sins(21, "2"),
        msg(b'E'),
        msg(b'S').u32(30).u8(1),
        sins(30, "9"),
        msg(b'E'),
        // The relation came in transaction 20's stream: the plain transaction needs its own.
        begin(0x100, 25),
        rel(1, "t", b'd', &["id"]),
        ins(1, &[Some("5"), Some("plain"), None]),
        commit(0x110),
        msg(b'S').u32(20).u8(0),
        sins(20, "3"),
        sins(21, "4"),
        msg(b'E'),
        msg(b'A').u32(30).u32(30),
        msg(b'A').u32(20).u32(21),
        msg(b'A').u32(99).u32(99), // nothing streamed of it
        msg(b'c').u32(20).u8(0).u64(0x200).u64(0x210).u64(TS),
        msg(b'c').u32(40).u8(0).u64(0x300).u64(0x310).u64(TS), // nothing streamed: empty
    ] {
        f.data(&m.0);
    }
    let run = start(&s, None, false);
    let got = run.wait(3);
    assert_eq!(
        got,
        [
            r#"public.t insert {"map":{"id":{"int":5}}} after {"map":{"id":{"int":5},"v":"plain","doc":null}} tx 25 first last {"lsn":"0/110"}"#,
            r#"public.t insert {"map":{"id":{"int":1}}} after {"map":{"id":{"int":1},"v":"s","doc":null}} tx 20 first"#,
            r#"public.t insert {"map":{"id":{"int":3}}} after {"map":{"id":{"int":3},"v":"s","doc":null}} tx 20 last {"lsn":"0/210"}"#,
        ]
    );
    // A stream left open when the run ends is removed.
    f.data(&msg(b'S').u32(50).u8(1).0);
    f.data(&sins(50, "8").0);
    wait_for("the spool", || dir.files() == 1);
    let _ = run.end();
    assert_eq!(dir.files(), 0, "spools left");
}

/// fit's `TestSourceOnce`: a job reads to the server's end as it was when it started, asking
/// for a reply with each status.
#[test]
fn once() {
    let f = Catalog::new().fake();
    f.st().sys = Ok(System {
        xlog_pos: Lsn(0x300),
        ..System::default()
    });
    let s = source(&[], f.dialer());
    f.data(&rel(1, "t", b'd', &["id"]).0);
    f.data(&begin(0x100, 10).0);
    f.data(&ins(1, &[Some("1"), Some("one"), None]).0);
    f.keepalive(0x400, false); // mid-transaction: not the end
    f.data(&commit(0x110).0);
    f.keepalive(0x300, false);
    let run = start(&s, None, true);
    run.result().unwrap();
    assert_eq!(run.recs.lock().unwrap().len(), 1);
    assert!(
        f.st().statuses.front().unwrap().reply_requested,
        "a job's status asks for no reply"
    );
    f.st().sys = Err(Error::Other("no identity".into()));
    let e = run_once(&s, None, true).unwrap_err();
    assert!(e.contains("no identity"), "{e}");
}

/// fit's `TestSourceLagWarning`.
#[test]
fn lag_warning() {
    let f = Catalog::new().fake();
    let s = source(
        &[("lag_warning", "100"), ("status_interval", r#""1ms""#)],
        f.dialer(),
    );
    let run = start(&s, Some(lsn_position(Lsn(0x10))), false);
    f.wait_status(0x10);
    // A transaction handed on, not confirmed, and the server far ahead.
    f.data(&rel(1, "t", b'd', &["id"]).0);
    f.data(&begin(0x20, 10).0);
    f.data(&ins(1, &[Some("1"), Some("one"), None]).0);
    f.data(&commit(0x30).0);
    f.keepalive(0x1000, false);
    wait_for("the warning", || s.sh.st.lock().unwrap().warned);
    f.keepalive(0x1001, false);
    s.confirm(&lsn_position(Lsn((1 << 20) + 1)));
    wait_for("the warning's end", || !s.sh.st.lock().unwrap().warned);
    let _ = run.end();
}

/// fit's `TestSourcePrepare`.
#[test]
fn prepare() {
    let cases: Vec<(&str, fn(&mut Catalog), Vec<(&str, &str)>, &str)> = vec![
        (
            "wal_level",
            |c| c.wal_level = "replica".into(),
            vec![],
            "wal_level is not logical",
        ),
        (
            "no publication",
            |c| c.publ = false,
            vec![],
            "the publication pub does not exist",
        ),
        (
            "table not published",
            |_| {},
            vec![("tables", r#"["other"]"#)],
            "has no table public.other",
        ),
        (
            "identity nothing",
            |c| c.idents[0][2] = s("n"),
            vec![],
            "REPLICA IDENTITY NOTHING",
        ),
        (
            "no key",
            |c| c.idents[0][3] = None,
            vec![],
            "has no primary key",
        ),
        (
            "bad key",
            |c| c.idents[0][3] = s("["),
            vec![],
            "the primary key of public.t",
        ),
        (
            "bad identity",
            |c| c.idents[0][4] = s("1"),
            vec![],
            "the replica identity of public.t",
        ),
        (
            "no table",
            |c| c.idents.truncate(1),
            vec![],
            "the table public.f does not exist",
        ),
        (
            "slot plugin",
            |c| c.slot_row[0] = "wal2json".into(),
            vec![],
            "not logical of pgoutput",
        ),
        (
            "no slot",
            |c| c.slot = false,
            vec![],
            "the slot slot does not exist",
        ),
        (
            "show fails",
            |c| c.fail = "SHOW".into(),
            vec![],
            "query failed",
        ),
        (
            "pub fails",
            |c| c.fail = "SELECT pubupdate".into(),
            vec![],
            "query failed",
        ),
        (
            "tables fail",
            |c| c.fail = "SELECT schemaname".into(),
            vec![],
            "query failed",
        ),
        (
            "idents fail",
            |c| c.fail = "SELECT n.nspname".into(),
            vec![],
            "query failed",
        ),
        (
            "slot fails",
            |c| c.fail = "SELECT plugin".into(),
            vec![],
            "query failed",
        ),
        (
            "create fails",
            |c| {
                c.publ = false;
                c.fail = "CREATE".into();
            },
            vec![("create", "true"), ("tables", r#"["t"]"#)],
            "query failed",
        ),
    ];
    for (name, edit, extra, want) in cases {
        let mut cat = Catalog::new();
        edit(&mut cat);
        let f = cat.fake();
        let s = source(&extra, f.dialer());
        let mut c = (s.dial)(&Ctx::new()).unwrap();
        let e = s.prepare(&mut *c, true, false).unwrap_err();
        assert!(e.contains(want), "{name}: {e}, want {want:?}");
    }

    // A publication of inserts alone needs no keys; an empty result is no row.
    let mut cat = Catalog::new();
    cat.pub_keyless = true;
    cat.idents[0][2] = s("n");
    let f = cat.clone().fake();
    let s0 = source(&[], f.dialer());
    s0.prepare(&mut *(s0.dial)(&Ctx::new()).unwrap(), true, false)
        .unwrap();
    let f = Fake::new(move |sql| {
        if sql == "SHOW wal_level" {
            return Ok(Vec::new());
        }
        cat.answer(sql)
    });
    let s0 = source(&[], f.dialer());
    assert!(
        s0.prepare(&mut *(s0.dial)(&Ctx::new()).unwrap(), true, false)
            .is_err(),
        "no wal_level"
    );

    // Created when missing, with create.
    let mut cat = Catalog::new();
    cat.publ = false;
    cat.slot = false;
    cat.idents = vec![
        vec![
            s("public"),
            s("t"),
            s("d"),
            s(r#"["id"]"#),
            None,
            s(r#"["id"]"#),
        ],
        vec![s("s"), s("u"), s("i"), None, s(r#"["k"]"#), s(r#"["k"]"#)],
    ];
    let f = cat.clone().fake();
    let extra = [("create", "true"), ("tables", r#"["t", "s.u"]"#)];
    let s0 = source(&extra, f.dialer());
    let st = s0
        .prepare(&mut *(s0.dial)(&Ctx::new()).unwrap(), true, false)
        .unwrap();
    assert!(
        f.queries()
            .contains(r#"CREATE PUBLICATION "pub" FOR TABLE "public"."t", "s"."u""#),
        "{}",
        f.queries()
    );
    {
        let fs = f.st();
        assert_eq!(fs.created.len(), 1);
        assert_eq!(fs.created[0].snapshot, Snapshot::Nothing);
        assert_eq!(fs.created[0].plugin, "pgoutput");
    }
    assert_eq!(st.slot.unwrap().consistent_point, Lsn(5));
    assert_eq!(st.pk["public.t"], ["id"]);
    // A connection test creates nothing.
    let f = cat.fake();
    let s0 = source(&extra, f.dialer());
    s0.test(&Ctx::new()).unwrap();
    assert!(!f.queries().contains("CREATE") && f.st().created.is_empty());
    f.st().slot_err = Some(Error::Other("no slot made".into()));
    let e = s0
        .prepare(&mut *(s0.dial)(&Ctx::new()).unwrap(), true, false)
        .unwrap_err();
    assert!(e.contains("no slot made"), "{e}");
    // An empty publication has no tables to check.
    let mut c = (s0.dial)(&Ctx::new()).unwrap();
    s0.identities(&mut *c, &[], true, &mut super::Setup::default())
        .unwrap();
}

/// fit's `TestPrepareSkipsShortRows`: rows of too few columns from the catalog are not tables.
#[test]
fn prepare_skips_short_rows() {
    let cat = Catalog::new();
    let f = Fake::new(move |sql| {
        let mut res = cat.answer(sql)?;
        if sql.starts_with("SELECT schemaname") {
            res[0].rows.push(vec![Some(b"public".to_vec())]);
        }
        if sql.starts_with("SELECT n.nspname") {
            res[0]
                .rows
                .push(vec![Some(b"public".to_vec()), Some(b"x".to_vec())]);
        }
        Ok(res)
    });
    let s0 = source(&[], f.dialer());
    let st = s0
        .prepare(&mut *(s0.dial)(&Ctx::new()).unwrap(), true, false)
        .unwrap();
    assert_eq!(
        st.tables.keys().cloned().collect::<Vec<_>>(),
        ["public.f", "public.t"]
    );
}

/// fit's `TestSourceErrors`.
#[test]
fn errors() {
    let s0 = source(&[], dial_err("refused"));
    assert_eq!(s0.test(&Ctx::new()).unwrap_err(), "refused");
    assert_eq!(run_once(&s0, None, false).unwrap_err(), "refused");
    for p in ["x", r#"{"lsn": "nope"}"#, r#"{"lsn": 1}"#, "[]"] {
        let e = run_once(&s0, Some(p), false).unwrap_err();
        assert!(e.contains("the checkpoint"), "{p}: {e}");
    }
    let mut cat = Catalog::new();
    cat.wal_level = "minimal".into();
    let s0 = source(&[], cat.fake().dialer());
    assert!(
        run_once(&s0, None, false)
            .unwrap_err()
            .contains("wal_level")
    );
    let f = Catalog::new().fake();
    f.st().start_err = Some(Error::Other("slot in use".into()));
    let s0 = source(&[], f.dialer());
    assert!(
        run_once(&s0, None, false)
            .unwrap_err()
            .contains("slot in use")
    );
    // A message the decoder refuses ends the run.
    let f = Catalog::new().fake();
    let s0 = source(&[], f.dialer());
    f.data(&msg(b'Z').0);
    let e = run_once(&s0, None, false).unwrap_err();
    assert!(e.contains("unknown pgoutput message"), "{e}");
    // Emit's error ends it.
    let f = Catalog::new().fake();
    let s0 = source(&[], f.dialer());
    f.data(&rel(1, "t", b'd', &["id"]).0);
    f.data(&begin(1, 1).0);
    f.data(&ins(1, &[Some("1"), Some("a"), None]).0);
    f.data(&ins(1, &[Some("2"), Some("a"), None]).0);
    let emit = |_: Record| Err::<(), _>(Stopped);
    let e = s0
        .run(&Ctx::new(), &Run::new(None, false, "p", &emit))
        .unwrap_err();
    assert_eq!(e, Stopped.to_string());

    // The real dial, to nothing listening.
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap().to_string();
    drop(ln);
    let s0 = load(&[
        ("address", &format!("{addr:?}")),
        ("connect_timeout", r#""5s""#),
    ])
    .unwrap();
    assert!((s0.dial)(&Ctx::new()).is_err(), "connected to nothing");
}

/// A server silent though asked for a reply is taken for gone.
#[test]
fn silent_server() {
    let f = Catalog::new().fake();
    let mut s0 = PgSource::with_dial(
        &conf(&params(&[("status_interval", r#""5ms""#)])).unwrap(),
        f.dialer(),
    )
    .unwrap();
    s0.timeout = Duration::from_millis(50);
    let e = run_once(&s0, None, false).unwrap_err();
    assert!(e.contains("nothing from the server"), "{e}");
    // Each status of the quiet stretch asked for a reply.
    assert!(f.st().statuses.iter().all(|s| s.reply_requested));
}

/// A checkpoint saved is told at once, not at the next status_interval; and the status goes on
/// while the records wait for room in the pipeline's queue, so the server never takes a slow
/// sink for a gone client.
#[test]
fn confirm_at_once_and_status_while_held() {
    let f = Catalog::new().fake();
    let s = source(&[("status_interval", r#""1h""#)], f.dialer());
    let run = start(&s, Some(lsn_position(Lsn(0x10))), false);
    f.wait_status(0x10);
    f.data(&rel(1, "t", b'd', &["id"]).0);
    f.data(&begin(0x20, 10).0);
    f.data(&ins(1, &[Some("1"), Some("one"), None]).0);
    f.data(&commit(0x30).0);
    run.wait(1);
    s.confirm(&lsn_position(Lsn(0x30)));
    f.wait_status(0x30);
    let _ = run.end();

    // The records held: emit waits on a gate.
    let f = Catalog::new().fake();
    let s = source(&[("status_interval", r#""5ms""#)], f.dialer());
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let g2 = Arc::clone(&gate);
    let ctx = Ctx::new();
    let (s2, c2) = (Arc::clone(&s), ctx.clone());
    let h = std::thread::spawn(move || {
        let emit = move |_: Record| {
            let (m, cv) = &*g2;
            let mut open = m.lock().unwrap();
            while !*open {
                open = cv.wait_timeout(open, T).unwrap().0;
            }
            Ok(())
        };
        s2.run(&c2, &Run::new(None, false, "p", &emit))
    });
    f.data(&rel(1, "t", b'd', &["id"]).0);
    f.data(&begin(0x20, 10).0);
    for i in 0..3 {
        f.data(&ins(1, &[Some(&i.to_string()), Some("x"), None]).0);
    }
    f.data(&commit(0x30).0);
    wait_for("the records taken", || f.st().msgs.is_empty());
    let seen = f.st().statuses.len();
    wait_for("statuses while held", || f.st().statuses.len() > seen + 3);
    {
        let (m, cv) = &*gate;
        *m.lock().unwrap() = true;
        cv.notify_all();
    }
    ctx.cancel();
    assert!(h.join().unwrap().is_err());
}

fn decoder(dir: &Path) -> Decoder {
    let mut d = Decoder::new(HashMap::new(), Lsn(0), dir.to_path_buf());
    d.handle(&rel(1, "t", b'd', &["id"]).0, &mut |_: Record| Ok(()))
        .unwrap();
    d
}

fn handle(d: &mut Decoder, m: &M, out: &mut Vec<Record>) -> Result<(), String> {
    d.handle(&m.0, &mut |r| {
        out.push(r);
        Ok(())
    })
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// fit's `TestDecoderErrors`: malformed and unexpected messages.
#[test]
fn decoder_errors() {
    let dir = TempDir::new();
    let in_tx = |m: M| vec![begin(1, 1), m];
    let cases: Vec<(&str, Vec<M>, &str)> = vec![
        ("empty", vec![M::default()], "cut short"),
        ("begin", vec![msg(b'B').u32(1)], "cut short"),
        ("commit", vec![msg(b'C').u8(0)], "cut short"),
        ("stream start", vec![msg(b'S')], "cut short"),
        ("stream commit", vec![msg(b'c').u32(1)], "cut short"),
        ("stream abort", vec![msg(b'A').u32(1)], "cut short"),
        ("relation", vec![msg(b'R').u32(1).str("s")], "cut short"),
        (
            "relation columns",
            vec![
                msg(b'R')
                    .u32(1)
                    .str("s")
                    .str("t")
                    .u8(b'd')
                    .u16(2)
                    .u8(0)
                    .str("a"),
            ],
            "cut short",
        ),
        (
            "unknown relation",
            in_tx(msg(b'I').u32(7).u8(b'N').tuple(&[Some("1")])),
            "before its relation message",
        ),
        (
            "insert",
            in_tx(msg(b'I').u32(1).u8(b'X')),
            "malformed pgoutput message 'I'",
        ),
        (
            "update",
            in_tx(msg(b'U').u32(1).u8(b'X')),
            "malformed pgoutput message 'U'",
        ),
        (
            "delete",
            in_tx(msg(b'D').u32(1).u8(b'N')),
            "malformed pgoutput message 'D'",
        ),
        (
            "short tuple",
            in_tx(msg(b'I').u32(1).u8(b'N').tuple(&[Some("1")])),
            "malformed",
        ),
        (
            "cut tuple",
            in_tx(msg(b'I').u32(1).u8(b'N').u16(3).u8(b't').u32(100)),
            "malformed",
        ),
        (
            "binary",
            in_tx(
                msg(b'I')
                    .u32(1)
                    .u8(b'N')
                    .u16(3)
                    .u8(b'b')
                    .u32(1)
                    .u8(1)
                    .u8(b'n')
                    .u8(b'n'),
            ),
            "not asked for",
        ),
        (
            "binary old",
            in_tx(
                msg(b'D')
                    .u32(1)
                    .u8(b'O')
                    .u16(3)
                    .u8(b'b')
                    .u32(1)
                    .u8(1)
                    .u8(b'n')
                    .u8(b'n'),
            ),
            "not asked for",
        ),
        ("truncate", in_tx(msg(b'T').u32(1000)), "cut short"),
        (
            "truncate unknown",
            in_tx(msg(b'T').u32(1).u8(0).u32(7)),
            "before its relation message",
        ),
        (
            "outside",
            vec![ins(1, &[Some("1"), None, None])],
            "outside a transaction",
        ),
        ("spool dir", vec![msg(b'S').u32(1).u8(1)], "spool"),
    ];
    for (name, msgs, want) in cases {
        let gone = dir.path().join("gone");
        let mut d = if name == "spool dir" {
            let mut d = Decoder::new(HashMap::new(), Lsn(0), gone);
            d.handle(&rel(1, "t", b'd', &["id"]).0, &mut |_: Record| Ok(()))
                .unwrap();
            d
        } else {
            decoder(dir.path())
        };
        let mut out = Vec::new();
        let mut err = None;
        for m in &msgs {
            if let Err(e) = handle(&mut d, m, &mut out) {
                err = Some(e);
                break;
            }
        }
        let e = err.unwrap_or_else(|| panic!("{name}: no error"));
        assert!(e.contains(want), "{name}: {e}, want {want:?}");
    }

    // A key the row lacks (a primary key not among the columns, an identity column
    // unchanged): no key.
    let mut pk = HashMap::new();
    pk.insert("public.k".to_owned(), vec!["nope".to_owned()]);
    let mut d = Decoder::new(pk, Lsn(0), dir.path().to_path_buf());
    let mut got = Vec::new();
    for m in [
        rel(2, "k", b'd', &["v"]),
        begin(1, 1),
        ins(2, &[Some("1"), Some(UNCHANGED), None]),
        ins(2, &[Some("1"), Some("x"), None]),
        commit(2),
    ] {
        handle(&mut d, &m, &mut got).unwrap();
    }
    assert_eq!(got.len(), 2);
    assert!(got[0].key.is_null());
    assert_eq!(
        rec_string(&got[1]),
        r#"public.k insert {"map":{"v":"x"}} after {"map":{"id":{"int":1},"v":"x","doc":null}} tx 1 last {"lsn":"0/2"}"#
    );
    // A table without a key at all.
    got.clear();
    for m in [
        rel(3, "n", b'n', &[]),
        begin(3, 2),
        ins(3, &[Some("1"), Some("x"), None]),
        commit(4),
    ] {
        handle(&mut d, &m, &mut got).unwrap();
    }
    assert_eq!(got.len(), 1);
    assert!(got[0].key.is_null());
    // Emit's error at a commit, and in a stream's replay.
    let mut stop = |_: Record| Err::<(), _>(Stopped);
    d.handle(&begin(5, 3).0, &mut stop).unwrap();
    d.handle(&ins(3, &[Some("1"), Some("x"), None]).0, &mut stop)
        .unwrap();
    assert_eq!(
        d.handle(&commit(6).0, &mut stop).unwrap_err(),
        super::pgoutput::DecodeError::Stopped
    );
    let sins = |id: &str| {
        msg(b'I')
            .xid(4)
            .u32(3)
            .u8(b'N')
            .tuple(&[Some(id), Some("x"), None])
    };
    for m in [msg(b'S').u32(4).u8(1), sins("1"), sins("2"), msg(b'E')] {
        d.handle(&m.0, &mut stop).unwrap();
    }
    assert_eq!(
        d.handle(&msg(b'c').u32(4).u8(0).u64(7).u64(8).u64(TS).0, &mut stop)
            .unwrap_err(),
        super::pgoutput::DecodeError::Stopped
    );
    // A spool cut short.
    let mut ok = |_: Record| Ok::<(), Stopped>(());
    for m in [msg(b'S').u32(5).u8(1), sins("1"), msg(b'E')] {
        d.handle(&m.0, &mut ok).unwrap();
    }
    d.spool_flush(5);
    truncate(&d.spool_path(5).unwrap(), 6);
    let e = d
        .handle(&msg(b'c').u32(5).u8(0).u64(9).u64(10).u64(TS).0, &mut ok)
        .unwrap_err()
        .to_string();
    assert!(e.contains("cut short"), "{e}");
    // A spool closed under the decoder.
    for m in [msg(b'S').u32(6).u8(1), sins("1")] {
        d.handle(&m.0, &mut ok).unwrap();
    }
    d.spool_close(6);
    let e = d
        .handle(&msg(b'c').u32(6).u8(0).u64(11).u64(12).u64(TS).0, &mut ok)
        .unwrap_err()
        .to_string();
    assert!(e.contains("spool"), "{e}");
    drop(d);
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        0,
        "spools left"
    );
}

fn truncate(p: &Path, n: u64) {
    std::fs::OpenOptions::new()
        .write(true)
        .open(p)
        .unwrap()
        .set_len(n)
        .unwrap();
}

/// fit's `TestDecoderEmitErrors`: each record after the first sends the one before it on, so
/// emit's error comes back from the message that made the second.
#[test]
fn decoder_emit_errors() {
    let dir = TempDir::new();
    let first = ins(1, &[Some("1"), Some("x"), None]);
    for (name, m) in [
        ("truncate", msg(b'T').u32(1).u8(0).u32(1)),
        (
            "key change",
            msg(b'U')
                .u32(1)
                .u8(b'K')
                .tuple(&[Some("1"), None, None])
                .u8(b'N')
                .tuple(&[Some("2"), Some("y"), None]),
        ),
    ] {
        let mut d = decoder(dir.path());
        let mut stop = |_: Record| Err::<(), _>(Stopped);
        d.handle(&begin(1, 1).0, &mut stop).unwrap();
        d.handle(&first.0, &mut stop).unwrap();
        assert_eq!(
            d.handle(&m.0, &mut stop).unwrap_err(),
            super::pgoutput::DecodeError::Stopped,
            "{name}"
        );
    }
    // A tuple with no column count.
    let mut d = decoder(dir.path());
    let mut out = Vec::new();
    handle(&mut d, &begin(1, 1), &mut out).unwrap();
    let e = handle(&mut d, &msg(b'I').u32(1).u8(b'N'), &mut out).unwrap_err();
    assert!(e.contains("malformed"), "{e}");
}

/// fit's `TestSpoolFailures`.
#[test]
fn spool_failures() {
    let dir = TempDir::new();
    let mut d = decoder(dir.path());
    let mut ok = |_: Record| Ok::<(), Stopped>(());
    let commit = |d: &mut Decoder, xid: u32| {
        d.handle(
            &msg(b'c').u32(xid).u8(0).u64(9).u64(10).u64(TS).0,
            &mut |_: Record| Ok(()),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    };
    // A spool whose file is gone before anything was buffered.
    d.handle(&msg(b'S').u32(1).u8(1).0, &mut ok).unwrap();
    d.spool_close(1);
    let e = commit(&mut d, 1).unwrap_err();
    assert!(e.contains("spool"), "{e}");
    // A message for a spool whose file is gone.
    d.handle(&msg(b'S').u32(2).u8(1).0, &mut ok).unwrap();
    d.spool_close(2);
    let big =
        msg(b'I')
            .xid(2)
            .u32(1)
            .u8(b'N')
            .tuple(&[Some(&"x".repeat(70 << 10)), Some("x"), None]);
    let e = d.handle(&big.0, &mut ok).unwrap_err().to_string();
    assert!(e.contains("spool"), "{e}");
    d.handle(&msg(b'E').0, &mut ok).unwrap();
    // A spool cut inside a length word.
    d.handle(&msg(b'S').u32(3).u8(1).0, &mut ok).unwrap();
    d.handle(
        &msg(b'I')
            .xid(3)
            .u32(1)
            .u8(b'N')
            .tuple(&[Some("1"), Some("x"), None])
            .0,
        &mut ok,
    )
    .unwrap();
    d.spool_flush(3);
    truncate(&d.spool_path(3).unwrap(), 2);
    let e = commit(&mut d, 3).unwrap_err();
    assert!(e.contains("cut short"), "{e}");
}

/// fit's `TestPositions`.
#[test]
fn positions() {
    let p = lsn_position(Lsn(0x16_B374_D848));
    assert_eq!(p, r#"{"lsn":"16/B374D848"}"#);
    assert_eq!(parse_position(Some(&p)).unwrap(), Lsn(0x16_B374_D848));
    assert_eq!(parse_position(None).unwrap(), Lsn(0));
    // Go's json.Unmarshal: a member's name without case, others left.
    assert_eq!(
        parse_position(Some(r#"{"LSN":"0/10","snapshot":{"id":"x"}}"#)).unwrap(),
        Lsn(0x10)
    );
    let f = Catalog::new().fake();
    assert_eq!(source(&[], f.dialer()).lag(), 0, "a lag before any run");
    assert_eq!(akit_config::sync::split_table("a.b.c"), ("a", "b.c"));
    assert_eq!(pg_time(TS), Time::utc(946_684_800 + 816_000_000, 0));
    // A time before 2000.
    assert_eq!(pg_time(u64::MAX), Time::utc(946_684_799, 999_999_000));
}

/// fit's `TestRealDialers`: the source's connection starts up as a replication connection with
/// the session's settings.
#[test]
fn real_dialer() {
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap().to_string();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut nc, _)) = ln.accept() else { return };
            let tx = tx.clone();
            std::thread::spawn(move || {
                nc.set_read_timeout(Some(T)).unwrap();
                let mut n = [0u8; 4];
                if nc.read_exact(&mut n).is_err() {
                    return;
                }
                let mut b = vec![0u8; u32::from_be_bytes(n) as usize - 4];
                if nc.read_exact(&mut b).is_err() {
                    return;
                }
                let _ = tx.send(String::from_utf8_lossy(&b[4..]).replace('\0', " "));
                let _ = nc.write_all(&[b'R', 0, 0, 0, 8, 0, 0, 0, 0, b'Z', 0, 0, 0, 5, b'I']);
                let mut sink = Vec::new();
                let _ = nc.read_to_end(&mut sink);
            });
        }
    });
    let s0 = load(&[("address", &format!("{addr:?}"))]).unwrap();
    let c = (s0.dial)(&Ctx::new()).unwrap();
    drop(c);
    let p = rx.recv_timeout(T).unwrap();
    for want in [
        "replication database",
        "database db",
        "user u",
        "application_name akit-sync",
        "DateStyle ISO",
        "TimeZone UTC",
        "extra_float_digits 3",
        "bytea_output hex",
        "IntervalStyle postgres",
    ] {
        assert!(p.contains(want), "{want:?} not in the startup {p:?}");
    }
    // The snapshot's connection drops replication from the same config.
    let c = (s0.dial_sql)(&Ctx::new()).unwrap();
    drop(c);
    let p = rx.recv_timeout(T).unwrap();
    assert!(
        !p.contains("replication") && p.contains("database db"),
        "the snapshot's startup {p:?}"
    );
}

/// The registry makes the source of its config, and refuses another's.
#[test]
fn register() {
    let r = crate::register(Registry::standard());
    let src = format!(
        r#"{{"sync": {{"state_dir": "/tmp/x", "pipelines": [{{"name": "p", "source": {{"module": "postgres", "params": {}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#,
        params(&[])
    );
    let c = akit_config::from_json(&src, None).unwrap();
    akit_sync::check(c.sync.as_ref(), &r).unwrap();
}

/// fit's `TestSourcePositionOnly`: transactions of no records (other tables'), and keepalives
/// between transactions, hand on their end as position-only records, so that a quiet table's
/// checkpoint follows the WAL; nothing at or before the checkpoint, inside a transaction or while
/// a streamed one is spooled.
#[test]
fn position_only() {
    let f = Catalog::new().fake();
    let dir = TempDir::new();
    let s = source(
        &[
            ("status_interval", r#""5ms""#),
            ("spool_dir", &format!("{:?}", dir.s())),
        ],
        f.dialer(),
    );
    for m in [
        rel(1, "t", b'd', &["id"]),
        begin(0x50, 9),
        commit(0x60), // at the checkpoint
        begin(0x100, 10),
        commit(0x110),
        begin(0x200, 11),
        ins(1, &[Some("1"), Some("one"), None]),
        commit(0x210),
    ] {
        f.data(&m.0);
    }
    f.keepalive(0x40, false); // before the checkpoint
    f.keepalive(0x300, false);
    f.data(&begin(0x400, 12).0);
    f.keepalive(0x500, false); // mid-transaction
    f.data(&ins(1, &[Some("2"), Some("two"), None]).0);
    f.data(&commit(0x410).0);
    // A streamed transaction open: none either.
    f.data(&msg(b'S').u32(20).u8(1).0);
    f.data(&msg(b'E').0);
    f.keepalive(0x550, false);
    f.data(&msg(b'A').u32(20).u32(20).0);
    f.keepalive(0x600, false);
    let run = start(&s, Some(lsn_position(Lsn(0x60))), false);
    wait_for("the positions", || run.pos.lock().unwrap().len() == 3);
    run.wait(2);
    let pos = run.pos.lock().unwrap().join(" ");
    let _ = run.end();
    assert_eq!(pos, r#"{"lsn":"0/110"} {"lsn":"0/300"} {"lsn":"0/600"}"#);
}

/// fit's `TestSourcePositionOnlyError`: the position-only record's error is the run's, from a
/// transaction's end and from a keepalive.
#[test]
fn position_only_error() {
    for keepalive in [false, true] {
        let f = Catalog::new().fake();
        let s = source(&[("status_interval", r#""5ms""#)], f.dialer());
        if keepalive {
            f.keepalive(0x300, false);
        } else {
            f.data(&begin(0x100, 10).0);
            f.data(&commit(0x110).0);
        }
        let emit = |_: Record| Ok::<(), Stopped>(());
        let positions = |_: &mut dyn FnMut() -> String| Err::<(), _>(Stopped);
        let run =
            Run::new(Some(lsn_position(Lsn(0x60))), false, "p", &emit).with_positions(&positions);
        let e = s.run(&Ctx::new(), &run).unwrap_err();
        assert_eq!(e, Stopped.to_string(), "keepalive {keepalive}");
    }
}

/// A pipeline without a checkpoint saves the stream's start before any record (fit's
/// `SaveStart`): the slot's confirmed position, or the consistent point of the slot it made, so
/// that a run killed before its first checkpoint (with nothing read, as an empty snapshot would
/// leave it) starts again from there, not from wherever the slot is by then; a run with a
/// checkpoint, and a job, save none.
#[test]
fn save_start() {
    // The slot made: its consistent point.
    let mut cat = Catalog::new();
    cat.slot = false;
    let f = cat.fake();
    let s = source(
        &[("create", "true"), ("tables", r#"["t", "f"]"#)],
        f.dialer(),
    );
    let run = start(&s, None, false);
    wait_for("the start", || !run.starts.lock().unwrap().is_empty());
    assert!(run.recs.lock().unwrap().is_empty());
    assert_eq!(*run.starts.lock().unwrap(), [r#"{"lsn":"0/5"}"#]);
    let _ = run.end();

    // The slot there: its confirmed position. The run killed with nothing read starts again from
    // the start saved, which the server is asked for.
    let mut cat = Catalog::new();
    cat.slot_row.push("0/1A0".into());
    let f = cat.fake();
    let s = source(&[], f.dialer());
    let run = start(&s, None, false);
    wait_for("the start", || !run.starts.lock().unwrap().is_empty());
    let saved = run.starts.lock().unwrap()[0].clone();
    assert_eq!(saved, r#"{"lsn":"0/1A0"}"#);
    let _ = run.end();
    let run = start(&s, Some(saved), false);
    wait_for("the stream", || f.st().start == Some(Lsn(0x1A0)));
    std::thread::sleep(Duration::from_millis(20));
    assert!(
        run.starts.lock().unwrap().is_empty(),
        "a start saved over a checkpoint"
    );
    let _ = run.end();

    // A job saves none.
    f.st().sys = Ok(System {
        xlog_pos: Lsn(0x10),
        ..System::default()
    });
    f.keepalive(0x10, false);
    let run = start(&s, None, true);
    run.result().unwrap();
    assert!(run.starts.lock().unwrap().is_empty());
}

/// A large transaction, spooled and plain, read by a slow sink: the pump waits for room in its
/// queue, not for the server, and its silence check (a server silent for status_interval plus
/// the connection's timeout, though asked for a reply) does not fire while it does (I185's
/// interop, where it fired: the cause was akit-sync-net's held reads, which
/// `wait_resumes_held_reads` covers).
#[test]
fn slow_sink_is_not_silence() {
    let f = Catalog::new().fake();
    let dir = TempDir::new();
    let mut s0 = PgSource::with_dial(
        &conf(&params(&[
            ("status_interval", r#""20ms""#),
            ("spool_dir", &format!("{:?}", dir.s())),
        ]))
        .unwrap(),
        f.dialer(),
    )
    .unwrap();
    s0.timeout = Duration::from_millis(200);
    f.st().replies = true;
    const N: usize = 6000;
    f.data(&rel(1, "t", b'd', &["id"]).0);
    // Streamed: kept in a spool, read back at its commit.
    f.data(&msg(b'S').u32(20).u8(1).0);
    for i in 0..N {
        let id = i.to_string();
        f.data(
            &msg(b'I')
                .xid(20)
                .u32(1)
                .u8(b'N')
                .tuple(&[Some(&id), Some("s"), None])
                .0,
        );
    }
    f.data(&msg(b'E').0);
    f.data(&msg(b'c').u32(20).u8(0).u64(0x200).u64(0x210).u64(TS).0);
    // Plain.
    f.data(&begin(0x300, 21).0);
    for i in 0..N {
        f.data(&ins(1, &[Some(&(N + i).to_string()), Some("p"), None]).0);
    }
    f.data(&commit(0x310).0);
    let n = Arc::new(AtomicU64::new(0));
    let n2 = Arc::clone(&n);
    let s0 = Arc::new(s0);
    let s2 = Arc::clone(&s0);
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    let h = std::thread::spawn(move || {
        let emit = move |_: Record| {
            // A sink of 25,000 records a second: the whole a good deal slower than the timeout.
            std::thread::sleep(Duration::from_micros(40));
            n2.fetch_add(1, Ordering::Relaxed);
            Ok(())
        };
        s2.run(&c2, &Run::new(None, false, "p", &emit))
    });
    let until = Instant::now() + T;
    while n.load(Ordering::Relaxed) < 2 * N as u64 {
        assert!(
            !h.is_finished(),
            "the run ended after {} records",
            n.load(Ordering::Relaxed)
        );
        assert!(
            Instant::now() < until,
            "{} records",
            n.load(Ordering::Relaxed)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    // A quiet server that answers: still running a while after.
    std::thread::sleep(Duration::from_millis(300));
    if h.is_finished() {
        panic!("a quiet server that answers taken for gone: {:?}", h.join());
    }
    ctx.cancel();
    let e = h.join().unwrap().unwrap_err();
    assert!(e.contains("stopping"), "{e}");
}
