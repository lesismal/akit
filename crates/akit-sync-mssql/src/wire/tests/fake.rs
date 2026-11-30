//! fit's fake TDS server (`fake_test.go`) on std threads: it negotiates encryption (TLS inside
//! the pre-login's packets, or TDS 8's TLS first), checks the login, and hands each request to
//! the test's handler.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use akio::tls::stream::Stream as TlsStream;
use akio::tls::{Certificate, PrivateKey, ServerConfig};
use akit_sync::Ctx;
use akit_sync_net::{Net, TlsFiles};

use super::super::packet::{HEADER_LEN, PKT_ATTENTION, PKT_LOGIN7, PKT_PRELOGIN, PKT_REPLY};
use super::super::prelogin::{ENCRYPT_NOT_SUP, ENCRYPT_ON, ENCRYPT_REQ};
use super::super::query::Param;
use super::super::tokens::*;
use super::super::value::{read_type_info, read_value};
use super::super::*;
use super::{bvarchar, t_done, t_env, t_feature_ack, t_info, t_login_ack, t_message};

/// Handles a request: its packet type and payload.
pub(crate) type Handle = Arc<dyn Fn(&mut Peer, u8, &[u8]) + Send + Sync>;
/// Answers the login in place of the usual answer.
pub(crate) type LoginFn = Arc<dyn Fn(&mut Peer, &[u8]) + Send + Sync>;

/// What the fake does.
#[derive(Clone)]
pub(crate) struct Opts {
    /// The pre-login's encryption answer; `no_enc` leaves the option out.
    pub(crate) enc: u8,
    pub(crate) no_enc: bool,
    pub(crate) strict: bool,
    pub(crate) tls: Option<ServerConfig>,
    pub(crate) user: String,
    pub(crate) pass: String,
    /// What the login's ENVCHANGE sets; 0 sets none.
    pub(crate) packet_size: usize,
    /// The server's messages go in packets of this size.
    pub(crate) reply_size: usize,
    pub(crate) handle: Option<Handle>,
    pub(crate) login: Option<LoginFn>,
    /// The pre-login's answer, in place of the usual one.
    pub(crate) pre: Option<Vec<u8>>,
}

struct State {
    opts: Mutex<Opts>,
    peers: Mutex<Vec<TcpStream>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    stop: AtomicBool,
    /// The client's last pre-login.
    pre_in: Mutex<Vec<u8>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A TDS server on a loopback port, its sessions on threads of their own; dropping it closes
/// them all.
pub(crate) struct Fake {
    pub(crate) addr: String,
    st: Arc<State>,
    listener: Option<TcpListener>,
    accept: Option<JoinHandle<()>>,
}

impl Fake {
    pub(crate) fn new() -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        Fake {
            addr: l.local_addr().unwrap().to_string(),
            st: Arc::new(State {
                opts: Mutex::new(Opts {
                    enc: ENCRYPT_NOT_SUP,
                    no_enc: false,
                    strict: false,
                    tls: None,
                    user: "sa".to_owned(),
                    pass: "secret".to_owned(),
                    packet_size: 4096,
                    reply_size: 4096,
                    handle: None,
                    login: None,
                    pre: None,
                }),
                peers: Mutex::new(Vec::new()),
                threads: Mutex::new(Vec::new()),
                stop: AtomicBool::new(false),
                pre_in: Mutex::new(Vec::new()),
            }),
            listener: Some(l),
            accept: None,
        }
    }

    /// Changes what the fake does, for the sessions to come and those that run.
    pub(crate) fn set(&self, f: impl FnOnce(&mut Opts)) {
        f(&mut lock(&self.st.opts));
    }

    pub(crate) fn handle(&self, h: impl Fn(&mut Peer, u8, &[u8]) + Send + Sync + 'static) {
        self.set(|o| o.handle = Some(Arc::new(h)));
    }

    pub(crate) fn login(&self, h: impl Fn(&mut Peer, &[u8]) + Send + Sync + 'static) {
        self.set(|o| o.login = Some(Arc::new(h)));
    }

    pub(crate) fn pre_in(&self) -> Vec<u8> {
        lock(&self.st.pre_in).clone()
    }

    pub(crate) fn start(mut self) -> Fake {
        let l = self.listener.take().unwrap();
        let st = Arc::clone(&self.st);
        self.accept = Some(thread::spawn(move || {
            for c in l.incoming() {
                if st.stop.load(Ordering::Acquire) {
                    return;
                }
                let Ok(c) = c else { return };
                lock(&st.peers).push(c.try_clone().unwrap());
                let st2 = Arc::clone(&st);
                let t = thread::spawn(move || serve(&st2, c));
                lock(&st.threads).push(t);
            }
        }));
        self
    }

    /// The config of a client of the fake: encryption off, a 5 s timeout.
    pub(crate) fn config(&self) -> Config {
        let o = lock(&self.st.opts);
        Config {
            address: self.addr.clone(),
            user: o.user.clone(),
            password: o.pass.clone(),
            database: "shop".to_owned(),
            encrypt: Encrypt::Off,
            timeout: Duration::from_secs(5),
            ..Config::default()
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.st.stop.store(true, Ordering::Release);
        // Wakes the accept loop.
        drop(TcpStream::connect(&self.addr));
        for p in lock(&self.st.peers).drain(..) {
            drop(p.shutdown(Shutdown::Both));
        }
        if let Some(a) = self.accept.take() {
            drop(a.join());
        }
        let threads: Vec<_> = lock(&self.st.threads).drain(..).collect();
        for t in threads {
            drop(t.join());
        }
    }
}

trait Rw: Read + Write + Send {}
impl<T: Read + Write + Send> Rw for T {}

/// A session's side of the fake: what the handlers read and write.
pub(crate) struct Peer {
    rw: Box<dyn Rw>,
    raw: TcpStream,
    reply_size: usize,
}

impl Peer {
    fn read_packet(&mut self) -> io::Result<(u8, u8, Vec<u8>)> {
        read_packet(&mut self.rw)
    }

    /// A whole message: its type and payload.
    pub(crate) fn read_msg(&mut self) -> io::Result<(u8, Vec<u8>)> {
        let mut out = Vec::new();
        loop {
            let (ty, status, body) = self.read_packet()?;
            out.extend_from_slice(&body);
            if status & 1 != 0 {
                return Ok((ty, out));
            }
        }
    }

    pub(crate) fn send(&mut self, ty: u8, b: &[u8]) {
        self.send_part(ty, b, true);
    }

    /// Part of a message, its end when `eom`.
    pub(crate) fn send_part(&mut self, ty: u8, b: &[u8], eom: bool) {
        for p in packets(ty, b, eom, self.reply_size) {
            if self.rw.write_all(&p).is_err() {
                return;
            }
        }
        drop(self.rw.flush());
    }

    /// Tokens as a reply.
    pub(crate) fn reply(&mut self, tokens: &[Vec<u8>]) {
        self.send(PKT_REPLY, &tokens.concat());
    }

    /// Writes raw bytes.
    pub(crate) fn write_raw(&mut self, b: &[u8]) {
        drop(self.rw.write_all(b));
        drop(self.rw.flush());
    }

    /// Closes the connection.
    pub(crate) fn close(&mut self) {
        drop(self.raw.shutdown(Shutdown::Both));
    }
}

fn read_packet(r: &mut dyn Read) -> io::Result<(u8, u8, Vec<u8>)> {
    let mut h = [0u8; HEADER_LEN];
    r.read_exact(&mut h)?;
    let n = usize::from(u16::from_be_bytes([h[2], h[3]]));
    let mut body = vec![0u8; n.saturating_sub(HEADER_LEN)];
    r.read_exact(&mut body)?;
    Ok((h[0], h[1], body))
}

/// `b` as packets of `size`, the last with EOM when `eom`.
fn packets(ty: u8, mut b: &[u8], eom: bool, size: usize) -> Vec<Vec<u8>> {
    let room = size - HEADER_LEN;
    let mut out = Vec::new();
    let mut first = true;
    while first || !b.is_empty() {
        first = false;
        let n = room.min(b.len());
        let mut h = vec![ty, 0, 0, 0, 0, 0, 1, 0];
        if n == b.len() && eom {
            h[1] = 1;
        }
        h[2..4].copy_from_slice(&((n + HEADER_LEN) as u16).to_be_bytes());
        h.extend_from_slice(&b[..n]);
        out.push(h);
        b = &b[n..];
    }
    out
}

/// The server's TLS handshake carried in PRELOGIN packets, then out of the way (fit's
/// `fakeHandshake`).
struct Frame {
    raw: TcpStream,
    done: Arc<AtomicBool>,
    buf: Vec<u8>,
    reply_size: usize,
}

impl Read for Frame {
    fn read(&mut self, p: &mut [u8]) -> io::Result<usize> {
        if self.done.load(Ordering::Acquire) {
            return self.raw.read(p);
        }
        if self.buf.is_empty() {
            let (_, _, body) = read_packet(&mut self.raw)?;
            self.buf = body;
        }
        let n = p.len().min(self.buf.len());
        p[..n].copy_from_slice(&self.buf[..n]);
        self.buf.drain(..n);
        Ok(n)
    }
}

impl Write for Frame {
    fn write(&mut self, p: &[u8]) -> io::Result<usize> {
        if self.done.load(Ordering::Acquire) {
            return self.raw.write(p);
        }
        for pk in packets(PKT_PRELOGIN, p, true, self.reply_size) {
            self.raw.write_all(&pk)?;
        }
        Ok(p.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.raw.flush()
    }
}

fn serve(st: &State, c: TcpStream) {
    let o = lock(&st.opts).clone();
    let raw = c.try_clone().unwrap();
    let mut rw: Box<dyn Rw> = Box::new(c.try_clone().unwrap());
    if o.strict {
        let mut t = TlsStream::server(o.tls.as_ref().unwrap(), c.try_clone().unwrap());
        if t.handshake().is_err() {
            return;
        }
        rw = Box::new(t);
    }
    let mut p = Peer {
        rw,
        raw,
        reply_size: o.reply_size,
    };
    let Ok((_, pre_in)) = p.read_msg() else {
        return;
    };
    *lock(&st.pre_in) = pre_in;
    let pre = if let Some(pre) = &o.pre {
        pre.clone()
    } else if o.no_enc {
        vec![0, 0, 6, 0, 6, 0xff, 16, 0, 0x10, 0x2d, 0, 0]
    } else {
        vec![
            0, 0, 11, 0, 6, 1, 0, 17, 0, 1, 0xff, 16, 0, 0x10, 0x2d, 0, 0, o.enc,
        ]
    };
    p.send(PKT_REPLY, &pre);
    if !o.strict && !o.no_enc && (o.enc == ENCRYPT_ON || o.enc == ENCRYPT_REQ) {
        let done = Arc::new(AtomicBool::new(false));
        let f = Frame {
            raw: c.try_clone().unwrap(),
            done: Arc::clone(&done),
            buf: Vec::new(),
            reply_size: o.reply_size,
        };
        let mut t = TlsStream::server(o.tls.as_ref().unwrap(), f);
        if t.handshake().is_err() {
            return;
        }
        done.store(true, Ordering::Release);
        p.rw = Box::new(t);
    }
    let Ok((ty, body)) = p.read_msg() else { return };
    if ty != PKT_LOGIN7 {
        return;
    }
    let login = lock(&st.opts).login.clone();
    if let Some(l) = login {
        l(&mut p, &body);
    } else {
        let user = ucs2_string(&login_field(&body, 40));
        let mut pass = login_field(&body, 44);
        for x in &mut pass {
            *x = (*x ^ 0xa5).rotate_left(4);
        }
        let pass = ucs2_string(&pass);
        if user != o.user || pass != o.pass {
            p.reply(&[
                t_message(
                    TOK_ERROR,
                    18456,
                    14,
                    &format!("Login failed for user '{user}'."),
                ),
                t_done(TOK_DONE, DONE_ERROR, 0),
            ]);
            return;
        }
        let mut toks = vec![
            t_env(1, &bvarchar("shop")),
            t_env(7, &[5, 0x09, 0x04, 0xd0, 0x00, 0x34]),
        ];
        if o.packet_size > 0 {
            toks.push(t_env(4, &bvarchar(&o.packet_size.to_string())));
        }
        toks.extend([
            t_info(5701, "Changed database context to 'shop'."),
            t_login_ack(),
            t_feature_ack(),
            t_done(TOK_DONE, 0, 0),
        ]);
        p.reply(&toks);
    }
    loop {
        let Ok((ty, body)) = p.read_msg() else { return };
        if ty == PKT_ATTENTION {
            p.reply(&[t_done(TOK_DONE, DONE_ATTN, 0)]);
            continue;
        }
        let handle = lock(&st.opts).handle.clone();
        match handle {
            Some(h) => h(&mut p, ty, &body),
            None => p.reply(&[t_done(TOK_DONE, 0, 0)]),
        }
    }
}

/// A LOGIN7 field by its offset's place.
pub(crate) fn login_field(b: &[u8], at: usize) -> Vec<u8> {
    let off = usize::from(u16::from_le_bytes([b[at], b[at + 1]]));
    let n = usize::from(u16::from_le_bytes([b[at + 2], b[at + 3]]));
    b[off..off + 2 * n].to_vec()
}

/// A parameter of an RPC request, as the fake reads it.
#[derive(Debug, Clone)]
pub(crate) struct RpcParam {
    pub(crate) name: String,
    pub(crate) output: bool,
    pub(crate) col: Column,
    pub(crate) value: Value,
}

/// An RPC request: its procedure (a name, or an id's text), transaction descriptor and
/// parameters.
pub(crate) fn parse_rpc(body: &[u8]) -> (String, [u8; 8], Vec<RpcParam>) {
    let total = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
    let tx: [u8; 8] = body[10..18].try_into().unwrap();
    let mut r = Reader::new(&body[total..]);
    let id = r.u16().unwrap();
    let proc_name = if id == 0xffff {
        r.u16().unwrap().to_string()
    } else {
        ucs2_string(r.take(usize::from(id) * 2).unwrap())
    };
    r.u16().unwrap();
    let mut params = Vec::new();
    while r.pos() < body.len() - total {
        let name = r.b_varchar().unwrap();
        let output = r.u8().unwrap() & 1 != 0;
        let col = read_type_info(&mut r, false).unwrap();
        let value = read_value(&mut r, &col, 1 << 30).unwrap();
        params.push(RpcParam {
            name,
            output,
            col,
            value,
        });
    }
    (proc_name, tx, params)
}

/// A SQL batch's text and transaction descriptor.
pub(crate) fn batch_sql(body: &[u8]) -> (String, [u8; 8]) {
    let total = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
    let tx: [u8; 8] = body[10..18].try_into().unwrap();
    (ucs2_string(&body[total..]), tx)
}

/// A request's SQL: a batch's text, or `sp_executesql`'s `@stmt`.
pub(crate) fn request_sql(ty: u8, body: &[u8]) -> String {
    if ty == packet::PKT_RPC {
        match parse_rpc(body).2.first().map(|p| p.value.clone()) {
            Some(Value::String(s)) => s,
            _ => String::new(),
        }
    } else {
        batch_sql(body).0
    }
}

/// A self-signed certificate for 127.0.0.1: the CA file of a client that trusts it, and a
/// server's configuration, with `alpn` when given; the CA file's directory goes with the
/// [`TempDir`].
pub(crate) fn test_cert(alpn: Option<&str>) -> (TlsFiles, ServerConfig, TempDir) {
    let (cert, key) = akio_x509::generate_simple_self_signed(["127.0.0.1"]).unwrap();
    let cert_pem = cert.to_pem();
    let chain = Certificate::from_pem(cert_pem.as_bytes()).unwrap();
    let k = PrivateKey::from_pem(key.to_pkcs8_pem().as_bytes()).unwrap();
    let mut b = ServerConfig::builder(chain, k);
    if let Some(p) = alpn {
        b = b.alpn([p]);
    }
    let dir = std::env::temp_dir().join(format!(
        "akit-sync-mssql-{}-{}",
        std::process::id(),
        CERTS.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let ca = dir.join("ca.pem");
    std::fs::write(&ca, cert_pem).unwrap();
    (
        TlsFiles {
            ca_file: ca.to_string_lossy().into_owned(),
            ..TlsFiles::default()
        },
        b.build().unwrap(),
        TempDir(dir),
    )
}

/// A directory removed when it goes.
pub(crate) struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

static CERTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The engine the tests' connections are dialled by.
pub(crate) fn net() -> Net {
    static NET: std::sync::OnceLock<Net> = std::sync::OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

/// A connection to the fake with its config.
pub(crate) fn dial(f: &Fake) -> Conn {
    Conn::dial(&net(), &f.config(), &Ctx::new()).unwrap()
}

/// A parameter of `value`.
pub(crate) fn arg(v: Value) -> Param {
    Param::value(v)
}
