//! The source `mysql` (I181 and I182; fit's `sync/mysql/source.go`, its I174 and I175): follows
//! MySQL (5.7 and later) or MariaDB (10.11 and later) as a replica: a snapshot of the tables read
//! by key without locks (`snapshot`), then the binlog in row format read with
//! `COM_BINLOG_DUMP_GTID` (or MariaDB's GTID position, or a file and offset) from the checkpoint,
//! from the snapshot's start, else from now. Each row inserted, updated or deleted is a record of
//! namespace `db.table`, its key the primary key's columns (or `keys`'), a DDL a `ddl` record; the
//! records of a transaction carry its GTID and boundaries, and the checkpoint, the GTID set and
//! the file and offset at a transaction's end, never falls inside one. A position the server no
//! longer has (binlogs purged) is an error saying a new snapshot is needed.
//!
//! The source runs on the pipeline's thread, its connections blocking there ([`crate::wire`]),
//! never on an I/O thread: the snapshot's, the stream's, and a second, made when first needed,
//! for `information_schema` and `SHOW BINARY LOGS` while the first streams. A job's chunks are
//! read on the job's reader threads, each on a connection of its own.
//!
//! - this file: [`MysqlSource`], the server's checks, the start, the stream and its records;
//! - `source_snapshot.rs`: the snapshot, its values, and a job's chunks;
//! - `source_gtid.rs`: GTID sets and MariaDB's positions;
//! - `source_schema.rs`: table maps completed from `information_schema`, keys, DDLs' tables.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akit_config::medialib::path_match;
use akit_config::sync::MysqlSource as Params;
use akit_sync::json::append_string;
use akit_sync::{
    Chunker, Ctx, Field, LAG_BYTES, Op, Origin, Record, Registry, Run, Source, Stopped, Time, Tx,
    Value,
};
use akit_sync_net::Net;

use crate::binlog::{Body, Decoder, Header, Query, Rows, RowsKind, TableMap};
use crate::conn::{Env, process_env, wire_config};
use crate::source_gtid::{GtidSet, MariaPos};
use crate::source_schema::{self as schema, Schema, ddl_table, first_word, is_ddl};
use crate::source_snapshot::SnapPos;
use crate::wire::{self, COM_BINLOG_DUMP, COM_BINLOG_DUMP_GTID, COM_REGISTER_SLAVE, Error, Param};

/// The databases the source never reads, when `tables` is left out.
const SYSTEM_DBS: [&str; 4] = ["mysql", "sys", "information_schema", "performance_schema"];

/// The source's retries of a stream cut by a lost connection, from the last transaction it
/// handed on, before the error is the pipeline's, which restarts it from its checkpoint.
const MAX_RETRIES: u32 = 5;
/// The first retry's wait, doubled at each.
const RETRY_BACKOFF: Duration = Duration::from_millis(100);
/// How often, at most, the source asks the server how far its binlog runs ahead.
const LAG_INTERVAL: Duration = Duration::from_secs(10);
/// The most rows the source reads of one of its queries (`information_schema`'s columns, `SHOW
/// BINARY LOGS`).
pub(crate) const MAX_QUERY_ROWS: usize = 100_000;

/// The flags of the dump commands.
const DUMP_NON_BLOCK: u16 = 0x01;
const DUMP_THROUGH_GTID: u16 = 0x04;

/// The server's error of a position it does not have.
const ERR_FATAL_READING: u16 = 1236;

/// A result's rows, each value as text (`None` for NULL).
pub(crate) type Cells = Vec<Vec<Option<String>>>;

/// What the source asks of a connection (fit's `srcConn`): the client's [`wire::Conn`], or a
/// fake in the tests. Errors are the client's, so that the server's answers
/// ([`Error::Server`]) are told from the connection's.
pub(crate) trait SrcConn: Send {
    /// Runs a statement that returns no rows.
    fn exec(&mut self, q: &str) -> Result<(), Error>;
    /// A query's rows, at most [`MAX_QUERY_ROWS`], with `args` for its placeholders.
    fn query_all(&mut self, q: &str, args: &[&str]) -> Result<Cells, Error>;
    /// A query's rows, each value typed by its column as the binlog types it
    /// ([`wire_value`](crate::source_snapshot::wire_value)), at most `max`: what the snapshot
    /// reads.
    fn query_values(
        &mut self,
        q: &str,
        args: &[Param<'_>],
        max: usize,
    ) -> Result<Vec<Vec<Value>>, Error>;
    /// A command answered by OK (`COM_REGISTER_SLAVE`).
    fn command(&mut self, cmd: u8, body: &[u8]) -> Result<(), Error>;
    /// Starts the binlog's stream.
    fn start_binlog(&mut self, cmd: u8, body: &[u8]) -> Result<(), Error>;
    /// The stream's next event; [`Error::Eof`] at a non-blocking dump's end.
    fn read_event(&mut self) -> Result<&[u8], Error>;
    /// The server's version.
    fn server_version(&self) -> &str;
    /// Whether the server is MariaDB.
    fn is_mariadb(&self) -> bool;
    /// Closes the connection.
    fn close(&mut self);
}

/// A value of a text query as text: what the source reads of `information_schema` and the
/// server's settings.
fn cell(v: wire::Value<'_>) -> Option<String> {
    Some(match v {
        wire::Value::Null => return None,
        wire::Value::Int(n) => n.to_string(),
        wire::Value::Uint(n) => n.to_string(),
        wire::Value::Float(f) => f.to_string(),
        wire::Value::Double(f) => f.to_string(),
        wire::Value::DateTime(d) => d.to_string(),
        wire::Value::Time(t) => t.to_string(),
        wire::Value::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
    })
}

impl SrcConn for wire::Conn {
    fn exec(&mut self, q: &str) -> Result<(), Error> {
        wire::Conn::exec(self, q, &[]).map(|_| ())
    }

    fn query_all(&mut self, q: &str, args: &[&str]) -> Result<Cells, Error> {
        let params: Vec<Param<'_>> = args.iter().map(|a| Param::Str(a)).collect();
        let mut rows = self.query(q, &params)?;
        let mut out = Vec::new();
        while rows.next_row()? {
            if out.len() >= MAX_QUERY_ROWS {
                return Err(Error::Other(format!(
                    "more than {MAX_QUERY_ROWS} rows from {q}"
                )));
            }
            out.push(rows.values().map(cell).collect());
        }
        rows.close()?;
        Ok(out)
    }

    fn query_values(
        &mut self,
        q: &str,
        args: &[Param<'_>],
        max: usize,
    ) -> Result<Vec<Vec<Value>>, Error> {
        let mut rows = self.query(q, args)?;
        let cols = rows.columns().to_vec();
        let none = wire::Column::default();
        let mut out = Vec::new();
        while rows.next_row()? {
            if out.len() >= max {
                return Err(Error::Other(format!("more than {max} rows from {q}")));
            }
            let row = rows
                .values()
                .enumerate()
                .map(|(i, v)| crate::source_snapshot::wire_value(cols.get(i).unwrap_or(&none), v))
                .collect();
            out.push(row);
        }
        rows.close()?;
        Ok(out)
    }

    fn command(&mut self, cmd: u8, body: &[u8]) -> Result<(), Error> {
        wire::Conn::command(self, cmd, body)
    }

    fn start_binlog(&mut self, cmd: u8, body: &[u8]) -> Result<(), Error> {
        wire::Conn::start_binlog(self, cmd, body)
    }

    fn read_event(&mut self) -> Result<&[u8], Error> {
        wire::Conn::read_event(self)
    }

    fn server_version(&self) -> &str {
        wire::Conn::server_version(self)
    }

    fn is_mariadb(&self) -> bool {
        wire::Conn::is_mariadb(self)
    }

    fn close(&mut self) {
        drop(wire::Conn::close(self));
    }
}

/// Dials a connection, whose calls end once the context is done.
pub(crate) type Dialer = Arc<dyn Fn(&Ctx) -> Result<Box<dyn SrcConn>, Error> + Send + Sync>;

/// How much a message the source logs matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    /// What it does.
    Info,
    /// What passes but may lose names, or a stream read again.
    Warn,
}

/// Takes the source's log messages.
pub type LogFn = Arc<dyn Fn(LogLevel, &str) + Send + Sync>;

/// The source `mysql` (fit's `syncmysql.Source`).
pub struct MysqlSource {
    pub(crate) p: Arc<Params>,
    pub(crate) dial: Dialer,
    pub(crate) log: LogFn,
    pub(crate) max_retries: u32,
    pub(crate) retry_backoff: Duration,
    pub(crate) lag_interval: Duration,
}

impl fmt::Debug for MysqlSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MysqlSource")
            .field("params", &self.p)
            .finish_non_exhaustive()
    }
}

/// The stopping error, as the source returns it.
pub(crate) fn stopped() -> String {
    Stopped.to_string()
}

/// A value of a result as text, "" for NULL (fit's `str`).
pub(crate) fn str_of(v: Option<&str>) -> &str {
    v.unwrap_or_default()
}

/// Whether the source reads table `ns`, `db.table`.
pub(crate) fn included(p: &Params, ns: &str) -> bool {
    let db = ns.split_once('.').map_or(ns, |(d, _)| d);
    if p.tables.is_empty() && is_system_db(db) {
        return false;
    }
    let m = |g: &String| path_match(g, ns).unwrap_or(false);
    (p.tables.is_empty() || p.tables.iter().any(m)) && !p.exclude.iter().any(m)
}

/// Whether the source may read a table of `db`, for a DDL whose table is not known.
pub(crate) fn includes_db(p: &Params, db: &str) -> bool {
    if db.is_empty() {
        return false;
    }
    if p.tables.is_empty() {
        return !is_system_db(db);
    }
    p.tables.iter().any(|g| {
        let gdb = g.split_once('.').map_or(g.as_str(), |(d, _)| d);
        path_match(gdb, db).unwrap_or(false)
    })
}

fn is_system_db(db: &str) -> bool {
    SYSTEM_DBS.iter().any(|d| d.eq_ignore_ascii_case(db))
}

impl MysqlSource {
    /// The source its params `p` set: the connection's params checked (the password read from
    /// the environment, the TLS and key files); nothing is sent until it runs. Its connections
    /// are dialled on the registry's engine, or one of its own.
    ///
    /// # Errors
    ///
    /// Every param that is wrong.
    pub fn new(registry: &Registry, p: &Params) -> Result<MysqlSource, String> {
        Self::new_with_env(registry, p, &process_env)
    }

    pub(crate) fn new_with_env(
        registry: &Registry,
        p: &Params,
        env: &Env,
    ) -> Result<MysqlSource, String> {
        let cfg = wire_config(&p.conn, env)?;
        let net = Net::of(registry)?;
        let dial: Dialer = Arc::new(move |ctx: &Ctx| {
            wire::Conn::dial(&net, cfg.clone(), ctx).map(|c| Box::new(c) as Box<dyn SrcConn>)
        });
        Ok(MysqlSource::with_dialer(p.clone(), dial))
    }

    pub(crate) fn with_dialer(p: Params, dial: Dialer) -> MysqlSource {
        MysqlSource {
            p: Arc::new(p),
            dial,
            log: Arc::new(|_, _| {}),
            max_retries: MAX_RETRIES,
            retry_backoff: RETRY_BACKOFF,
            lag_interval: LAG_INTERVAL,
        }
    }

    /// The source, its messages (a stream read again, columns named by position) handed to
    /// `log`; without one they are dropped.
    #[must_use]
    pub fn with_log(mut self, log: LogFn) -> MysqlSource {
        self.log = log;
        self
    }

    /// Connects and checks that the server writes a binlog the source can read (fit's `Test`):
    /// on, in row format, with full row images, and GTIDs' mode readable.
    ///
    /// # Errors
    ///
    /// Why the source cannot read the server.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c = (self.dial)(ctx).map_err(|e| e.to_string())?;
        let r = check_server(c.as_mut());
        c.close();
        r.map(|_| ())
    }
}

/// What the source learned of the server it reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Server {
    pub(crate) mariadb: bool,
    /// The server has GTIDs: MariaDB always, MySQL with `gtid_mode` ON.
    pub(crate) gtid: bool,
    pub(crate) checksum: bool,
    pub(crate) major: u32,
    pub(crate) minor: u32,
}

/// The first row of `q`'s result.
fn query_row(c: &mut dyn SrcConn, q: &str) -> Result<Vec<Option<String>>, String> {
    let rows = c
        .query_all(q, &[])
        .map_err(|e| format!("mysql: {q}: {e}"))?;
    rows.into_iter()
        .next()
        .ok_or_else(|| format!("mysql: {q}: no row"))
}

fn at(row: &[Option<String>], i: usize) -> &str {
    str_of(row.get(i).and_then(Option::as_deref))
}

/// Checks the binlog's settings: on, in row format, with full row images.
pub(crate) fn check_server(c: &mut dyn SrcConn) -> Result<Server, String> {
    let mut srv = Server {
        mariadb: c.is_mariadb(),
        ..Server::default()
    };
    let mut parts = c.server_version().split('.');
    let num = |s: Option<&str>| s.and_then(|s| s.parse().ok()).unwrap_or(0);
    srv.major = num(parts.next());
    srv.minor = num(parts.next());
    let row = query_row(
        c,
        "SELECT @@GLOBAL.log_bin, @@GLOBAL.binlog_format, @@GLOBAL.binlog_row_image, @@GLOBAL.binlog_checksum",
    )?;
    let (log_bin, format, image, checksum) = (at(&row, 0), at(&row, 1), at(&row, 2), at(&row, 3));
    if log_bin != "1" && !log_bin.eq_ignore_ascii_case("ON") {
        return Err(
            "mysql: the server's binlog is off (log_bin): there is nothing to follow".to_owned(),
        );
    }
    if !format.eq_ignore_ascii_case("ROW") {
        return Err(format!(
            "mysql: the server's binlog_format is {format}, not ROW, which the source needs to read the rows changed"
        ));
    }
    if !image.eq_ignore_ascii_case("FULL") {
        return Err(format!(
            "mysql: the server's binlog_row_image is {image}, not FULL, which the source needs for whole rows"
        ));
    }
    srv.checksum = checksum.eq_ignore_ascii_case("CRC32");
    srv.gtid = srv.mariadb;
    if !srv.mariadb {
        let row = query_row(c, "SELECT @@GLOBAL.gtid_mode")?;
        srv.gtid = at(&row, 0).eq_ignore_ascii_case("ON");
    }
    Ok(srv)
}

/// The source's checkpoint: the GTID set (MySQL's, or MariaDB's position) and the binlog file and
/// offset at a transaction's end, from which the stream resumes, by GTIDs where the server has
/// them. fit's JSON, `{"gtids", "file", "pos", "snapshot"}`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Position {
    pub(crate) gtids: String,
    pub(crate) file: String,
    pub(crate) pos: u64,
    /// Where a snapshot is, while it is read (I182); the position is then the stream's start.
    pub(crate) snapshot: Option<SnapPos>,
}

impl Position {
    /// The position's JSON, as fit's `encoding/json` writes it (empty fields left out).
    pub(crate) fn marshal(&self) -> String {
        let mut b = self.marshal_open();
        if let Some(s) = &self.snapshot {
            if b.len() > 1 {
                b.push(',');
            }
            b.push_str("\"snapshot\":");
            s.append(&mut b);
        }
        b.push('}');
        b
    }

    /// The position's JSON without its snapshot, and without its closing brace.
    pub(crate) fn marshal_open(&self) -> String {
        let mut b = String::from("{");
        if !self.gtids.is_empty() {
            b.push_str("\"gtids\":");
            append_string(&mut b, &self.gtids);
        }
        if !self.file.is_empty() {
            if b.len() > 1 {
                b.push(',');
            }
            b.push_str("\"file\":");
            append_string(&mut b, &self.file);
        }
        if self.pos != 0 {
            if b.len() > 1 {
                b.push(',');
            }
            b.push_str("\"pos\":");
            b.push_str(&self.pos.to_string());
        }
        b
    }

    /// A position from its JSON.
    pub(crate) fn parse(s: &str) -> Result<Position, String> {
        use akit_config::value::Value as J;
        let v = akit_config::value::parse(s).map_err(|e| e.to_string())?;
        let J::Object(ms) = v else {
            return Err("not a JSON object".to_owned());
        };
        let mut p = Position::default();
        for (k, v) in &ms {
            match (k.as_str(), v) {
                (_, J::Null) => {}
                ("gtids", J::String(g)) => p.gtids.clone_from(g),
                ("file", J::String(f)) => p.file.clone_from(f),
                ("pos", J::Number(n)) => {
                    p.pos = n.parse().map_err(|_| format!("pos {n} is not an offset"))?;
                }
                ("snapshot", J::Object(sm)) => p.snapshot = Some(SnapPos::of(sm)?),
                ("gtids" | "file" | "pos" | "snapshot", _) => {
                    return Err(format!("{k}: wrong type"));
                }
                _ => {}
            }
        }
        Ok(p)
    }
}

/// The server's binlog position now: its file and offset, and its GTIDs.
pub(crate) fn binlog_status(c: &mut dyn SrcConn, srv: Server) -> Result<Position, String> {
    let q = if !srv.mariadb && (srv.major > 8 || srv.major == 8 && srv.minor >= 2) {
        "SHOW BINARY LOG STATUS"
    } else {
        "SHOW MASTER STATUS"
    };
    let row = query_row(c, q)?;
    let mut p = Position {
        file: at(&row, 0).to_owned(),
        pos: at(&row, 1).parse().unwrap_or(0),
        ..Position::default()
    };
    if srv.mariadb {
        let row = query_row(c, "SELECT @@GLOBAL.gtid_binlog_pos")?;
        p.gtids = at(&row, 0).to_owned();
    } else if srv.gtid && row.len() > 4 {
        p.gtids = at(&row, 4).to_owned();
    }
    if !p.gtids.is_empty() {
        // Checked, and written as the source writes it.
        p.gtids = if srv.mariadb {
            MariaPos::parse(&p.gtids)?.to_string()
        } else {
            GtidSet::parse(&p.gtids)?.to_string()
        };
    }
    Ok(p)
}

impl Source for MysqlSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Reads the snapshot, when the checkpoint is inside one or `snapshot` says so, then the
    /// binlog from the checkpoint, from the snapshot's start, or from now.
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let from = match &run.from {
            Some(f) => {
                let p =
                    Position::parse(f).map_err(|e| format!("mysql: the checkpoint {f}: {e}"))?;
                if p.file.is_empty() && p.gtids.is_empty() {
                    return Err(format!(
                        "mysql: the checkpoint {f} has neither GTIDs nor a file"
                    ));
                }
                Some(p)
            }
            None => None,
        };
        let from = self.snapshot_first(ctx, run, from)?;
        let mut st = Streamer::new(self, ctx, run);
        let r = st.run(from);
        st.close();
        r
    }

    fn chunker(&self) -> Option<&dyn Chunker> {
        Some(self)
    }
}

/// Why the stream stopped: the connection, after which it is read again where it was, or
/// anything else, which is the run's error.
#[derive(Debug)]
enum Fail {
    Conn(String),
    Fatal(String),
}

type Res<T = ()> = Result<T, Fail>;

/// `e` as the connection's, unless the server answered it.
fn wrap_conn(e: &Error) -> Fail {
    match e.cause() {
        Error::Server(_) => Fail::Fatal(e.to_string()),
        _ => Fail::Conn(e.to_string()),
    }
}

fn fatal(s: impl Into<String>) -> Fail {
    Fail::Fatal(s.into())
}

/// Reads the binlog as a replica.
struct Streamer<'a, 'r> {
    s: &'a MysqlSource,
    ctx: &'a Ctx,
    run: &'a Run<'r>,
    srv: Server,
    conn: Option<Box<dyn SrcConn>>,
    dec: Decoder,
    schema: Arc<Mutex<Schema>>,

    /// Where the stream is as of the last transaction ended: what a reconnect resumes from and
    /// the position of the records.
    at: Position,
    /// The position was set (from the checkpoint or the server's now).
    positioned: bool,
    gtids: Option<GtidSet>,
    maria: Option<MariaPos>,
    /// The binlog file being read, from the rotates.
    file: String,

    // The transaction being read.
    in_tx: bool,
    begun: bool,
    tx_id: String,
    sid: String,
    gno: i64,
    maria_gtid: Option<(u32, String)>,
    commit: Option<Time>,
    /// The transaction's last record so far, held until the next tells whether it is the last;
    /// `n` counts the records the transaction made.
    held: Option<Record>,
    n: u64,
    /// After a reconnect inside a transaction, its first `skip_n` records, handed on already,
    /// are passed over.
    skip_tx: String,
    skip_n: u64,

    last_lag: Option<Instant>,
}

impl<'a, 'r> Streamer<'a, 'r> {
    fn new(s: &'a MysqlSource, ctx: &'a Ctx, run: &'a Run<'r>) -> Streamer<'a, 'r> {
        let schema = Schema::new(
            Arc::clone(&s.p),
            Arc::clone(&s.dial),
            ctx.clone(),
            Arc::clone(&s.log),
        );
        Streamer {
            s,
            ctx,
            run,
            srv: Server::default(),
            conn: None,
            dec: Decoder::new(),
            schema: Arc::new(Mutex::new(schema)),
            at: Position::default(),
            positioned: false,
            gtids: None,
            maria: None,
            file: String::new(),
            in_tx: false,
            begun: false,
            tx_id: String::new(),
            sid: String::new(),
            gno: 0,
            maria_gtid: None,
            commit: None,
            held: None,
            n: 0,
            skip_tx: String::new(),
            skip_n: 0,
            last_lag: None,
        }
    }

    fn close(&mut self) {
        if let Some(mut c) = self.conn.take() {
            c.close();
        }
        schema::lock(&self.schema).drop_meta();
    }

    /// Makes `p` the stream's position.
    fn set_position(&mut self, p: Position) -> Result<(), String> {
        self.file.clone_from(&p.file);
        self.gtids = None;
        self.maria = None;
        if p.gtids.is_empty() {
            if self.srv.mariadb {
                self.maria = Some(MariaPos::default());
            } else {
                self.gtids = Some(GtidSet::default());
            }
        } else if self.srv.mariadb {
            self.maria = Some(MariaPos::parse(&p.gtids)?);
        } else {
            self.gtids = Some(GtidSet::parse(&p.gtids)?);
        }
        self.at = p;
        self.positioned = true;
        Ok(())
    }

    fn run(&mut self, mut from: Option<Position>) -> Result<(), String> {
        let mut failures: u32 = 0;
        loop {
            let r = self.connect(from.as_ref()).and_then(|()| {
                from = None;
                self.follow(&mut failures)
            });
            let e = match r {
                Ok(()) => return Ok(()),
                Err(e) => e,
            };
            if self.ctx.is_done() {
                return Err(stopped());
            }
            let e = match e {
                Fail::Fatal(e) => return Err(e),
                Fail::Conn(e) if failures >= self.s.max_retries => return Err(e),
                Fail::Conn(e) => e,
            };
            failures = failures.saturating_add(1);
            (self.s.log)(
                LogLevel::Warn,
                &format!(
                    "the binlog's stream is cut ({e}): reading it again from {}",
                    self.at.marshal()
                ),
            );
            self.reset_tx();
            if let Some(mut c) = self.conn.take() {
                c.close();
            }
            let shift = failures.saturating_sub(1).min(16);
            let wait = self
                .s
                .retry_backoff
                .saturating_mul(1u32.checked_shl(shift).unwrap_or(u32::MAX));
            if self.ctx.wait(wait) {
                return Err(stopped());
            }
        }
    }

    /// Forgets the transaction being read, after a stream cut inside it: the records it handed
    /// on already are passed over when it is read again.
    fn reset_tx(&mut self) {
        if self.in_tx {
            let mut emitted = self.n;
            if self.held.is_some() {
                emitted = emitted.saturating_sub(1);
            }
            if self.skip_tx == self.tx_id {
                emitted = emitted.max(self.skip_n);
            }
            self.skip_tx.clone_from(&self.tx_id);
            self.skip_n = emitted;
        }
        self.clear_tx();
    }

    fn clear_tx(&mut self) {
        self.in_tx = false;
        self.begun = false;
        self.tx_id.clear();
        self.held = None;
        self.n = 0;
        self.maria_gtid = None;
        self.sid.clear();
    }

    /// Connects, checks the server, and starts the stream from `from` (the checkpoint, the first
    /// time), from where the stream was, or from now.
    fn connect(&mut self, from: Option<&Position>) -> Res {
        let c = (self.s.dial)(self.ctx).map_err(|e| Fail::Conn(e.to_string()))?;
        self.srv = check_server(self.conn.insert(c).as_mut()).map_err(Fail::Fatal)?;
        if let Some(p) = from {
            self.set_position(p.clone())
                .map_err(|e| fatal(format!("mysql: the checkpoint: {e}")))?;
        } else if !self.positioned {
            let p = match self.conn.as_mut() {
                Some(c) => binlog_status(c.as_mut(), self.srv).map_err(Fail::Fatal)?,
                None => return Err(fatal("mysql: no connection")),
            };
            self.set_position(p).map_err(Fail::Fatal)?;
            // The stream's start is the pipeline's checkpoint before its first record: a run
            // killed before any record is acknowledged reads again from here, rather than from
            // a later now that misses what was written meanwhile.
            self.run
                .save_start(&self.at.marshal())
                .map_err(Fail::Fatal)?;
        }
        let mut dec = Decoder::new();
        dec.set_checksum(self.srv.checksum);
        let sch = Arc::clone(&self.schema);
        dec.on_table_map = Some(Box::new(move |tm: &mut TableMap| {
            schema::lock(&sch).complete(tm);
        }));
        self.dec = dec;
        {
            let mut sch = schema::lock(&self.schema);
            sch.tables.clear();
            sch.keys.clear();
        }
        self.start_dump()
    }

    /// Registers as a replica and asks for the binlog from `at`.
    fn start_dump(&mut self) -> Res {
        let hb = u64::try_from(self.s.p.heartbeat().as_nanos()).unwrap_or(u64::MAX);
        let mut set = format!(
            "SET @master_binlog_checksum = @@GLOBAL.binlog_checksum, @source_binlog_checksum = @@GLOBAL.binlog_checksum, \
             @master_heartbeat_period = {hb}, @source_heartbeat_period = {hb}"
        );
        if self.srv.mariadb {
            set.push_str(", @mariadb_slave_capability = 4");
        }
        let Some(c) = self.conn.as_mut() else {
            return Err(fatal("mysql: no connection"));
        };
        c.exec(&set).map_err(|e| fatal(e.to_string()))?;
        let mut flags: u16 = 0;
        if self.run.once {
            flags |= DUMP_NON_BLOCK;
        }
        let use_gtid = self.srv.gtid
            && !self.at.gtids.is_empty()
            && !self.gtids.as_ref().is_some_and(GtidSet::tagged);
        if use_gtid && self.srv.mariadb {
            let state = self
                .maria
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default();
            c.exec(&format!(
                "SET @slave_connect_state = '{state}', @slave_gtid_strict_mode = 0, @slave_gtid_ignore_duplicates = 0"
            ))
            .map_err(|e| fatal(e.to_string()))?;
        }
        let id = self.s.p.server_id.to_le_bytes();
        let mut reg = id.to_vec();
        // Host, user and password, empty; the port; the rank; the source's ID.
        reg.extend_from_slice(&[0; 3 + 2 + 4 + 4]);
        c.command(COM_REGISTER_SLAVE, &reg)
            .map_err(|e| wrap_conn(&e))?;
        let r = if use_gtid && !self.srv.mariadb {
            let data = self.gtids.as_ref().map(GtidSet::encode).unwrap_or_default();
            let mut b = (flags | DUMP_THROUGH_GTID).to_le_bytes().to_vec();
            b.extend_from_slice(&id);
            b.extend_from_slice(&0u32.to_le_bytes()); // no file
            b.extend_from_slice(&4u64.to_le_bytes());
            b.extend_from_slice(&u32::try_from(data.len()).unwrap_or(u32::MAX).to_le_bytes());
            b.extend_from_slice(&data);
            c.start_binlog(COM_BINLOG_DUMP_GTID, &b)
        } else {
            let (file, pos) = if use_gtid {
                // MariaDB: the server starts from @slave_connect_state.
                ("", 4)
            } else if self.at.file.is_empty() {
                return Err(fatal(format!(
                    "mysql: the position {} names no binlog file, and the server cannot start from its GTIDs",
                    self.at.marshal()
                )));
            } else {
                (self.at.file.as_str(), self.at.pos)
            };
            let mut b = u32::try_from(pos.max(4))
                .unwrap_or(u32::MAX)
                .to_le_bytes()
                .to_vec();
            b.extend_from_slice(&flags.to_le_bytes());
            b.extend_from_slice(&id);
            b.extend_from_slice(file.as_bytes());
            c.start_binlog(COM_BINLOG_DUMP, &b)
        };
        r.map_err(|e| wrap_conn(&e))
    }

    /// Reads the stream's events until an error, or, in a job, its end.
    fn follow(&mut self, failures: &mut u32) -> Res {
        loop {
            let Some(c) = self.conn.as_mut() else {
                return Err(fatal("mysql: no connection"));
            };
            let decoded = match c.read_event() {
                Ok(b) => self.dec.decode(b),
                Err(Error::Eof) => {
                    if self.in_tx {
                        return Err(fatal(
                            "mysql: the binlog's stream ended inside a transaction",
                        ));
                    }
                    return Ok(());
                }
                Err(e) => {
                    if e.cause()
                        .server()
                        .is_some_and(|s| s.code == ERR_FATAL_READING)
                    {
                        return Err(fatal(format!(
                            "mysql: the server cannot send the binlog from {}, which it may have purged: \
                             a new snapshot is needed (the pipeline's snapshot, or a reset of its checkpoint): {e}",
                            self.at.marshal()
                        )));
                    }
                    return Err(wrap_conn(&e));
                }
            };
            if let Some(e) = schema::lock(&self.schema).err.take() {
                return Err(fatal(e));
            }
            let ev = decoded.map_err(|e| fatal(format!("mysql: the binlog {}: {e}", self.file)))?;
            self.event(ev.body, ev.header, ev.header)?;
            *failures = 0;
        }
    }

    /// Handles an event's body, of the stream or of a transaction payload, whose outer event's
    /// header is `outer`.
    fn event(&mut self, body: Body, h: Header, outer: Header) -> Res {
        match body {
            Body::Rotate(r) => {
                self.file.clone_from(&r.next_file);
                if outer.log_pos == 0 && !self.in_tx {
                    // The artificial rotate that starts a stream names the file and the offset
                    // it starts at, which a stream started by GTIDs did not know.
                    self.at.file = r.next_file;
                    self.at.pos = r.position;
                }
            }
            Body::Heartbeat(_) => {
                if !self.in_tx {
                    self.run.report_lag(0, LAG_BYTES);
                    self.last_lag = Some(Instant::now());
                }
            }
            Body::Gtid(g) => {
                self.begin(h, outer);
                if !g.anonymous {
                    self.tx_id = g.to_string();
                    self.sid = crate::binlog::format_uuid(&g.sid).to_ascii_lowercase();
                    if !g.tag.is_empty() {
                        self.sid.push(':');
                        self.sid.push_str(&g.tag.to_ascii_lowercase());
                    }
                    self.gno = g.gno;
                }
                if g.original_commit_timestamp != 0 {
                    let us = i64::try_from(g.original_commit_timestamp).unwrap_or(i64::MAX);
                    let nanos = u32::try_from(us.rem_euclid(1_000_000))
                        .unwrap_or(0)
                        .saturating_mul(1000);
                    self.commit = Some(Time::utc(us.div_euclid(1_000_000), nanos));
                }
            }
            Body::MariaGtid(g) => {
                self.begin(h, outer);
                self.tx_id = g.to_string();
                self.maria_gtid = Some((g.domain, g.to_string()));
                self.begun = !g.standalone();
            }
            Body::Query(q) => return self.query(&q, h, outer),
            Body::Rows(r) => return self.rows(r),
            Body::Xid(_) => return self.end_tx(outer),
            Body::Payload(p) => {
                for e in p.events {
                    self.event(e.body, e.header, outer)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Starts a transaction at an event of header `h`.
    fn begin(&mut self, h: Header, outer: Header) {
        self.in_tx = true;
        self.begun = false;
        self.maria_gtid = None;
        self.sid.clear();
        let start = u64::from(outer.log_pos).saturating_sub(u64::from(outer.size));
        self.tx_id = format!("{}:{start}", self.file);
        self.commit = Some(Time::utc(i64::from(h.timestamp), 0));
        self.held = None;
        self.n = 0;
        schema::lock(&self.schema).bound();
    }

    /// Handles a statement: `BEGIN`, `COMMIT`, or a DDL.
    fn query(&mut self, q: &Query, h: Header, outer: Header) -> Res {
        let sql = q.sql.trim();
        let word = first_word(sql).to_ascii_uppercase();
        match word.as_str() {
            "BEGIN" => {
                if !self.in_tx {
                    self.begin(h, outer);
                }
                self.begun = true;
                return Ok(());
            }
            "COMMIT" => return self.end_tx(outer),
            "ROLLBACK" => {
                if sql.to_ascii_uppercase().contains(" TO ") {
                    return Ok(());
                }
                return self.end_tx(outer);
            }
            "SAVEPOINT" | "XA" | "RELEASE" | "#" | "" => return Ok(()),
            "INSERT" | "UPDATE" | "DELETE" | "REPLACE" | "LOAD" => {
                if includes_db(&self.s.p, &q.schema) {
                    let head: String = sql.chars().take(80).collect();
                    return Err(fatal(format!(
                        "mysql: a statement-based change in the binlog ({head}): every change must be logged in row format"
                    )));
                }
                return Ok(());
            }
            w if !is_ddl(w) => return Ok(()),
            _ => {}
        }
        // A DDL changes what information_schema says.
        schema::lock(&self.schema).tables.clear();
        let alone = !self.in_tx || !self.begun;
        if !self.in_tx {
            self.begin(h, outer);
        }
        let ns = match ddl_table(sql, &q.schema) {
            Some(ns) if included(&self.s.p, &ns) => Some(ns),
            Some(_) => None,
            None if includes_db(&self.s.p, &q.schema) => Some(q.schema.clone()),
            None => None,
        };
        if let Some(ns) = ns {
            let mut rec = Record::default();
            rec.namespace = ns;
            rec.op = Some(Op::Ddl);
            rec.after = Value::map(vec![
                Field::new("statement", Value::String(sql.to_owned())),
                Field::new("database", Value::String(q.schema.clone())),
            ]);
            self.push(rec)?;
        }
        if alone {
            return self.end_tx(outer);
        }
        Ok(())
    }

    /// Hands on the record held, and holds `rec`, of the transaction being read.
    fn push(&mut self, mut rec: Record) -> Res {
        self.n = self.n.saturating_add(1);
        if self.skip_tx == self.tx_id && self.n <= self.skip_n {
            return Ok(());
        }
        rec.source = crate::NAME.to_owned();
        rec.commit_time = self.commit;
        rec.tx = Tx {
            id: self.tx_id.clone(),
            first: self.n == 1,
            last: false,
        };
        // The transaction's GTID, or its binlog file and offset, and the record's place in it.
        rec.origin = Origin {
            stream: self.tx_id.clone(),
            n: [self.n, 0, 0, 0],
        };
        if let Some(h) = self.held.take() {
            self.run.emit(h).map_err(|_| fatal(stopped()))?;
        }
        self.held = Some(rec);
        Ok(())
    }

    /// Ends the transaction: its GTID added to the position, and its last record handed on with
    /// the position; a transaction of none of the tables read hands on the position alone.
    fn end_tx(&mut self, outer: Header) -> Res {
        if !self.sid.is_empty() {
            if let Some(g) = self.gtids.as_mut() {
                g.add(&self.sid, self.gno);
                self.at.gtids = g.to_string();
            }
        }
        if let (Some((d, g)), Some(m)) = (self.maria_gtid.take(), self.maria.as_mut()) {
            m.set(d, g);
            self.at.gtids = m.to_string();
        }
        if outer.log_pos != 0 {
            self.at.file.clone_from(&self.file);
            self.at.pos = u64::from(outer.log_pos);
        }
        let held = self.held.take();
        if self.skip_tx == self.tx_id {
            self.skip_tx.clear();
            self.skip_n = 0;
        }
        self.clear_tx();
        if let Some(mut h) = held {
            h.tx.last = true;
            h.position = Some(self.at.marshal());
            self.run.emit(h).map_err(|_| fatal(stopped()))?;
        } else {
            // A transaction of none of the tables read moves the checkpoint all the same, so
            // that a quiet table's does not stay behind the binlogs the server purges.
            let at = &self.at;
            self.run
                .emit_position(|| at.marshal())
                .map_err(|_| fatal(stopped()))?;
        }
        self.lag();
        Ok(())
    }

    /// Tells the pipeline, every `lag_interval`, how many bytes of binlog the server has past
    /// the stream's position, from `SHOW BINARY LOGS` on the second connection; nothing when it
    /// is refused (it needs `REPLICATION CLIENT`).
    fn lag(&mut self) {
        if self
            .last_lag
            .is_some_and(|t| t.elapsed() < self.s.lag_interval)
        {
            return;
        }
        self.last_lag = Some(Instant::now());
        let rows = {
            let mut sch = schema::lock(&self.schema);
            let rows = match sch.meta_conn() {
                Ok(c) => c.query_all("SHOW BINARY LOGS", &[]).map_err(|_| ()),
                Err(_) => return,
            };
            match rows {
                Ok(r) => r,
                Err(()) => {
                    sch.drop_meta();
                    return;
                }
            }
        };
        let mut behind: i64 = 0;
        for row in &rows {
            if row.len() < 2 {
                continue;
            }
            let name = at(row, 0);
            let size: i64 = at(row, 1).parse().unwrap_or(0);
            if name == self.at.file {
                let pos = i64::try_from(self.at.pos).unwrap_or(i64::MAX);
                behind = behind.saturating_add(size.saturating_sub(pos));
            } else if name > self.at.file.as_str() {
                behind = behind.saturating_add(size);
            }
        }
        self.run.report_lag(behind, LAG_BYTES);
    }

    /// Makes the records of a rows event of a table read.
    fn rows(&mut self, b: Rows) -> Res {
        let Some(tm) = b.table else {
            return Ok(());
        };
        let Some(key) = schema::lock(&self.schema).keys.get(&b.table_id).cloned() else {
            return Ok(()); // not a table read
        };
        let ns = format!("{}.{}", tm.schema, tm.table);
        let partial = b.present.iter().enumerate().any(|(i, p)| {
            !p || b.kind == RowsKind::Update && !b.present_after.get(i).copied().unwrap_or(false)
        });
        if partial {
            return Err(fatal(format!(
                "mysql: a rows event of {ns} without every column: binlog_row_image must be FULL, also in the sessions that write"
            )));
        }
        if !self.in_tx {
            return Err(fatal(format!(
                "mysql: a rows event of {ns} outside a transaction"
            )));
        }
        for row in b.rows {
            let before = row.before.as_deref();
            let after = row.after.as_deref();
            let mk = |op, key, before, after| {
                let mut r = Record::default();
                r.namespace.clone_from(&ns);
                r.op = Some(op);
                r.key = key;
                r.before = before;
                r.after = after;
                r
            };
            match b.kind {
                RowsKind::Insert => {
                    let r = mk(
                        Op::Insert,
                        key_value(&tm, &key, after),
                        Value::Null,
                        row_value(&tm, after),
                    );
                    self.push(r)?;
                }
                RowsKind::Delete => {
                    let r = mk(
                        Op::Delete,
                        key_value(&tm, &key, before),
                        row_value(&tm, before),
                        Value::Null,
                    );
                    self.push(r)?;
                }
                RowsKind::Update => {
                    let (old, new) = (key_value(&tm, &key, before), key_value(&tm, &key, after));
                    if old == new {
                        let r = mk(
                            Op::Update,
                            new,
                            row_value(&tm, before),
                            row_value(&tm, after),
                        );
                        self.push(r)?;
                    } else {
                        // A key changed: the old row deleted, the new one inserted, so that a
                        // sink by key does not keep both.
                        let del = mk(Op::Delete, old, row_value(&tm, before), Value::Null);
                        self.push(del)?;
                        let ins = mk(Op::Insert, new, Value::Null, row_value(&tm, after));
                        self.push(ins)?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// A column's name, `@n` by its position when the table map has none.
fn col_name(tm: &TableMap, i: usize) -> String {
    match tm.columns.get(i) {
        Some(c) if !c.name.is_empty() => c.name.clone(),
        _ => format!("@{}", i.saturating_add(1)),
    }
}

/// A row as a map of its columns; null without one.
fn row_value(tm: &TableMap, vals: Option<&[Value]>) -> Value {
    let Some(vals) = vals else {
        return Value::Null;
    };
    Value::map(
        vals.iter()
            .enumerate()
            .map(|(i, v)| Field::new(col_name(tm, i), v.clone()))
            .collect(),
    )
}

/// A row's key, the map of the key's columns; null for a table without one.
fn key_value(tm: &TableMap, key: &[usize], vals: Option<&[Value]>) -> Value {
    if key.is_empty() {
        return Value::Null;
    }
    let Some(vals) = vals else {
        return Value::Null;
    };
    Value::map(
        key.iter()
            .map(|k| {
                Field::new(
                    col_name(tm, *k),
                    vals.get(*k).cloned().unwrap_or(Value::Null),
                )
            })
            .collect(),
    )
}
