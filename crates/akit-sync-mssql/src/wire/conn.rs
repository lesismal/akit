//! The connection (fit's `conn.go` and the network half of `packet.go`): dialling, the
//! pre-login and its encryption, the login, and the packets of the calls read and written
//! within their deadlines.
//!
//! A [`Conn`] is used by one thread, a pipeline's: it reads and writes with
//! [`akit_sync_net`]'s [`Io`], whose waits are the caller's, never an I/O thread's (rule 1).
//!
//! Cancellation (fit's I215 decision 9): a call whose context has ended when the client is
//! about to wait for the server sends an attention, and reads its answer within
//! [`Config::attention_timeout`]; the connection goes on. A context that ends *during* a wait
//! wakes it through the stream's [`Interrupter`], hooked to the call's context
//! ([`Ctx::on_cancel`]): the wait ends with the connection open (an I/O error `WouldBlock`
//! carrying [`NetError::Interrupted`]), and the client sends its attention the same way. The
//! connection's [`Io`] runs under a context of its own that never ends, so that no call's end
//! closes it. [`Rows::close`](super::Rows::close) cancels the rest of an answer by an attention
//! too. A context that ends between two packets of a request closes the connection: a message
//! cannot be cut short.
//!
//! Encryption `on` (TDS 7.x) runs TLS 1.2's handshake ([`BlockingTls`]) over [`Link`], which
//! carries its records in PRELOGIN packets of 4096 bytes, then gets out of the way: TDS goes
//! over the TLS stream, a packet a record. `strict` (TDS 8) is TLS from the first byte, akio's, dialled with the
//! ALPN protocol `tds/8.0` ([`Dial::tls`]). `off` is no TLS.

use std::fmt;
use std::io::{self, ErrorKind, Read, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use akio::tls::{BlockingTls, Certificate, ClientConfig, PrivateKey, RootCerts};
use akit_sync::Ctx;
use akit_sync_net::{Dial, Interrupter, Io, Net, NetError, Stream, TlsFiles, host_port, net_error};

use super::login::{Login7, login7};
use super::packet::{
    self, DEFAULT_PACKET_SIZE, MAX_PACKET_SIZE, MIN_PACKET_SIZE, MessageWriter, PKT_LOGIN7,
    PKT_PRELOGIN, PKT_SSPI, next_packet,
};
use super::prelogin::{self, Encrypt};
use super::tokens::{Decoder, EnvChange, ServerError, Token};
use super::types::{Collation, Column};
use super::value::Value;
use super::{Error, malformed, refused};

/// SQL Server's port, when the address names none.
pub const DEFAULT_PORT: u16 = 1433;
/// The default [`Config::timeout`].
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// The default [`Config::max_value_bytes`]: 64 MiB.
pub const DEFAULT_MAX_VALUE_BYTES: usize = 64 << 20;
/// The default [`Config::attention_timeout`].
pub const DEFAULT_ATTENTION_TIMEOUT: Duration = Duration::from_secs(10);

/// The packet size of the pre-login, and of the TLS handshake carried in its packets.
const PRELOGIN_PACKET_SIZE: usize = 4096;
/// The bytes read from the transport at a time.
const READ_CHUNK: usize = 32 << 10;
/// A token's bytes past [`Config::max_value_bytes`] the client still buffers: the rest of its
/// row, its type's header.
const TOKEN_SLACK: usize = 64 << 10;

/// Integrated (Windows) authentication: the security tokens of TDS's SSPI exchange, in LOGIN7
/// and its SSPI messages: [`Ntlm`](super::Ntlm)'s, or Kerberos's in SPNEGO.
pub trait Sspi: Send {
    /// The first token, which LOGIN7 carries, for the service `spn`.
    ///
    /// # Errors
    ///
    /// Why there is none.
    fn start(&mut self, ctx: &Ctx, spn: &str) -> Result<Vec<u8>, String>;

    /// The answer to the server's token `input`, `None` when there is none to send.
    ///
    /// # Errors
    ///
    /// The server's token refused.
    fn next(&mut self, ctx: &Ctx, input: &[u8]) -> Result<Option<Vec<u8>>, String>;
}

/// Makes a login's [`Sspi`].
pub type SspiFactory = Arc<dyn Fn() -> Box<dyn Sspi> + Send + Sync>;
/// Gets an access token for Microsoft Entra ID.
pub type AccessToken = Arc<dyn Fn(&Ctx) -> Result<String, String> + Send + Sync>;
/// Takes the server's informational messages.
pub type OnInfo = Arc<dyn Fn(&ServerError) + Send + Sync>;

/// What a connection needs (fit's `Config`). The zero values are the defaults.
#[derive(Clone, Default)]
pub struct Config {
    /// The server's host and port; the port is 1433 when it names none.
    pub address: String,
    /// The login's user (SQL authentication).
    pub user: String,
    /// Its password.
    pub password: String,
    /// The session's initial database; the login's default when empty.
    pub database: String,
    /// The program name the server shows; `akit` when empty.
    pub app_name: String,
    /// The encryption: `on` (the default), `strict` or `off`.
    pub encrypt: Encrypt,
    /// The name the server's certificate is checked for, and LOGIN7's server name: the
    /// address's host when empty.
    pub server_name: String,
    /// The TLS files: the CAs the server's certificate is verified with (the system's when
    /// empty), and a client certificate.
    pub tls: TlsFiles,
    /// Bounds connecting and logging in together, each wait for the server's next bytes within
    /// a call, and each write; 60 s when zero. A call's whole length is its context's.
    pub timeout: Duration,
    /// How long the server's answer to an attention is waited for before the connection is
    /// closed; 10 s when zero.
    pub attention_timeout: Duration,
    /// The packet size asked for, from 512 to 32767; 4096 when zero.
    pub packet_size: usize,
    /// Bounds one value read (a PLP stream, a text) and one row, and a whole pre-login answer;
    /// 64 MiB when zero.
    pub max_value_bytes: usize,
    /// Takes each informational message (PRINT, RAISERROR below class 11, "changed database
    /// context").
    pub on_info: Option<OnInfo>,
    /// Logs in with Microsoft Entra ID in place of the user and password: the access token it
    /// returns goes in LOGIN7's FEDAUTH feature extension ([`EntraClient`](super::entra::EntraClient)'s,
    /// or one read from the environment or a file).
    pub access_token: Option<AccessToken>,
    /// Logs in with integrated authentication in place of the user and password (NTLM, or
    /// Kerberos).
    pub sspi: Option<SspiFactory>,
    /// The service principal name SSPI authenticates to; `MSSQLSvc/host:port` of the address
    /// when empty.
    pub spn: String,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("address", &self.address)
            .field("user", &self.user)
            .field("database", &self.database)
            .field("app_name", &self.app_name)
            .field("encrypt", &self.encrypt)
            .field("server_name", &self.server_name)
            .field("tls", &self.tls)
            .field("timeout", &self.timeout)
            .field("attention_timeout", &self.attention_timeout)
            .field("packet_size", &self.packet_size)
            .field("max_value_bytes", &self.max_value_bytes)
            .field("access_token", &self.access_token.is_some())
            .field("sspi", &self.sspi.is_some())
            .field("spn", &self.spn)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// The config with its defaults filled in, checked.
    fn normalized(&self) -> Result<Config, Error> {
        let mut c = self.clone();
        if c.timeout.is_zero() {
            c.timeout = DEFAULT_TIMEOUT;
        }
        if c.attention_timeout.is_zero() {
            c.attention_timeout = DEFAULT_ATTENTION_TIMEOUT;
        }
        if c.max_value_bytes == 0 {
            c.max_value_bytes = DEFAULT_MAX_VALUE_BYTES;
        }
        if c.packet_size == 0 {
            c.packet_size = DEFAULT_PACKET_SIZE;
        }
        if !(MIN_PACKET_SIZE..=MAX_PACKET_SIZE).contains(&c.packet_size) {
            return Err(refused(format!(
                "a packet size of {} is not from {MIN_PACKET_SIZE} to {MAX_PACKET_SIZE}",
                c.packet_size
            )));
        }
        if c.app_name.is_empty() {
            "akit".clone_into(&mut c.app_name);
        }
        if c.access_token.is_some() && c.sspi.is_some() {
            return Err(refused("an access token and SSPI at once"));
        }
        if c.access_token.is_some() && c.encrypt == Encrypt::Off {
            return Err(refused(
                "an access token needs encrypt on or strict: it would go in clear",
            ));
        }
        if host_port(&c.address).is_err() || bare_ipv6(&c.address) {
            c.address = if c.address.contains(':') {
                format!("[{}]:{DEFAULT_PORT}", c.address)
            } else {
                format!("{}:{DEFAULT_PORT}", c.address)
            };
        }
        Ok(c)
    }
}

/// Whether `a` is an IPv6 address without brackets or a port, which [`host_port`] would split
/// at its last colon.
fn bare_ipv6(a: &str) -> bool {
    !a.starts_with('[') && a.matches(':').count() > 1
}

/// A TLS client configuration of `files`, read now: TLS 1.2 only when `tls12` (TDS 7.x's
/// pre-login speaks no other), the ALPN protocol `alpn` when given.
fn client_config(files: &TlsFiles, alpn: Option<&str>, tls12: bool) -> Result<ClientConfig, Error> {
    let tls = |e: String| Error::Broken(format!("mssql: TLS: {e}"));
    let read = |path: &str| std::fs::read(path).map_err(|e| tls(format!("{path}: {e}")));
    let roots = if files.ca_file.is_empty() {
        RootCerts::system().map_err(|e| tls(format!("the system's CAs: {e}")))?
    } else {
        let pem = read(&files.ca_file)?;
        let mut r = RootCerts::empty();
        if !matches!(r.add_pem(&pem), Ok(n) if n > 0) {
            return Err(tls(format!("{} holds no PEM certificate", files.ca_file)));
        }
        r
    };
    let mut b = ClientConfig::builder().roots(roots).tls12_only(tls12);
    if let Some(p) = alpn {
        b = b.alpn([p]);
    }
    if !files.cert_file.is_empty() {
        let (cert, key) = (&files.cert_file, &files.key_file);
        let chain = Certificate::from_pem(&read(cert)?).map_err(|e| tls(format!("{cert}: {e}")))?;
        if chain.is_empty() {
            return Err(tls(format!("{cert} holds no PEM certificate")));
        }
        let k = PrivateKey::from_pem(&read(key)?).map_err(|e| tls(format!("{key}: {e}")))?;
        b = b.client_cert(chain, k);
    }
    b.build().map_err(|e| tls(e.to_string()))
}

/// What the connection and its [`Link`] share: how long the link's next wait may be.
#[derive(Debug)]
struct Ctl {
    wait: Duration,
}

fn ctl(c: &Mutex<Ctl>) -> std::sync::MutexGuard<'_, Ctl> {
    c.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The connection's bytes: the stream as [`Io`], each wait bounded by the connection's, and
/// while TLS's handshake runs inside the pre-login, its records framed in PRELOGIN packets
/// (fit's `handshakeConn`).
struct Link {
    io: Io,
    ctl: Arc<Mutex<Ctl>>,
    /// It frames what passes in PRELOGIN packets: TLS's handshake runs.
    framing: bool,
    /// A packet read in part, while framing.
    raw: Vec<u8>,
    /// The body of the packet read last, `pos` of it handed out.
    body: Vec<u8>,
    pos: usize,
}

impl Link {
    /// Whether it frames, its next wait bounded as the connection says.
    fn framing(&mut self) -> bool {
        let wait = ctl(&self.ctl).wait;
        self.io.set_timeout(wait);
        self.framing
    }
}

impl Read for Link {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.framing() {
            return self.io.read(buf);
        }
        while self.pos >= self.body.len() {
            match next_packet(&self.raw) {
                Ok(p) => {
                    let n = p.size();
                    self.body.clear();
                    self.body.extend_from_slice(p.body);
                    self.pos = 0;
                    self.raw.drain(..n.min(self.raw.len()));
                }
                Err(Error::NeedMore { .. }) => {
                    let mut chunk = [0u8; 4096];
                    let n = self.io.read(&mut chunk)?;
                    if n == 0 {
                        return Ok(0);
                    }
                    self.raw
                        .extend_from_slice(chunk.get(..n).unwrap_or_default());
                }
                Err(e) => return Err(io::Error::new(ErrorKind::InvalidData, e.to_string())),
            }
        }
        let rest = self.body.get(self.pos..).unwrap_or_default();
        let n = rest.len().min(buf.len());
        if let (Some(d), Some(s)) = (buf.get_mut(..n), rest.get(..n)) {
            d.copy_from_slice(s);
        }
        self.pos = self.pos.saturating_add(n);
        Ok(n)
    }
}

impl Write for Link {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !self.framing() {
            return self.io.write(buf);
        }
        // An Io write queues all it is given, or fails.
        let msg = packet::message(PKT_PRELOGIN, buf, PRELOGIN_PACKET_SIZE);
        self.io.write(&msg)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.io.flush()
    }
}

/// The connection's transport: in clear (or akio's TLS, `strict`), or TLS of the client's
/// own over the link (`on`).
enum Transport {
    Plain(Link),
    Tls(Box<BlockingTls<Link>>),
}

impl Read for Transport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Transport::Plain(l) => l.read(buf),
            Transport::Tls(t) => t.read(buf),
        }
    }
}

impl Write for Transport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Transport::Plain(l) => l.write(buf),
            Transport::Tls(t) => t.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Transport::Plain(l) => l.flush(),
            Transport::Tls(t) => t.flush(),
        }
    }
}

/// What ends a wait for the server besides its deadline.
#[derive(Clone, Copy)]
pub(crate) enum Watch<'a> {
    /// Nothing: an attention's answer, read after the call's context ended.
    None,
    /// The login's context: its end fails the dial.
    Login(&'a Ctx),
    /// A call's context: its end sends an attention, once.
    Call(&'a Ctx),
}

/// What a token said, as the calls take it.
#[derive(Debug)]
pub(crate) enum Step {
    /// A result set's columns, `None` for a COLMETADATA of none.
    Columns(Option<Vec<Column>>),
    /// A row.
    Row(Vec<Value>),
    /// A DONE, DONEPROC or DONEINPROC.
    Done,
    /// Anything else.
    Other,
}

/// One request's answer, read token after token (fit's `response`).
#[derive(Debug, Default)]
pub(crate) struct Answer {
    pub(crate) errs: Vec<ServerError>,
    /// The rows the statements changed.
    pub(crate) affected: u64,
    /// A procedure's return status.
    pub(crate) status: Option<i32>,
    /// The output parameters, by name.
    pub(crate) outputs: Vec<(String, Value)>,
    /// The answer's last DONE was read.
    pub(crate) last: bool,
    /// A DONE acknowledged an attention.
    pub(crate) attn_acked: bool,
    /// Its message was begun.
    pub(crate) begun: bool,
    /// The login's: a LOGINACK came.
    pub(crate) login_ack: bool,
    /// The login's: the server's SSPI token.
    pub(crate) sspi: Option<Vec<u8>>,
    /// SSPI tokens are the login's only.
    pub(crate) login: bool,
}

impl Answer {
    /// The answer's error: its first server error, the others after it.
    pub(crate) fn error(&self) -> Option<Error> {
        server_error(&self.errs, self.login)
    }
}

fn server_error(errs: &[ServerError], login: bool) -> Option<Error> {
    let (first, more) = errs.split_first()?;
    Some(Error::Server {
        error: first.clone(),
        more: more.to_vec(),
        login,
    })
}

/// A call under way: its context, whose end wakes the connection's waits, and whether the
/// caller cancelled the rest of its answer ([`Rows::close`](super::Rows::close)).
#[derive(Debug)]
pub(crate) struct Call {
    pub(crate) ctx: Ctx,
    key: Option<u64>,
    pub(crate) cancel: bool,
    ended: bool,
}

/// One connection to a server (fit's `Conn`): blocking, used by one thread, one request at a
/// time. Its calls take a context: when it ends during a call, the client sends an attention,
/// which the server answers by cancelling the request; the call returns
/// [`Error::Cancelled`] and the connection stays usable. A server that answers neither within
/// the timeouts has the connection closed. Server errors leave it usable unless their class
/// is 20 or above.
pub struct Conn {
    pub(crate) cfg: Config,
    address: String,
    io: Option<Transport>,
    ctl: Arc<Mutex<Ctl>>,
    /// Ends the stream's wait under way without closing it: a call's context's end.
    interrupter: Interrupter,
    tls: bool,
    /// Bytes read, not yet a whole packet.
    rbuf: Vec<u8>,
    /// The message's payload read, `pos` of it decoded; `open` while more packets of it come.
    msg: Vec<u8>,
    pos: usize,
    open: bool,
    decoder: Decoder,
    pub(crate) packet_size: usize,
    /// The transaction descriptor, from the server's ENVCHANGE; zeros outside a transaction.
    pub(crate) tx: [u8; 8],
    pub(crate) collation: Collation,
    database: String,
    version: u32,
    fed_auth_echo: bool,
    nonce: Option<[u8; 32]>,
    /// The server a routing ENVCHANGE sends the client on to.
    route: Option<String>,
    /// When an attention was sent whose answer is not read.
    attn_at: Option<Instant>,
    /// The login's deadline, while it runs.
    until: Option<Instant>,
    pub(crate) broken: Option<Error>,
    closed: bool,
}

impl fmt::Debug for Conn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conn")
            .field("address", &self.address)
            .field("tls", &self.tls)
            .field("database", &self.database)
            .field("packet_size", &self.packet_size)
            .field("in_transaction", &self.in_transaction())
            .field("broken", &self.broken)
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

impl Conn {
    /// Connects to `cfg.address` with `net`'s engine, negotiates encryption and logs in,
    /// within `cfg.timeout` in all, or until `ctx` ends. Azure's routing is followed once:
    /// the connection is made again to the server it names.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a config out of its bounds or an encryption the server's answer
    /// does not allow, [`Error::Server`] for a login refused, [`Error::Broken`] for a server
    /// that cannot be reached, a TLS handshake that fails, or bytes out of the protocol,
    /// [`Error::Cancelled`] when `ctx` ends.
    pub fn dial(net: &Net, cfg: &Config, ctx: &Ctx) -> Result<Conn, Error> {
        let cfg = cfg.normalized()?;
        let c = Conn::dial_once(net, &cfg, ctx)?;
        match c.route.clone() {
            // Azure SQL's gateway sends the client on to the server that holds the database,
            // once; the certificate and the SPN are the new host's unless the config names
            // them.
            Some(route) => {
                drop(c);
                let mut to = cfg;
                to.address = route;
                let mut c = Conn::dial_once(net, &to, ctx)?;
                c.route = None;
                Ok(c)
            }
            None => Ok(c),
        }
    }

    fn dial_once(net: &Net, cfg: &Config, ctx: &Ctx) -> Result<Conn, Error> {
        if ctx.is_done() {
            return Err(cancelled("connecting"));
        }
        let deadline = Instant::now()
            .checked_add(cfg.timeout)
            .unwrap_or_else(Instant::now);
        let (host, port) = host_port(&cfg.address).map_err(refused)?;
        let server_name = if cfg.server_name.is_empty() {
            host.clone()
        } else {
            cfg.server_name.clone()
        };
        let strict = cfg.encrypt == Encrypt::Strict;
        let d = Dial {
            address: cfg.address.clone(),
            tls: if strict {
                Some(client_config(&cfg.tls, Some("tds/8.0"), false)?)
            } else {
                None
            },
            server_name: server_name.clone(),
            connect_timeout: cfg.timeout,
            ..Dial::default()
        };
        let what = if strict { " (TLS, strict)" } else { "" };
        let stream = Stream::dial(net, &d, ctx, deadline).map_err(|e| match e {
            NetError::Stopped => cancelled("connecting"),
            e => Error::Broken(format!("mssql: connecting to {}{what}: {e}", cfg.address)),
        })?;
        let ctl = Arc::new(Mutex::new(Ctl { wait: cfg.timeout }));
        // A context of the connection's own, never ended: the calls' end their waits through
        // the interrupter, which leaves the connection open.
        let io = stream.into_io(&Ctx::new(), cfg.timeout);
        let interrupter = io.interrupter();
        let mut c = Conn {
            cfg: cfg.clone(),
            address: cfg.address.clone(),
            io: Some(Transport::Plain(Link {
                io,
                ctl: Arc::clone(&ctl),
                framing: false,
                raw: Vec::new(),
                body: Vec::new(),
                pos: 0,
            })),
            ctl,
            interrupter: interrupter.clone(),
            tls: strict,
            rbuf: Vec::new(),
            msg: Vec::new(),
            pos: 0,
            open: false,
            decoder: Decoder::new(cfg.max_value_bytes),
            packet_size: DEFAULT_PACKET_SIZE,
            tx: [0; 8],
            collation: Collation::default(),
            database: String::new(),
            version: 0,
            fed_auth_echo: false,
            nonce: None,
            route: None,
            attn_at: None,
            until: Some(deadline),
            broken: None,
            closed: false,
        };
        let key = ctx.on_cancel(move || interrupter.interrupt());
        let r = c.handshake(ctx, &host, port, &server_name);
        if let Some(k) = key {
            ctx.forget(k);
        }
        r?;
        c.until = None;
        Ok(c)
    }

    /// Negotiates encryption and logs in.
    fn handshake(
        &mut self,
        ctx: &Ctx,
        host: &str,
        port: u16,
        server_name: &str,
    ) -> Result<(), Error> {
        let pre = prelogin::request(
            self.cfg.encrypt,
            std::process::id(),
            self.cfg.access_token.is_some(),
        );
        self.write_message(PKT_PRELOGIN, &pre, None)?;
        let b = self.read_message(Watch::Login(ctx))?;
        let p = prelogin::parse(&b).map_err(|e| self.fail(e))?;
        self.version = p.version;
        self.fed_auth_echo = p.fed_auth_required;
        self.nonce = p.nonce;
        let inside = self
            .cfg
            .encrypt
            .negotiate(p.encryption)
            .map_err(|e| self.fail(e))?;
        if inside {
            self.start_tls(ctx, server_name)?;
        }
        self.login(ctx, host, port)
    }

    /// TLS 1.2 inside the pre-login's packets, then TDS over it.
    fn start_tls(&mut self, ctx: &Ctx, server_name: &str) -> Result<(), Error> {
        let cfg = client_config(&self.cfg.tls, None, true).map_err(|e| self.fail(e))?;
        let Some(Transport::Plain(mut link)) = self.io.take() else {
            return Err(self.fail(Error::Broken("mssql: TLS over TLS".to_owned())));
        };
        link.framing = true;
        self.set_wait();
        let tls_err = |e: io::Error| Error::Broken(format!("mssql: TLS: {e}"));
        let mut t =
            BlockingTls::client(&cfg, server_name, link).map_err(|e| self.fail(tls_err(e)))?;
        loop {
            match t.handshake() {
                Ok(()) => break,
                // Woken by the login's context's end (or a wake-up left from before): look.
                Err(e) if interrupted(&e) => {
                    if ctx.is_done() {
                        return Err(self.fail(cancelled("logging in")));
                    }
                    self.set_wait();
                }
                Err(e) => return Err(self.fail(tls_err(e))),
            }
        }
        // TDS goes over the TLS stream from now on, its records in clear on the link.
        t.get_mut().framing = false;
        self.io = Some(Transport::Tls(Box::new(t)));
        self.tls = true;
        Ok(())
    }

    /// Sends LOGIN7 and reads the answer up to its LOGINACK and DONE, going through SSPI's
    /// exchange when it is integrated authentication.
    fn login(&mut self, ctx: &Ctx, host: &str, port: u16) -> Result<(), Error> {
        let (mut user, mut password) = (self.cfg.user.clone(), self.cfg.password.clone());
        let mut token = None;
        let mut auth = None;
        let mut first = None;
        if let Some(get) = self.cfg.access_token.clone() {
            let t = get(ctx).map_err(|e| refused(format!("getting an access token: {e}")))?;
            if t.is_empty() {
                return Err(refused("the access token is empty"));
            }
            token = Some(t);
            (user, password) = (String::new(), String::new());
        } else if let Some(make) = self.cfg.sspi.clone() {
            let spn = if self.cfg.spn.is_empty() {
                format!("MSSQLSvc/{host}:{port}")
            } else {
                self.cfg.spn.clone()
            };
            let mut a = make();
            first = Some(
                a.start(ctx, &spn)
                    .map_err(|e| refused(format!("SSPI: {e}")))?,
            );
            auth = Some(a);
            (user, password) = (String::new(), String::new());
        }
        let hostname = super::ntlm::hostname();
        let msg = login7(&Login7 {
            hostname: &hostname,
            user: &user,
            password: &password,
            app_name: &self.cfg.app_name,
            server_name: host,
            database: &self.cfg.database,
            packet_size: u32::try_from(self.cfg.packet_size).unwrap_or(4096),
            client_pid: std::process::id(),
            sspi: first.as_deref(),
            access_token: token.as_deref(),
            fed_auth_echo: self.fed_auth_echo,
            nonce: self.nonce.as_ref().map(<[u8; 32]>::as_slice),
        })?;
        self.write_message(PKT_LOGIN7, &msg, None)?;
        loop {
            let mut a = Answer {
                login: true,
                ..Answer::default()
            };
            // An answer that needs SSPI's next token ends with its SSPI token, without a DONE.
            while !a.last && !(a.begun && !self.open && self.pos >= self.msg.len()) {
                self.step(&mut a, Watch::Login(ctx))?;
            }
            if let Some(e) = a.error() {
                return Err(e);
            }
            if let Some(input) = a.sspi.take() {
                let Some(auth) = auth.as_mut() else {
                    return Err(self.fail(malformed(
                        "the server sent an SSPI token to a login without SSPI",
                    )));
                };
                let out = auth
                    .next(ctx, &input)
                    .map_err(|e| self.fail(refused(format!("SSPI: {e}"))))?;
                if !a.last {
                    // A mechanism done with its side (Kerberos once it has checked the AP-REP)
                    // has nothing to send: the server goes on by itself to its LOGINACK or its
                    // refusal, and may close the connection after it, so a message sent for
                    // nothing could fail the login in place of the server's answer.
                    if let Some(out) = out.filter(|o| !o.is_empty()) {
                        self.write_message(PKT_SSPI, &out, None)?;
                    }
                    continue;
                }
            }
            if !a.last {
                return Err(self.fail(malformed("the server's login answer ended without a DONE")));
            }
            if !a.login_ack {
                return Err(self.fail(malformed(
                    "the server answered the login without a LOGINACK",
                )));
            }
            return Ok(());
        }
    }

    /// Closes the connection; the calls after it fail with [`Error::Closed`].
    pub fn close(&mut self) {
        self.closed = true;
        self.io = None;
    }

    /// Why the connection broke, `None` while it works.
    #[must_use]
    pub fn err(&self) -> Option<&Error> {
        self.broken.as_ref()
    }

    /// The session's current database.
    #[must_use]
    pub fn database(&self) -> &str {
        &self.database
    }

    /// The server's version, as major.minor.build.
    #[must_use]
    pub fn server_version(&self) -> String {
        prelogin::version_text(self.version)
    }

    /// The database's default collation, which varchar parameters are sent in.
    #[must_use]
    pub fn collation(&self) -> Collation {
        self.collation
    }

    /// Whether the connection is encrypted (`on` or `strict`).
    #[must_use]
    pub fn tls(&self) -> bool {
        self.tls
    }

    /// The packet size the server set.
    #[must_use]
    pub fn packet_size(&self) -> usize {
        self.packet_size
    }

    /// The address the connection was made to (the routed server's, after a routing).
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Whether the session is in a transaction the client began.
    #[must_use]
    pub fn in_transaction(&self) -> bool {
        self.tx != [0; 8]
    }

    /// Why the connection cannot take a call, if it cannot.
    pub(crate) fn usable(&self) -> Result<(), Error> {
        if let Some(b) = &self.broken {
            return Err(b.clone());
        }
        if self.closed || self.io.is_none() {
            return Err(Error::Closed);
        }
        Ok(())
    }

    /// Marks the connection broken by `e`, closing it, and returns `e`.
    pub(crate) fn fail(&mut self, e: Error) -> Error {
        if self.broken.is_none() {
            self.broken = Some(e.clone());
        }
        self.io = None;
        e
    }

    /// Starts a call: `ctx`'s end wakes the connection's waits from now on, until
    /// [`end`](Conn::end), which takes the hook back.
    pub(crate) fn begin_call(&mut self, ctx: &Ctx) -> Call {
        self.attn_at = None;
        let i = self.interrupter.clone();
        let key = ctx.on_cancel(move || i.interrupt());
        Call {
            ctx: ctx.clone(),
            key,
            cancel: false,
            ended: false,
        }
    }

    /// Sends a request of type `ty`, `payload` its body, as a call under `ctx`.
    pub(crate) fn request(&mut self, ctx: &Ctx, ty: u8, payload: &[u8]) -> Result<Call, Error> {
        self.usable()?;
        if ctx.is_done() {
            return Err(cancelled("the call"));
        }
        let mut call = self.begin_call(ctx);
        if let Err(e) = self.write_message(ty, payload, Some(ctx)) {
            call.ended = true;
            if let Some(k) = call.key.take() {
                ctx.forget(k);
            }
            return Err(e);
        }
        Ok(call)
    }

    /// Ends a call: an attention sent is read to its acknowledgement, after which the call's
    /// error is the context's (or none, for a cancellation of the caller's own). `err` is the
    /// answer's, so far.
    pub(crate) fn end(
        &mut self,
        call: &mut Call,
        ans: &mut Answer,
        err: Option<Error>,
    ) -> Result<(), Error> {
        if !call.ended {
            call.ended = true;
            if let Some(k) = call.key.take() {
                call.ctx.forget(k);
            }
            if self.attn_at.is_some() {
                return self.end_attention(call, ans);
            }
        }
        match err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn end_attention(&mut self, call: &Call, ans: &mut Answer) -> Result<(), Error> {
        let mut rerr = None;
        while !ans.attn_acked && self.broken.is_none() {
            if ans.last {
                // The answer ended before the attention's: it comes in a message of its own.
                ans.last = false;
                ans.begun = false;
            }
            if let Err(e) = self.step(ans, Watch::None) {
                rerr = Some(e);
                break;
            }
        }
        self.attn_at = None;
        if rerr.is_none() {
            rerr.clone_from(&self.broken);
        }
        if let Some(e) = rerr {
            self.fail(e.clone());
            if call.cancel {
                return Err(e);
            }
            return Err(Error::Cancelled(format!(
                "mssql: the call was cancelled (and the server did not answer the attention: {e})"
            )));
        }
        if call.cancel {
            Ok(())
        } else {
            Err(cancelled("the call"))
        }
    }

    /// Asks the server to cancel the request under way, once a call.
    pub(crate) fn attention(&mut self) {
        if self.attn_at.is_some() || self.broken.is_some() {
            return;
        }
        self.attn_at = Some(Instant::now());
        self.set_wait();
        let r = match self.io.as_mut() {
            Some(io) => io.write_all(&packet::attention()),
            None => return,
        };
        if let Err(e) = r {
            self.fail(Error::Broken(format!("mssql: writing to the server: {e}")));
        }
    }

    /// The next wait's bound: the login's deadline, an attention's, or the timeout.
    fn set_wait(&self) {
        let now = Instant::now();
        let wait = if let Some(u) = self.until {
            u.saturating_duration_since(now)
        } else if let Some(at) = self.attn_at {
            at.checked_add(self.cfg.attention_timeout)
                .map_or(Duration::ZERO, |u| u.saturating_duration_since(now))
        } else {
            self.cfg.timeout
        };
        // A wait of zero would not wait at all: the least is a millisecond, then a timeout.
        ctl(&self.ctl).wait = wait.max(Duration::from_millis(1));
    }

    /// Writes a whole message of type `ty`: packets of the connection's size. With `ctx`, its
    /// end between two packets closes the connection, as a message cannot be cut short; before
    /// the first, nothing is sent.
    pub(crate) fn write_message(
        &mut self,
        ty: u8,
        payload: &[u8],
        ctx: Option<&Ctx>,
    ) -> Result<(), Error> {
        let size = if ty == PKT_PRELOGIN {
            PRELOGIN_PACKET_SIZE
        } else {
            self.packet_size
        };
        let mut w = MessageWriter::new(ty, size);
        let mut out = Vec::with_capacity(payload.len().saturating_add(64));
        w.write(payload, &mut out);
        w.finish(&mut out);
        self.write_packets(&out, ctx, true)
    }

    /// Writes `out`, whole packets, each with one write (TLS's one record a packet). `first`
    /// says they begin their message.
    pub(crate) fn write_packets(
        &mut self,
        out: &[u8],
        ctx: Option<&Ctx>,
        first: bool,
    ) -> Result<(), Error> {
        let mut rest = out;
        let mut first = first;
        while !rest.is_empty() {
            let n = match next_packet(rest) {
                Ok(p) => p.size(),
                Err(_) => rest.len(),
            };
            if let Some(c) = ctx {
                if c.is_done() {
                    if first {
                        return Err(cancelled("the call"));
                    }
                    return Err(self.fail(Error::Cancelled(
                        "mssql: a request cut short by the end of its call, the connection closed"
                            .to_owned(),
                    )));
                }
            }
            let (pkt, after) = rest.split_at(n.min(rest.len()));
            self.usable()?;
            self.set_wait();
            // An interrupt ends a write's wait for its bytes to drain, which are queued: the
            // context is looked at before the next packet.
            let r = match self.io.as_mut() {
                Some(io) => io.write_all(pkt).and_then(|()| io.flush()),
                None => Err(io::Error::new(ErrorKind::NotConnected, "closed")),
            };
            if let Err(e) = r {
                return Err(self.fail(Error::Broken(format!("mssql: writing to the server: {e}"))));
            }
            first = false;
            rest = after;
        }
        Ok(())
    }

    /// Reads more bytes into `rbuf`. `watch`'s context ending wakes the wait: the login fails,
    /// a call sends its attention and goes on reading.
    fn fill(&mut self, watch: Watch<'_>) -> Result<(), Error> {
        loop {
            if let Some(b) = &self.broken {
                return Err(b.clone());
            }
            match watch {
                Watch::None => {}
                Watch::Login(ctx) => {
                    if ctx.is_done() {
                        return Err(self.fail(cancelled("logging in")));
                    }
                }
                Watch::Call(ctx) => {
                    if ctx.is_done() && self.attn_at.is_none() {
                        self.attention();
                        continue;
                    }
                }
            }
            self.set_wait();
            let start = self.rbuf.len();
            self.rbuf.resize(start.saturating_add(READ_CHUNK), 0);
            let r = match (self.io.as_mut(), self.rbuf.get_mut(start..)) {
                (Some(io), Some(buf)) => io.read(buf),
                _ => Err(io::Error::new(ErrorKind::NotConnected, "closed")),
            };
            match r {
                Ok(0) => {
                    self.rbuf.truncate(start);
                    return Err(self.fail(Error::Broken(
                        "mssql: reading from the server: the server closed the connection"
                            .to_owned(),
                    )));
                }
                Ok(n) => {
                    self.rbuf.truncate(start.saturating_add(n));
                    return Ok(());
                }
                // Woken by a context's end (or a wake-up left from an ended call): look at
                // the context again, the connection open.
                Err(e) if interrupted(&e) => self.rbuf.truncate(start),
                Err(e) => {
                    self.rbuf.truncate(start);
                    if self.io.is_none() {
                        return Err(self.broken.clone().unwrap_or(Error::Closed));
                    }
                    return Err(self.fail(Error::Broken(format!(
                        "mssql: reading from the server: {e}"
                    ))));
                }
            }
        }
    }

    /// Reads the message's next packet, its body appended to the message.
    fn read_packet(&mut self, watch: Watch<'_>) -> Result<(), Error> {
        loop {
            match next_packet(&self.rbuf) {
                Ok(p) => {
                    let n = p.size();
                    let eom = p.header.eom();
                    self.msg.extend_from_slice(p.body);
                    self.rbuf.drain(..n.min(self.rbuf.len()));
                    self.open = !eom;
                    return Ok(());
                }
                Err(Error::NeedMore { .. }) => {}
                Err(e) => return Err(self.fail(e)),
            }
            self.fill(watch)?;
        }
    }

    /// Starts reading a message, unless the one under way has bytes left.
    fn begin_message(&mut self) {
        if self.pos >= self.msg.len() && !self.open {
            self.msg.clear();
            self.pos = 0;
            self.open = true;
        }
    }

    /// Reads a whole message, at most [`Config::max_value_bytes`].
    fn read_message(&mut self, watch: Watch<'_>) -> Result<Vec<u8>, Error> {
        self.begin_message();
        loop {
            self.read_packet(watch)?;
            if self.msg.len().saturating_sub(self.pos) > self.cfg.max_value_bytes {
                return Err(self.fail(Error::TooLarge(
                    "the server's message is too large".to_owned(),
                )));
            }
            if !self.open {
                let b = self.msg.split_off(self.pos);
                self.msg.clear();
                self.pos = 0;
                return Ok(b);
            }
        }
    }

    /// The message's next token, read from as many packets as it takes.
    fn next_token(&mut self, watch: Watch<'_>) -> Result<Token, Error> {
        let limit = self.cfg.max_value_bytes.saturating_add(TOKEN_SLACK);
        loop {
            let avail = self.msg.get(self.pos..).unwrap_or_default();
            if avail.is_empty() {
                if !self.open {
                    return Err(self.fail(short()));
                }
            } else {
                match self.decoder.next(avail) {
                    Ok((t, n)) => {
                        self.pos = self.pos.saturating_add(n);
                        if self.pos >= self.msg.len() {
                            self.msg.clear();
                            self.pos = 0;
                        } else if self.pos > (64 << 10) {
                            self.msg.drain(..self.pos);
                            self.pos = 0;
                        }
                        return Ok(t);
                    }
                    Err(Error::NeedMore { need }) => {
                        if need > limit {
                            return Err(self.fail(Error::TooLarge(format!(
                                "a token of the server past the bound of {limit} bytes"
                            ))));
                        }
                        if !self.open {
                            return Err(self.fail(short()));
                        }
                        // Read up to what it needs before decoding it again.
                        while self.open && self.msg.len().saturating_sub(self.pos) < need {
                            self.read_packet(watch)?;
                        }
                        continue;
                    }
                    Err(e) => return Err(self.fail(e)),
                }
            }
            self.read_packet(watch)?;
        }
    }

    /// Reads the next token of `a` and does what it says (fit's `response.step`).
    pub(crate) fn step(&mut self, a: &mut Answer, watch: Watch<'_>) -> Result<Step, Error> {
        if !a.begun {
            self.begin_message();
            a.begun = true;
        }
        let t = self.next_token(watch)?;
        Ok(match t {
            Token::ColMetadata(c) => Step::Columns(c),
            Token::Row(v) => Step::Row(v),
            Token::Done(d) => {
                a.affected = a.affected.saturating_add(d.affected());
                if d.attention() {
                    a.attn_acked = true;
                }
                if d.server_error() {
                    self.fail(Error::Broken(
                        "mssql: the server reported a severe error and ended the session"
                            .to_owned(),
                    ));
                }
                if d.is_final() {
                    a.last = true;
                }
                Step::Done
            }
            Token::ReturnStatus(s) => {
                a.status = Some(s);
                Step::Other
            }
            Token::ReturnValue { name, value, .. } => {
                a.outputs.push((name, value));
                Step::Other
            }
            Token::Error(e) => {
                let fatal = e.class >= 20;
                a.errs.push(e);
                if fatal {
                    if let Some(err) = server_error(&a.errs, a.login) {
                        self.fail(err);
                    }
                }
                Step::Other
            }
            Token::Info(e) => {
                if let Some(f) = &self.cfg.on_info {
                    f(&e);
                }
                Step::Other
            }
            Token::EnvChange(e) => {
                self.env_change(e);
                Step::Other
            }
            Token::LoginAck(_) => {
                a.login_ack = true;
                Step::Other
            }
            Token::Sspi(b) => {
                if !a.login {
                    return Err(self.fail(malformed("an SSPI token outside the login")));
                }
                a.sspi = Some(b);
                Step::Other
            }
            Token::Order(_) | Token::FeatureExtAck(_) | Token::Skipped(_) => Step::Other,
        })
    }

    fn env_change(&mut self, e: EnvChange) {
        match e {
            EnvChange::Database(d) => self.database = d,
            EnvChange::PacketSize(Some(n)) => self.packet_size = n,
            EnvChange::Collation(Some(c)) => self.collation = c,
            EnvChange::BeginTransaction(Some(d)) => self.tx = d,
            EnvChange::CommitTransaction
            | EnvChange::RollbackTransaction
            | EnvChange::TransactionEnded => self.tx = [0; 8],
            EnvChange::Routing { host, port } => {
                self.route = Some(if host.contains(':') {
                    format!("[{host}]:{port}")
                } else {
                    format!("{host}:{port}")
                });
            }
            EnvChange::PacketSize(None)
            | EnvChange::Collation(None)
            | EnvChange::BeginTransaction(None)
            | EnvChange::Other(_) => {}
        }
    }
}

/// Whether an I/O error is an [`Interrupter`]'s: a wait ended, the connection open.
fn interrupted(e: &io::Error) -> bool {
    net_error(e) == Some(&NetError::Interrupted)
}

/// The error of a context's end.
pub(crate) fn cancelled(what: &str) -> Error {
    Error::Cancelled(format!("mssql: {what} was cancelled: its context ended"))
}

fn short() -> Error {
    malformed("the server's message ends inside a token")
}
