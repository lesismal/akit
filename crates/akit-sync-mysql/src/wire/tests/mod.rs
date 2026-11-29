//! fit's `sync/mysql/wire` tests, against an in-process fake server: a `std` listener on a
//! thread of its own reading and writing packets as a server does, its script saying what it
//! answers.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::type_complexity
)]

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use akio::tls::stream::Stream as TlsStream;
use akio::tls::{Certificate, ClientConfig, PrivateKey, RootCerts, ServerConfig};
use akit_sync::Ctx;
use akit_sync_net::Net;

use super::auth::*;
use super::packet::{MAX_PAYLOAD, Rd, append_len_enc, append_len_enc_bytes, put_header};
use super::value::*;
use super::*;

mod auth;
mod cover;
mod literal;
mod query;
mod replica;
mod stmt;

/// The fake's script ends: the client left, or the test is over.
struct FakeEnd;

fn end() -> ! {
    resume_unwind(Box::new(FakeEnd))
}

enum FakeConn {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

/// The server's end of a connection in the tests.
pub(super) struct Fake {
    conn: FakeConn,
    /// What is written while capturing, sent in one write by [`Fake::flush_capture`].
    capture: Option<Vec<u8>>,
    pub(super) seq: u8,
    pub(super) caps: u32,
    pub(super) scramble: Vec<u8>,
    pub(super) user: String,
    pub(super) auth: Vec<u8>,
    pub(super) db: String,
    pub(super) plugin: String,
    errors: Arc<Mutex<Vec<String>>>,
}

/// A fake server: dropping it ends its script and checks it saw nothing wrong.
pub(super) struct Server {
    pub(super) addr: String,
    stop: Arc<AtomicBool>,
    conn: Arc<Mutex<Option<TcpStream>>>,
    errors: Arc<Mutex<Vec<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(c) = self.conn.lock().unwrap().take() {
            let _ = c.shutdown(Shutdown::Both);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let errors = self.errors.lock().unwrap();
        if !thread::panicking() {
            assert!(errors.is_empty(), "the fake server: {errors:?}");
        }
    }
}

/// Listens and runs `script` for the first connection.
pub(super) fn serve(script: impl FnOnce(&mut Fake) + Send + 'static) -> Server {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    l.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let conn = Arc::new(Mutex::new(None));
    let errors = Arc::new(Mutex::new(Vec::new()));
    let (stop2, conn2, errors2) = (stop.clone(), conn.clone(), errors.clone());
    let thread = thread::spawn(move || {
        let s = loop {
            match l.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if stop2.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(2));
                }
                Err(_) => return,
            }
        };
        s.set_nonblocking(false).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        s.set_nodelay(true).unwrap();
        *conn2.lock().unwrap() = Some(s.try_clone().unwrap());
        let mut f = Fake {
            conn: FakeConn::Plain(s),
            capture: None,
            seq: 0,
            caps: 0,
            scramble: b"abcdefghij0123456789".to_vec(),
            user: String::new(),
            auth: Vec::new(),
            db: String::new(),
            plugin: String::new(),
            errors: errors2.clone(),
        };
        let r = catch_unwind(AssertUnwindSafe(|| script(&mut f)));
        if let Err(p) = r {
            if !p.is::<FakeEnd>() {
                let msg = p
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_default();
                errors2.lock().unwrap().push(format!("panicked: {msg}"));
            }
        }
        f.close();
    });
    Server {
        addr,
        stop,
        conn,
        errors,
        thread: Some(thread),
    }
}

/// The fake server's certificate for 127.0.0.1, and the client's configuration trusting it.
fn certs() -> &'static (ServerConfig, ClientConfig) {
    static CERTS: OnceLock<(ServerConfig, ClientConfig)> = OnceLock::new();
    CERTS.get_or_init(|| {
        let (cert, key) = akio_x509::generate_simple_self_signed(["127.0.0.1"]).unwrap();
        let cert = Certificate::from_der(cert.as_der().to_vec());
        let key = PrivateKey::from_pkcs8_der(key.to_pkcs8_der());
        let mut roots = RootCerts::empty();
        roots.add(&cert).unwrap();
        let s = ServerConfig::builder(vec![cert], key).build().unwrap();
        let c = ClientConfig::builder().roots(roots).build().unwrap();
        (s, c)
    })
}

pub(super) fn client_tls() -> ClientConfig {
    certs().1.clone()
}

/// A test RSA key (2048 bits, made for these tests): its private half, and its public half as
/// `PUBLIC KEY` and as `RSA PUBLIC KEY`.
pub(super) const RSA_PRIVATE_PEM: &str = "-----BEGIN RSA PRIVATE KEY-----
MIIEpAIBAAKCAQEA7dtsXZSgXuUs/SP2zujvnVH3oQ9GuWXJ7QWigh6AouEEnZhp
ewjEi/SB7y0YOfG+pHqFtyeLYt32bFpYNlUJWDWC30Vj/ql7H/C65WSXziNuHC5N
VcAtS5U37H8MC6qkFIqAc0VsNJGBYE9L5ZpPSwwuNJ8DunNzfTO3dMZXFR9dRu7L
oHLkzXx9S8bC4QBJvA1ZYwN/fLenkZY4w4qijoLem2Uw0fQRBme/+AbUFh7TyMai
ruP8uLmnaqf4y/1Q2TcaWbSQvBDTL7X+msa9Znh//5ipDorIQA9oWvy6KQjNWJci
9v53mcRaOkQzE20P7QT4AX8dlISSHUlRlHIxgwIDAQABAoIBABqFC3kHmDXcYX67
4snBCO5GdFCdzmnfYnst1KejVP5UDlqv4prYKGneUhpjsb7MKFBYZM4993mHe/Eq
xYkRRCB0nunb58E+Dj9KbNwkshRGuQElXHQCIEq8EWcp5yLp3K95nca8Z8sYqg8d
6D1qTgr1CbXOQPEp7Cd6e6rmblEpXgWMvKf3yRRUPIZkYGBJj41QmS7/Gq78AFGd
iekZjlxFv6auKMYGWkrkgv5n9jUoGvQuaVYhGxar+oFSGFuVAMPgrqPE0weJpTe1
Ul/7nPuxmqVQJisEi4OUbdgtdy7D5ePkHyvhXVOnsSJNCAdnoVipteLHnXdcYcOj
Ro2V+PkCgYEA/frMNJ7Hj/nWQKhOF1dhdg54FKEW2YWN2gzhBn4d65+pCesVRU0/
trhR/2XagIYK0+QEBLDFq0eaCwIrtj8kxY7zP1DxDg2lcr3ScGvRO0xUlC7+rJ0w
wirhxD/v2MaNONhkqeDv9/mX2t9kYAgbUPcilOoG9BK4IXLfSH4Aae8CgYEA77/L
NKOM0HX9cZ/UyPGSOE16IlUYjujPXfsPiG9GZ8KZFsjX3+FeDPlykEu4MwLgY6m2
r+lcviDARloZnOqfJQ/8gaT30xvYRhYUHGEhILq4PzxgREsjfacH0tIqt69hqpSE
WOyOeUie9sEQuLe87SlHTasNyZ4Kw0b72BQmFa0CgYEA1HaBbWOGPgMaIGyrJwuK
FGB2Q4ueucjnqYkslWnbTcj6d7mYyaidrBT1Q1nJN8rqM+eDFQlr0qTLUHo4ZvTb
pgi3pDfp73+q8BmreTA4kAqClpPZqDy3FTcaNjnmQsmWSf979kCdfivlxMssBMnD
UC/tVfWQa41dS131O4dsgTECgYAQoVs1IYspAqY79XxLHAaqhSVNsF1tvFR2Dm47
ZoyZsfPwkqn2y6k8eSkrPTVfxHlQMHuNpEBcp+TufF1+dv/nED7Rt2HBcRMFeY6X
kV086fbR3BxJYHTryGRQiWeRKkc6D+dGS9JuM01jjGzeg1BFmzFo/86LB71zYj8h
8/PYWQKBgQDFFjkV6PUD87llIk8/7LIThC7T7L929wZXSO5Cd+rCgYUqQoRdLoPg
hcQ9fKSz042vtdxvRdnU/L+AQe7CErkFHMSCxmlhtND3sdoahCFn+EkgI3XA9Ncw
4K22Uhg59ECrEupp6CYUr3g8D9n9uo97r4xVMZ6I0XoWG6MpSPN4gw==
-----END RSA PRIVATE KEY-----
";
pub(super) const RSA_PEM: &str = "-----BEGIN PUBLIC KEY-----
MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA7dtsXZSgXuUs/SP2zujv
nVH3oQ9GuWXJ7QWigh6AouEEnZhpewjEi/SB7y0YOfG+pHqFtyeLYt32bFpYNlUJ
WDWC30Vj/ql7H/C65WSXziNuHC5NVcAtS5U37H8MC6qkFIqAc0VsNJGBYE9L5ZpP
SwwuNJ8DunNzfTO3dMZXFR9dRu7LoHLkzXx9S8bC4QBJvA1ZYwN/fLenkZY4w4qi
joLem2Uw0fQRBme/+AbUFh7TyMairuP8uLmnaqf4y/1Q2TcaWbSQvBDTL7X+msa9
Znh//5ipDorIQA9oWvy6KQjNWJci9v53mcRaOkQzE20P7QT4AX8dlISSHUlRlHIx
gwIDAQAB
-----END PUBLIC KEY-----
";
pub(super) const RSA_PKCS1_PEM: &str = "-----BEGIN RSA PUBLIC KEY-----
MIIBCgKCAQEA7dtsXZSgXuUs/SP2zujvnVH3oQ9GuWXJ7QWigh6AouEEnZhpewjE
i/SB7y0YOfG+pHqFtyeLYt32bFpYNlUJWDWC30Vj/ql7H/C65WSXziNuHC5NVcAt
S5U37H8MC6qkFIqAc0VsNJGBYE9L5ZpPSwwuNJ8DunNzfTO3dMZXFR9dRu7LoHLk
zXx9S8bC4QBJvA1ZYwN/fLenkZY4w4qijoLem2Uw0fQRBme/+AbUFh7TyMairuP8
uLmnaqf4y/1Q2TcaWbSQvBDTL7X+msa9Znh//5ipDorIQA9oWvy6KQjNWJci9v53
mcRaOkQzE20P7QT4AX8dlISSHUlRlHIxgwIDAQAB
-----END RSA PUBLIC KEY-----
";

pub(super) fn test_rsa() -> rsa::PublicKey {
    parse_public_key(RSA_PEM.as_bytes()).unwrap()
}

fn test_rsa_private() -> rsa::PrivateKey {
    let blocks = akio_crypto::pem::decode(RSA_PRIVATE_PEM.as_bytes()).unwrap();
    rsa::PrivateKey::from_pkcs1_der(&blocks[0].1).unwrap()
}

pub(super) const FAKE_CAPS: u32 = CAP_LONG_PASSWORD
    | CAP_LONG_FLAG
    | CAP_CONNECT_WITH_DB
    | CAP_PROTOCOL41
    | CAP_TRANSACTIONS
    | CAP_SECURE_CONNECTION
    | CAP_MULTI_RESULTS
    | CAP_PS_MULTI_RESULTS
    | CAP_PLUGIN_AUTH
    | CAP_PLUGIN_AUTH_LEN_ENC;

impl Fake {
    /// Records a failure of the test seen by the fake.
    pub(super) fn error(&self, msg: impl Into<String>) {
        self.errors.lock().unwrap().push(msg.into());
    }

    fn read_exact(&mut self, b: &mut [u8]) {
        let r = match &mut self.conn {
            FakeConn::Plain(s) => s.read_exact(b),
            FakeConn::Tls(t) => t.read_exact(b),
        };
        if r.is_err() {
            end();
        }
    }

    /// Writes bytes as they are, or captures them.
    pub(super) fn raw_write(&mut self, b: &[u8]) {
        if let Some(c) = &mut self.capture {
            c.extend_from_slice(b);
            return;
        }
        let r = match &mut self.conn {
            FakeConn::Plain(s) => s.write_all(b),
            FakeConn::Tls(t) => t.write_all(b).and_then(|()| t.flush()),
        };
        if r.is_err() {
            end();
        }
    }

    /// Captures what is written from now until [`flush_capture`](Fake::flush_capture).
    pub(super) fn start_capture(&mut self) {
        self.capture = Some(Vec::new());
    }

    /// Writes what was captured in one write.
    pub(super) fn flush_capture(&mut self) {
        if let Some(b) = self.capture.take() {
            self.raw_write(&b);
        }
    }

    /// Closes the connection, both ways.
    pub(super) fn close(&mut self) {
        match &mut self.conn {
            FakeConn::Plain(s) => {
                let _ = s.shutdown(Shutdown::Both);
            }
            FakeConn::Tls(t) => {
                let _ = t.get_ref().shutdown(Shutdown::Both);
            }
        }
    }

    /// Reads until the client hangs up.
    pub(super) fn drain(&mut self) -> ! {
        let mut b = [0u8; 4096];
        loop {
            let r = match &mut self.conn {
                FakeConn::Plain(s) => s.read(&mut b),
                FakeConn::Tls(t) => t.read(&mut b),
            };
            if !matches!(r, Ok(n) if n > 0) {
                end();
            }
        }
    }

    /// Reads a logical packet; at the stream's end the script stops.
    pub(super) fn read(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let mut h = [0u8; 4];
            self.read_exact(&mut h);
            let n = usize::from(h[0]) | usize::from(h[1]) << 8 | usize::from(h[2]) << 16;
            if h[3] != self.seq {
                self.error(format!("fake: packet {}, expected {}", h[3], self.seq));
            }
            self.seq = h[3].wrapping_add(1);
            let at = out.len();
            out.resize(at + n, 0);
            self.read_exact(&mut out[at..]);
            if n < MAX_PAYLOAD {
                return out;
            }
        }
    }

    /// Reads a command: its byte and its body.
    pub(super) fn cmd(&mut self) -> (u8, Vec<u8>) {
        self.seq = 0;
        let p = self.read();
        if p.is_empty() {
            self.error("fake: an empty command");
            return (0, Vec::new());
        }
        (p[0], p[1..].to_vec())
    }

    /// Writes a logical packet, split as the protocol splits it.
    pub(super) fn write(&mut self, mut p: &[u8]) {
        loop {
            let n = p.len().min(MAX_PAYLOAD);
            let mut b = vec![0u8; 4];
            put_header(&mut b, n, self.seq);
            self.seq = self.seq.wrapping_add(1);
            b.extend_from_slice(&p[..n]);
            self.raw_write(&b);
            p = &p[n..];
            if n < MAX_PAYLOAD {
                return;
            }
        }
    }

    /// Sends the handshake with `plugin` and the server's `caps`.
    pub(super) fn greet(&mut self, version: &str, caps: u32, plugin: &str) {
        let mut b = vec![10];
        b.extend_from_slice(version.as_bytes());
        b.push(0);
        b.extend_from_slice(&42u32.to_le_bytes());
        b.extend_from_slice(&self.scramble[..8]);
        b.push(0);
        b.extend_from_slice(&(caps as u16).to_le_bytes());
        b.push(45);
        b.extend_from_slice(&STATUS_AUTOCOMMIT.to_le_bytes());
        b.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
        b.push((self.scramble.len() + 1) as u8);
        b.extend_from_slice(&[0; 10]);
        b.extend_from_slice(&self.scramble.clone()[8..]);
        b.push(0);
        b.extend_from_slice(plugin.as_bytes());
        b.push(0);
        self.write(&b);
    }

    /// Reads the handshake response, through TLS when the client asks for it.
    pub(super) fn response(&mut self) {
        let mut p = self.read();
        let caps = Rd::new(&p).u32();
        self.caps = caps;
        if p.len() == 32 {
            if self.caps & CAP_SSL == 0 {
                self.error("fake: an SSL request without CAP_SSL");
            }
            let FakeConn::Plain(s) = &self.conn else {
                panic!("TLS twice");
            };
            let s = s.try_clone().unwrap();
            let mut t = TlsStream::server(&certs().0, s);
            if t.handshake().is_err() {
                end();
            }
            self.conn = FakeConn::Tls(Box::new(t));
            p = self.read();
        }
        let mut r = Rd::new(&p);
        r.take(32);
        self.user = String::from_utf8_lossy(r.nul()).into_owned();
        self.auth = if self.caps & CAP_PLUGIN_AUTH_LEN_ENC != 0 {
            r.len_enc_bytes().unwrap_or_default().to_vec()
        } else {
            let n = usize::from(r.u8());
            r.take(n).unwrap_or_default().to_vec()
        };
        if self.caps & CAP_CONNECT_WITH_DB != 0 {
            self.db = String::from_utf8_lossy(r.nul()).into_owned();
        }
        self.plugin = String::from_utf8_lossy(r.nul()).into_owned();
        if r.bad {
            self.error("fake: a malformed handshake response");
        }
    }

    /// Reads a password encrypted as the client does: RSA-OAEP (SHA-1) of the password and a
    /// NUL, XORed with the scramble.
    pub(super) fn decrypt(&self, b: &[u8]) -> String {
        let Ok(mut plain) = test_rsa_private().decrypt_oaep(rsa::HashAlg::Sha1, b, b"") else {
            self.error("fake: decrypting");
            return String::new();
        };
        for (i, c) in plain.iter_mut().enumerate() {
            *c ^= self.scramble[i % self.scramble.len()];
        }
        if plain.last() == Some(&0) {
            plain.pop();
        }
        String::from_utf8_lossy(&plain).into_owned()
    }

    /// Sends an OK packet.
    pub(super) fn ok(&mut self, affected: u64, insert_id: u64, status: u16) {
        let mut b = vec![0];
        append_len_enc(&mut b, affected);
        append_len_enc(&mut b, insert_id);
        b.extend_from_slice(&status.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        self.write(&b);
    }

    /// Sends what ends a result set: EOF, or OK with 0xfe with DEPRECATE_EOF.
    pub(super) fn end(&mut self, status: u16) {
        let mut b = vec![0xfe, 0, 0];
        b.extend_from_slice(&status.to_le_bytes());
        if self.caps & CAP_DEPRECATE_EOF != 0 {
            b.extend_from_slice(&[0, 0]);
        }
        self.write(&b);
    }

    pub(super) fn eof(&mut self) {
        if self.caps & CAP_DEPRECATE_EOF == 0 {
            self.write(&[0xfe, 0, 0, STATUS_AUTOCOMMIT as u8, 0]);
        }
    }

    /// Sends an ERR packet.
    pub(super) fn fail(&mut self, code: u16, state: &str, msg: &str) {
        let mut b = vec![0xff];
        b.extend_from_slice(&code.to_le_bytes());
        if !state.is_empty() {
            b.push(b'#');
            b.extend_from_slice(state.as_bytes());
        }
        b.extend_from_slice(msg.as_bytes());
        self.write(&b);
    }

    /// Answers a native-password client: the greeting, its response, OK.
    pub(super) fn login(&mut self, caps: u32) {
        self.greet("8.0.40", caps, PLUGIN_NATIVE);
        self.response();
        self.ok(0, 0, STATUS_AUTOCOMMIT);
    }

    /// Sends a column count and the columns.
    pub(super) fn columns(&mut self, cols: &[Column]) {
        let mut b = Vec::new();
        append_len_enc(&mut b, cols.len() as u64);
        self.write(&b);
        for c in cols {
            self.write(&col_def(c));
        }
        self.eof();
    }

    /// Sends a text row; `None` is NULL.
    pub(super) fn text_row(&mut self, vals: &[Option<&[u8]>]) {
        let mut b = Vec::new();
        for v in vals {
            match v {
                None => b.push(0xfb),
                Some(v) => append_len_enc_bytes(&mut b, v),
            }
        }
        self.write(&b);
    }

    /// A text row of one value.
    pub(super) fn row1(&mut self, v: &[u8]) {
        self.text_row(&[Some(v)]);
    }
}

pub(super) fn col_def(c: &Column) -> Vec<u8> {
    let mut b = Vec::new();
    append_len_enc_bytes(&mut b, b"def");
    for s in [&c.schema, &c.table, &c.org_table, &c.name, &c.org_name] {
        append_len_enc_bytes(&mut b, s.as_bytes());
    }
    b.push(0x0c);
    b.extend_from_slice(&c.collation.to_le_bytes());
    b.extend_from_slice(&c.length.to_le_bytes());
    b.push(c.typ);
    b.extend_from_slice(&c.flags.to_le_bytes());
    b.extend_from_slice(&[c.decimals, 0, 0]);
    b
}

/// A column of `name` and `typ`.
pub(super) fn col(name: &str, typ: u8) -> Column {
    Column {
        name: name.to_owned(),
        typ,
        ..Column::default()
    }
}

/// A column of `name`, `typ` and `flags`.
pub(super) fn colf(name: &str, typ: u8, flags: u16) -> Column {
    Column {
        flags,
        ..col(name, typ)
    }
}

/// The engine the tests' connections are dialled by.
pub(super) fn net() -> &'static Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap())
}

/// A configuration for `addr` as user `u`.
pub(super) fn cfg(addr: &str) -> Config {
    Config {
        address: addr.to_owned(),
        user: "u".to_owned(),
        timeout: Duration::from_secs(30),
        ..Config::default()
    }
}

pub(super) fn dial(c: Config) -> Result<Conn, Error> {
    Conn::dial(net(), c, &Ctx::new())
}

pub(super) fn dial_t(c: Config) -> Conn {
    dial(c).unwrap()
}

/// The values of the current row, owned.
pub(super) fn row_of(r: &Rows<'_>) -> Vec<Owned> {
    r.values().map(Owned::from).collect()
}

/// A [`Value`] owned, to compare.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Owned {
    Null,
    Int(i64),
    Uint(u64),
    Float(f32),
    Double(f64),
    DateTime(DateTime),
    Time(i64),
    Bytes(Vec<u8>),
}

impl From<Value<'_>> for Owned {
    fn from(v: Value<'_>) -> Owned {
        match v {
            Value::Null => Owned::Null,
            Value::Int(v) => Owned::Int(v),
            Value::Uint(v) => Owned::Uint(v),
            Value::Float(v) => Owned::Float(v),
            Value::Double(v) => Owned::Double(v),
            Value::DateTime(v) => Owned::DateTime(v),
            Value::Time(v) => Owned::Time(v),
            Value::Bytes(v) => Owned::Bytes(v.to_vec()),
        }
    }
}

pub(super) fn bytes(s: &str) -> Owned {
    Owned::Bytes(s.as_bytes().to_vec())
}

/// A `DateTime` of its parts.
pub(super) fn dt(
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    microsecond: u32,
) -> DateTime {
    DateTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
        microsecond,
    }
}

/// Microseconds of hours, minutes, seconds and microseconds.
pub(super) fn hms(h: i64, m: i64, s: i64, us: i64) -> i64 {
    ((h * 60 + m) * 60 + s) * 1_000_000 + us
}

/// Whether `e`'s text holds `want`.
#[track_caller]
pub(super) fn assert_err<T: fmt::Debug>(r: Result<T, Error>, want: &str) -> Error {
    match r {
        Ok(v) => panic!("got {v:?}, want an error with {want:?}"),
        Err(e) => {
            assert!(e.to_string().contains(want), "got {e}, want {want:?}");
            e
        }
    }
}

/// Decodes a binary value of `col` from `b`, as the client reads it.
pub(super) fn binary_owned(col: &Column, b: &[u8]) -> (Owned, bool, usize) {
    let mut r = Rd::new(b);
    let cell = binary_value(col, &mut r);
    let v = Owned::from(cell.value(b));
    (v, r.bad, r.left().len())
}
