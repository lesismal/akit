//! The source's tests' server (fit's `source_fake_test.go`): answers to queries, and the binlog
//! streams each dump reads, in order; builders of binlog events; and a source run on a thread of
//! its own, its records, positions, lags and start on channels.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::type_complexity,
    unreachable_pub
)]

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use akit_sync::{Ctx, Record, Run, Source, SourceLag, Stopped};

use crate::binlog::{EventType, HEADER_SIZE};
use crate::source::{Cells, Dialer, MysqlSource, SrcConn};
use crate::wire::{self, Column, Error, Param, ServerError};

pub(crate) const UUID_A: &str = "3e11fa47-71ca-11e1-9e33-c80aa9429562";
pub(crate) const UUID_B: &str = "4e11fa47-71ca-11e1-9e33-c80aa9429562";

/// The error of a connection cut, as the client says it.
pub(crate) fn cut() -> Error {
    Error::Io("fake: connection cut".to_owned())
}

/// A server's error.
pub(crate) fn server_err(code: u16, msg: &str) -> Error {
    Error::Server(ServerError {
        code,
        state: "HY000".to_owned(),
        message: msg.to_owned(),
    })
}

/// An item of a stream: an event, or an error.
pub(crate) type Item = Result<Vec<u8>, Error>;

pub(crate) type QueryFn = Box<dyn Fn(&str, &[&str]) -> Option<Result<Cells, Error>> + Send>;

/// A value of a typed result, as the client reads it, owned.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Wv {
    Int(i64),
    Bytes(Vec<u8>),
}

impl Wv {
    pub(crate) fn wire(&self) -> wire::Value<'_> {
        match self {
            Wv::Int(n) => wire::Value::Int(*n),
            Wv::Bytes(b) => wire::Value::Bytes(b),
        }
    }
}

/// A typed result: its columns and rows.
pub(crate) type Typed = (Vec<Column>, Vec<Vec<Wv>>);

pub(crate) type ValuesFn = Box<dyn Fn(&str, &[Param<'_>]) -> Option<Result<Typed, Error>> + Send>;

/// The server's state.
pub(crate) struct State {
    pub version: String,
    pub mariadb: bool,
    /// The rows of queries, by their text; `query`, when set, is asked first, and answers when
    /// it returns some.
    pub answers: HashMap<String, Cells>,
    pub query: Option<QueryFn>,
    /// The typed results of queries (the snapshot's), when it returns some.
    pub values: Option<ValuesFn>,
    pub exec_err: Option<Box<dyn Fn(&str) -> Option<Error> + Send>>,
    pub dial_err: Option<Box<dyn Fn(usize) -> Option<Error> + Send>>,
    /// What `command` answers.
    pub cmd_err: Option<Error>,
    /// What each dump reads: events, then an error, or, past them, a wait for the context's end.
    pub streams: VecDeque<Vec<Item>>,
    pub execs: Vec<String>,
    pub cmds: Vec<Vec<u8>>,
    pub dumps: Vec<Vec<u8>>,
    pub dials: usize,
    pub open: usize,
}

/// A fake server, shared by the connections it makes.
#[derive(Clone)]
pub(crate) struct Fake(pub Arc<Mutex<State>>);

pub(crate) fn text(s: &str) -> Option<String> {
    Some(s.to_owned())
}

impl Fake {
    pub(crate) fn new() -> Fake {
        let status = vec![vec![
            text("bin.000001"),
            text("157"),
            None,
            None,
            text(&format!("{UUID_A}:1-5")),
        ]];
        let mut answers = HashMap::new();
        answers.insert(
            "SELECT @@GLOBAL.log_bin, @@GLOBAL.binlog_format, @@GLOBAL.binlog_row_image, @@GLOBAL.binlog_checksum".to_owned(),
            vec![vec![text("1"), text("ROW"), text("FULL"), text("CRC32")]],
        );
        answers.insert(
            "SELECT @@GLOBAL.gtid_mode".to_owned(),
            vec![vec![text("ON")]],
        );
        answers.insert("SHOW BINARY LOG STATUS".to_owned(), status.clone());
        answers.insert("SHOW MASTER STATUS".to_owned(), status);
        answers.insert(
            "SELECT @@GLOBAL.gtid_binlog_pos".to_owned(),
            vec![vec![text("0-1-5")]],
        );
        Fake(Arc::new(Mutex::new(State {
            version: "8.4.3".to_owned(),
            mariadb: false,
            answers,
            query: None,
            values: None,
            exec_err: None,
            dial_err: None,
            cmd_err: None,
            streams: VecDeque::new(),
            execs: Vec::new(),
            cmds: Vec::new(),
            dumps: Vec::new(),
            dials: 0,
            open: 0,
        })))
    }

    pub(crate) fn st(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub(crate) fn dialer(&self) -> Dialer {
        let f = self.clone();
        Arc::new(move |ctx: &Ctx| {
            let mut st = f.st();
            st.dials += 1;
            let n = st.dials;
            if let Some(e) = st.dial_err.as_ref().and_then(|d| d(n)) {
                return Err(e);
            }
            st.open += 1;
            Ok(Box::new(FakeConn {
                f: f.clone(),
                version: st.version.clone(),
                ctx: ctx.clone(),
                stream: VecDeque::new(),
                cur: Vec::new(),
                closed: false,
            }) as Box<dyn SrcConn>)
        })
    }

    pub(crate) fn push_stream(&self, items: Vec<Item>) {
        self.st().streams.push_back(items);
    }

    pub(crate) fn dumps(&self) -> Vec<Vec<u8>> {
        self.st().dumps.clone()
    }

    pub(crate) fn execs(&self) -> Vec<String> {
        self.st().execs.clone()
    }
}

struct FakeConn {
    f: Fake,
    /// The server's version when the connection was made.
    version: String,
    ctx: Ctx,
    stream: VecDeque<Item>,
    cur: Vec<u8>,
    closed: bool,
}

impl SrcConn for FakeConn {
    fn exec(&mut self, q: &str) -> Result<(), Error> {
        let mut st = self.f.st();
        st.execs.push(q.to_owned());
        match st.exec_err.as_ref().and_then(|e| e(q)) {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn query_all(&mut self, q: &str, args: &[&str]) -> Result<Cells, Error> {
        let st = self.f.st();
        if let Some(r) = st.query.as_ref().and_then(|f| f(q, args)) {
            return r;
        }
        st.answers
            .get(q)
            .cloned()
            .ok_or_else(|| server_err(1064, &format!("fake: {q}")))
    }

    fn query_values(
        &mut self,
        q: &str,
        args: &[Param<'_>],
        max: usize,
    ) -> Result<Vec<Vec<akit_sync::Value>>, Error> {
        let st = self.f.st();
        let Some(r) = st.values.as_ref().and_then(|f| f(q, args)) else {
            return Err(server_err(1064, &format!("fake: {q}")));
        };
        let (cols, rows) = r?;
        assert!(
            rows.len() <= max,
            "{} rows for at most {max}: {q}",
            rows.len()
        );
        let none = Column::default();
        Ok(rows
            .iter()
            .map(|r| {
                r.iter()
                    .enumerate()
                    .map(|(i, v)| {
                        crate::source_snapshot::wire_value(cols.get(i).unwrap_or(&none), v.wire())
                    })
                    .collect()
            })
            .collect())
    }

    fn command(&mut self, cmd: u8, body: &[u8]) -> Result<(), Error> {
        let mut st = self.f.st();
        let mut c = vec![cmd];
        c.extend_from_slice(body);
        st.cmds.push(c);
        match &st.cmd_err {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }

    fn start_binlog(&mut self, cmd: u8, body: &[u8]) -> Result<(), Error> {
        let mut st = self.f.st();
        let mut c = vec![cmd];
        c.extend_from_slice(body);
        st.dumps.push(c);
        if let Some(s) = st.streams.pop_front() {
            self.stream = s.into();
        }
        Ok(())
    }

    fn read_event(&mut self) -> Result<&[u8], Error> {
        match self.stream.pop_front() {
            Some(Ok(ev)) => {
                self.cur = ev;
                Ok(&self.cur)
            }
            Some(Err(e)) => Err(e),
            None => {
                while !self.ctx.wait(Duration::from_secs(1)) {}
                Err(Error::Stopped)
            }
        }
    }

    fn server_version(&self) -> &str {
        &self.version
    }

    fn is_mariadb(&self) -> bool {
        self.f.st().mariadb
    }

    fn close(&mut self) {
        if !self.closed {
            self.f.st().open -= 1;
        }
        self.closed = true;
    }
}

// Builders of binlog events.

pub(crate) fn le(v: u64, n: usize) -> Vec<u8> {
    (0..n).map(|i| (v >> (8 * i)) as u8).collect()
}

pub(crate) fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

pub(crate) fn lenenc(n: usize) -> Vec<u8> {
    if n < 251 {
        vec![n as u8]
    } else {
        cat(&[&[0xfc], &le(n as u64, 2)])
    }
}

fn lstr(s: &str) -> Vec<u8> {
    cat(&[&lenenc(s.len()), s.as_bytes()])
}

/// An event of type `t` with `body`, ending at `log_pos`, with a CRC32 when `crc`.
pub(crate) fn event_at(t: EventType, body: &[u8], log_pos: u32, crc: bool) -> Vec<u8> {
    let mut size = HEADER_SIZE + body.len();
    if crc {
        size += 4;
    }
    let mut b = cat(&[
        &le(1_700_000_000, 4),
        &[t.0],
        &le(1, 4),
        &le(size as u64, 4),
        &le(u64::from(log_pos), 4),
        &le(0, 2),
        body,
    ]);
    if crc {
        let c = akio_crypto::crc::crc32(&b);
        b.extend_from_slice(&c.to_le_bytes());
    }
    b
}

/// A binlog stream's events, each ending at the next offset.
pub(crate) struct Stream {
    pub pos: u32,
    pub items: Vec<Item>,
    pub crc: bool,
}

pub(crate) fn uuid_bytes(u: &str) -> Vec<u8> {
    let h: String = u.chars().filter(|c| *c != '-').collect();
    (0..16)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

impl Stream {
    /// A stream from `file` at `pos`: the artificial rotate and the format description.
    pub(crate) fn new(file: &str, pos: u32, version: &str) -> Stream {
        let mut s = Stream {
            pos,
            items: Vec::new(),
            crc: true,
        };
        s.items.push(Ok(event_at(
            EventType::ROTATE,
            &cat(&[&le(u64::from(pos), 8), file.as_bytes()]),
            0,
            true,
        )));
        let mut ph = vec![0u8; 42];
        ph[usize::from(EventType::QUERY.0) - 1] = 13;
        ph[usize::from(EventType::ROTATE.0) - 1] = 8;
        ph[usize::from(EventType::TABLE_MAP.0) - 1] = 8;
        for t in [
            EventType::WRITE_ROWS_V2,
            EventType::UPDATE_ROWS_V2,
            EventType::DELETE_ROWS_V2,
        ] {
            ph[usize::from(t.0) - 1] = 10;
        }
        ph[usize::from(EventType::GTID.0) - 1] = 42;
        let mut v = vec![0u8; 50];
        v[..version.len()].copy_from_slice(version.as_bytes());
        s.items.push(Ok(event_at(
            EventType::FORMAT_DESCRIPTION,
            &cat(&[&le(4, 2), &v, &le(0, 4), &[19], &ph, &[1]]),
            0,
            true,
        )));
        s
    }

    /// A stream of events alone, without a CRC: a transaction payload's.
    pub(crate) fn inner() -> Stream {
        Stream {
            pos: 0,
            items: Vec::new(),
            crc: false,
        }
    }

    /// Adds an event of `t` and `body`.
    pub(crate) fn add(mut self, t: EventType, body: &[u8]) -> Stream {
        self.pos += (HEADER_SIZE + body.len() + 4) as u32;
        self.items.push(Ok(event_at(t, body, self.pos, self.crc)));
        self
    }

    pub(crate) fn fail(mut self, e: Error) -> Stream {
        self.items.push(Err(e));
        self
    }

    pub(crate) fn gtid(self, uuid: &str, gno: u64) -> Stream {
        let body = cat(&[
            &[1],
            &uuid_bytes(uuid),
            &le(gno, 8),
            &[2],
            &le(0, 8),
            &le(1, 8),
            &le(1_700_000_000_123_456, 7),
        ]);
        self.add(EventType::GTID, &body)
    }

    pub(crate) fn maria_gtid(self, seq: u64, domain: u32, flags: u8) -> Stream {
        let body = cat(&[&le(seq, 8), &le(u64::from(domain), 4), &[flags]]);
        self.add(EventType::MARIA_GTID, &body)
    }

    pub(crate) fn query(self, db: &str, sql: &str) -> Stream {
        let body = cat(&[
            &le(1, 4),
            &le(0, 4),
            &[db.len() as u8],
            &le(0, 2),
            &le(0, 2),
            db.as_bytes(),
            &[0],
            sql.as_bytes(),
        ]);
        self.add(EventType::QUERY, &body)
    }

    pub(crate) fn xid(self) -> Stream {
        self.add(EventType::XID, &le(9, 8))
    }

    pub(crate) fn heartbeat(mut self) -> Stream {
        self.items.push(Ok(event_at(
            EventType::HEARTBEAT,
            b"bin.000001",
            self.pos,
            self.crc,
        )));
        self
    }

    /// A table of an INT and a VARCHAR column: `names`, when given, in the optional metadata
    /// with the primary key `pk`.
    pub(crate) fn table(
        self,
        id: u64,
        db: &str,
        name: &str,
        names: Option<&[&str]>,
        pk: &[u8],
    ) -> Stream {
        let types = [crate::binlog::TYPE_LONG, crate::binlog::TYPE_VARCHAR];
        let meta = le(80, 2);
        let mut b = cat(&[
            &le(id, 6),
            &le(1, 2),
            &[db.len() as u8],
            db.as_bytes(),
            &[0],
            &[name.len() as u8],
            name.as_bytes(),
            &[0],
            &lenenc(types.len()),
            &types,
            &lenenc(meta.len()),
            &meta,
            &[0xff],
        ]);
        if let Some(names) = names {
            let nb: Vec<u8> = names.iter().flat_map(|n| lstr(n)).collect();
            b = cat(&[
                &b,
                &[crate::binlog::META_COLUMN_NAME],
                &lenenc(nb.len()),
                &nb,
                &[crate::binlog::META_SIMPLE_PRIMARY_KEY],
                &lenenc(pk.len()),
                pk,
            ]);
        }
        self.add(EventType::TABLE_MAP, &b)
    }

    pub(crate) fn rows(self, t: EventType, id: u64, images: &[Vec<u8>]) -> Stream {
        let mut b = cat(&[
            &le(id, 6),
            &le(u64::from(crate::binlog::ROWS_STMT_END), 2),
            &le(2, 2),
            &lenenc(2),
            &[3],
        ]);
        if t == EventType::UPDATE_ROWS_V2 {
            b.push(3);
        }
        for i in images {
            b.extend_from_slice(i);
        }
        self.add(t, &b)
    }

    /// The events' bytes, one after the other: a payload's data.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        self.items
            .iter()
            .flat_map(|i| i.as_ref().unwrap().clone())
            .collect()
    }
}

/// A row image of the two columns; `None` for a null VARCHAR.
pub(crate) fn img(id: i32, v: Option<&str>) -> Vec<u8> {
    match v {
        None => cat(&[&[2], &le(u64::from(id as u32), 4)]),
        Some(v) => cat(&[
            &[0],
            &le(u64::from(id as u32), 4),
            &[v.len() as u8],
            v.as_bytes(),
        ]),
    }
}

/// A transaction payload (uncompressed) of `data`.
pub(crate) fn payload(data: &[u8]) -> Vec<u8> {
    cat(&[
        &[1],
        &lenenc(lenenc(data.len()).len()),
        &lenenc(data.len()),
        &[2, 3, 0xfc, 0xff, 0],
        &[0],
        data,
    ])
}

/// The source `mysql` of params `extra` (JSON members after the defaults' `username`,
/// `server_id` and `snapshot` `never`, unless `extra` names one), its connections made by `f`,
/// read as the config reads them.
pub(crate) fn source(f: &Fake, extra: &str) -> MysqlSource {
    let p = params(extra).unwrap();
    let mut s = MysqlSource::with_dialer(p, f.dialer());
    s.retry_backoff = Duration::from_millis(1);
    s
}

/// The source's params as the config reads them.
pub(crate) fn params(extra: &str) -> Result<akit_config::sync::MysqlSource, String> {
    let sep = if extra.is_empty() { "" } else { ", " };
    // The binlog alone, unless a test asks for a snapshot.
    let snap = if extra.contains("\"snapshot\"") {
        ""
    } else {
        r#", "snapshot": "never""#
    };
    let doc = format!(
        r#"{{"sync": {{"state_dir": "/tmp/akit-sync-mysql-test", "pipelines": [{{"name": "p",
		"source": {{"module": "mysql", "params": {{"username": "repl", "server_id": 4101{snap}{sep}{extra}}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory"}}}}]}}]}}}}"#
    );
    let c = akit_config::from_json(&doc, None).map_err(|e| e.to_string())?;
    match &c.sync.unwrap().pipelines[0].source {
        akit_config::sync::Source::Mysql(p) => Ok((**p).clone()),
        other => panic!("{other:?}"),
    }
}

/// How a test runs the source.
#[derive(Default)]
pub(crate) struct Opts {
    pub from: Option<String>,
    pub once: bool,
    /// What the position-only records' hook returns: `Ok` when false.
    pub positions_fail: bool,
}

/// A source run on a thread of its own.
pub(crate) struct Running {
    pub recs: Receiver<Record>,
    pub lags: Receiver<SourceLag>,
    pub positions: Receiver<String>,
    pub starts: Receiver<String>,
    ctx: Ctx,
    done: Receiver<Result<(), String>>,
    result: Option<Result<(), String>>,
    thread: Option<JoinHandle<()>>,
}

const GUARD: Duration = Duration::from_secs(60);

pub(crate) fn start(s: MysqlSource, o: Opts) -> Running {
    let ctx = Ctx::new();
    let (rtx, recs) = mpsc::channel();
    let (ltx, lags) = mpsc::channel();
    let (ptx, positions) = mpsc::channel();
    let (stx, starts) = mpsc::channel();
    let (dtx, done) = mpsc::channel();
    let c2 = ctx.clone();
    let thread = std::thread::Builder::new()
        .name("mysql-source-test".to_owned())
        .spawn(move || {
            let emit = move |r: Record| rtx.send(r).map_err(|_| Stopped);
            let lag = move |l: SourceLag| {
                let _ = ltx.send(l);
            };
            let fail = o.positions_fail;
            let pos = move |p: &mut dyn FnMut() -> String| {
                if fail {
                    return Err(Stopped);
                }
                let _ = ptx.send(p());
                Ok(())
            };
            let save = move |p: &str| {
                let _ = stx.send(p.to_owned());
                Ok(())
            };
            let run = Run::new(o.from, o.once, "p", &emit)
                .with_lag(&lag)
                .with_positions(&pos)
                .with_start(&save);
            let r = s.run(&c2, &run);
            let _ = dtx.send(r);
        })
        .unwrap();
    Running {
        recs,
        lags,
        positions,
        starts,
        ctx,
        done,
        result: None,
        thread: Some(thread),
    }
}

impl Running {
    /// The next `n` records.
    pub(crate) fn take(&mut self, n: usize) -> Vec<Record> {
        let mut out = Vec::new();
        let deadline = Instant::now() + GUARD;
        while out.len() < n {
            match self.recs.recv_timeout(Duration::from_millis(10)) {
                Ok(r) => out.push(r),
                Err(RecvTimeoutError::Timeout) => {
                    if self.result.is_none() {
                        if let Ok(r) = self.done.try_recv() {
                            self.result = Some(r);
                        }
                    }
                    if self.result.is_some() {
                        while let Ok(r) = self.recs.try_recv() {
                            out.push(r);
                        }
                        assert!(
                            out.len() >= n,
                            "the source stopped after {} of {n} records: {:?}",
                            out.len(),
                            self.result
                        );
                    }
                    assert!(Instant::now() < deadline, "{} of {n} records", out.len());
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("the source stopped after {} of {n} records", out.len())
                }
            }
        }
        out
    }

    /// The source's result once it stops by itself.
    pub(crate) fn wait(&mut self) -> Result<(), String> {
        if let Some(r) = self.result.take() {
            self.join();
            return r;
        }
        let r = self
            .done
            .recv_timeout(GUARD)
            .expect("the source did not stop");
        self.join();
        r
    }

    pub(crate) fn stop(&mut self) -> Result<(), String> {
        self.ctx.cancel();
        self.wait()
    }

    fn join(&mut self) {
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.ctx.cancel();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Waits, a minute at most, until `f` holds.
pub(crate) fn until(mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + GUARD;
    while !f() {
        assert!(Instant::now() < deadline, "a condition never held");
        std::thread::sleep(Duration::from_millis(1));
    }
}
