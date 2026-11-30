//! A fake HTTP/1.1 server on std threads, for Entra ID's token endpoints in the tests (fit's
//! `httptest`): each request read whole and handed to the test's handler, whose bytes are the
//! answer; the connection then closes.
#![allow(clippy::arithmetic_side_effects)]

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

/// A request as the fake read it.
#[derive(Debug, Clone, Default)]
pub(crate) struct HttpReq {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) query: Vec<(String, String)>,
    /// Their names in lower case.
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl HttpReq {
    /// A query parameter, empty when missing.
    pub(crate) fn q(&self, k: &str) -> String {
        find(&self.query, k)
    }

    /// A header, empty when missing.
    pub(crate) fn header(&self, k: &str) -> String {
        find(&self.headers, &k.to_ascii_lowercase())
    }

    /// A form field of the body, empty when missing.
    pub(crate) fn form(&self, k: &str) -> String {
        find(&parse_form(&String::from_utf8_lossy(&self.body)), k)
    }
}

fn find(v: &[(String, String)], k: &str) -> String {
    v.iter()
        .find(|(n, _)| n == k)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'+', _) => out.push(b' '),
            (b'%', Some(x)) => {
                out.push(x);
                i += 2;
            }
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `a=b&c=d`, unescaped.
pub(crate) fn parse_form(s: &str) -> Vec<(String, String)> {
    s.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (unescape(k), unescape(v))
        })
        .collect()
}

/// An answer of `status` and `body`, JSON's content type.
pub(crate) fn respond(status: u16, reason: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

type Handler = Arc<dyn Fn(&HttpReq) -> Vec<u8> + Send + Sync>;

/// The server; dropping it stops it.
pub(crate) struct HttpFake {
    /// `http://127.0.0.1:port`.
    pub(crate) url: String,
    addr: String,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
    threads: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl HttpFake {
    pub(crate) fn start(h: impl Fn(&HttpReq) -> Vec<u8> + Send + Sync + 'static) -> HttpFake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let threads: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::default();
        let h: Handler = Arc::new(h);
        let (s2, t2) = (Arc::clone(&stop), Arc::clone(&threads));
        let accept = thread::spawn(move || {
            for c in l.incoming() {
                if s2.load(Ordering::Acquire) {
                    return;
                }
                let Ok(c) = c else { return };
                let h = Arc::clone(&h);
                t2.lock().unwrap().push(thread::spawn(move || serve(c, &h)));
            }
        });
        HttpFake {
            url: format!("http://{addr}"),
            addr,
            stop,
            accept: Some(accept),
            threads,
        }
    }
}

impl Drop for HttpFake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        drop(TcpStream::connect(&self.addr));
        if let Some(a) = self.accept.take() {
            drop(a.join());
        }
        let ts: Vec<_> = self.threads.lock().unwrap().drain(..).collect();
        for t in ts {
            drop(t.join());
        }
    }
}

fn serve(mut c: TcpStream, h: &Handler) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        match c.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let target = first.next().unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let n: usize = find(&headers, "content-length").parse().unwrap_or(0);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < n {
        match c.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(k) => body.extend_from_slice(&chunk[..k]),
        }
    }
    let req = HttpReq {
        method,
        path: path.to_owned(),
        query: parse_form(query),
        headers,
        body,
    };
    let out = h(&req);
    drop(c.write_all(&out));
    drop(c.flush());
    drop(c.shutdown(Shutdown::Both));
}

/// A test RSA key (2048 bits, akit-sync-mysql's test key).
pub(crate) const RSA_PRIVATE_PEM: &str = "-----BEGIN RSA PRIVATE KEY-----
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

/// A self-signed certificate of [`RSA_PRIVATE_PEM`]: its DER, and a PEM file's text of the
/// certificate and the key, as `client_certificate_file` holds them.
pub(crate) fn rsa_cert() -> (Vec<u8>, String) {
    let key = akio_crypto::pkey::PrivateKey::from_pem(RSA_PRIVATE_PEM.as_bytes()).unwrap();
    let cert = akio_x509::CertificateParams::new(["akit"])
        .self_signed(&key)
        .unwrap();
    (
        cert.as_der().to_vec(),
        format!("{}{RSA_PRIVATE_PEM}", cert.to_pem()),
    )
}

/// The test key's public half.
pub(crate) fn rsa_public() -> akio_crypto::rsa::PublicKey {
    match akio_crypto::pkey::PrivateKey::from_pem(RSA_PRIVATE_PEM.as_bytes()).unwrap() {
        akio_crypto::pkey::PrivateKey::Rsa(k) => k.public_key().clone(),
        _ => panic!("not an RSA key"),
    }
}
