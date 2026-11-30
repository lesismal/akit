//! One connection to a server (fit's `conn.go`): dialled on `akit-sync-net`, `hello` said over
//! `OP_MSG`, SCRAM-SHA-256 run, then commands sent one at a time, each waiting for its answer.

use std::time::{Duration, Instant};

use akio::tls::ClientConfig;
use akit_sync::Ctx;
use akit_sync_net::{Dial, Limits, Net, Stream, TlsFiles, io_error};

use super::bson::Raw;
use super::encode::{Bson, D, E, append_elem, end_document};
use super::errors::{Error, NetError, command_error, other};
use super::msg::{
    FLAG_MORE_TO_COME, HEADER_SIZE, Sequence, append_msg, check_size, msg_size, parse_msg,
    read_header,
};
use super::scram::{MECHANISM, SaltCache, Scram, sasl_continue, sasl_payload, sasl_start};
use super::uri::{Options, Tls};

/// MongoDB 4.2's wire version: servers older are refused (fit is tested with 6.0, 7.0 and 8.0).
pub const MIN_WIRE_VERSION: i64 = 8;

/// A buffer kept between commands at most this large; a larger one is let go.
const KEEP_BUFFER: usize = 1 << 20;

/// What a server says of itself in answer to `hello`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hello {
    /// It is the primary (or a standalone server, or a mongos).
    pub is_writable_primary: bool,
    /// It is a secondary.
    pub secondary: bool,
    /// The replica set's name; empty for a standalone server or a mongos.
    pub set_name: String,
    /// The primary's address as the server knows it.
    pub primary: String,
    /// The server's own address as the set knows it.
    pub me: String,
    /// The set's members that can be primary, and its passives.
    pub hosts: Vec<String>,
    /// `isdbgrid` for a mongos.
    pub msg: String,
    /// The largest document: 16 MiB by default.
    pub max_bson_object_size: usize,
    /// The largest message: 48,000,000 by default.
    pub max_message_size_bytes: usize,
    /// The most writes in a batch: 100,000 by default.
    pub max_write_batch_size: usize,
    /// The oldest wire version it speaks.
    pub min_wire_version: i64,
    /// The newest wire version it speaks.
    pub max_wire_version: i64,
    /// The mechanisms the user asked about can authenticate with.
    pub sasl_supported_mechs: Vec<String>,
    /// The whole answer.
    pub reply: Vec<u8>,
}

impl Hello {
    /// Reads `hello`'s answer; a field missing or of another type is its default.
    #[must_use]
    pub fn read(r: Raw<'_>) -> Hello {
        let s = |k: &str| {
            r.lookup(k)
                .and_then(|v| v.string_value())
                .map(std::borrow::Cow::into_owned)
                .unwrap_or_default()
        };
        let num = |k: &str, def: usize| {
            r.lookup(k)
                .and_then(|v| v.int())
                .filter(|&n| n > 0)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(def)
        };
        let strs = |k: &str| -> Vec<String> {
            r.lookup(k)
                .and_then(|v| v.array())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|e| e.string_value().map(std::borrow::Cow::into_owned))
                .collect()
        };
        let wire = |k: &str| {
            r.lookup(k)
                .and_then(|v| v.int())
                .filter(|&n| n > 0)
                .unwrap_or(0)
        };
        let primary = r
            .lookup("isWritablePrimary")
            .or_else(|| r.lookup("ismaster"))
            .is_some_and(|v| v.truthy());
        let mut hosts = strs("hosts");
        hosts.extend(strs("passives"));
        Hello {
            is_writable_primary: primary,
            secondary: r.lookup("secondary").is_some_and(|v| v.truthy()),
            set_name: s("setName"),
            primary: s("primary"),
            me: s("me"),
            hosts,
            msg: s("msg"),
            max_bson_object_size: num("maxBsonObjectSize", 16 << 20),
            max_message_size_bytes: num("maxMessageSizeBytes", 48_000_000),
            max_write_batch_size: num("maxWriteBatchSize", 100_000),
            min_wire_version: wire("minWireVersion"),
            max_wire_version: wire("maxWireVersion"),
            sasl_supported_mechs: strs("saslSupportedMechs"),
            reply: r.0.to_vec(),
        }
    }
}

/// The TLS client configuration of a connection string's files, read now: `tlsCAFile` the
/// roots (the system's when empty), `tlsCertificateKeyFile` one PEM of the certificate and its
/// key.
///
/// # Errors
///
/// A file that cannot be read or holds no PEM of what it should.
pub fn tls_config(t: &Tls) -> Result<ClientConfig, Error> {
    akit_sync_net::tls_config(&TlsFiles {
        ca_file: t.ca_file.clone(),
        cert_file: t.cert_key_file.clone(),
        key_file: if t.key_file.is_empty() {
            t.cert_key_file.clone()
        } else {
            t.key_file.clone()
        },
    })
    .map_err(|e| other(format!("TLS: {e}")))
}

/// The earliest of `a` and `b`.
pub(crate) fn earliest(a: Instant, b: Option<Instant>) -> Instant {
    b.map_or(a, |b| a.min(b))
}

/// `d` from now; a year when that cannot be told, as good as never.
pub(crate) fn after(d: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(d)
        .or_else(|| now.checked_add(Duration::from_secs(86_400 * 365)))
        .unwrap_or(now)
}

/// Whether the caller's deadline has passed.
pub(crate) fn passed(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|d| Instant::now() >= d)
}

/// One connection to a server: commands are sent one at a time and each waits for its answer.
/// A connection whose I/O failed, or whose round trip was cut, is closed and returns an error
/// for every command after it. It is used by one thread at a time: a pool's, or a cursor's.
#[derive(Debug)]
pub struct Conn {
    addr: String,
    stream: Stream,
    wbuf: Vec<u8>,
    body: Vec<u8>,
    next_id: i32,
    hello: Hello,
    max_msg: usize,
    timeout: Duration,
    /// Why it is closed, once it is.
    err: Option<String>,
    /// The client's generation it was made in.
    pub(crate) generation: u64,
}

impl Conn {
    /// Connects to the server at `addr` (`host:port`), says hello and, with a username,
    /// authenticates (fit's `Dial`); `o`'s hosts and replica set are not used. `deadline`, when
    /// set, bounds it as `o.connect_timeout` does.
    ///
    /// # Errors
    ///
    /// The TLS files that cannot be read, the connection's error, `hello`'s or the
    /// authentication's, a server older than MongoDB 4.2, `ctx` done or `deadline` passed.
    pub fn dial(
        net: &Net,
        ctx: &Ctx,
        deadline: Option<Instant>,
        addr: &str,
        o: &Options,
    ) -> Result<Conn, Error> {
        let o = o.clone().with_defaults();
        let tls = o.tls.as_ref().map(tls_config).transpose()?;
        let mut c = Conn::dial_hello(net, tls.as_ref(), ctx, deadline, None, addr, &o)?;
        if let Err(e) = c.authenticate(ctx, deadline, None, &o, None) {
            c.close();
            return Err(e);
        }
        Ok(c)
    }

    /// Connects to `addr` and says hello, within `o.connect_timeout`, `deadline` (the caller's)
    /// and `limit` (the server selection's).
    pub(crate) fn dial_hello(
        net: &Net,
        tls: Option<&ClientConfig>,
        ctx: &Ctx,
        deadline: Option<Instant>,
        limit: Option<Instant>,
        addr: &str,
        o: &Options,
    ) -> Result<Conn, Error> {
        let until = earliest(earliest(after(o.connect_timeout), deadline), limit);
        let hold_at = akit_sync_net::DEFAULT_HOLD_AT;
        let d = Dial {
            address: addr.to_owned(),
            tls: tls.cloned(),
            server_name: o
                .tls
                .as_ref()
                .map(|t| t.server_name.clone())
                .unwrap_or_default(),
            connect_timeout: o.connect_timeout,
            // An answer is refused past max_message_bytes before it is all read: the inbox
            // holds one answer, and what arrives with its last bytes.
            limits: Limits {
                max_inbox: o
                    .max_message_bytes
                    .saturating_add(hold_at)
                    .saturating_add(1 << 20),
                hold_at,
                max_queued: akit_sync_net::DEFAULT_MAX_QUEUED,
            },
        };
        let stream = Stream::dial(net, &d, ctx, until).map_err(|e| {
            let why = e.to_string();
            classify(ctx, deadline, addr, &why, e)
        })?;
        let mut c = Conn {
            addr: addr.to_owned(),
            stream,
            wbuf: Vec::new(),
            body: Vec::new(),
            next_id: 0,
            hello: Hello::default(),
            max_msg: o.max_message_bytes,
            timeout: o.timeout,
            err: None,
            generation: 0,
        };
        let mut cmd = D::new();
        cmd.push("hello", 1i32);
        cmd.push("helloOk", true);
        cmd.push("client", client_metadata(&o.app_name));
        if !o.username.is_empty() {
            cmd.push(
                "saslSupportedMechs",
                format!("{}.{}", o.auth_source, o.username),
            );
        }
        let until = earliest(earliest(after(o.connect_timeout), deadline), limit);
        let reply = match c.round_trip(ctx, until, deadline, "admin", &cmd, &[]) {
            Ok(r) => r,
            Err(e) => {
                c.close();
                return Err(e);
            }
        };
        c.hello = Hello::read(Raw(&reply));
        if c.hello.max_wire_version < MIN_WIRE_VERSION {
            c.close();
            return Err(other(format!(
                "{addr}: wire version {} is older than MongoDB 4.2's",
                c.hello.max_wire_version
            )));
        }
        c.max_msg = c.max_msg.min(c.hello.max_message_size_bytes);
        Ok(c)
    }

    /// Runs SCRAM-SHA-256 when `o` has a username, within `o.connect_timeout`, `deadline` and
    /// `limit`; the salted password from `cache` when it has it.
    pub(crate) fn authenticate(
        &mut self,
        ctx: &Ctx,
        deadline: Option<Instant>,
        limit: Option<Instant>,
        o: &Options,
        cache: Option<&SaltCache>,
    ) -> Result<(), Error> {
        if o.username.is_empty() {
            return Ok(());
        }
        let mechs = &self.hello.sasl_supported_mechs;
        if !mechs.is_empty() && !mechs.iter().any(|m| m == MECHANISM) {
            return Err(other(format!(
                "{} offers {mechs:?} for {}, not SCRAM-SHA-256",
                self.addr, o.username
            )));
        }
        let until = earliest(earliest(after(o.connect_timeout), deadline), limit);
        let db = o.auth_source.as_str();
        let mut s = Scram::new(&o.username, &o.password)?;
        let reply = self.round_trip(
            ctx,
            until,
            deadline,
            db,
            &sasl_start(&s.client_first()),
            &[],
        )?;
        let conv = Raw(&reply).lookup("conversationId");
        let fin = s.client_final(&sasl_payload(Raw(&reply)), cache)?;
        let mut reply = self.round_trip(
            ctx,
            until,
            deadline,
            db,
            &sasl_continue(conv, fin.as_bytes()),
            &[],
        )?;
        s.verify(&sasl_payload(Raw(&reply)))?;
        for i in 0.. {
            if Raw(&reply).lookup("done").is_some_and(|v| v.truthy()) {
                return Ok(());
            }
            if i == 2 {
                break;
            }
            let cont = sasl_continue(conv, b"");
            reply = self.round_trip(ctx, until, deadline, db, &cont, &[])?;
        }
        Err(other("SCRAM: the server does not end the conversation"))
    }

    /// The server's address.
    #[must_use]
    pub fn addr(&self) -> &str {
        &self.addr
    }

    /// What the server said in answer to hello.
    #[must_use]
    pub fn hello(&self) -> &Hello {
        &self.hello
    }

    /// The largest message sent or read on it: the client's bound, or the server's when lower.
    #[must_use]
    pub fn max_message_bytes(&self) -> usize {
        self.max_msg
    }

    /// Why it is closed, `None` while it can be used.
    #[must_use]
    pub fn err(&self) -> Option<String> {
        self.err.clone().or_else(|| self.stream.broken())
    }

    /// Closes the connection.
    pub fn close(&mut self) {
        self.err
            .get_or_insert_with(|| "use of closed network connection".to_owned());
        self.stream.close();
    }

    /// Sends `cmd` to database `db`, with the document sequences `seqs`, and returns the
    /// answer. `deadline`, or the connection's timeout when it is `None`, bounds the round trip;
    /// a round trip cut by it or by `ctx` closes the connection, since its answer may still
    /// come.
    ///
    /// # Errors
    ///
    /// [`Error::Command`] for an answer with `ok: 0`; a command that cannot be written or is
    /// larger than a message may be (the connection is kept); [`Error::Net`] for the
    /// connection's error or an answer that cannot be read; [`Error::Stopped`] and
    /// [`Error::Deadline`].
    pub fn run(
        &mut self,
        ctx: &Ctx,
        deadline: Option<Instant>,
        db: &str,
        cmd: &D,
        seqs: &[Sequence<'_>],
    ) -> Result<Vec<u8>, Error> {
        let until = deadline.unwrap_or_else(|| after(self.timeout));
        self.round_trip(ctx, until, deadline, db, cmd, seqs)
    }

    /// A round trip bounded by `until`; `deadline` is the caller's, which tells its end from a
    /// timeout's.
    fn round_trip(
        &mut self,
        ctx: &Ctx,
        until: Instant,
        deadline: Option<Instant>,
        db: &str,
        cmd: &D,
        seqs: &[Sequence<'_>],
    ) -> Result<Vec<u8>, Error> {
        if let Some(why) = self.err() {
            return Err(net_error(&self.addr, std::io::ErrorKind::NotConnected, why));
        }
        // The body is the command and its database, written without copying the command.
        self.body.clear();
        self.body.extend_from_slice(&[0; 4]);
        let written = cmd
            .0
            .iter()
            .chain(std::iter::once(&E {
                key: "$db".to_owned(),
                value: Bson::String(db.to_owned()),
            }))
            .try_for_each(|e| append_elem(&mut self.body, &e.key, &e.value))
            .and_then(|()| end_document(&mut self.body, 0));
        if let Err(e) = written {
            self.body.clear();
            return Err(e);
        }
        check_size(msg_size(Raw(&self.body), seqs), self.max_msg)?;
        if ctx.is_done() {
            return Err(Error::Stopped(format!(
                "{}: before the command was sent",
                self.addr
            )));
        }
        if passed(deadline) {
            return Err(Error::Deadline(format!(
                "{}: before the command was sent",
                self.addr
            )));
        }
        self.next_id = self.next_id.wrapping_add(1);
        let id = self.next_id;
        self.wbuf.clear();
        append_msg(&mut self.wbuf, id, Raw(&self.body), seqs)?;
        let sent = if self.wbuf.capacity() > KEEP_BUFFER {
            self.stream.send_owned(std::mem::take(&mut self.wbuf))
        } else {
            self.stream.send(&self.wbuf)
        };
        if self.body.capacity() > KEEP_BUFFER {
            self.body = Vec::new();
        }
        if let Err(e) = sent.and_then(|()| self.stream.flush(ctx, until)) {
            return Err(self.fail(ctx, deadline, e));
        }
        let max = self.max_msg;
        let r = self.stream.read(ctx, until, |inbox| {
            let Some(hdr) = inbox.first_chunk::<HEADER_SIZE>() else {
                return Ok(None);
            };
            // The header is checked before the rest is waited for.
            let n = read_header(hdr, id, max).map_err(|e| e.to_string())?;
            let Some(msg) = inbox.get(..n) else {
                return Ok(None);
            };
            let m = parse_msg(msg).map_err(|e| e.to_string())?;
            if m.flags & FLAG_MORE_TO_COME != 0 {
                return Err("an answer with moreToCome, which was not asked for".to_owned());
            }
            Ok(Some((m.body.0.to_vec(), n)))
        });
        let reply = r.map_err(|e| self.fail(ctx, deadline, e))?;
        command_error(Raw(&reply))?;
        Ok(reply)
    }

    /// Closes the connection for `e` and returns it as the client's error.
    fn fail(&mut self, ctx: &Ctx, deadline: Option<Instant>, e: akit_sync_net::NetError) -> Error {
        let why = e.to_string();
        self.stream.close();
        self.err = Some(why.clone());
        classify(ctx, deadline, &self.addr, &why, e)
    }
}

/// A connection's error as the client's: [`Error::Stopped`] when `ctx` is done,
/// [`Error::Deadline`] when the caller's deadline passed, else [`Error::Net`].
fn classify(
    ctx: &Ctx,
    deadline: Option<Instant>,
    addr: &str,
    why: &str,
    e: akit_sync_net::NetError,
) -> Error {
    if ctx.is_done() || e == akit_sync_net::NetError::Stopped {
        return Error::Stopped(format!("{addr}: {why}"));
    }
    if passed(deadline) {
        return Error::Deadline(format!("{addr}: {why}"));
    }
    Error::Net(NetError {
        addr: addr.to_owned(),
        err: io_error(e),
    })
}

/// An [`Error::Net`] of `addr` of `kind` for `why`.
fn net_error(addr: &str, kind: std::io::ErrorKind, why: String) -> Error {
    Error::Net(NetError {
        addr: addr.to_owned(),
        err: std::io::Error::new(kind, why),
    })
}

/// The client's metadata sent in `hello`; the application's name cut to 128 bytes.
fn client_metadata(app: &str) -> D {
    let mut driver = D::new();
    driver.push("name", "akit-sync-mongo");
    driver.push("version", env!("CARGO_PKG_VERSION"));
    let mut os = D::new();
    os.push("type", std::env::consts::OS);
    os.push("architecture", std::env::consts::ARCH);
    let mut md = D::new();
    md.push("driver", driver);
    md.push("os", os);
    md.push("platform", "rust");
    if !app.is_empty() {
        let mut end = app.len().min(128);
        while !app.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        let mut a = D::new();
        a.push("name", app.get(..end).unwrap_or_default());
        md.push("application", a);
    }
    md
}
