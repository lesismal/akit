//! fit's `sync/postgres/wire` tests against a scripted PostgreSQL backend in the process (fit's
//! `fake_test.go`): a `std` listener on a thread, each connection running the test's script on
//! a thread of its own, TLS offered when a certificate is set, cancel requests counted.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::type_complexity
)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use akio::tls::{RootCerts, ServerConfig};
use akio_crypto::base64::STANDARD;
use akio_crypto::hash::Sha256;
use akio_crypto::mac::Hmac;
use akit_sync::Ctx;
use akit_sync_net::Net;

use super::{CANCEL_CODE, Config, Conn, Error, SSL_REQUEST_CODE, SslMode};

mod auth;
mod copy;
mod gone;
mod query;
mod replication;
mod types;
mod wire;

/// The client engine every test's connections are dialled by.
pub(super) fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

/// Connects with a context of its own.
pub(super) fn connect(cfg: Config) -> Result<Conn, Error> {
    Conn::connect(&net(), &Ctx::new(), cfg)
}

/// The fake's connection: plain, or TLS after an `SSLRequest`.
enum FakeIo {
    Tcp(TcpStream),
    Tls(Box<akio::tls::stream::Stream<TcpStream>>),
    Gone,
}

/// The script's side of one connection.
pub(super) struct Fake {
    io: FakeIo,
    cert: Option<ServerConfig>,
    /// Bytes read before the script began (the first message's head).
    pending: Vec<u8>,
    fails: Arc<Mutex<Vec<String>>>,
    pub(super) params: HashMap<String, String>,
    pub(super) last: Vec<u8>,
}

pub(super) type Script = Arc<dyn Fn(&mut Fake) + Send + Sync>;

/// What a fake server offers.
#[derive(Default, Clone)]
pub(super) struct FakeOpts {
    pub(super) cert: Option<ServerConfig>,
    pub(super) cancels: Option<Sender<(u32, u32)>>,
}

/// A fake server: its address; what its scripts found wrong fails the test when it goes.
pub(super) struct FakeServer {
    pub(super) addr: String,
    fails: Arc<Mutex<Vec<String>>>,
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        let fails = self.fails.lock().unwrap().clone();
        if !std::thread::panicking() && !fails.is_empty() {
            panic!("the fake server: {fails:?}");
        }
    }
}

pub(super) fn fake_server(script: impl Fn(&mut Fake) + Send + Sync + 'static) -> FakeServer {
    fake_server_opts(FakeOpts::default(), script)
}

pub(super) fn fake_server_opts(
    o: FakeOpts,
    script: impl Fn(&mut Fake) + Send + Sync + 'static,
) -> FakeServer {
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap().to_string();
    let fails = Arc::new(Mutex::new(Vec::new()));
    let script: Script = Arc::new(script);
    let f2 = Arc::clone(&fails);
    std::thread::spawn(move || {
        for nc in ln.incoming() {
            let Ok(mut nc) = nc else { return };
            let (o, script, fails) = (o.clone(), Arc::clone(&script), Arc::clone(&f2));
            std::thread::spawn(move || {
                // A hang guard.
                let _ = nc.set_read_timeout(Some(Duration::from_secs(60)));
                let _ = nc.set_write_timeout(Some(Duration::from_secs(60)));
                let mut head = [0u8; 8];
                if nc.read_exact(&mut head).is_err() {
                    return;
                }
                if u32::from_be_bytes(head[4..8].try_into().unwrap()) == CANCEL_CODE {
                    let mut b = [0u8; 8];
                    let _ = nc.read_exact(&mut b);
                    if let Some(c) = &o.cancels {
                        let pid = u32::from_be_bytes(b[..4].try_into().unwrap());
                        let secret = u32::from_be_bytes(b[4..].try_into().unwrap());
                        let _ = c.send((pid, secret));
                    }
                    return;
                }
                let mut f = Fake {
                    io: FakeIo::Tcp(nc),
                    cert: o.cert.clone(),
                    pending: head.to_vec(),
                    fails,
                    params: HashMap::new(),
                    last: Vec::new(),
                };
                script(&mut f);
                f.close();
            });
        }
    });
    FakeServer { addr, fails }
}

pub(super) fn u32b(v: u32) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

pub(super) fn u16b(v: u16) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

pub(super) fn u64b(v: u64) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

pub(super) fn cs(s: &str) -> Vec<u8> {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    b
}

pub(super) fn hmac(key: &[u8], msg: &str) -> [u8; 32] {
    Hmac::<Sha256>::mac(key, msg.as_bytes())
}

impl Fake {
    /// Records what the script found wrong: the test fails with it.
    pub(super) fn fail(&self, what: String) {
        self.fails.lock().unwrap().push(what);
    }

    fn raw_read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if !self.pending.is_empty() {
            let n = buf.len().min(self.pending.len());
            buf[..n].copy_from_slice(&self.pending[..n]);
            self.pending.drain(..n);
            return Ok(n);
        }
        match &mut self.io {
            FakeIo::Tcp(t) => t.read(buf),
            FakeIo::Tls(t) => t.read(buf),
            FakeIo::Gone => Ok(0),
        }
    }

    fn read_n(&mut self, n: usize) -> Option<Vec<u8>> {
        let mut b = vec![0u8; n];
        let mut at = 0;
        while at < n {
            match self.raw_read(&mut b[at..]) {
                Ok(0) | Err(_) => return None,
                Ok(k) => at += k,
            }
        }
        Some(b)
    }

    /// Writes `b` as it is.
    pub(super) fn write(&mut self, b: &[u8]) {
        let _ = match &mut self.io {
            FakeIo::Tcp(t) => t.write_all(b),
            FakeIo::Tls(t) => t.write_all(b),
            FakeIo::Gone => Ok(()),
        };
    }

    /// Closes the connection.
    pub(super) fn close(&mut self) {
        match std::mem::replace(&mut self.io, FakeIo::Gone) {
            FakeIo::Tcp(t) => {
                let _ = t.shutdown(Shutdown::Both);
            }
            FakeIo::Tls(t) => {
                let _ = t.get_ref().shutdown(Shutdown::Both);
            }
            FakeIo::Gone => {}
        }
    }

    /// Reads the startup message, answering an `SSLRequest` first.
    pub(super) fn startup(&mut self) -> Option<HashMap<String, String>> {
        loop {
            let n = u32::from_be_bytes(self.read_n(4)?.try_into().unwrap()) as usize;
            if n < 8 {
                return None;
            }
            let b = self.read_n(n - 4)?;
            if u32::from_be_bytes(b[..4].try_into().unwrap()) == SSL_REQUEST_CODE {
                let Some(cfg) = self.cert.clone() else {
                    self.write(b"N");
                    continue;
                };
                self.write(b"S");
                let FakeIo::Tcp(tcp) = std::mem::replace(&mut self.io, FakeIo::Gone) else {
                    return None;
                };
                let mut s = akio::tls::stream::Stream::server(&cfg, tcp);
                if s.handshake().is_err() {
                    return None;
                }
                self.io = FakeIo::Tls(Box::new(s));
                continue;
            }
            let parts: Vec<&[u8]> = b[4..].split(|&c| c == 0).collect();
            self.params.clear();
            let mut i = 0;
            while i + 1 < parts.len() {
                self.params.insert(
                    String::from_utf8_lossy(parts[i]).into_owned(),
                    String::from_utf8_lossy(parts[i + 1]).into_owned(),
                );
                i += 2;
            }
            return Some(self.params.clone());
        }
    }

    /// Reads a message: its type (0 once the connection is gone) and body.
    pub(super) fn read(&mut self) -> (u8, Vec<u8>) {
        let Some(hdr) = self.read_n(5) else {
            return (0, Vec::new());
        };
        let n = u32::from_be_bytes(hdr[1..5].try_into().unwrap()) as usize;
        let b = self.read_n(n.saturating_sub(4)).unwrap_or_default();
        self.last.clone_from(&b);
        (hdr[0], b)
    }

    /// Reads messages up to one of type `t`, returning the types read.
    pub(super) fn until(&mut self, t: u8) -> String {
        let mut seen = String::new();
        loop {
            let (typ, _) = self.read();
            if typ == 0 {
                return seen;
            }
            seen.push(char::from(typ));
            if typ == t {
                return seen;
            }
        }
    }

    /// Sends a message of type `t` whose body is `parts`.
    pub(super) fn send(&mut self, t: u8, parts: &[&[u8]]) {
        let all: Vec<u8> = parts.concat();
        let mut m = vec![t];
        m.extend_from_slice(&u32b(all.len() as u32 + 4));
        m.extend_from_slice(&all);
        self.write(&m);
    }

    pub(super) fn ready(&mut self) {
        self.send(b'R', &[&u32b(0)]);
        self.send(b'S', &[&cs("server_version"), &cs("16.4 (Debian)")]);
        self.send(b'K', &[&u32b(42), &u32b(7)]);
        self.send(b'Z', &[b"I"]);
    }

    pub(super) fn z(&mut self) {
        self.send(b'Z', &[b"I"]);
    }

    pub(super) fn err_resp(&mut self, code: &str, msg: &str) {
        self.send(
            b'E',
            &[
                &cs("SERROR"),
                &cs("VERROR"),
                &cs(&format!("C{code}")),
                &cs(&format!("M{msg}")),
                &[0],
            ],
        );
    }

    /// Sends a `RowDescription` of these columns.
    pub(super) fn row_desc(&mut self, cols: &[(&str, u32)]) {
        let mut b = u16b(cols.len() as u16);
        for (name, oid) in cols {
            b.extend_from_slice(&cs(name));
            b.extend_from_slice(&u32b(0));
            b.extend_from_slice(&u16b(0));
            b.extend_from_slice(&u32b(*oid));
            b.extend_from_slice(&u16b(0));
            b.extend_from_slice(&u32b(0xFFFF_FFFF));
            b.extend_from_slice(&u16b(0));
        }
        self.send(b'T', &[&b]);
    }

    /// Sends a `DataRow`; `None` is NULL.
    pub(super) fn data_row(&mut self, vals: &[Option<&[u8]>]) {
        let mut b = u16b(vals.len() as u16);
        for v in vals {
            match v {
                None => b.extend_from_slice(&u32b(0xFFFF_FFFF)),
                Some(v) => {
                    b.extend_from_slice(&u32b(v.len() as u32));
                    b.extend_from_slice(v);
                }
            }
        }
        self.send(b'D', &[&b]);
    }

    /// Answers a Parse, Describe and Sync with the parameter types and the columns given
    /// (`RowDescription` when there are columns, else `NoData`).
    pub(super) fn prepared(&mut self, params: &[u32], cols: &[(&str, u32)]) {
        self.until(b'S');
        self.send(b'1', &[]);
        let mut b = u16b(params.len() as u16);
        for p in params {
            b.extend_from_slice(&u32b(*p));
        }
        self.send(b't', &[&b]);
        if cols.is_empty() {
            self.send(b'n', &[]);
        } else {
            self.row_desc(cols);
        }
        self.z();
    }

    /// Answers a simple query with one row of text columns.
    pub(super) fn result(&mut self, cols: &[(&str, &str)]) {
        let desc: Vec<(&str, u32)> = cols.iter().map(|(n, _)| (*n, super::OID_TEXT)).collect();
        self.row_desc(&desc);
        let vals: Vec<Option<&[u8]>> = cols.iter().map(|(_, v)| Some(v.as_bytes())).collect();
        self.data_row(&vals);
        self.send(b'C', &[&cs("SELECT 1")]);
        self.z();
    }

    /// Reads CopyData up to CopyDone or CopyFail, returning the data and the closing message's
    /// type.
    pub(super) fn read_copy(&mut self) -> (Vec<u8>, u8) {
        let mut data = Vec::new();
        loop {
            let (typ, b) = self.read();
            match typ {
                b'd' => data.extend_from_slice(&b),
                b'S' | b'H' => {} // Flush or Sync between, as libpq may send
                _ => return (data, typ),
            }
        }
    }

    /// Runs the server's side of SCRAM-SHA-256 for `password` with the mechanisms offered,
    /// and returns the client's gs2 header; `cb` is the channel binding data a -PLUS exchange
    /// must carry.
    pub(super) fn scram(&mut self, password: &str, mechs: &[&str], cb: &[u8]) -> String {
        let mut b = u32b(10);
        for m in mechs {
            b.extend_from_slice(&cs(m));
        }
        b.push(0);
        self.send(b'R', &[&b]);
        let (typ, init) = self.read();
        if typ != b'p' {
            return String::new(); // the client gave up
        }
        let z = init.iter().position(|&c| c == 0).unwrap();
        let mech = String::from_utf8_lossy(&init[..z]).into_owned();
        let first = String::from_utf8_lossy(&init[z + 5..]).into_owned();
        let gs2end = first.find(",,").unwrap() + 2;
        let (gs2, bare) = (first[..gs2end].to_owned(), first[gs2end..].to_owned());
        if (mech == "SCRAM-SHA-256-PLUS") != gs2.starts_with("p=") {
            self.fail(format!("mechanism {mech} with gs2 {gs2:?}"));
        }
        let cnonce = &bare[bare.find("r=").unwrap() + 2..];
        let salt = b"salt-of-the-fake";
        let server_first = format!("r={cnonce}srv,s={},i=4096", STANDARD.encode(salt));
        self.send(b'R', &[&u32b(11), server_first.as_bytes()]);
        if self.read().0 != b'p' {
            return gs2;
        }
        let fin = String::from_utf8_lossy(&self.last).into_owned();
        let at = fin.find(",p=").unwrap();
        let no_proof = &fin[..at];
        let proof = STANDARD.decode(&fin[at + 3..]).unwrap();
        let mut c = gs2.as_bytes().to_vec();
        if gs2.starts_with("p=") {
            c.extend_from_slice(cb);
        }
        let want_c = format!("c={}", STANDARD.encode(&c));
        if !no_proof.starts_with(&format!("{want_c},")) {
            self.fail(format!("client final {no_proof:?}, want {want_c:?}"));
        }
        let mut salted = [0u8; 32];
        akio_crypto::kdf::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, 4096, &mut salted);
        let stored = Sha256::digest(&hmac(&salted, "Client Key"));
        let auth_msg = format!("{bare},{server_first},{no_proof}");
        let sig = hmac(&stored, &auth_msg);
        let ck: Vec<u8> = proof
            .iter()
            .zip(sig.iter().cycle())
            .map(|(p, s)| p ^ s)
            .collect();
        if Sha256::digest(&ck) != stored {
            self.err_resp("28P01", "password authentication failed");
            return gs2;
        }
        let v = STANDARD.encode(hmac(&hmac(&salted, "Server Key"), &auth_msg));
        self.send(b'R', &[&u32b(12), format!("v={v}").as_bytes()]);
        self.ready();
        gs2
    }
}

/// A self-signed certificate for 127.0.0.1, ECDSA P-256 with SHA-256 or Ed25519: the server's
/// configuration, the roots that trust it, and its DER.
pub(super) fn test_cert(ed: bool) -> (ServerConfig, RootCerts, Vec<u8>) {
    use akio_crypto::pkey::PrivateKey;
    let key = if ed {
        PrivateKey::Ed25519(akio_crypto::ed25519::SigningKey::generate().unwrap())
    } else {
        PrivateKey::P256(akio_crypto::p256::SecretKey::generate().unwrap())
    };
    let cert = akio_x509::CertificateParams::new(["127.0.0.1"])
        .self_signed(&key)
        .unwrap();
    let der = cert.as_der().to_vec();
    let c = akio::tls::Certificate::from_der(der.clone());
    let k = akio::tls::PrivateKey::from_pkcs8_der(key.to_pkcs8_der());
    let mut roots = RootCerts::empty();
    roots.add(&c).unwrap();
    let cfg = ServerConfig::builder(vec![c], k).build().unwrap();
    (cfg, roots, der)
}

/// A config for the fake at `addr`: user `u`, no TLS.
pub(super) fn cfg(addr: &str) -> Config {
    Config {
        address: addr.to_owned(),
        user: "u".into(),
        ssl_mode: SslMode::Disable,
        ..Config::default()
    }
}

/// A connection to a fake that completes the startup without authentication and then runs
/// `script`.
pub(super) fn session(script: impl Fn(&mut Fake) + Send + Sync + 'static) -> (Conn, FakeServer) {
    session_cfg(Config::default(), script)
}

/// [`session`] with a config of the test's.
pub(super) fn session_cfg(
    mut c: Config,
    script: impl Fn(&mut Fake) + Send + Sync + 'static,
) -> (Conn, FakeServer) {
    let srv = fake_server(move |f| {
        f.startup();
        f.ready();
        script(f);
    });
    c.address.clone_from(&srv.addr);
    "u".clone_into(&mut c.user);
    c.ssl_mode = SslMode::Disable;
    (connect(c).unwrap(), srv)
}

/// A session with replication, of a server of `version`.
pub(super) fn repl_session(
    version: &'static str,
    script: impl Fn(&mut Fake) + Send + Sync + 'static,
) -> (Conn, FakeServer) {
    let srv = fake_server(move |f| {
        f.startup();
        f.send(b'R', &[&u32b(0)]);
        f.send(b'S', &[&cs("server_version"), &cs(version)]);
        f.send(b'K', &[&u32b(42), &u32b(7)]);
        f.z();
        script(f);
    });
    let mut c = cfg(&srv.addr);
    c.replication = true;
    (connect(c).unwrap(), srv)
}
