//! A stand-in HTTP/1.1 server on a port of 127.0.0.1 the system picks, each connection on a
//! thread of its own: the tests' ClickHouse, and the nodes that fail.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a connection waits for a request, or a hanging answer for its release.
const IDLE: Duration = Duration::from_secs(10);

/// A request the server read.
#[derive(Debug, Clone)]
pub(crate) struct Req {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) query: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl Req {
    pub(crate) fn header(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map_or("", |(_, v)| v.as_str())
    }
}

/// What the server does with a request.
pub(crate) enum Reply {
    /// Answers with a status, ClickHouse's error code (sent as `X-ClickHouse-Exception-Code`
    /// when not 0) and a body.
    Answer(u16, i64, String),
    /// Closes the connection without an answer.
    Drop,
    /// Waits until the server is released (or dropped), then closes the connection.
    Hang,
}

pub(crate) type Handler = Arc<dyn Fn(&Req) -> Reply + Send + Sync>;

/// The server; it stops when dropped.
pub(crate) struct Stand {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    release: Arc<(Mutex<bool>, Condvar)>,
    accept: Option<JoinHandle<()>>,
}

impl Stand {
    pub(crate) fn new(h: Handler) -> Stand {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = l.local_addr().expect("addr");
        let stop = Arc::new(AtomicBool::new(false));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let (s, r) = (Arc::clone(&stop), Arc::clone(&release));
        let accept = std::thread::spawn(move || {
            for c in l.incoming() {
                if s.load(Ordering::Acquire) {
                    break;
                }
                let Ok(c) = c else { continue };
                let (h, r) = (Arc::clone(&h), Arc::clone(&r));
                std::thread::spawn(move || serve(c, &h, &r));
            }
        });
        Stand {
            addr,
            stop,
            release,
            accept: Some(accept),
        }
    }

    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub(crate) fn host(&self) -> String {
        self.addr.to_string()
    }

    /// Lets the hanging answers go.
    pub(crate) fn release(&self) {
        let (m, cv) = &*self.release;
        *m.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        cv.notify_all();
    }
}

impl Drop for Stand {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.release();
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1));
        if let Some(a) = self.accept.take() {
            let _ = a.join();
        }
    }
}

/// The URL of a port nothing listens on.
pub(crate) fn closed_url() -> (String, String) {
    let l = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = l.local_addr().expect("addr");
    drop(l);
    (format!("http://{addr}"), addr.to_string())
}

fn serve(c: TcpStream, h: &Handler, release: &(Mutex<bool>, Condvar)) {
    let _ = c.set_read_timeout(Some(IDLE));
    let _ = c.set_write_timeout(Some(IDLE));
    let Ok(w) = c.try_clone() else { return };
    let mut w = w;
    let mut r = BufReader::new(c);
    loop {
        let Some(req) = read(&mut r) else { return };
        match h(&req) {
            Reply::Answer(status, code, body) => {
                let code = if code == 0 {
                    String::new()
                } else {
                    format!("X-ClickHouse-Exception-Code: {code}\r\n")
                };
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: text/plain\r\n{code}Content-Length: {}\r\n\r\n",
                    body.len()
                );
                // Head and body in one write: written apart, Nagle holds the body until
                // the client's delayed ACK of the head, 40 ms a request on Linux.
                let mut out = head.into_bytes();
                out.extend_from_slice(body.as_bytes());
                if w.write_all(&out).is_err() {
                    return;
                }
            }
            Reply::Drop => return,
            Reply::Hang => {
                let (m, cv) = release;
                let until = Instant::now() + IDLE;
                let mut g = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                while !*g && Instant::now() < until {
                    g = cv
                        .wait_timeout(g, Duration::from_millis(100))
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                }
                return;
            }
        }
    }
}

fn read(r: &mut BufReader<TcpStream>) -> Option<Req> {
    let mut line = String::new();
    if r.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.trim_end().splitn(3, ' ');
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_owned(), q.to_owned()),
        None => (target, String::new()),
    };
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).ok()? == 0 {
            return None;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    let mut req = Req {
        method,
        path,
        query,
        headers,
        body: Vec::new(),
    };
    let n: usize = req.header("content-length").parse().unwrap_or(0);
    assert!(
        req.header("transfer-encoding").is_empty(),
        "the client sent a chunked body"
    );
    req.body = vec![0; n];
    r.read_exact(&mut req.body).ok()?;
    Some(req)
}
