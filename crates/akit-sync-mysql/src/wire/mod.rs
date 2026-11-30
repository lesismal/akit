//! A client of MySQL's and MariaDB's protocol (fit's `sync/mysql/wire`, I179): a connection's
//! handshake, TLS, the password plugins `mysql_native_password`, `caching_sha2_password` (its
//! fast path, and its full authentication over TLS or with the server's RSA key),
//! `sha256_password` and `mysql_clear_password`, text queries and their result sets, prepared
//! statements with the binary protocol, multi-row inserts with parameters, transactions, and the
//! replica's commands.
//!
//! A [`Conn`] is a blocking connection for one thread at a time (a pipeline's, never an I/O
//! thread: rule 1), over akit-sync-net's [`Io`]: akio dials it and its I/O thread fills a bounded
//! inbox the connection reads within [`Config::timeout`]. Every wait for the server is bounded by
//! that timeout (the dial, and each read and write of a call, not the whole call, so a long
//! result read steadily is not cut), and every call ends once the [`Ctx`] the connection was
//! dialled with is done. A call ended by either, or by a broken or malformed stream, closes the
//! connection, since what the server sends next can no longer be told apart: the error is
//! [`Error::Broken`], and every later call returns it. An error the server answers
//! ([`Error::Server`]) leaves the connection usable.
//!
//! Values come back typed by their column ([`Value`]): `Int` or `Uint` (by the column's
//! `UNSIGNED` flag) for the integer types and `YEAR`, `Float` for `FLOAT`, `Double` for
//! `DOUBLE`, [`DateTime`] for `DATE`, `DATETIME` and `TIMESTAMP`, `Time` (signed microseconds)
//! for `TIME`, `Null` for NULL, and `Bytes` for everything else (character and binary strings,
//! `DECIMAL` as its text, `BIT`, `ENUM`, `SET`, `JSON`, `GEOMETRY`), the same from the text
//! protocol and the binary one. A row's bytes are borrowed from the connection's buffer until
//! the next row is read.
//!
//! Left out, as fit leaves them: compression, `LOAD DATA LOCAL` (answered with an empty file and
//! refused), `CLIENT_MULTI_STATEMENTS`, `COM_STMT_SEND_LONG_DATA`, cursors, connection
//! attributes and session tracking.

use std::fmt;
use std::time::{Duration, Instant};

use akio::tls::{BlockingTls, ClientConfig};
use akio_crypto::rsa;
use akit_observe::Zone;
use akit_sync::Ctx;
use akit_sync_net::{Dial, Io, Limits, Net, NetError, Stream};

mod auth;
mod insert;
mod literal;
mod packet;
mod query;
mod replica;
mod stmt;
mod value;

pub use auth::parse_public_key;
pub use insert::MAX_PLACEHOLDERS;
pub use literal::STATUS_NO_BACKSLASH_ESCAPES;
pub use query::Rows;
pub use replica::{COM_BINLOG_DUMP, COM_BINLOG_DUMP_GTID, COM_REGISTER_SLAVE};
pub use stmt::Stmt;
pub use value::{
    BINARY_COLLATION, Column, DateTime, FLAG_BINARY, FLAG_NOT_NULL, FLAG_PRI_KEY, FLAG_UNSIGNED,
    Param, TYPE_BIT, TYPE_BLOB, TYPE_DATE, TYPE_DATETIME, TYPE_DECIMAL, TYPE_DOUBLE, TYPE_ENUM,
    TYPE_FLOAT, TYPE_GEOMETRY, TYPE_INT24, TYPE_JSON, TYPE_LONG, TYPE_LONG_BLOB, TYPE_LONGLONG,
    TYPE_MEDIUM_BLOB, TYPE_NEWDECIMAL, TYPE_NULL, TYPE_SET, TYPE_SHORT, TYPE_STRING, TYPE_TIME,
    TYPE_TIMESTAMP, TYPE_TINY, TYPE_TINY_BLOB, TYPE_VAR_STRING, TYPE_VARCHAR, TYPE_YEAR, Value,
};

use packet::{Loc, READ_BUFFER, Rd};

/// The default [`Config::timeout`].
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// The default [`Config::max_packet_size`]: 64 MiB.
pub const DEFAULT_MAX_PACKET_SIZE: usize = 64 << 20;
/// The default [`Config::collation`]: `utf8mb4_general_ci`, which every supported server has.
pub const DEFAULT_COLLATION: u8 = 45;
/// The most columns a result set may have.
pub const MAX_COLUMNS: u64 = 4096;

/// Server status flag: a transaction is open.
pub const STATUS_IN_TRANS: u16 = 0x0001;
/// Server status flag: autocommit is on.
pub const STATUS_AUTOCOMMIT: u16 = 0x0002;
/// Server status flag: more results follow.
pub const STATUS_MORE_RESULTS_EXIST: u16 = 0x0008;

/// How to reach and log in to a server.
#[derive(Clone)]
pub struct Config {
    /// The server's host and port (`host:port`, `[v6]:port`). Unix sockets are not dialled.
    pub address: String,
    /// The user.
    pub user: String,
    /// The user's password.
    pub password: String,
    /// The connection's default database, when set.
    pub database: String,
    /// TLS, when set, is required: a server that does not offer it is refused. There is no
    /// "preferred" mode falling back to plain text.
    pub tls: Option<ClientConfig>,
    /// The name the server's certificate is verified for: the address's host when empty.
    pub server_name: String,
    /// The server's RSA key, for `caching_sha2_password`'s and `sha256_password`'s full
    /// authentication without TLS: the password is sent encrypted with it (RSA-OAEP).
    pub server_public_key: Option<rsa::PublicKey>,
    /// Lets the client ask the server for its RSA key when it needs one and has none, which a
    /// man in the middle can answer with a key of its own.
    pub allow_public_key_retrieval: bool,
    /// Allows `mysql_clear_password` over a connection that is not TLS.
    pub allow_cleartext_password: bool,
    /// Bounds every wait for the server, the dial included, and each read and write of a call.
    /// Zero is [`DEFAULT_TIMEOUT`]; `Duration::MAX` is as good as none.
    pub timeout: Duration,
    /// Bounds a packet read, a row with all its columns; zero is [`DEFAULT_MAX_PACKET_SIZE`].
    pub max_packet_size: usize,
    /// The connection's character set and collation, by ID; zero is [`DEFAULT_COLLATION`].
    pub collation: u8,
    /// The zone of [`Param::SystemTime`] parameters, which are sent as `DATETIME`: UTC by
    /// default.
    pub location: Zone,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            address: String::new(),
            user: String::new(),
            password: String::new(),
            database: String::new(),
            tls: None,
            server_name: String::new(),
            server_public_key: None,
            allow_public_key_retrieval: false,
            allow_cleartext_password: false,
            timeout: Duration::ZERO,
            max_packet_size: 0,
            collation: 0,
            location: Zone::utc(),
        }
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("address", &self.address)
            .field("user", &self.user)
            .field("database", &self.database)
            .field("tls", &self.tls.is_some())
            .field("server_name", &self.server_name)
            .field("server_public_key", &self.server_public_key.is_some())
            .field(
                "allow_public_key_retrieval",
                &self.allow_public_key_retrieval,
            )
            .field("allow_cleartext_password", &self.allow_cleartext_password)
            .field("timeout", &self.timeout)
            .field("max_packet_size", &self.max_packet_size)
            .field("collation", &self.collation)
            .field("location", &self.location)
            .finish_non_exhaustive()
    }
}

/// An error the server answered. The connection stays usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerError {
    /// The error's number (1062 for a duplicate key).
    pub code: u16,
    /// The SQL state, empty when the server sent none.
    pub state: String,
    /// The message.
    pub message: String,
}

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The server's answer; the connection stays usable.
    Server(ServerError),
    /// A packet that does not parse, or out of order.
    Malformed(String),
    /// A packet past [`Config::max_packet_size`].
    PacketTooLarge(String),
    /// A call on a connection that streams the binlog, or whose last result is still open.
    Busy,
    /// A call on a closed connection.
    Closed,
    /// The connection's [`Ctx`] is done.
    Stopped,
    /// A wait for the server passed [`Config::timeout`].
    TimedOut,
    /// The stream ended at a packet's boundary; [`Conn::read_event`]'s at a non-blocking
    /// dump's end.
    Eof,
    /// The stream ended inside a packet.
    UnexpectedEof,
    /// The transport's error.
    Io(String),
    /// The TLS handshake's error.
    Tls(String),
    /// Anything else: a call refused before anything is sent, a feature left out.
    Other(String),
    /// The connection broke on the error inside: it is closed, and every later call returns
    /// this.
    Broken(Box<Error>),
}

impl Error {
    /// The error that broke the connection, or this one.
    #[must_use]
    pub fn cause(&self) -> &Error {
        match self {
            Error::Broken(e) => e.cause(),
            e => e,
        }
    }

    /// The server's error, when it is one.
    #[must_use]
    pub fn server(&self) -> Option<&ServerError> {
        match self {
            Error::Server(e) => Some(e),
            _ => None,
        }
    }

    fn detail(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Server(e) if e.state.is_empty() => {
                write!(f, "error {}: {}", e.code, e.message)
            }
            Error::Server(e) => write!(f, "error {} ({}): {}", e.code, e.state, e.message),
            Error::Malformed(s) => write!(f, "malformed packet: {s}"),
            Error::PacketTooLarge(s) => write!(f, "packet too large: {s}"),
            Error::Busy => f.write_str("the connection is busy"),
            Error::Closed => f.write_str("connection closed"),
            Error::Stopped => f.write_str("the pipeline is stopping"),
            Error::TimedOut => f.write_str("i/o timeout"),
            Error::Eof => f.write_str("EOF"),
            Error::UnexpectedEof => f.write_str("unexpected EOF"),
            Error::Io(s) | Error::Other(s) => f.write_str(s),
            Error::Tls(s) => write!(f, "TLS: {s}"),
            Error::Broken(e) => {
                f.write_str("connection broken: ")?;
                e.detail(f)
            }
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("mysql: ")?;
        self.detail(f)
    }
}

impl std::error::Error for Error {}

/// What a statement that returns no rows answers, or the status at the end of rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExecResult {
    /// The rows the statement changed.
    pub affected_rows: u64,
    /// The `AUTO_INCREMENT` value it made.
    pub last_insert_id: u64,
    /// The server status flags.
    pub status: u16,
    /// The warnings.
    pub warnings: u16,
    /// The server's human-readable information (`Records: 3  Duplicates: 0`).
    pub info: String,
}

/// The connection's byte stream: plain, or TLS over it.
pub(crate) enum Transport {
    Plain(Io),
    Tls(Box<BlockingTls<Io>>),
    Gone,
}

impl Transport {
    fn io_mut(&mut self) -> Option<&mut Io> {
        match self {
            Transport::Plain(w) => Some(w),
            Transport::Tls(t) => Some(t.get_mut()),
            Transport::Gone => None,
        }
    }

    fn stream(&self) -> Option<&Stream> {
        match self {
            Transport::Plain(w) => Some(w.stream()),
            Transport::Tls(t) => Some(t.get_ref().stream()),
            Transport::Gone => None,
        }
    }

    fn close(&self) {
        if let Some(s) = self.stream() {
            s.close();
        }
    }
}

/// Commands.
pub(crate) const COM_QUIT: u8 = 0x01;
pub(crate) const COM_INIT_DB: u8 = 0x02;
pub(crate) const COM_QUERY: u8 = 0x03;
pub(crate) const COM_PING: u8 = 0x0e;
pub(crate) const COM_STMT_PREPARE: u8 = 0x16;
pub(crate) const COM_STMT_EXECUTE: u8 = 0x17;
pub(crate) const COM_STMT_CLOSE: u8 = 0x19;
pub(crate) const COM_STMT_RESET: u8 = 0x1a;

/// The IDs of connections, which a statement is checked against.
static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A connection to a server, for one thread at a time.
pub struct Conn {
    id: u64,
    pub(crate) cfg: Config,
    max_packet: usize,
    ctx: Ctx,
    t: Transport,

    rb: Vec<u8>,
    rpos: usize,
    rend: usize,
    pub(crate) seq: u8,
    rbuf: Vec<u8>,
    wbuf: Vec<u8>,
    /// A statement's parameters, being encoded.
    pub(crate) ptypes: Vec<u8>,
    pub(crate) pvals: Vec<u8>,

    pub(crate) caps: u32,
    pub(crate) status: u16,
    version: String,
    mariadb: bool,
    conn_id: u32,
    secure: bool,
    broken: Option<Error>,
    /// A result's rows are being read.
    pub(crate) rows_open: bool,
    pub(crate) max_allow: usize,
    /// The connection is a binlog's stream ([`Conn::start_binlog`]).
    pub(crate) dumping: bool,
    /// Writes fail after this many (tests).
    #[cfg(test)]
    pub(crate) fail_writes: Option<usize>,
}

impl fmt::Debug for Conn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conn")
            .field("address", &self.cfg.address)
            .field("version", &self.version)
            .field("connection_id", &self.conn_id)
            .field("broken", &self.broken)
            .finish_non_exhaustive()
    }
}

/// A [`NetError`] of the dial as the connection's.
fn net_err(e: NetError) -> Error {
    match e {
        NetError::Broken(why) => Error::Io(why),
        NetError::Timeout => Error::TimedOut,
        NetError::Stopped => Error::Stopped,
        // An interrupter's, which this client never makes.
        NetError::Interrupted => Error::Io("interrupted".to_owned()),
    }
}

impl Conn {
    /// Dials `cfg.address` with `net`'s engine and logs in. The connection's calls end once
    /// `ctx` is done.
    ///
    /// # Errors
    ///
    /// The dial's, the TLS handshake's, the server's refusal ([`Error::Server`]), or a stream
    /// that broke or does not parse ([`Error::Broken`]).
    pub fn dial(net: &Net, mut cfg: Config, ctx: &Ctx) -> Result<Conn, Error> {
        if cfg.timeout.is_zero() {
            cfg.timeout = DEFAULT_TIMEOUT;
        }
        if cfg.max_packet_size == 0 {
            cfg.max_packet_size = DEFAULT_MAX_PACKET_SIZE;
        }
        if cfg.collation == 0 {
            cfg.collation = DEFAULT_COLLATION;
        }
        if ctx.is_done() {
            return Err(Error::Stopped);
        }
        let now = Instant::now();
        let deadline = now
            .checked_add(cfg.timeout)
            .or_else(|| now.checked_add(Duration::from_secs(86_400 * 365)))
            .unwrap_or(now);
        let d = Dial {
            address: cfg.address.clone(),
            tls: None,
            server_name: String::new(),
            connect_timeout: cfg.timeout,
            limits: Limits::default(),
        };
        let stream = Stream::dial(net, &d, ctx, deadline).map_err(net_err)?;
        let io = stream.into_io(ctx, cfg.timeout);
        let mut c = Conn {
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            max_packet: cfg.max_packet_size,
            cfg,
            ctx: ctx.clone(),
            t: Transport::Plain(io),
            rb: vec![0; READ_BUFFER],
            rpos: 0,
            rend: 0,
            seq: 0,
            rbuf: Vec::new(),
            wbuf: Vec::new(),
            ptypes: Vec::new(),
            pvals: Vec::new(),
            caps: 0,
            status: 0,
            version: String::new(),
            mariadb: false,
            conn_id: 0,
            secure: false,
            broken: None,
            rows_open: false,
            max_allow: 0,
            dumping: false,
            #[cfg(test)]
            fail_writes: None,
        };
        match c.handshake() {
            Ok(()) => Ok(c),
            Err(e @ Error::Server(_)) => {
                c.t.close();
                Err(e)
            }
            Err(e) => Err(c.fail(e)),
        }
    }

    /// The connection's ID among this process's connections, which its statements carry.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Starts a call: the connection is usable, it does not stream the binlog, no result is
    /// open, the context is not done.
    pub(crate) fn begin(&mut self) -> Result<(), Error> {
        if self.dumping && self.broken.is_none() {
            return Err(Error::Busy);
        }
        self.begin_any()
    }

    /// [`begin`](Conn::begin), on a connection that may stream the binlog: the stream's own
    /// reads.
    pub(crate) fn begin_any(&mut self) -> Result<(), Error> {
        if let Some(e) = &self.broken {
            return Err(e.clone());
        }
        if self.rows_open {
            return Err(Error::Busy);
        }
        if self.ctx.is_done() {
            return Err(Error::Stopped);
        }
        Ok(())
    }

    /// Closes the connection after `e`, an error of the stream, and returns the error every
    /// later call returns.
    pub(crate) fn fail(&mut self, e: Error) -> Error {
        if let Some(b) = &self.broken {
            return b.clone();
        }
        // The context ended the call, whatever the transport made of it (the stream closed
        // under the read).
        let e = if self.ctx.is_done() {
            Error::Stopped
        } else {
            e
        };
        let b = Error::Broken(Box::new(e));
        self.broken = Some(b.clone());
        self.rows_open = false;
        self.t.close();
        b
    }

    /// The error that broke the connection, `None` while it is usable.
    #[must_use]
    pub fn err(&self) -> Option<&Error> {
        self.broken.as_ref()
    }

    /// Sends `COM_QUIT`, waiting at most a second for it to go, and closes the connection.
    /// Closing a closed or broken connection is not an error.
    ///
    /// # Errors
    ///
    /// None today: the quit's failure is not reported, as fit's.
    pub fn close(&mut self) -> Result<(), Error> {
        if self.broken.is_some() {
            self.broken = Some(Error::Closed);
            return Ok(());
        }
        if !self.rows_open && !self.dumping {
            if let Some(io) = self.t.io_mut() {
                io.set_timeout(Duration::from_secs(1));
            }
            let b = self.start_command(COM_QUIT);
            let _ = self.write_packet(b);
        }
        self.rows_open = false;
        self.broken = Some(Error::Closed);
        self.t.close();
        self.t = Transport::Gone;
        Ok(())
    }

    /// The version the server announced, without MariaDB's `5.5.5-` prefix.
    #[must_use]
    pub fn server_version(&self) -> &str {
        &self.version
    }

    /// Whether the server is MariaDB.
    #[must_use]
    pub fn is_mariadb(&self) -> bool {
        self.mariadb
    }

    /// The server's ID of the connection, as `KILL` takes it.
    #[must_use]
    pub fn connection_id(&self) -> u32 {
        self.conn_id
    }

    /// The server status flags of the last answer.
    #[must_use]
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Whether the server said a transaction is open.
    #[must_use]
    pub fn in_transaction(&self) -> bool {
        self.status & STATUS_IN_TRANS != 0
    }

    /// Whether the connection is over TLS.
    #[must_use]
    pub fn is_tls(&self) -> bool {
        matches!(self.t, Transport::Tls(_))
    }

    /// Sends `COM_PING`.
    ///
    /// # Errors
    ///
    /// The server's, or the stream's (which breaks the connection).
    pub fn ping(&mut self) -> Result<(), Error> {
        self.simple(COM_PING, &[])
    }

    /// Makes `db` the connection's default database.
    ///
    /// # Errors
    ///
    /// The server's (an unknown database), or the stream's.
    pub fn use_database(&mut self, db: &str) -> Result<(), Error> {
        self.simple(COM_INIT_DB, db.as_bytes())
    }

    /// Runs a command answered by OK or ERR.
    pub(crate) fn simple(&mut self, cmd: u8, body: &[u8]) -> Result<(), Error> {
        self.begin()?;
        let mut b = self.start_command(cmd);
        b.extend_from_slice(body);
        if let Err(e) = self.write_packet(b) {
            return Err(self.fail(e));
        }
        let loc = match self.read_packet() {
            Ok(l) => l,
            Err(e) => return Err(self.fail(e)),
        };
        match self.pkt(loc).first() {
            Some(0x00) => self.parse_ok(loc).map(|_| ()),
            Some(0xff) => Err(self.parse_err(loc)),
            f => {
                let f = f.copied().unwrap_or(0);
                Err(self.fail(Error::Malformed(format!("unexpected answer 0x{f:x}"))))
            }
        }
    }

    /// Reads an OK packet, or the OK or EOF that ends a result set, and keeps its status.
    pub(crate) fn parse_ok(&mut self, loc: Loc) -> Result<ExecResult, Error> {
        match parse_ok_packet(self.pkt(loc), self.caps) {
            Some(res) => {
                self.status = res.status;
                Ok(res)
            }
            None => Err(self.fail(Error::Malformed("OK packet".to_owned()))),
        }
    }

    /// Reads an ERR packet: the server's error, or the connection broken when it does not
    /// parse.
    pub(crate) fn parse_err(&mut self, loc: Loc) -> Error {
        match parse_err_packet(self.pkt(loc)) {
            Some(e) => Error::Server(e),
            None => self.fail(Error::Malformed("ERR packet".to_owned())),
        }
    }
}

/// An OK packet, or the EOF of a result set; `None` when it does not parse.
fn parse_ok_packet(p: &[u8], caps: u32) -> Option<ExecResult> {
    let mut r = Rd::new(p);
    let first = r.u8();
    let mut res = ExecResult::default();
    if first == 0xfe && p.len() < 9 && caps & auth::CAP_DEPRECATE_EOF == 0 {
        res.warnings = r.u16();
        res.status = r.u16();
    } else {
        res.affected_rows = r.len_enc().0;
        res.last_insert_id = r.len_enc().0;
        res.status = r.u16();
        res.warnings = r.u16();
        if !r.left().is_empty() {
            let info = if caps & auth::CAP_SESSION_TRACK != 0 {
                r.len_enc_bytes().unwrap_or(&[])
            } else {
                r.rest()
            };
            res.info = String::from_utf8_lossy(info).into_owned();
        }
    }
    (!r.bad).then_some(res)
}

/// An ERR packet; `None` when it does not parse.
fn parse_err_packet(p: &[u8]) -> Option<ServerError> {
    let mut r = Rd::new(p);
    r.u8();
    let code = r.u16();
    let mut state = String::new();
    if r.left().first() == Some(&b'#') {
        r.take(1);
        state = String::from_utf8_lossy(r.take(5).unwrap_or(&[])).into_owned();
    }
    let message = String::from_utf8_lossy(r.rest()).into_owned();
    (!r.bad).then_some(ServerError {
        code,
        state,
        message,
    })
}

#[cfg(test)]
mod tests;
