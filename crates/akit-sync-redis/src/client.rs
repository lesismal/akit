//! A RESP client on a transport (fit's `wire.Conn` and `conn`): the handshake (`HELLO 3`, or
//! RESP2 and `AUTH`, the connection named and the database selected), commands one at a time or
//! pipelined within a deadline, and the connection a connector holds, dialled when first needed
//! and again once it breaks.
//!
//! The transport is a [`Transport`] a [`Dialer`] makes: the role's network
//! (`akit-sync-net`'s stream on an akio connection) in the module, an in-process server in the
//! tests. It is used by one thread at a time, a pipeline's, never an I/O thread.

use std::fmt;
use std::time::Instant;

use akit_sync::Ctx;

use crate::resp::{self, Limits, Reply};

/// Why a round trip failed: the transport broke (the connection is closed and dialled again),
/// its deadline passed (the connection is broken too: what ran is unknown), or the pipeline
/// stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// The connection is closed, or could not be made: why.
    Broken(String),
    /// The deadline passed.
    Timeout,
    /// The pipeline stops.
    Stopped,
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetError::Broken(why) => f.write_str(why),
            NetError::Timeout => f.write_str("i/o timeout"),
            NetError::Stopped => f.write_str("the pipeline is stopping"),
        }
    }
}

/// A parser a [`Transport`] runs on what has arrived.
pub type Parse<'a> = dyn FnMut(&[u8]) -> Result<Option<(Reply, usize)>, String> + 'a;

/// A connection's bytes, written and read by one thread at a time.
pub trait Transport: Send {
    /// Queues `b` to be written.
    ///
    /// # Errors
    ///
    /// The connection is closed.
    fn send(&mut self, b: Vec<u8>) -> Result<(), NetError>;

    /// Parses a reply from what has arrived, waiting for more until `deadline` or `ctx` is done;
    /// a parse error, the deadline or `ctx`'s end breaks the connection.
    ///
    /// # Errors
    ///
    /// The connection closed or broken, the deadline, or the pipeline stopping.
    fn read(
        &mut self,
        ctx: &Ctx,
        deadline: Instant,
        parse: &mut Parse<'_>,
    ) -> Result<Reply, NetError>;

    /// Closes the connection.
    fn close(&mut self);
}

/// Makes a connection's transport.
pub trait Dialer: Send + Sync {
    /// Dials the server, within `deadline`.
    ///
    /// # Errors
    ///
    /// Why it could not be connected.
    fn dial(&self, ctx: &Ctx, deadline: Instant) -> Result<Box<dyn Transport>, NetError>;
}

/// How to speak to the server once connected (fit's `wire.Options`, the dial's part being the
/// [`Dialer`]'s).
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The ACL user, with `password`; the default user when empty.
    pub username: String,
    /// The password: no authentication when empty.
    pub password: String,
    /// The database selected, when not 0.
    pub db: u32,
    /// 2, 3, or 0 for 3 when the server knows `HELLO` and 2 otherwise.
    pub protocol: u8,
    /// The connection's name (`CLIENT SETNAME`), when not empty.
    pub client_name: String,
    /// What a reply may hold.
    pub limits: Limits,
}

/// A connection to a server.
pub struct Client {
    t: Box<dyn Transport>,
    limits: Limits,
    proto: u8,
    broken: Option<String>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("proto", &self.proto)
            .field("broken", &self.broken)
            .finish_non_exhaustive()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.t.close();
    }
}

impl Client {
    /// Says `HELLO` in the protocol asked (falling back to RESP2 for 0 when the server does not
    /// know it), authenticates, names the connection and selects the database, on `t`.
    ///
    /// # Errors
    ///
    /// The connection failing, or the server refusing a step: the step's name and its error.
    pub fn handshake(
        t: Box<dyn Transport>,
        o: &Options,
        ctx: &Ctx,
        deadline: Instant,
    ) -> Result<Client, String> {
        let mut c = Client {
            t,
            limits: o.limits,
            proto: 2,
            broken: None,
        };
        let user = if o.username.is_empty() && !o.password.is_empty() {
            "default"
        } else {
            o.username.as_str()
        };
        let net = |e: NetError| format!("redis: {e}");
        if o.protocol != 2 {
            let mut hello = vec!["HELLO", "3"];
            if !o.password.is_empty() {
                hello.extend(["AUTH", user, o.password.as_str()]);
            }
            if !o.client_name.is_empty() {
                hello.extend(["SETNAME", o.client_name.as_str()]);
            }
            let v = c.run(ctx, deadline, &args(&hello)).map_err(net)?;
            match v.error() {
                None => c.proto = 3,
                Some(e)
                    if o.protocol == 0
                        && (resp::code(e) == "NOPROTO" || e.starts_with("ERR unknown command")) =>
                {
                    // RESP2 only: the server is older than Redis 6.
                }
                Some(e) => return Err(format!("HELLO: redis: {e}")),
            }
        }
        if c.proto == 2 {
            if !o.password.is_empty() {
                let auth = if o.username.is_empty() {
                    vec!["AUTH", o.password.as_str()]
                } else {
                    vec!["AUTH", o.username.as_str(), o.password.as_str()]
                };
                c.ok(ctx, deadline, &auth)
                    .map_err(|e| format!("AUTH: {e}"))?;
            }
            if !o.client_name.is_empty() {
                c.ok(
                    ctx,
                    deadline,
                    &["CLIENT", "SETNAME", o.client_name.as_str()],
                )
                .map_err(|e| format!("CLIENT SETNAME: {e}"))?;
            }
        }
        if o.db != 0 {
            let db = o.db.to_string();
            c.ok(ctx, deadline, &["SELECT", db.as_str()])
                .map_err(|e| format!("SELECT: {e}"))?;
        }
        Ok(c)
    }

    fn ok(&mut self, ctx: &Ctx, deadline: Instant, a: &[&str]) -> Result<(), String> {
        let v = self
            .run(ctx, deadline, &args(a))
            .map_err(|e| format!("redis: {e}"))?;
        match v.error() {
            Some(e) => Err(format!("redis: {e}")),
            None => Ok(()),
        }
    }

    /// The RESP version spoken: 2 or 3.
    #[must_use]
    pub fn protocol(&self) -> u8 {
        self.proto
    }

    /// Why the connection broke, `None` while it works.
    #[must_use]
    pub fn broken(&self) -> Option<&str> {
        self.broken.as_deref()
    }

    /// Sends a command and reads its reply. An error the server answers with is the reply, a
    /// [`Reply::Error`]; the `Err` says the connection broke.
    ///
    /// # Errors
    ///
    /// The connection broke, the deadline passed or the pipeline stops.
    pub fn run(
        &mut self,
        ctx: &Ctx,
        deadline: Instant,
        cmd: &[Vec<u8>],
    ) -> Result<Reply, NetError> {
        let mut v = self.pipeline(ctx, deadline, std::slice::from_ref(&cmd.to_vec()))?;
        Ok(v.pop().unwrap_or(Reply::Null))
    }

    /// Sends the commands at once and reads their replies, in order: one round trip. Errors the
    /// server answers with are replies; the `Err` says the connection broke, and how many
    /// commands ran is then unknown. Pushes (RESP3) are dropped, attributes skipped.
    ///
    /// # Errors
    ///
    /// The connection broke, the deadline passed or the pipeline stops.
    pub fn pipeline(
        &mut self,
        ctx: &Ctx,
        deadline: Instant,
        cmds: &[Vec<Vec<u8>>],
    ) -> Result<Vec<Reply>, NetError> {
        if let Some(b) = &self.broken {
            return Err(NetError::Broken(b.clone()));
        }
        if ctx.is_done() {
            return Err(NetError::Stopped);
        }
        let mut b = Vec::new();
        for c in cmds {
            resp::encode(&mut b, c);
        }
        let r = self.round(ctx, deadline, b, cmds.len());
        if let Err(e) = &r {
            self.broken = Some(format!("redis: the connection is broken: {e}"));
            self.t.close();
        }
        r
    }

    fn round(
        &mut self,
        ctx: &Ctx,
        deadline: Instant,
        b: Vec<u8>,
        n: usize,
    ) -> Result<Vec<Reply>, NetError> {
        self.t.send(b)?;
        let limits = self.limits;
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let v = self
                .t
                .read(ctx, deadline, &mut |buf| resp::parse(buf, &limits))?;
            if !matches!(v, Reply::Push(_)) {
                out.push(v);
            }
        }
        Ok(out)
    }

    /// Closes the connection.
    pub fn close(&mut self) {
        if self.broken.is_none() {
            self.broken = Some("redis: the connection is broken: closed".to_owned());
        }
        self.t.close();
    }
}

/// `a` as a command's arguments.
#[must_use]
pub fn args(a: &[&str]) -> Vec<Vec<u8>> {
    a.iter().map(|s| s.as_bytes().to_vec()).collect()
}

/// A connection a connector holds: dialled when first needed, again once it breaks (fit's
/// `conn`).
pub struct Conn {
    dialer: Box<dyn Dialer>,
    opts: Options,
    client: Option<Client>,
}

impl fmt::Debug for Conn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conn")
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

impl Conn {
    /// A connection made by `dialer` and set up with `opts`, not dialled yet.
    #[must_use]
    pub fn new(dialer: Box<dyn Dialer>, opts: Options) -> Conn {
        Conn {
            dialer,
            opts,
            client: None,
        }
    }

    /// The connection, dialled when there is none or it broke.
    ///
    /// # Errors
    ///
    /// Why it could not be dialled or set up.
    pub fn get(&mut self, ctx: &Ctx, deadline: Instant) -> Result<&mut Client, String> {
        if self.client.as_ref().is_some_and(|c| c.broken().is_some()) {
            self.client = None;
        }
        if self.client.is_none() {
            let t = self
                .dialer
                .dial(ctx, deadline)
                .map_err(|e| format!("redis: {e}"))?;
            self.client = Some(Client::handshake(t, &self.opts, ctx, deadline)?);
        }
        self.client
            .as_mut()
            .ok_or_else(|| "redis: no connection".to_owned())
    }

    /// Dials a connection of its own and `PING`s it (fit's `conn.test`, I188b): the module's is
    /// its pipeline's.
    ///
    /// # Errors
    ///
    /// Why it could not be dialled, set up or answered.
    pub fn test(&self, ctx: &Ctx, deadline: Instant) -> Result<(), String> {
        let t = self
            .dialer
            .dial(ctx, deadline)
            .map_err(|e| format!("redis: {e}"))?;
        let mut c = Client::handshake(t, &self.opts, ctx, deadline)?;
        let v = c
            .run(ctx, deadline, &args(&["PING"]))
            .map_err(|e| format!("redis: {e}"))?;
        c.close();
        match v.error() {
            Some(e) => Err(format!("PING: redis: {e}")),
            None => Ok(()),
        }
    }

    /// Closes the connection.
    pub fn close(&mut self) {
        if let Some(mut c) = self.client.take() {
            c.close();
        }
    }
}
