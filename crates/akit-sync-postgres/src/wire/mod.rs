//! A PostgreSQL client with no driver beneath it (fit's `pgwire`): the frontend/backend
//! protocol 3.0 over TCP, TLS by `sslmode`, SCRAM-SHA-256 with and without channel binding, MD5
//! and cleartext passwords only when enabled, the simple and the extended query protocol, `COPY
//! FROM STDIN` and `TO STDOUT`, and the replication connection's commands (`IDENTIFY_SYSTEM`,
//! `CREATE_REPLICATION_SLOT`, `DROP_REPLICATION_SLOT`, `START_REPLICATION` with its CopyBoth
//! stream and standby status updates), which the sync role's PostgreSQL source and sink build on.
//!
//! A [`Conn`] is a blocking connection for one thread of its own, as the sync role's connections
//! to databases are (fit's decision 036): few, long, and off akio's I/O threads. It reads and
//! writes an akio connection through [`Io`]: every wait for the server is bounded by
//! [`Config::timeout`] (and the whole connect by [`Config::connect_timeout`]), and ends once the
//! [`Ctx`] the connection was made with is done.
//!
//! A wait that times out, or that the context ends, sends a `CancelRequest` to the server (on a
//! connection of its own, best effort) and breaks the connection: the protocol cannot be resumed
//! at an arbitrary point, so the caller makes a new one. A context already done when a call
//! starts refuses the call and leaves the connection as it was. Server errors
//! ([`Error::Server`]) leave the connection usable.
//!
//! Rows ([`Rows`]) and copies ([`CopyIn`]) borrow the connection until they are read or ended,
//! so nothing else runs on it meanwhile; a replication stream holds it until
//! [`Conn::end_replication`], refusing other calls with [`Error::Busy`].

use std::collections::HashMap;
use std::fmt;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use akio::tls::{BlockingTls, Certificate, ClientConfig, PrivateKey, RootCerts, TlsInfo};
use akit_sync::Ctx;
use akit_sync_net::{Dial, Io, Net, Stream, TlsFiles};

mod auth;
mod copy;
mod query;
mod replication;
mod types;

pub use copy::{CopyIn, append_copy_row};
pub use query::{Field, QueryResult, Rows, Stmt, rows_affected};
pub use replication::{
    Keepalive, Lsn, ReplicationMessage, Slot, SlotOptions, Snapshot, StandbyStatus, System,
    XLogData,
};
pub use types::{
    INFINITY, NEG_INFINITY, OID_BOOL, OID_BPCHAR, OID_BYTEA, OID_CHAR, OID_DATE, OID_FLOAT4,
    OID_FLOAT8, OID_INT2, OID_INT4, OID_INT8, OID_INTERVAL, OID_JSON, OID_JSONB, OID_NAME,
    OID_NUMERIC, OID_OID, OID_TEXT, OID_TIME, OID_TIMESTAMP, OID_TIMESTAMPTZ, OID_TIMETZ, OID_UUID,
    OID_VARCHAR, OID_XML, append_param, decode_binary,
};

#[cfg(test)]
mod tests;

/// The default [`Config::connect_timeout`].
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The default [`Config::timeout`], as the MySQL client's.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// The default [`Config::max_message_bytes`]: 64 MiB.
pub const DEFAULT_MAX_MESSAGE_BYTES: usize = 64 << 20;
/// The most run-time parameters a connection keeps from the server's `ParameterStatus`.
const MAX_PARAMS: usize = 256;
/// How much a connection reads from the server at a time.
const READ_BUF: usize = 32 << 10;
/// A read or write buffer grown past this is let go once it is no longer needed.
const KEEP_BUF: usize = 1 << 20;

const PROTOCOL_VERSION: u32 = 196_608; // 3.0
const SSL_REQUEST_CODE: u32 = 80_877_103;
const CANCEL_CODE: u32 = 80_877_102;
/// How long a `CancelRequest`'s connection may take, from its dial to the server's close.
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

/// TLS modes, as libpq names them. There is no `prefer` or `allow`: a client that silently falls
/// back to plain text when TLS fails is what fit's decision 036 rules out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SslMode {
    /// No TLS.
    Disable,
    /// TLS, the server's certificate not checked.
    Require,
    /// TLS, the certificate checked against the roots, not the name.
    VerifyCa,
    /// TLS, the certificate and the host name checked (the default).
    #[default]
    VerifyFull,
}

impl SslMode {
    /// The mode named `s` (`disable`, `require`, `verify-ca`, `verify-full`); empty is
    /// `verify-full`.
    ///
    /// # Errors
    ///
    /// Another name.
    pub fn parse(s: &str) -> Result<SslMode, Error> {
        match s {
            "disable" => Ok(SslMode::Disable),
            "require" => Ok(SslMode::Require),
            "verify-ca" => Ok(SslMode::VerifyCa),
            "" | "verify-full" => Ok(SslMode::VerifyFull),
            _ => Err(Error::Other(format!("unknown sslmode {s:?}"))),
        }
    }
}

/// Channel binding modes for SCRAM-SHA-256-PLUS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChannelBinding {
    /// Bind when TLS is used and the server offers it (the default).
    #[default]
    Prefer,
    /// Fail unless the server is authenticated with SCRAM-SHA-256-PLUS.
    Require,
    /// Never bind.
    Disable,
}

impl ChannelBinding {
    /// The mode named `s` (`prefer`, `require`, `disable`); empty is `prefer`.
    ///
    /// # Errors
    ///
    /// Another name.
    pub fn parse(s: &str) -> Result<ChannelBinding, Error> {
        match s {
            "" | "prefer" => Ok(ChannelBinding::Prefer),
            "require" => Ok(ChannelBinding::Require),
            "disable" => Ok(ChannelBinding::Disable),
            _ => Err(Error::Other(format!("unknown channel_binding {s:?}"))),
        }
    }
}

/// What TLS is made with, whatever the [`SslMode`].
#[derive(Clone, Debug, Default)]
pub struct TlsOptions {
    /// The CAs the server's certificate must chain to: the system's when `None`.
    pub roots: Option<RootCerts>,
    /// The client certificate (leaf first) and its key, presented when the server asks.
    pub client_cert: Option<(Vec<Certificate>, PrivateKey)>,
    /// The name the certificate is checked for, and the SNI: the address's host when empty.
    pub server_name: String,
}

impl TlsOptions {
    /// The options of a connector's TLS files, read now: the roots of `ca_file` (the system's
    /// when empty), the client certificate of `cert_file` and `key_file` when set.
    ///
    /// # Errors
    ///
    /// A file that cannot be read or holds no PEM of what it should.
    pub fn from_files(files: &TlsFiles) -> Result<TlsOptions, String> {
        let read = |path: &str| std::fs::read(path).map_err(|e| format!("{path}: {e}"));
        let mut o = TlsOptions::default();
        if !files.ca_file.is_empty() {
            let mut r = RootCerts::empty();
            if !matches!(r.add_pem(&read(&files.ca_file)?), Ok(n) if n > 0) {
                return Err(format!("{} holds no PEM certificate", files.ca_file));
            }
            o.roots = Some(r);
        }
        if !files.cert_file.is_empty() {
            let (cert, key) = (&files.cert_file, &files.key_file);
            let chain = Certificate::from_pem(&read(cert)?).map_err(|e| format!("{cert}: {e}"))?;
            if chain.is_empty() {
                return Err(format!("{cert} holds no PEM certificate"));
            }
            let k = PrivateKey::from_pem(&read(key)?).map_err(|e| format!("{key}: {e}"))?;
            o.client_cert = Some((chain, k));
        }
        Ok(o)
    }
}

/// Called with each `NoticeResponse`.
pub type NoticeHook = Arc<dyn Fn(&ServerError) + Send + Sync>;

/// What a connection needs.
#[derive(Clone, Default)]
pub struct Config {
    /// `host:port`; the port defaults to 5432.
    pub address: String,
    /// The user.
    pub user: String,
    /// The password.
    pub password: String,
    /// The database: the user's name when empty, as the server has it.
    pub database: String,
    /// The TLS mode.
    pub ssl_mode: SslMode,
    /// The roots, the client certificate and the server name TLS is made with.
    pub tls: TlsOptions,
    /// The channel binding mode.
    pub channel_binding: ChannelBinding,
    /// Lets the server ask for an MD5-hashed password, refused otherwise.
    pub allow_md5: bool,
    /// Lets the server ask for a cleartext password, refused otherwise.
    pub allow_cleartext: bool,
    /// Opens a logical replication connection (`replication=database`), on which the
    /// replication commands and simple queries run.
    pub replication: bool,
    /// `application_name`: `akit` when empty.
    pub application_name: String,
    /// Other startup parameters (`search_path`, `TimeZone`, ...), in order; `client_encoding`
    /// is always `UTF8`.
    pub params: Vec<(String, String)>,
    /// Bounds the dial, TLS and authentication together: [`DEFAULT_CONNECT_TIMEOUT`] when zero.
    pub connect_timeout: Duration,
    /// Bounds every wait for the server (a read, a write waiting for the server to take what
    /// is queued): [`DEFAULT_TIMEOUT`] when zero. A replication stream's waits are bounded by it
    /// too, so it must exceed the server's keepalive interval (`wal_sender_timeout` / 2).
    pub timeout: Duration,
    /// Bounds one message from the server, and the rows a [`Conn::simple_query`] keeps:
    /// [`DEFAULT_MAX_MESSAGE_BYTES`] when zero.
    pub max_message_bytes: usize,
    /// Called with each `NoticeResponse`, on the connection's thread.
    pub on_notice: Option<NoticeHook>,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("address", &self.address)
            .field("user", &self.user)
            .field("database", &self.database)
            .field("ssl_mode", &self.ssl_mode)
            .field("channel_binding", &self.channel_binding)
            .field("allow_md5", &self.allow_md5)
            .field("allow_cleartext", &self.allow_cleartext)
            .field("replication", &self.replication)
            .field("application_name", &self.application_name)
            .field("connect_timeout", &self.connect_timeout)
            .field("timeout", &self.timeout)
            .field("max_message_bytes", &self.max_message_bytes)
            .finish_non_exhaustive()
    }
}

/// An `ErrorResponse` (or a `NoticeResponse`) from the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerError {
    /// `ERROR`, `FATAL`, `NOTICE`, ...
    pub severity: String,
    /// The SQLSTATE.
    pub code: String,
    /// The primary message.
    pub message: String,
    /// The detail.
    pub detail: String,
    /// The hint.
    pub hint: String,
    /// The position in the query.
    pub position: String,
    /// Where: the context.
    pub where_: String,
    /// The schema.
    pub schema: String,
    /// The table.
    pub table: String,
    /// The column.
    pub column: String,
    /// The data type.
    pub data_type: String,
    /// The constraint.
    pub constraint: String,
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "postgres: {}: {} (SQLSTATE {})",
            self.severity, self.message, self.code
        )?;
        if !self.detail.is_empty() {
            write!(f, ": {}", self.detail)?;
        }
        Ok(())
    }
}

/// Why a call failed. [`Error::Server`] leaves the connection usable, as do [`Error::Busy`],
/// [`Error::Stopped`] returned before the call began and the caller's own mistakes
/// ([`Error::Other`] before anything was sent); the others break it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The server's error.
    Server(Box<ServerError>),
    /// The server asks for an MD5 password, refused unless [`Config::allow_md5`].
    Md5Refused,
    /// The server asks for a cleartext password, refused unless [`Config::allow_cleartext`].
    CleartextRefused,
    /// The server does not accept TLS.
    TlsRefused,
    /// Channel binding is required, and the server did not authenticate with
    /// SCRAM-SHA-256-PLUS.
    ChannelBinding,
    /// The connection is in a replication stream (or rows or a copy were left unfinished).
    Busy,
    /// The connection is closed.
    Closed,
    /// The connection's [`Ctx`] is done.
    Stopped,
    /// A wait for the server passed its timeout.
    Timeout,
    /// The server closed the connection in the middle of a message.
    UnexpectedEof,
    /// The server ended the replication stream (CopyDone); [`Conn::end_replication`] leaves it.
    ReplicationEnded,
    /// TLS failed: why.
    Tls(String),
    /// The connection failed: why.
    Broken(String),
    /// The server sent a malformed or unexpected message.
    Protocol(String),
    /// Anything else: a configuration, an argument, a value, SCRAM.
    Other(String),
}

impl Error {
    /// The server's error, when it is one.
    #[must_use]
    pub fn server(&self) -> Option<&ServerError> {
        match self {
            Error::Server(e) => Some(e),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Server(e) => e.fmt(f),
            Error::Md5Refused => f.write_str(
                "postgres: the server asks for an MD5 password, which is refused unless allowed",
            ),
            Error::CleartextRefused => f.write_str(
                "postgres: the server asks for a cleartext password, which is refused unless allowed",
            ),
            Error::TlsRefused => f.write_str("postgres: the server does not accept TLS"),
            Error::ChannelBinding => f.write_str(
                "postgres: channel binding is required, and the server did not authenticate with SCRAM-SHA-256-PLUS",
            ),
            Error::Busy => f.write_str(
                "postgres: the connection is busy with rows, a copy or a replication stream",
            ),
            Error::Closed => f.write_str("postgres: the connection is closed"),
            Error::Stopped => f.write_str("postgres: the connection's context is done"),
            Error::Timeout => f.write_str("postgres: i/o timeout"),
            Error::UnexpectedEof => f.write_str("postgres: unexpected EOF"),
            Error::ReplicationEnded => {
                f.write_str("postgres: the server ended the replication stream")
            }
            Error::Tls(why) => write!(f, "postgres: TLS: {why}"),
            Error::Broken(why) | Error::Protocol(why) | Error::Other(why) => {
                write!(f, "postgres: {why}")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<ServerError> for Error {
    fn from(e: ServerError) -> Error {
        Error::Server(Box::new(e))
    }
}

/// An I/O error of the connection as an [`Error`].
fn io_err(e: &std::io::Error) -> Error {
    use std::io::ErrorKind;
    if let Some(n) = akit_sync_net::net_error(e) {
        return match n {
            akit_sync_net::NetError::Timeout => Error::Timeout,
            akit_sync_net::NetError::Stopped => Error::Stopped,
            akit_sync_net::NetError::Broken(why) => Error::Broken(why.clone()),
            // The client interrupts no wait of its own.
            akit_sync_net::NetError::Interrupted => Error::Broken(n.to_string()),
        };
    }
    match e.kind() {
        ErrorKind::TimedOut => Error::Timeout,
        ErrorKind::UnexpectedEof => Error::UnexpectedEof,
        ErrorKind::InvalidData => Error::Tls(e.to_string()),
        _ => Error::Broken(e.to_string()),
    }
}

/// The connection's byte stream: the server's, or TLS over it.
enum Transport {
    Plain(Io),
    Tls(Box<BlockingTls<Io>>),
}

impl fmt::Debug for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Transport::Plain(_) => "Plain",
            Transport::Tls(_) => "Tls",
        })
    }
}

impl Transport {
    fn io(&self) -> &Io {
        match self {
            Transport::Plain(io) => io,
            Transport::Tls(t) => t.get_ref(),
        }
    }

    fn io_mut(&mut self) -> &mut Io {
        match self {
            Transport::Plain(io) => io,
            Transport::Tls(t) => t.get_mut(),
        }
    }

    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Transport::Plain(io) => io.read(b),
            Transport::Tls(t) => t.read(b),
        }
    }

    fn write_all(&mut self, b: &[u8]) -> std::io::Result<()> {
        match self {
            Transport::Plain(io) => io.write_all(b),
            Transport::Tls(t) => t.write_all(b),
        }
    }
}

/// One connection to a server.
pub struct Conn {
    cfg: Config,
    addr: String,
    net: Net,
    ctx: Ctx,
    tr: Transport,
    tls: Option<TlsInfo>,
    /// While connecting: when the connect must be done.
    deadline: Option<Instant>,

    rbuf: Vec<u8>,
    rpos: usize,
    rlen: usize,
    /// The last read from the transport filled what it was given: more may be waiting in it
    /// (TLS's records decrypted and not taken), which [`Conn::wait_replication`] must not wait
    /// past.
    more: bool,
    /// The body of the last message read.
    msg: Vec<u8>,
    wbuf: Vec<u8>,

    pid: u32,
    secret: u32,
    params: HashMap<String, String>,
    tx_status: u8,
    /// Authenticated with SCRAM-SHA-256-PLUS.
    bound: bool,
    /// Rows, a copy or a replication stream in progress.
    busy: bool,
    streaming: bool,

    broken: Option<Error>,
    closed: bool,
}

impl fmt::Debug for Conn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conn")
            .field("addr", &self.addr)
            .field("transport", &self.tr)
            .field("pid", &self.pid)
            .field("broken", &self.broken)
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.close();
    }
}

/// `addr` with PostgreSQL's port when it has none.
fn with_port(addr: &str) -> String {
    if addr.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{addr}]:5432")
    } else if akit_sync_net::host_port(addr).is_ok() {
        addr.to_owned()
    } else {
        format!("{addr}:5432")
    }
}

impl Conn {
    /// Dials `cfg.address` with `net`'s engine, negotiates TLS, starts up and authenticates.
    /// The connection's waits end once `ctx` is done.
    ///
    /// # Errors
    ///
    /// The configuration, the dial, TLS, the authentication, or the server's error.
    pub fn connect(net: &Net, ctx: &Ctx, mut cfg: Config) -> Result<Conn, Error> {
        if cfg.channel_binding == ChannelBinding::Require && cfg.ssl_mode == SslMode::Disable {
            return Err(Error::Other("channel binding needs TLS".into()));
        }
        if cfg.application_name.is_empty() {
            "akit".clone_into(&mut cfg.application_name);
        }
        if cfg.connect_timeout.is_zero() {
            cfg.connect_timeout = DEFAULT_CONNECT_TIMEOUT;
        }
        if cfg.timeout.is_zero() {
            cfg.timeout = DEFAULT_TIMEOUT;
        }
        if cfg.max_message_bytes == 0 {
            cfg.max_message_bytes = DEFAULT_MAX_MESSAGE_BYTES;
        }
        if ctx.is_done() {
            return Err(Error::Stopped);
        }
        let addr = with_port(&cfg.address);
        let now = Instant::now();
        let deadline = now.checked_add(cfg.connect_timeout).unwrap_or(now);
        let d = Dial {
            address: addr.clone(),
            connect_timeout: cfg.connect_timeout,
            ..Dial::default()
        };
        let stream = Stream::dial(net, &d, ctx, deadline).map_err(|e| match e {
            akit_sync_net::NetError::Stopped => Error::Stopped,
            akit_sync_net::NetError::Timeout => Error::Timeout,
            akit_sync_net::NetError::Broken(why) => Error::Broken(why),
            e @ akit_sync_net::NetError::Interrupted => Error::Broken(e.to_string()),
        })?;
        let io = stream.into_io(ctx, cfg.timeout.min(cfg.connect_timeout));
        let (tr, tls) = if cfg.ssl_mode == SslMode::Disable {
            (Transport::Plain(io), None)
        } else {
            let (tr, info) = start_tls(io, &cfg, &addr, deadline)?;
            (tr, Some(info))
        };
        let mut c = Conn {
            cfg,
            addr,
            net: net.clone(),
            ctx: ctx.clone(),
            tr,
            tls,
            deadline: Some(deadline),
            rbuf: vec![0; READ_BUF],
            rpos: 0,
            rlen: 0,
            more: false,
            msg: Vec::new(),
            wbuf: Vec::new(),
            pid: 0,
            secret: 0,
            params: HashMap::new(),
            tx_status: 0,
            bound: false,
            busy: false,
            streaming: false,
            broken: None,
            closed: false,
        };
        if let Err(e) = c.startup() {
            c.fail(e.clone());
            return Err(e);
        }
        c.deadline = None;
        Ok(c)
    }

    /// Sends the startup message, authenticates, and reads to the first `ReadyForQuery`.
    fn startup(&mut self) -> Result<(), Error> {
        let i = self.begin(0);
        self.wbuf.extend_from_slice(&PROTOCOL_VERSION.to_be_bytes());
        let put = |w: &mut Vec<u8>, k: &str, v: &str| {
            w.extend_from_slice(k.as_bytes());
            w.push(0);
            w.extend_from_slice(v.as_bytes());
            w.push(0);
        };
        put(&mut self.wbuf, "user", &self.cfg.user);
        if !self.cfg.database.is_empty() {
            put(&mut self.wbuf, "database", &self.cfg.database);
        }
        put(&mut self.wbuf, "client_encoding", "UTF8");
        put(
            &mut self.wbuf,
            "application_name",
            &self.cfg.application_name,
        );
        if self.cfg.replication {
            put(&mut self.wbuf, "replication", "database");
        }
        for (k, v) in &self.cfg.params {
            if matches!(
                k.as_str(),
                "user" | "database" | "client_encoding" | "replication" | "application_name"
            ) {
                continue;
            }
            put(&mut self.wbuf, k, v);
        }
        self.wbuf.push(0);
        self.end(i)?;
        self.flush()?;
        self.authenticate()?;
        loop {
            match self.recv()? {
                b'K' => {
                    let mut r = Rd(&self.msg);
                    let (Some(pid), Some(secret)) = (r.u32(), r.u32()) else {
                        return Err(self.proto_err("BackendKeyData"));
                    };
                    self.pid = pid;
                    self.secret = secret;
                }
                b'Z' => {
                    self.ready();
                    return Ok(());
                }
                b'E' => return Err(parse_error(&self.msg).into()),
                t => return Err(self.unexpected(t, "startup")),
            }
        }
    }

    /// Ends the connection with a `Terminate` message.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        if self.broken.is_none() && !self.ctx.is_done() {
            self.tr.io_mut().set_timeout(Duration::from_secs(1));
            let _ = self.tr.write_all(&[b'X', 0, 0, 0, 4]);
        }
        self.tr.io().stream().close();
    }

    /// The error that broke the connection, [`Error::Closed`] once closed, or `None` while it
    /// is usable.
    #[must_use]
    pub fn err(&self) -> Option<Error> {
        if let Some(e) = &self.broken {
            return Some(e.clone());
        }
        self.closed.then_some(Error::Closed)
    }

    /// A run-time parameter the server reported (`server_version`, `TimeZone`,
    /// `integer_datetimes`, ...), "" when it did not.
    #[must_use]
    pub fn parameter_status(&self, name: &str) -> &str {
        self.params.get(name).map_or("", String::as_str)
    }

    /// `server_version` as a number: 170002 for 17.2, 130018 for 13.18; 0 when it cannot be
    /// read.
    #[must_use]
    pub fn server_version(&self) -> u32 {
        server_version(self.parameter_status("server_version"))
    }

    /// The transaction status of the last `ReadyForQuery`: `I` idle, `T` in a transaction, `E`
    /// in a failed transaction.
    #[must_use]
    pub fn tx_status(&self) -> u8 {
        self.tx_status
    }

    /// Whether the connection authenticated with SCRAM-SHA-256-PLUS, bound to its TLS channel.
    #[must_use]
    pub fn channel_bound(&self) -> bool {
        self.bound
    }

    /// The connection's TLS, or `None` without TLS.
    #[must_use]
    pub fn tls(&self) -> Option<&TlsInfo> {
        self.tls.as_ref()
    }

    /// The server process serving the connection.
    #[must_use]
    pub fn backend_pid(&self) -> u32 {
        self.pid
    }

    /// Starts a call: the connection usable, not busy, its context not done.
    fn enter(&self) -> Result<(), Error> {
        if let Some(e) = self.err() {
            return Err(e);
        }
        if self.busy {
            return Err(Error::Busy);
        }
        if self.ctx.is_done() {
            return Err(Error::Stopped);
        }
        Ok(())
    }

    /// Breaks the connection with `e`. A wait that timed out or was stopped leaves the server
    /// running what it was asked: a `CancelRequest` asks it to stop.
    fn fail(&mut self, e: Error) {
        if self.broken.is_none() {
            if matches!(e, Error::Timeout | Error::Stopped) {
                self.cancel_request();
            }
            self.broken = Some(e);
        }
        self.closed = true;
        self.tr.io().stream().close();
    }

    /// Breaks the connection with `e` and returns it.
    fn failed(&mut self, e: Error) -> Error {
        self.fail(e);
        self.broken.clone().unwrap_or(Error::Closed)
    }

    /// Asks the server, on a connection of its own on a thread of its own, to cancel what the
    /// connection runs. It is best effort.
    fn cancel_request(&self) {
        if self.pid == 0 {
            return;
        }
        let (net, addr, pid, secret) = (self.net.clone(), self.addr.clone(), self.pid, self.secret);
        let _ = std::thread::Builder::new()
            .name("pg-cancel".into())
            .spawn(move || send_cancel(&net, &addr, pid, secret));
    }

    /// How long the next wait may take: the timeout, within the connect's deadline.
    fn wait(&mut self) -> Result<Duration, Error> {
        let Some(d) = self.deadline else {
            return Ok(self.cfg.timeout);
        };
        let left = d.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(self.failed(Error::Timeout));
        }
        Ok(left.min(self.cfg.timeout))
    }

    /// Starts a message of type `t` (0 for the untyped startup messages) in `wbuf` and returns
    /// where its length goes.
    fn begin(&mut self, t: u8) -> usize {
        if t != 0 {
            self.wbuf.push(t);
        }
        let i = self.wbuf.len();
        self.wbuf.extend_from_slice(&[0; 4]);
        i
    }

    /// Writes the length of the message begun at `i`.
    fn end(&mut self, i: usize) -> Result<(), Error> {
        let n = self.wbuf.len().saturating_sub(i);
        let Ok(n) = i32::try_from(n) else {
            self.wbuf.truncate(i.saturating_sub(1));
            return Err(Error::Other(format!("a message of {n} bytes")));
        };
        if let Some(s) = self.wbuf.get_mut(i..).and_then(|s| s.get_mut(..4)) {
            s.copy_from_slice(&n.to_be_bytes());
        }
        Ok(())
    }

    /// Writes what `wbuf` holds.
    fn flush(&mut self) -> Result<(), Error> {
        if let Some(e) = &self.broken {
            self.wbuf.clear();
            return Err(e.clone());
        }
        let t = match self.wait() {
            Ok(t) => t,
            Err(e) => {
                self.wbuf.clear();
                return Err(e);
            }
        };
        self.tr.io_mut().set_timeout(t);
        let r = self.tr.write_all(&self.wbuf);
        self.wbuf.clear();
        if self.wbuf.capacity() > KEEP_BUF {
            self.wbuf = Vec::new();
        }
        r.map_err(|e| self.failed(io_err(&e)))
    }

    /// Reads exactly `dst.len()` bytes.
    fn read_exact(&mut self, mut dst: &mut [u8]) -> Result<(), Error> {
        while !dst.is_empty() {
            if self.rpos >= self.rlen {
                let t = self.wait()?;
                self.tr.io_mut().set_timeout(t);
                // A large read goes straight to its place.
                let big = dst.len() >= self.rbuf.len();
                let r = if big {
                    self.tr.read(dst)
                } else {
                    self.tr.read(&mut self.rbuf)
                };
                let n = match r {
                    Ok(0) => return Err(self.failed(Error::UnexpectedEof)),
                    Ok(n) => n,
                    Err(e) => return Err(self.failed(io_err(&e))),
                };
                self.more = n >= if big { dst.len() } else { self.rbuf.len() };
                if big {
                    dst = dst.get_mut(n..).unwrap_or_default();
                } else {
                    self.rpos = 0;
                    self.rlen = n.min(self.rbuf.len());
                }
                continue;
            }
            let avail = self.rbuf.get(self.rpos..self.rlen).unwrap_or_default();
            let k = avail.len().min(dst.len());
            if let (Some(d), Some(s)) = (dst.get_mut(..k), avail.get(..k)) {
                d.copy_from_slice(s);
            }
            self.rpos = self.rpos.saturating_add(k);
            dst = dst.get_mut(k..).unwrap_or_default();
        }
        Ok(())
    }

    /// Reads the next message into `msg`, returning its type.
    fn recv_raw(&mut self) -> Result<u8, Error> {
        if let Some(e) = &self.broken {
            return Err(e.clone());
        }
        let mut hdr = [0u8; 5];
        self.read_exact(&mut hdr)?;
        let [t, a, b, c, d] = hdr;
        let len = u32::from_be_bytes([a, b, c, d]);
        let n = usize::try_from(len).unwrap_or(usize::MAX);
        let Some(n) = n
            .checked_sub(4)
            .filter(|n| *n <= self.cfg.max_message_bytes)
        else {
            let max = self.cfg.max_message_bytes;
            let shown = i64::from(len).saturating_sub(4);
            return Err(self.failed(Error::Protocol(format!(
                "a message of {shown} bytes, beyond the bound of {max}"
            ))));
        };
        let mut msg = std::mem::take(&mut self.msg);
        if msg.capacity() > KEEP_BUF && n < KEEP_BUF {
            msg = Vec::new();
        }
        msg.clear();
        msg.resize(n, 0);
        let r = self.read_exact(&mut msg);
        self.msg = msg;
        r?;
        Ok(t)
    }

    /// Reads the next message, handling the asynchronous ones (notices, parameter status,
    /// notifications). Its body is in `msg` until the next one.
    fn recv(&mut self) -> Result<u8, Error> {
        loop {
            match self.recv_raw()? {
                b'N' => {
                    if let Some(f) = &self.cfg.on_notice {
                        f(&parse_error(&self.msg));
                    }
                }
                b'S' => {
                    let mut r = Rd(&self.msg);
                    if let (Some(k), Some(v)) = (r.cstr(), r.cstr()) {
                        let (k, v) = (lossy(k), lossy(v));
                        if self.params.len() < MAX_PARAMS || self.params.contains_key(&k) {
                            self.params.insert(k, v);
                        }
                    }
                }
                b'A' => {}
                t => return Ok(t),
            }
        }
    }

    /// Takes the transaction status from a `ReadyForQuery` in `msg`.
    fn ready(&mut self) {
        if let Some(&s) = self.msg.first() {
            self.tx_status = s;
        }
    }

    /// Reads up to `ReadyForQuery`, keeping the first server error.
    fn drain(&mut self, mut err: Option<Error>) -> Result<(), Error> {
        loop {
            match self.recv()? {
                b'E' => {
                    if err.is_none() {
                        err = Some(parse_error(&self.msg).into());
                    }
                }
                b'Z' => {
                    self.ready();
                    return err.map_or(Ok(()), Err);
                }
                _ => {}
            }
        }
    }

    /// Reads up to `ReadyForQuery` after the server's error `e`, and returns it (or the
    /// connection's error).
    fn drain_err(&mut self, e: Error) -> Error {
        match self.drain(Some(e)) {
            Err(e) => e,
            Ok(()) => Error::Closed,
        }
    }

    /// Breaks the connection for a malformed message.
    fn proto_err(&mut self, what: &str) -> Error {
        self.failed(Error::Protocol(format!("a malformed {what} message")))
    }

    /// Breaks the connection for a message out of place.
    fn unexpected(&mut self, t: u8, during: &str) -> Error {
        self.failed(Error::Protocol(format!(
            "an unexpected message {:?} during {during}",
            char::from(t)
        )))
    }

    /// Sends `sql` as a simple `Query` message.
    fn send_query(&mut self, sql: &str) -> Result<(), Error> {
        let i = self.begin(b'Q');
        self.wbuf.extend_from_slice(sql.as_bytes());
        self.wbuf.push(0);
        self.end(i)?;
        self.flush()
    }

    /// Sends a `CopyFail` with `reason`.
    fn send_copy_fail(&mut self, reason: &str) -> Result<(), Error> {
        let i = self.begin(b'f');
        self.wbuf.extend_from_slice(reason.as_bytes());
        self.wbuf.push(0);
        self.end(i)?;
        self.flush()
    }

    /// Breaks the connection's stream as a write the server never takes would (tests).
    #[cfg(test)]
    fn kill(&self) {
        self.tr.io().stream().close();
    }
}

/// Asks for TLS with `SSLRequest` and makes it over `io`, each wait within `deadline`.
fn start_tls(
    mut io: Io,
    cfg: &Config,
    addr: &str,
    deadline: Instant,
) -> Result<(Transport, TlsInfo), Error> {
    let wait = |io: &mut Io| -> Result<(), Error> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::Timeout);
        }
        io.set_timeout(left.min(cfg.timeout));
        Ok(())
    };
    let mut req = [0u8; 8];
    req[..4].copy_from_slice(&8u32.to_be_bytes());
    req[4..].copy_from_slice(&SSL_REQUEST_CODE.to_be_bytes());
    wait(&mut io)?;
    io.write_all(&req).map_err(|e| io_err(&e))?;
    // One byte, nothing past it: what follows is the server's TLS.
    let mut ans = [0u8; 1];
    wait(&mut io)?;
    match io.read(&mut ans) {
        Ok(0) => return Err(Error::UnexpectedEof),
        Ok(_) => {}
        Err(e) => return Err(io_err(&e)),
    }
    if ans != *b"S" {
        return Err(Error::TlsRefused);
    }
    let name = if cfg.tls.server_name.is_empty() {
        akit_sync_net::host_port(addr)
            .map(|(h, _)| h)
            .unwrap_or_default()
    } else {
        cfg.tls.server_name.clone()
    };
    let roots = match &cfg.tls.roots {
        Some(r) => r.clone(),
        None if cfg.ssl_mode == SslMode::Require => RootCerts::empty(),
        None => RootCerts::system().map_err(|e| Error::Tls(format!("the system's CAs: {e}")))?,
    };
    let mut b = ClientConfig::builder().roots(roots.clone());
    if let Some((chain, key)) = &cfg.tls.client_cert {
        b = b.client_cert(chain.clone(), key.clone());
    }
    if matches!(cfg.ssl_mode, SslMode::Require | SslMode::VerifyCa) {
        // verify-ca's chain is checked below, without the name.
        b = b.insecure_skip_verify();
    }
    let tc = b.build().map_err(|e| Error::Tls(e.to_string()))?;
    wait(&mut io)?;
    let mut t = BlockingTls::client(&tc, &name, io).map_err(|e| Error::Tls(e.to_string()))?;
    t.handshake().map_err(|e| match io_err(&e) {
        Error::Broken(why) => Error::Tls(why),
        other => other,
    })?;
    let info = t.info();
    if cfg.ssl_mode == SslMode::VerifyCa {
        verify_ca(&roots, &info.peer_certificates)?;
    }
    Ok((Transport::Tls(Box::new(t)), info))
}

/// verify-ca: the server's chain checked against `roots`, its name not.
fn verify_ca(roots: &RootCerts, chain: &[Vec<u8>]) -> Result<(), Error> {
    let bad = |e: akio_x509::Error| Error::Tls(format!("the server's certificate: {e:?}"));
    let mut certs = Vec::with_capacity(chain.len());
    for der in chain {
        certs.push(akio_x509::Certificate::from_der(der.clone()).map_err(bad)?);
    }
    let Some((leaf, rest)) = certs.split_first() else {
        return Err(Error::Tls("the server sent no certificate".into()));
    };
    akio_x509::Verifier::new(roots.store())
        .usage(akio_x509::Usage::ServerAuth)
        .verify(leaf, rest, None)
        .map(|_| ())
        .map_err(bad)
}

/// Sends a `CancelRequest` for the backend `pid` with `secret` to `addr`, and waits for the
/// server to close it, within [`CANCEL_TIMEOUT`].
fn send_cancel(net: &Net, addr: &str, pid: u32, secret: u32) {
    let ctx = Ctx::new();
    let now = Instant::now();
    let deadline = now.checked_add(CANCEL_TIMEOUT).unwrap_or(now);
    let d = Dial {
        address: addr.to_owned(),
        connect_timeout: CANCEL_TIMEOUT,
        ..Dial::default()
    };
    let Ok(s) = Stream::dial(net, &d, &ctx, deadline) else {
        return;
    };
    let mut io = s.into_io(&ctx, CANCEL_TIMEOUT);
    let mut b = Vec::with_capacity(16);
    for v in [16, CANCEL_CODE, pid, secret] {
        b.extend_from_slice(&u32::to_be_bytes(v));
    }
    if io.write_all(&b).is_err() {
        return;
    }
    let mut sink = [0u8; 64];
    while Instant::now() < deadline {
        match io.read(&mut sink) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

/// `server_version` as a number: the leading digits of the major and the minor version.
fn server_version(v: &str) -> u32 {
    let v = v.find([' ', '(']).map_or(v, |i| v.get(..i).unwrap_or(v));
    // The leading digits of each part: "18beta1" is 18, "17.2" is 17 and 2.
    let digits = |s: &str| -> u32 {
        let mut n: u32 = 0;
        for c in s.bytes().take_while(u8::is_ascii_digit) {
            n = n
                .saturating_mul(10)
                .saturating_add(u32::from(c.wrapping_sub(b'0')));
        }
        n
    };
    let (major, minor) = v.split_once('.').unwrap_or((v, ""));
    let ma = digits(major);
    if ma < 10 {
        // Before 10 the numbering was different; the sync role needs 13 and later.
        return 0;
    }
    ma.saturating_mul(10_000).saturating_add(digits(minor))
}

/// An `ErrorResponse` or `NoticeResponse` body.
fn parse_error(mut b: &[u8]) -> ServerError {
    let mut e = ServerError::default();
    while let Some((&f, rest)) = b.split_first() {
        if f == 0 {
            break;
        }
        let mut r = Rd(rest);
        let Some(v) = r.cstr() else {
            break;
        };
        b = r.0;
        let v = lossy(v);
        match f {
            b'V' => e.severity = v,
            b'S' => {
                if e.severity.is_empty() {
                    e.severity = v;
                }
            }
            b'C' => e.code = v,
            b'M' => e.message = v,
            b'D' => e.detail = v,
            b'H' => e.hint = v,
            b'P' => e.position = v,
            b'W' => e.where_ = v,
            b's' => e.schema = v,
            b't' => e.table = v,
            b'c' => e.column = v,
            b'd' => e.data_type = v,
            b'n' => e.constraint = v,
            _ => {}
        }
    }
    e
}

/// Text from the server, which sends UTF-8 (`client_encoding` is): anything else replaced.
fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Reads a message's body: big-endian numbers and C strings, `None` past its end.
#[derive(Debug, Clone, Copy)]
struct Rd<'a>(&'a [u8]);

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }

    fn arr<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N).and_then(|b| b.try_into().ok())
    }

    fn u8(&mut self) -> Option<u8> {
        self.arr::<1>().map(|[b]| b)
    }

    fn u16(&mut self) -> Option<u16> {
        self.arr().map(u16::from_be_bytes)
    }

    fn i16(&mut self) -> Option<i16> {
        self.arr().map(i16::from_be_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.arr().map(u32::from_be_bytes)
    }

    fn i32(&mut self) -> Option<i32> {
        self.arr().map(i32::from_be_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.arr().map(u64::from_be_bytes)
    }

    fn i64(&mut self) -> Option<i64> {
        self.arr().map(i64::from_be_bytes)
    }

    /// A string up to its NUL, which is skipped.
    fn cstr(&mut self) -> Option<&'a [u8]> {
        let i = self.0.iter().position(|&b| b == 0)?;
        let s = self.take(i)?;
        self.take(1)?;
        Some(s)
    }
}

/// Quotes a name for SQL: `"a""b"`.
#[must_use]
pub fn quote_identifier(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Quotes a string for SQL as a standard-conforming literal, with `E''` when it has a
/// backslash.
#[must_use]
pub fn quote_literal(s: &str) -> String {
    let q = format!("'{}'", s.replace('\'', "''"));
    if s.contains('\\') {
        format!("E{}", q.replace('\\', "\\\\"))
    } else {
        q
    }
}
