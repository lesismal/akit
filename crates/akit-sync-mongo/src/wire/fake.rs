//! fit's `fake_test.go`: an in-process server speaking `OP_MSG` on `std` threads. It answers
//! `hello` as its hello function says, runs SCRAM-SHA-256 for its user and password, and hands
//! every other command to its handler.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use akio::tls::{Certificate, PrivateKey, ServerConfig};
use akio_crypto::base64::STANDARD;
use akio_crypto::hash::Sha256;
use akio_crypto::kdf::pbkdf2_hmac;
use akio_crypto::mac::Hmac;

use super::*;

/// What a handler answers.
pub(crate) enum Answer {
    /// A document: its fields, `ok: 1` added when it has no `ok`.
    Doc(D),
    /// No answer: the connection is read until the client closes it.
    Nothing,
    /// The connection is closed.
    Close,
    /// These bytes, as they are.
    Bytes(Vec<u8>),
    /// These bytes, an answer to the request: its `responseTo` set to the request's ID.
    Reply(Vec<u8>),
}

pub(crate) type HelloFn = Arc<dyn Fn() -> Answer + Send + Sync>;
pub(crate) type HandleFn = Arc<dyn Fn(&str, Raw<'_>) -> Answer + Send + Sync>;

/// The fake's settings, changed by [`Fake::set`].
pub(crate) struct Settings {
    pub(crate) hello: HelloFn,
    pub(crate) handle: HandleFn,
    pub(crate) user: String,
    pub(crate) pass: String,
    pub(crate) iter: u32,
    /// Makes SCRAM go wrong: `badfirst`, `badsig`, `neverdone`, `continuefail`, `lastfail`.
    pub(crate) scram_mode: String,
}

struct Shared {
    settings: Mutex<Settings>,
    cmds: Mutex<Vec<String>>,
    conns: Mutex<Vec<TcpStream>>,
    stopped: AtomicBool,
    tls: Option<ServerConfig>,
}

/// A fake MongoDB server.
pub(crate) struct Fake {
    pub(crate) addr: String,
    shared: Arc<Shared>,
    accept: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.close();
    }
}

/// A document of `d`'s fields.
pub(crate) fn doc(d: D) -> Answer {
    Answer::Doc(d)
}

/// The answer of a command that failed with `code`.
pub(crate) fn fail(code: i32, msg: &str) -> Answer {
    doc(doc! {"ok" => 0.0, "code" => code, "errmsg" => msg})
}

impl Fake {
    /// A fake on a port of its own.
    pub(crate) fn new() -> Fake {
        Fake::on("127.0.0.1:0", None)
    }

    /// A fake speaking TLS with `cfg`.
    pub(crate) fn tls(cfg: ServerConfig) -> Fake {
        Fake::on("127.0.0.1:0", Some(cfg))
    }

    /// A fake on `addr`, which a closed fake held.
    pub(crate) fn at(addr: &str) -> Fake {
        Fake::on(addr, None)
    }

    fn on(addr: &str, tls: Option<ServerConfig>) -> Fake {
        let ln = TcpListener::bind(addr).unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let shared = Arc::new(Shared {
            settings: Mutex::new(Settings {
                hello: Arc::new(|| doc(doc! {"isWritablePrimary" => true})),
                handle: Arc::new(|_, _| doc(D::new())),
                user: String::new(),
                pass: String::new(),
                iter: 4096,
                scram_mode: String::new(),
            }),
            cmds: Mutex::new(Vec::new()),
            conns: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
            tls,
        });
        let s = Arc::clone(&shared);
        let accept = std::thread::spawn(move || {
            for c in ln.incoming() {
                if s.stopped.load(Ordering::Acquire) {
                    return;
                }
                let Ok(c) = c else { continue };
                let _ = c.set_nodelay(true);
                s.conns.lock().unwrap().push(c.try_clone().unwrap());
                let sock = c.try_clone().unwrap();
                let s = Arc::clone(&s);
                std::thread::spawn(move || {
                    match &s.tls {
                        Some(cfg) => serve(&s, akio::tls::stream::Stream::server(cfg, c)),
                        None => serve(&s, c),
                    }
                    // Its clones kept for close would keep it open.
                    let _ = sock.shutdown(Shutdown::Both);
                });
            }
        });
        Fake {
            addr,
            shared,
            accept: Mutex::new(Some(accept)),
        }
    }

    /// Changes the settings.
    pub(crate) fn set(&self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.shared.settings.lock().unwrap());
    }

    /// The commands received, by name.
    pub(crate) fn commands(&self) -> Vec<String> {
        self.shared.cmds.lock().unwrap().clone()
    }

    /// Stops listening and cuts every connection; the port is free once it returns.
    pub(crate) fn close(&self) {
        let Some(h) = self.accept.lock().unwrap().take() else {
            return;
        };
        self.shared.stopped.store(true, Ordering::Release);
        let _ = TcpStream::connect(&self.addr);
        let _ = h.join();
        for c in self.shared.conns.lock().unwrap().drain(..) {
            let _ = c.shutdown(Shutdown::Both);
        }
    }
}

/// Serves one connection until it closes.
fn serve(s: &Shared, mut c: impl Read + Write) {
    let mut scram: Option<ScramServer> = None;
    loop {
        let mut hdr = [0u8; HEADER_SIZE];
        if c.read_exact(&mut hdr).is_err() {
            return;
        }
        let n = u32::from_le_bytes(hdr[..4].try_into().unwrap()) as usize;
        if !(HEADER_SIZE..=64 << 20).contains(&n) {
            return;
        }
        let mut msg = vec![0u8; n];
        msg[..HEADER_SIZE].copy_from_slice(&hdr);
        if c.read_exact(&mut msg[HEADER_SIZE..]).is_err() {
            return;
        }
        let id = i32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let m = parse_msg(&msg).unwrap();
        let body = m.body;
        let name = body.keys().unwrap()[0].clone();
        s.cmds.lock().unwrap().push(name.clone());
        let (hello, handle, user, pass, iter, mode) = {
            let st = s.settings.lock().unwrap();
            (
                Arc::clone(&st.hello),
                Arc::clone(&st.handle),
                st.user.clone(),
                st.pass.clone(),
                st.iter,
                st.scram_mode.clone(),
            )
        };
        let ans = match name.as_str() {
            "hello" => match hello() {
                Answer::Doc(mut d) => {
                    if !has(&d, "maxWireVersion") {
                        d.push("maxWireVersion", 21i32);
                    }
                    let asked = body
                        .lookup("saslSupportedMechs")
                        .and_then(|v| v.string_value())
                        .is_some_and(|v| v == format!("admin.{user}"));
                    if asked && !has(&d, "saslSupportedMechs") {
                        d.push("saslSupportedMechs", vec![Bson::from("SCRAM-SHA-256")]);
                    }
                    Answer::Doc(d)
                }
                a => a,
            },
            "saslStart" => {
                let mut srv = ScramServer {
                    user,
                    pass,
                    iter,
                    mode,
                    client_first: String::new(),
                    server_first: String::new(),
                };
                let a = srv.start(body);
                scram = Some(srv);
                Answer::Doc(a)
            }
            "saslContinue" => match &scram {
                Some(srv) => Answer::Doc(srv.next(body)),
                None => fail(17, "no conversation"),
            },
            _ => handle(&name, body),
        };
        let out = match ans {
            Answer::Nothing => {
                let mut sink = [0u8; 4096];
                while matches!(c.read(&mut sink), Ok(n) if n > 0) {}
                return;
            }
            Answer::Close => return,
            Answer::Bytes(b) => b,
            Answer::Reply(mut b) => {
                if let Some(to) = b.get_mut(8..12) {
                    to.copy_from_slice(&id.to_le_bytes());
                }
                b
            }
            Answer::Doc(mut d) => {
                if !has(&d, "ok") {
                    d.push("ok", 1.0);
                }
                let r = marshal(&d).unwrap();
                let mut out = Vec::new();
                append_msg(&mut out, 0, Raw(&r), &[]).unwrap();
                out[8..12].copy_from_slice(&id.to_le_bytes());
                out
            }
        };
        if c.write_all(&out).and_then(|()| c.flush()).is_err() {
            return;
        }
    }
}

fn has(d: &D, k: &str) -> bool {
    d.0.iter().any(|e| e.key == k)
}

/// A message of `d`, answering request 0.
pub(crate) fn msg_of(d: &D) -> Vec<u8> {
    let r = marshal(d).unwrap();
    let mut out = Vec::new();
    append_msg(&mut out, 0, Raw(&r), &[]).unwrap();
    out
}

pub(crate) const TEST_SALT: &[u8] = b"fit-mongowire-salt";

fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    Hmac::<Sha256>::new(key).chain(msg).finalize()
}

/// The server's side of SCRAM-SHA-256.
struct ScramServer {
    user: String,
    pass: String,
    iter: u32,
    mode: String,
    client_first: String,
    server_first: String,
}

fn attrs(msg: &str) -> std::collections::HashMap<String, String> {
    msg.split(',')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

fn auth_failed() -> D {
    doc! {"ok" => 0.0, "code" => 18i32, "codeName" => "AuthenticationFailed",
    "errmsg" => "Authentication failed."}
}

impl ScramServer {
    fn start(&mut self, body: Raw<'_>) -> D {
        let p = sasl_payload(body);
        self.client_first = p.strip_prefix("n,,").unwrap_or(&p).to_owned();
        let a = attrs(&self.client_first);
        let n = self.user.replace('=', "=3D").replace(',', "=2C");
        if a.get("n") != Some(&n) {
            return auth_failed();
        }
        if self.mode == "badfirst" {
            return doc! {"conversationId" => 1i32, "done" => false,
            "payload" => b"r=x,s=AA==,i=4096".as_slice()};
        }
        self.server_first = format!(
            "r={}srv,s={},i={}",
            a.get("r").cloned().unwrap_or_default(),
            STANDARD.encode(TEST_SALT),
            self.iter
        );
        doc! {"conversationId" => 1i32, "done" => false,
        "payload" => self.server_first.as_bytes()}
    }

    fn next(&self, body: Raw<'_>) -> D {
        let fin = sasl_payload(body);
        if fin.is_empty() {
            return match self.mode.as_str() {
                "neverdone" => {
                    doc! {"conversationId" => 1i32, "done" => false, "payload" => b"".as_slice()}
                }
                "lastfail" => doc! {"ok" => 0.0, "code" => 18i32, "errmsg" => "no"},
                _ => doc! {"conversationId" => 1i32, "done" => true, "payload" => b"".as_slice()},
            };
        }
        if self.mode == "continuefail" {
            return doc! {"ok" => 0.0, "code" => 18i32, "errmsg" => "no"};
        }
        let Some(i) = fin.rfind(",p=") else {
            return auth_failed();
        };
        let mut salted = [0u8; 32];
        pbkdf2_hmac::<Sha256>(self.pass.as_bytes(), TEST_SALT, self.iter, &mut salted);
        let client_key = hmac(&salted, b"Client Key");
        let stored = Sha256::digest(&client_key);
        let auth = format!("{},{},{}", self.client_first, self.server_first, &fin[..i]);
        let sig = hmac(&stored, auth.as_bytes());
        let mut proof = STANDARD.decode(&fin[i + 3..]).unwrap_or_default();
        for (p, s) in proof.iter_mut().zip(sig) {
            *p ^= s;
        }
        if proof != client_key {
            return auth_failed();
        }
        let v = if self.mode == "badsig" {
            STANDARD.encode(b"wrong")
        } else {
            STANDARD.encode(hmac(&hmac(&salted, b"Server Key"), auth.as_bytes()))
        };
        doc! {"conversationId" => 1i32, "done" => false,
        "payload" => format!("v={v}").as_bytes()}
    }
}

/// A self-signed certificate for 127.0.0.1 and its key, as PEM, and a server's configuration
/// of them.
pub(crate) fn test_cert() -> (String, String, ServerConfig) {
    let (cert, key) = akio_x509::generate_simple_self_signed(["127.0.0.1"]).unwrap();
    let cert_pem = cert.to_pem();
    let key_pem = key.to_pkcs8_pem();
    let chain = Certificate::from_pem(cert_pem.as_bytes()).unwrap();
    let k = PrivateKey::from_pem(key_pem.as_bytes()).unwrap();
    let cfg = ServerConfig::builder(chain, k).build().unwrap();
    (cert_pem, key_pem, cfg)
}
