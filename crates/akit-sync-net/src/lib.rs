#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The network of the sync role's connectors (the databases' wires, I179 to I190 and I206 to
//! I208; the message systems', I191 to I205): a TCP or TLS connection dialled by akio, used by a
//! pipeline's thread as if it were blocking.
//!
//! A [`Stream`]'s I/O thread never blocks: its handler only appends what arrives to the
//! connection's inbox, at most [`Limits::max_inbox`] bytes, and holds the connection's reads once
//! the inbox holds [`Limits::hold_at`] bytes (rule 8), until the pipeline's thread has parsed what
//! is there. That thread (a source's, a sink's writer: never an I/O thread, rule 1) sends what it
//! has to say with [`Stream::send`] and parses the replies with [`Stream::read`], which waits
//! within a deadline, and returns at once once the [`Ctx`] it was given is done. It is
//! akit-tls's Redis client's connection (I62), made general.
//!
//! A protocol that reads its own framing over a byte stream (MySQL's and PostgreSQL's packets),
//! or that begins TLS after a clear exchange on the same connection (`akio_tls::BlockingTls`
//! over it), takes the stream as [`Io`]: `std::io::Read` and `Write`, each call waiting within
//! the stream's timeout and returning once its [`Ctx`] is done.
//!
//! A protocol that cancels a request on the connection itself (SQL Server's attention) needs
//! its wait to end with the connection still open: an [`Interrupter`] ends the wait under way
//! (or the next) with [`NetError::Interrupted`], from another thread (a hook of the call's
//! [`Ctx`], [`Ctx::on_cancel`]), and the connection goes on.
//!
//! The engine is the role's when the registry has one ([`Net::of`]), or one of the connector's
//! own, of one client thread, stopped when the last [`Net`] of it goes ([`Net::own`]).

use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use akio::dns::HappyEyeballs;
use akio::tls::{Certificate, ClientConfig, PrivateKey, RootCerts, Tls};
use akio::{Acceptor, Conn, Engine, Handler};
use akit_sync::Ctx;

/// The default [`Limits::max_inbox`]: 16 MiB beyond the largest reply a connector allows,
/// which a connector raises to its own bound.
pub const DEFAULT_MAX_INBOX: usize = 16 << 20;
/// The default [`Limits::hold_at`]: 1 MiB.
pub const DEFAULT_HOLD_AT: usize = 1 << 20;
/// The default [`Limits::max_queued`]: 1 MiB.
pub const DEFAULT_MAX_QUEUED: usize = 1 << 20;

/// What bounds a connection's inbox.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most bytes the inbox holds: past it the connection is closed with an error, since a
    /// reply that large is out of the protocol's bounds. It must exceed the largest reply the
    /// connector reads plus `hold_at`.
    pub max_inbox: usize,
    /// The bytes past which the connection's reads are held until its reader has taken what is
    /// there.
    pub hold_at: usize,
    /// The bytes queued to be written past which a write waits until they are written
    /// ([`Stream::flush`], which [`Io`]'s writes call).
    pub max_queued: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_inbox: DEFAULT_MAX_INBOX,
            hold_at: DEFAULT_HOLD_AT,
            max_queued: DEFAULT_MAX_QUEUED,
        }
    }
}

/// Why a connection could not be used: it broke (it is closed, and is dialled again by its
/// connector), its deadline passed (it is broken then too: what is in flight is unknown), or the
/// pipeline stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// The connection is closed, or was never made: why.
    Broken(String),
    /// The deadline passed with the reply not all there.
    Timeout,
    /// The [`Ctx`] is done.
    Stopped,
    /// An [`Interrupter`] ended the wait: the connection is still open and usable, what was in
    /// flight still to be read.
    Interrupted,
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetError::Broken(why) => f.write_str(why),
            NetError::Timeout => f.write_str("i/o timeout"),
            NetError::Stopped => f.write_str("the pipeline is stopping"),
            NetError::Interrupted => f.write_str("the wait was interrupted"),
        }
    }
}

impl std::error::Error for NetError {}

/// An engine of one client thread, stopped once the last [`Net`] holding it goes.
struct OwnEngine(Arc<Engine>);

impl Drop for OwnEngine {
    fn drop(&mut self) {
        akit_observe::stop_client_engine(&self.0);
    }
}

/// The engine a connector's connections are dialled by.
#[derive(Clone)]
pub struct Net {
    engine: Arc<Engine>,
    _own: Option<Arc<OwnEngine>>,
}

impl fmt::Debug for Net {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Net")
            .field("own", &self._own.is_some())
            .finish()
    }
}

impl Net {
    /// The role's engine when the registry has one, else an engine of the connector's own.
    ///
    /// # Errors
    ///
    /// An engine of its own that cannot start.
    pub fn of(registry: &akit_sync::Registry) -> Result<Net, String> {
        match registry.engine_ref() {
            Some(e) => Ok(Net {
                engine: Arc::clone(e),
                _own: None,
            }),
            None => Net::own(),
        }
    }

    /// An engine of the connector's own, of one client thread.
    ///
    /// # Errors
    ///
    /// When it cannot start.
    pub fn own() -> Result<Net, String> {
        let mut cfg = akio::Config::default();
        cfg.shutdown_timeout = Duration::from_secs(1);
        let engine = Engine::builder()
            .client_threads(1)
            .config(cfg)
            .build()
            .map_err(|e| format!("the connector's client: {e}"))?;
        engine
            .start()
            .map_err(|e| format!("the connector's client: {e}"))?;
        let engine = Arc::new(engine);
        Ok(Net {
            engine: Arc::clone(&engine),
            _own: Some(Arc::new(OwnEngine(engine))),
        })
    }

    /// The engine.
    #[must_use]
    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }
}

/// The TLS files of a connector's params, as fit's connectors take them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TlsFiles {
    /// The CAs the server's certificate is verified with: the system's when empty.
    pub ca_file: String,
    /// The client certificate, with `key_file`.
    pub cert_file: String,
    /// `cert_file`'s private key.
    pub key_file: String,
}

/// A TLS client configuration of `files`, read now: its roots from `ca_file` (the system's when
/// empty), the client certificate of `cert_file` and `key_file` when set.
///
/// # Errors
///
/// A file that cannot be read or holds no PEM of what it should.
pub fn tls_config(files: &TlsFiles) -> Result<ClientConfig, String> {
    let read = |path: &str| std::fs::read(path).map_err(|e| format!("{path}: {e}"));
    let roots = if files.ca_file.is_empty() {
        RootCerts::system().map_err(|e| format!("the system's CAs: {e}"))?
    } else {
        let pem = read(&files.ca_file)?;
        let mut r = RootCerts::empty();
        if !matches!(r.add_pem(&pem), Ok(n) if n > 0) {
            return Err(format!("{} holds no PEM certificate", files.ca_file));
        }
        r
    };
    let mut b = ClientConfig::builder().roots(roots);
    if !files.cert_file.is_empty() {
        let (cert, key) = (&files.cert_file, &files.key_file);
        let chain = Certificate::from_pem(&read(cert)?).map_err(|e| format!("{cert}: {e}"))?;
        if chain.is_empty() {
            return Err(format!("{cert} holds no PEM certificate"));
        }
        let k = PrivateKey::from_pem(&read(key)?).map_err(|e| format!("{key}: {e}"))?;
        b = b.client_cert(chain, k);
    }
    b.build().map_err(|e| e.to_string())
}

/// `address`'s host (without brackets) and port.
///
/// # Errors
///
/// When it is not a host and a port.
pub fn host_port(address: &str) -> Result<(String, u16), String> {
    let bad = || format!("{address:?} is not a host and port");
    let (host, port) = match address.strip_prefix('[') {
        Some(r) => r.split_once("]:").ok_or_else(bad)?,
        None => address.rsplit_once(':').ok_or_else(bad)?,
    };
    if host.is_empty() {
        return Err(bad());
    }
    Ok((host.to_owned(), port.parse().map_err(|_| bad())?))
}

/// How to dial a server.
#[derive(Clone, Default)]
pub struct Dial {
    /// The server's host and port.
    pub address: String,
    /// TLS with this configuration, when set.
    pub tls: Option<ClientConfig>,
    /// The name the server's certificate is checked for: the address's host when empty.
    pub server_name: String,
    /// How long the connection may take to open: the deadline given bounds it too.
    pub connect_timeout: Duration,
    /// The inbox's bounds.
    pub limits: Limits,
}

impl fmt::Debug for Dial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dial")
            .field("address", &self.address)
            .field("tls", &self.tls.is_some())
            .field("server_name", &self.server_name)
            .field("connect_timeout", &self.connect_timeout)
            .field("limits", &self.limits)
            .finish()
    }
}

/// What a connection's I/O thread and its reader share.
#[derive(Default)]
struct Inbox {
    data: Vec<u8>,
    conn: Option<Conn<Handle>>,
    /// It opened: a connection that opened, sent its bytes and closed before its dialler
    /// looked is a dial that succeeded, its bytes there to read.
    opened: bool,
    /// Why it closed, once it has.
    closed: Option<String>,
    /// Its dialler gave up waiting for it to open: it is closed once it does.
    abandoned: bool,
    /// Its reads are held: `data` passed `hold_at`.
    held: bool,
    /// An [`Interrupter`] asked the wait under way, or the next, to return.
    interrupted: bool,
    /// Bumped each time what was queued has been written, which a [`Stream::flush`] waits for.
    drained: u64,
    /// A [`Waker`] woke the stream: a [`Stream::wait`] returns, and takes it.
    woken: bool,
}

struct Wire {
    inbox: Mutex<Inbox>,
    cv: Condvar,
    limits: Limits,
}

impl Wire {
    fn inbox(&self) -> MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self, why: &str) {
        let mut ib = self.inbox();
        ib.closed.get_or_insert_with(|| why.to_owned());
        let c = ib.conn.take();
        drop(ib);
        if let Some(c) = c {
            c.close();
        }
        self.cv.notify_all();
    }

    /// Wakes the waits: a context ended. Each checks its own context, so that the end of one
    /// stops only the waits made under it, and a connection outlives the context of a run it
    /// served (a pooled one, idle meanwhile). The lock is taken so that a wait between its
    /// check and its sleep is not missed.
    fn wake(&self) {
        drop(self.inbox());
        self.cv.notify_all();
    }
}

/// A connection's handler, on its I/O thread: never blocks, holds the inbox's lock only to
/// append.
#[doc(hidden)]
pub struct Handle {
    wire: Arc<Wire>,
}

impl fmt::Debug for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Handle").finish_non_exhaustive()
    }
}

impl Handler for Handle {
    fn on_data(&mut self, c: &Conn<Self>, data: &[u8]) {
        let mut ib = self.wire.inbox();
        if ib.data.len().saturating_add(data.len()) > self.wire.limits.max_inbox {
            let max = self.wire.limits.max_inbox;
            ib.closed
                .get_or_insert_with(|| format!("a reply larger than {max} bytes"));
            drop(ib);
            c.close();
        } else {
            ib.data.extend_from_slice(data);
            if ib.data.len() > self.wire.limits.hold_at && !ib.held {
                ib.held = true;
                c.hold_reads(true);
            }
            drop(ib);
        }
        self.wire.cv.notify_all();
    }

    fn on_close(&mut self, c: &Conn<Self>, err: Option<akio::Error>) {
        // A server certificate the handshake refused closes the connection as the server
        // would: say why, as a TLS error.
        let refused = akio::tls::refused_certificate(c.inner());
        let mut ib = self.wire.inbox();
        ib.conn = None;
        ib.closed.get_or_insert_with(|| match (refused, err) {
            (Some(r), _) => format!("TLS: {r}"),
            (None, Some(e)) => e.to_string(),
            (None, None) => "the server closed the connection".to_owned(),
        });
        drop(ib);
        self.wire.cv.notify_all();
    }
}

struct Opener {
    wire: Arc<Wire>,
}

impl Acceptor for Opener {
    type Handler = Handle;

    fn on_open(&self, c: &Conn<Handle>) -> Handle {
        let mut ib = self.wire.inbox();
        if ib.abandoned {
            drop(ib);
            c.close();
        } else {
            ib.conn = Some(c.clone());
            ib.opened = true;
            drop(ib);
        }
        self.wire.cv.notify_all();
        Handle {
            wire: Arc::clone(&self.wire),
        }
    }
}

/// A connection to a server, used by one thread at a time (a connector's), which sends with
/// [`send`](Stream::send) and parses the replies with [`read`](Stream::read). Dropping it closes
/// it.
pub struct Stream {
    wire: Arc<Wire>,
    /// The contexts its waits were woken by, each with its hook's key: a hook is registered
    /// once for each, and taken back when the stream goes.
    ctxs: Mutex<Vec<(Ctx, u64)>>,
    /// The engine it was dialled by, kept while it lives: an engine of the connector's own stops
    /// with its last `Net`, and would close the connection under a caller that let its `Net` go.
    _net: Net,
}

impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stream")
            .field("broken", &self.broken())
            .finish()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.wire.close("closed");
        let ctxs = std::mem::take(&mut *self.ctxs.lock().unwrap_or_else(PoisonError::into_inner));
        for (c, key) in ctxs {
            c.forget(key);
        }
    }
}

/// The most contexts a stream remembers having hooked: past it the oldest are forgotten (a
/// connection lives for one run of its pipeline, whose context is one).
const MAX_CTXS: usize = 8;

impl Stream {
    /// Dials `d.address` with `net`'s engine (happy eyeballs, TLS when `d.tls` is set) and waits
    /// for the connection to open, until `deadline`, `d.connect_timeout` from now, or `ctx` is
    /// done.
    ///
    /// # Errors
    ///
    /// The address that is not a host and port, the connection refused or failed, the time
    /// passed, or the pipeline stopping.
    pub fn dial(net: &Net, d: &Dial, ctx: &Ctx, deadline: Instant) -> Result<Stream, NetError> {
        let (host, port) = host_port(&d.address).map_err(NetError::Broken)?;
        let timeout = if d.connect_timeout.is_zero() {
            Duration::from_secs(10)
        } else {
            d.connect_timeout
        };
        let deadline = deadline.min(Instant::now().checked_add(timeout).unwrap_or(deadline));
        let wire = Arc::new(Wire {
            inbox: Mutex::new(Inbox::default()),
            cv: Condvar::new(),
            limits: d.limits,
        });
        let s = Stream {
            wire: Arc::clone(&wire),
            ctxs: Mutex::new(Vec::new()),
            _net: net.clone(),
        };
        s.hook(ctx);
        let failed = Arc::clone(&wire);
        let on_error = move |e: std::io::Error| failed.close(&e.to_string());
        let mut he = HappyEyeballs::default();
        he.connect_timeout = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        let opener = Opener {
            wire: Arc::clone(&wire),
        };
        match &d.tls {
            Some(cfg) => {
                let name = if d.server_name.is_empty() {
                    host.as_str()
                } else {
                    d.server_name.as_str()
                };
                let a = Tls::client(cfg.clone(), name, opener)
                    .map_err(|e| NetError::Broken(format!("tls: {e}")))?;
                he.connect(net.engine(), &host, port, a, on_error);
            }
            None => he.connect(net.engine(), &host, port, opener, on_error),
        }
        let mut ib = wire.inbox();
        loop {
            if ib.conn.is_some() || ib.opened {
                return Ok(s);
            }
            if let Some(why) = &ib.closed {
                return Err(NetError::Broken(why.clone()));
            }
            if ctx.is_done() {
                ib.abandoned = true;
                return Err(NetError::Stopped);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                ib.abandoned = true;
                return Err(NetError::Broken(format!(
                    "connecting to {}: i/o timeout",
                    d.address
                )));
            }
            ib = wire
                .cv
                .wait_timeout(ib, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Makes `ctx`'s end wake this stream's waits, once per context.
    fn hook(&self, ctx: &Ctx) {
        let mut ctxs = self.ctxs.lock().unwrap_or_else(PoisonError::into_inner);
        if ctxs.iter().any(|(c, _)| c.same(ctx)) {
            return;
        }
        if ctxs.len() >= MAX_CTXS {
            let (old, key) = ctxs.remove(0);
            old.forget(key);
        }
        let weak: Weak<Wire> = Arc::downgrade(&self.wire);
        let key = ctx.on_cancel(move || {
            if let Some(w) = weak.upgrade() {
                w.wake();
            }
        });
        if let Some(key) = key {
            ctxs.push((ctx.clone(), key));
        }
    }

    /// Why the connection is closed, `None` while it is open.
    #[must_use]
    pub fn broken(&self) -> Option<String> {
        let ib = self.wire.inbox();
        if ib.conn.is_none() {
            return Some(ib.closed.clone().unwrap_or_else(|| "closed".to_owned()));
        }
        ib.closed.clone()
    }

    /// Queues `b` to be written: it does not wait for it to be.
    ///
    /// # Errors
    ///
    /// The connection is closed.
    pub fn send(&self, b: &[u8]) -> Result<(), NetError> {
        let conn = self.wire.inbox().conn.clone();
        let Some(conn) = conn else {
            return Err(NetError::Broken(self.broken().unwrap_or_default()));
        };
        conn.send(b).map_err(|e| {
            let why = match akio::tls::refused_certificate(conn.inner()) {
                Some(r) => format!("TLS: {r}"),
                None => e.to_string(),
            };
            self.wire.close(&why);
            NetError::Broken(self.broken().unwrap_or(why))
        })
    }

    /// Queues `b` to be written without copying it.
    ///
    /// # Errors
    ///
    /// The connection is closed.
    pub fn send_owned(&self, b: Vec<u8>) -> Result<(), NetError> {
        let conn = self.wire.inbox().conn.clone();
        let Some(conn) = conn else {
            return Err(NetError::Broken(self.broken().unwrap_or_default()));
        };
        conn.send_owned(b).map_err(|e| {
            let why = match akio::tls::refused_certificate(conn.inner()) {
                Some(r) => format!("TLS: {r}"),
                None => e.to_string(),
            };
            self.wire.close(&why);
            NetError::Broken(self.broken().unwrap_or(why))
        })
    }

    /// Parses a reply from what has arrived: `parse` is given the inbox's bytes and returns the
    /// reply and how many bytes it took, `Ok(None)` while it is not all there, or an error,
    /// which closes the connection (its state is unknown). It waits for more until `deadline`
    /// or `ctx` is done; either breaks the connection, a reply half read leaving it unusable.
    ///
    /// # Errors
    ///
    /// The connection closed, the reply out of the protocol (`parse`'s error), the deadline
    /// passed, or `ctx` done.
    pub fn read<T>(
        &self,
        ctx: &Ctx,
        deadline: Instant,
        mut parse: impl FnMut(&[u8]) -> Result<Option<(T, usize)>, String>,
    ) -> Result<T, NetError> {
        self.hook(ctx);
        let mut ib = self.wire.inbox();
        loop {
            match parse(&ib.data) {
                Ok(Some((v, took))) => {
                    let took = took.min(ib.data.len());
                    ib.data.drain(..took);
                    return Ok(v);
                }
                Ok(None) => {}
                Err(e) => {
                    drop(ib);
                    self.wire.close(&e);
                    return Err(NetError::Broken(e));
                }
            }
            if let Some(why) = &ib.closed {
                return Err(NetError::Broken(why.clone()));
            }
            if ctx.is_done() {
                drop(ib);
                self.wire.close("the pipeline is stopping");
                return Err(NetError::Stopped);
            }
            if ib.interrupted {
                ib.interrupted = false;
                return Err(NetError::Interrupted);
            }
            if ib.held {
                ib.held = false;
                if let Some(c) = &ib.conn {
                    c.hold_reads(false);
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                drop(ib);
                self.wire.close("i/o timeout");
                return Err(NetError::Timeout);
            }
            ib = self
                .wire
                .cv
                .wait_timeout(ib, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Waits until the bytes queued to be written are at most [`Limits::max_queued`], until
    /// `deadline` or `ctx` is done (rule 8: a writer goes no faster than its server reads). A
    /// connection that has closed has nothing left to wait for: what the server said before it
    /// closed is still read.
    ///
    /// # Errors
    ///
    /// The deadline passed or `ctx` done, either of which breaks the connection.
    pub fn flush(&self, ctx: &Ctx, deadline: Instant) -> Result<(), NetError> {
        self.hook(ctx);
        loop {
            let mut ib = self.wire.inbox();
            let Some(conn) = ib.conn.clone() else {
                return Ok(());
            };
            if conn.queued_bytes() <= self.wire.limits.max_queued {
                return Ok(());
            }
            let seen = ib.drained;
            drop(ib);
            let w = Arc::downgrade(&self.wire);
            conn.on_drain(move || {
                if let Some(w) = w.upgrade() {
                    let mut ib = w.inbox();
                    ib.drained = ib.drained.wrapping_add(1);
                    drop(ib);
                    w.cv.notify_all();
                }
            });
            ib = self.wire.inbox();
            while ib.drained == seen && ib.conn.is_some() {
                if ctx.is_done() {
                    drop(ib);
                    self.wire.close("the pipeline is stopping");
                    return Err(NetError::Stopped);
                }
                if ib.interrupted {
                    ib.interrupted = false;
                    return Err(NetError::Interrupted);
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    drop(ib);
                    self.wire.close("i/o timeout");
                    return Err(NetError::Timeout);
                }
                ib = self
                    .wire
                    .cv
                    .wait_timeout(ib, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
    }

    /// Waits, reading nothing, until something has arrived, the connection has closed, `ctx` is
    /// done, `until` passes or a [`Waker`] of the stream wakes it: true when a read would not
    /// wait (bytes are there, or the read would report the close or the stop), false at `until`
    /// or a wake, which it takes. Neither breaks the connection: it is how a connector waits for
    /// its server and for something of its own at once (a PostgreSQL source's standby status,
    /// due on a timer or when the pipeline saves its checkpoint, I185).
    #[must_use]
    pub fn wait(&self, ctx: &Ctx, until: Instant) -> bool {
        self.hook(ctx);
        let mut ib = self.wire.inbox();
        loop {
            if !ib.data.is_empty() || ib.closed.is_some() || ctx.is_done() {
                return true;
            }
            if ib.woken {
                ib.woken = false;
                return false;
            }
            // The inbox is empty: reads held when it was full go on, or nothing would come.
            if ib.held {
                ib.held = false;
                if let Some(c) = &ib.conn {
                    c.hold_reads(false);
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            ib = self
                .wire
                .cv
                .wait_timeout(ib, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// What wakes this stream's [`wait`](Stream::wait) from another thread.
    #[must_use]
    pub fn waker(&self) -> Waker {
        Waker(Arc::downgrade(&self.wire))
    }

    /// Whether a reply has arrived in part or whole, without waiting.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.wire.inbox().data.len()
    }

    /// Closes the connection.
    pub fn close(&self) {
        self.wire.close("closed");
    }

    /// Closes the connection once what was queued is written: a protocol's goodbye (MQTT's
    /// DISCONNECT) sent last reaches the server, where [`close`](Stream::close) may drop it. It
    /// does not wait; the stream reads as closed from now on.
    pub fn close_after_send(&self) {
        let mut ib = self.wire.inbox();
        ib.closed.get_or_insert_with(|| "closed".to_owned());
        let c = ib.conn.take();
        drop(ib);
        if let Some(c) = c {
            c.close_after_send();
        }
        self.wire.cv.notify_all();
    }

    /// A handle that ends this stream's wait under way, or its next, from another thread,
    /// leaving the connection open ([`Interrupter`]).
    #[must_use]
    pub fn interrupter(&self) -> Interrupter {
        Interrupter {
            wire: Arc::downgrade(&self.wire),
        }
    }

    /// The stream as `std::io::Read` and `Write` under `ctx`, each call waiting at most
    /// `timeout` (fit's `Config.Timeout`: a bound on every wait for the server, not on the
    /// whole exchange).
    #[must_use]
    pub fn into_io(self, ctx: &Ctx, timeout: Duration) -> Io {
        self.hook(ctx);
        Io {
            stream: self,
            ctx: ctx.clone(),
            timeout,
        }
    }
}

/// Wakes a [`Stream::wait`] from another thread; nothing once the stream is gone. A wake before
/// the wait is kept for it.
#[derive(Clone)]
pub struct Waker(Weak<Wire>);

impl fmt::Debug for Waker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Waker").finish_non_exhaustive()
    }
}

impl Waker {
    /// Wakes the stream's wait.
    pub fn wake(&self) {
        if let Some(w) = self.0.upgrade() {
            w.inbox().woken = true;
            w.cv.notify_all();
        }
    }
}

/// Ends a [`Stream`]'s wait without closing it ([`Stream::interrupter`]): the wait under way in
/// [`Stream::read`] or [`Stream::flush`], or the next one if none is, returns
/// [`NetError::Interrupted`] once, and the connection stays open and usable. An [`Io`] read
/// reports it as the I/O error `WouldBlock` (interrupted, the connection still usable; std's
/// `read_exact` surfaces it as an error); an [`Io`] write takes it as the end of its wait for
/// the queue to drain, its bytes queued. A protocol that cancels its request on the connection
/// (SQL Server's attention) hooks it to its call's [`Ctx`] with [`Ctx::on_cancel`], its
/// [`Io`] running under a context of its own.
#[derive(Clone)]
pub struct Interrupter {
    wire: Weak<Wire>,
}

impl fmt::Debug for Interrupter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Interrupter").finish_non_exhaustive()
    }
}

impl Interrupter {
    /// Ends the stream's wait under way, or its next; nothing once the stream is gone.
    pub fn interrupt(&self) {
        if let Some(w) = self.wire.upgrade() {
            w.inbox().interrupted = true;
            w.cv.notify_all();
        }
    }
}

/// A [`Stream`] read and written as a blocking byte stream ([`Stream::into_io`]): a read takes
/// what has arrived, waiting for some within the timeout; a write queues all it is given. A
/// timeout, the [`Ctx`] done or the connection closed is an error that leaves the stream broken.
#[derive(Debug)]
pub struct Io {
    stream: Stream,
    ctx: Ctx,
    timeout: Duration,
}

impl Io {
    /// The stream.
    #[must_use]
    pub fn stream(&self) -> &Stream {
        &self.stream
    }

    /// Each wait's bound from now on.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// The context its calls end with.
    #[must_use]
    pub fn ctx(&self) -> &Ctx {
        &self.ctx
    }

    /// A handle that ends its read or write under way, or its next ([`Interrupter`]).
    #[must_use]
    pub fn interrupter(&self) -> Interrupter {
        self.stream.interrupter()
    }

    fn deadline(&self) -> Instant {
        let now = Instant::now();
        // A timeout too large to add is a year, as good as none.
        now.checked_add(self.timeout)
            .or_else(|| now.checked_add(Duration::from_secs(86_400 * 365)))
            .unwrap_or(now)
    }
}

/// A [`NetError`] as an I/O error, carrying it ([`net_error`] gives it back): `TimedOut`,
/// `ConnectionAborted` for a pipeline that stops, `WouldBlock` for an [`Interrupter`]'s wait
/// ended (the connection still usable), else `BrokenPipe`. Never `Interrupted`, which
/// `read_exact`, `write_all` and akio's TLS retry: a stopped pipeline's call would spin.
#[must_use]
pub fn io_error(e: NetError) -> std::io::Error {
    use std::io::{Error, ErrorKind};
    let kind = match e {
        NetError::Timeout => ErrorKind::TimedOut,
        NetError::Stopped => ErrorKind::ConnectionAborted,
        NetError::Interrupted => ErrorKind::WouldBlock,
        NetError::Broken(_) => ErrorKind::BrokenPipe,
    };
    Error::new(kind, e)
}

/// The [`NetError`] an I/O error of an [`Io`] carries, through any layer that passes the error
/// on as it is (akio's `BlockingTls`).
#[must_use]
pub fn net_error(e: &std::io::Error) -> Option<&NetError> {
    e.get_ref().and_then(|x| x.downcast_ref::<NetError>())
}

impl std::io::Read for Io {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let deadline = self.deadline();
        let r = self.stream.read(&self.ctx, deadline, |data| {
            let n = data.len().min(buf.len());
            if n == 0 {
                return Ok(None);
            }
            if let (Some(dst), Some(src)) = (buf.get_mut(..n), data.get(..n)) {
                dst.copy_from_slice(src);
            }
            Ok(Some((n, n)))
        });
        match r {
            Ok(n) => Ok(n),
            // The server closed with nothing left: the end of the stream.
            Err(NetError::Broken(_)) if self.stream.wire.inbox().conn.is_none() => {
                let ib = self.stream.wire.inbox();
                match &ib.closed {
                    Some(why) if why == "the server closed the connection" => Ok(0),
                    Some(why) => Err(io_error(NetError::Broken(why.clone()))),
                    None => Ok(0),
                }
            }
            Err(e) => Err(io_error(e)),
        }
    }
}

impl std::io::Write for Io {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.ctx.is_done() {
            return Err(io_error(NetError::Stopped));
        }
        if let Err(e) = self.stream.send(buf) {
            // A server that answered and closed (an error, say) before this write: the write
            // goes nowhere, as a socket's would, and the next read takes what it said.
            if !self.stream.wire.inbox().data.is_empty() {
                return Ok(buf.len());
            }
            return Err(io_error(e));
        }
        let deadline = self.deadline();
        match self.stream.flush(&self.ctx, deadline) {
            // The bytes are queued: an Interrupter ended the wait for them to drain.
            Ok(()) | Err(NetError::Interrupted) => Ok(buf.len()),
            Err(e) => Err(io_error(e)),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
