//! A stand-in HTTP/1.1 server on a port of 127.0.0.1 the system picks, each connection on a
//! thread of its own: the tests' frontend and backend.
//!
//! A request with `Expect: 100-continue` is first shown to the stand's `head` handler, which may
//! answer it on its head alone, as a Doris frontend answers its redirect: the body is then never
//! read, and the bytes that still come before the client closes are counted ([`Early`]).
//! Otherwise the stand answers `100 Continue`, as Go's server does when its handler reads the
//! body, or, made with [`Continue::Never`], reads the body whenever the client sends it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a connection waits for a request.
const IDLE: Duration = Duration::from_secs(10);

/// How long a connection answered on its head waits for the client to close it.
const DRAIN: Duration = Duration::from_secs(5);

/// A request the server read.
#[derive(Debug, Clone)]
pub(crate) struct Req {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
    /// With `Expect: 100-continue`: none of the body had come when the head was read (the
    /// client held it).
    pub(crate) held: bool,
    /// From the head read to the body read.
    pub(crate) waited: Duration,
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
    /// Answers with a status, header fields and a body.
    Answer(u16, Vec<(String, String)>, String),
    /// Closes the connection without an answer.
    Drop,
}

pub(crate) type Handler = Arc<dyn Fn(&Req) -> Reply + Send + Sync>;

/// Shown a request with `Expect: 100-continue` before its body (`body` empty): `Some` answers it
/// on its head alone.
pub(crate) type Head = Arc<dyn Fn(&Req) -> Option<Reply> + Send + Sync>;

/// Whether the stand answers `Expect: 100-continue` with `100 Continue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Continue {
    /// It answers `100 Continue`, then reads the body.
    Send,
    /// It never does: the body is read when the client sends it anyway.
    Never,
}

/// The requests answered on their heads alone.
#[derive(Debug, Default)]
pub(crate) struct Early {
    /// How many were answered so.
    pub(crate) answered: AtomicUsize,
    /// How many of their connections the client closed, or that timed out, since.
    pub(crate) closed: AtomicUsize,
    /// The bytes that came on them after the head: a body sent when it should not have been.
    pub(crate) bytes: AtomicUsize,
}

/// The server; it stops when dropped.
pub(crate) struct Stand {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
    early: Arc<Early>,
}

impl Stand {
    pub(crate) fn new(h: Handler) -> Stand {
        Stand::with(h, None, Continue::Send)
    }

    /// A stand whose `head` may answer requests with `Expect: 100-continue` on their heads, and
    /// that answers the others `100 Continue` or not.
    pub(crate) fn with(h: Handler, head: Option<Head>, cont: Continue) -> Stand {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = l.local_addr().expect("addr");
        let stop = Arc::new(AtomicBool::new(false));
        let s = Arc::clone(&stop);
        let early = Arc::new(Early::default());
        let e = Arc::clone(&early);
        let accept = std::thread::spawn(move || {
            for c in l.incoming() {
                if s.load(Ordering::Acquire) {
                    break;
                }
                let Ok(c) = c else { continue };
                let (h, head, e) = (Arc::clone(&h), head.clone(), Arc::clone(&e));
                std::thread::spawn(move || serve(c, &h, head.as_ref(), cont, &e));
            }
        });
        Stand {
            addr,
            stop,
            accept: Some(accept),
            early,
        }
    }

    /// Waits, at most 10s, until every connection answered on its head is closed, and returns
    /// how many were answered so and the bytes that came on them after the head.
    pub(crate) fn early_settled(&self) -> (usize, usize) {
        let e = &self.early;
        let end = Instant::now() + Duration::from_secs(10);
        while e.closed.load(Ordering::Acquire) < e.answered.load(Ordering::Acquire)
            && Instant::now() < end
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            e.closed.load(Ordering::Acquire),
            e.answered.load(Ordering::Acquire),
            "a connection answered on its head was left open"
        );
        (
            e.answered.load(Ordering::Acquire),
            e.bytes.load(Ordering::Acquire),
        )
    }

    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Stops taking connections (those open stay until they idle out or are closed).
    pub(crate) fn close(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1));
        if let Some(a) = self.accept.take() {
            let _ = a.join();
        }
    }
}

impl Drop for Stand {
    fn drop(&mut self) {
        self.close();
    }
}

fn serve(c: TcpStream, h: &Handler, head: Option<&Head>, cont: Continue, early: &Early) {
    let _ = c.set_read_timeout(Some(IDLE));
    let _ = c.set_write_timeout(Some(IDLE));
    let Ok(w) = c.try_clone() else { return };
    let mut w = w;
    let mut r = BufReader::new(c);
    loop {
        let Some(mut req) = read_head(&mut r) else {
            return;
        };
        let expects = req.header("expect").eq_ignore_ascii_case("100-continue");
        if expects {
            req.held = r.buffer().is_empty() && nothing_waiting(r.get_ref());
            if let Some(reply) = head.and_then(|f| f(&req)) {
                if matches!(reply, Reply::Drop) {
                    return;
                }
                early.answered.fetch_add(1, Ordering::AcqRel);
                let _ = write(&mut w, reply);
                drain(&mut r, early);
                early.closed.fetch_add(1, Ordering::AcqRel);
                return;
            }
            if cont == Continue::Send && w.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").is_err() {
                return;
            }
        }
        let start = Instant::now();
        if read_body(&mut r, &mut req).is_none() {
            return;
        }
        req.waited = start.elapsed();
        if !write(&mut w, h(&req)) {
            return;
        }
    }
}

/// Writes a reply; false when the connection is to be closed.
fn write(w: &mut TcpStream, reply: Reply) -> bool {
    match reply {
        Reply::Answer(status, headers, body) => {
            let mut head = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n");
            for (k, v) in headers {
                head.push_str(&format!("{k}: {v}\r\n"));
            }
            head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
            // Head and body in one write: written apart, Nagle holds the body until
            // the client's delayed ACK of the head, 40 ms a request on Linux.
            let mut out = head.into_bytes();
            out.extend_from_slice(body.as_bytes());
            w.write_all(&out).is_ok()
        }
        Reply::Drop => false,
    }
}

/// Whether no byte waits to be read on `c` now.
fn nothing_waiting(c: &TcpStream) -> bool {
    if c.set_nonblocking(true).is_err() {
        return false;
    }
    let mut b = [0u8; 1];
    let none = matches!(c.peek(&mut b), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock);
    let _ = c.set_nonblocking(false);
    none
}

/// Counts the bytes that come after a request answered on its head, until the client closes
/// the connection (or [`DRAIN`] passes).
fn drain(r: &mut BufReader<TcpStream>, early: &Early) {
    early.bytes.fetch_add(r.buffer().len(), Ordering::AcqRel);
    r.consume(r.buffer().len());
    let _ = r.get_ref().set_read_timeout(Some(DRAIN));
    let mut b = [0u8; 4096];
    while let Ok(n) = r.get_mut().read(&mut b) {
        if n == 0 {
            break;
        }
        early.bytes.fetch_add(n, Ordering::AcqRel);
    }
}

fn read_head(r: &mut BufReader<TcpStream>) -> Option<Req> {
    let mut line = String::new();
    if r.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.trim_end().splitn(3, ' ');
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let path = target.split('?').next().unwrap_or_default().to_owned();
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
    Some(Req {
        method,
        path,
        headers,
        body: Vec::new(),
        held: false,
        waited: Duration::ZERO,
    })
}

fn read_body(r: &mut BufReader<TcpStream>, req: &mut Req) -> Option<()> {
    let n: usize = req.header("content-length").parse().unwrap_or(0);
    assert!(
        req.header("transfer-encoding").is_empty(),
        "the client sent a chunked body"
    );
    req.body = vec![0; n];
    r.read_exact(&mut req.body).ok()
}
