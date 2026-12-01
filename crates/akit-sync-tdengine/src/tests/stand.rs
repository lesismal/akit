//! A stand-in HTTP/1.1 endpoint on a port of 127.0.0.1 the system picks, each connection on a
//! thread of its own (fit's `receiver`): it keeps what it is sent and answers as a test says.
//! A copy of `akit-sync-influxdb`'s.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a connection waits for a request, or a hanging answer for its release.
const IDLE: Duration = Duration::from_secs(30);

/// A request the endpoint read.
#[derive(Debug, Clone)]
pub(crate) struct Req {
    pub(crate) method: String,
    pub(crate) target: String,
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

/// What the endpoint does with a request.
pub(crate) enum Reply {
    /// Answers with a status and a body.
    Answer(u16, String),
    /// Answers with a status, header fields and a body.
    With(u16, Vec<(String, String)>, String),
    /// Waits until the endpoint is released (or dropped), then closes the connection.
    Hang,
}

/// The `n`th request (from 1) and what it is.
pub(crate) type Handler = Arc<dyn Fn(usize, &Req) -> Reply + Send + Sync>;

struct Shared {
    reqs: Mutex<Vec<Req>>,
    seen: Condvar,
    handler: Mutex<Handler>,
    released: Mutex<bool>,
    release: Condvar,
}

/// The endpoint; it stops when dropped.
pub(crate) struct Stand {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    sh: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Stand {
    pub(crate) fn new(h: Handler) -> Stand {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = l.local_addr().expect("addr");
        let stop = Arc::new(AtomicBool::new(false));
        let sh = Arc::new(Shared {
            reqs: Mutex::new(Vec::new()),
            seen: Condvar::new(),
            handler: Mutex::new(h),
            released: Mutex::new(false),
            release: Condvar::new(),
        });
        let (s, shared) = (Arc::clone(&stop), Arc::clone(&sh));
        let accept = std::thread::spawn(move || {
            for c in l.incoming() {
                if s.load(Ordering::Acquire) {
                    break;
                }
                let Ok(c) = c else { continue };
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || serve(c, &shared));
            }
        });
        Stand {
            addr,
            stop,
            sh,
            accept: Some(accept),
        }
    }

    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The requests read so far, in order.
    pub(crate) fn requests(&self) -> Vec<Req> {
        lock(&self.sh.reqs).clone()
    }

    /// Waits until `n` requests were read, a minute at most.
    pub(crate) fn wait_requests(&self, n: usize) -> bool {
        let until = Instant::now() + Duration::from_secs(60);
        let mut g = lock(&self.sh.reqs);
        while g.len() < n {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            g = self
                .sh
                .seen
                .wait_timeout(g, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    /// Lets the hanging answers go.
    pub(crate) fn release(&self) {
        *lock(&self.sh.released) = true;
        self.sh.release.notify_all();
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

fn serve(c: TcpStream, sh: &Shared) {
    let _ = c.set_read_timeout(Some(IDLE));
    let _ = c.set_write_timeout(Some(IDLE));
    let Ok(mut w) = c.try_clone() else { return };
    let mut r = BufReader::new(c);
    loop {
        let Some(req) = read(&mut r) else { return };
        let head = req.method == "HEAD";
        let n = {
            let mut g = lock(&sh.reqs);
            g.push(req.clone());
            g.len()
        };
        sh.seen.notify_all();
        let h = Arc::clone(&lock(&sh.handler));
        let reply = match h(n, &req) {
            Reply::Answer(s, b) => Some((s, Vec::new(), b)),
            Reply::With(s, x, b) => Some((s, x, b)),
            Reply::Hang => None,
        };
        match reply {
            Some((status, extra, body)) => {
                let mut head_line = format!("HTTP/1.1 {status} X\r\nContent-Type: text/plain\r\n");
                for (k, v) in extra {
                    head_line.push_str(&format!("{k}: {v}\r\n"));
                }
                head_line.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
                // Head and body in one write: written apart, Nagle holds the body until
                // the client's delayed ACK of the head, 40 ms a request on Linux.
                let mut out = head_line.into_bytes();
                if !head {
                    out.extend_from_slice(body.as_bytes());
                }
                if w.write_all(&out).is_err() {
                    return;
                }
            }
            None => {
                let until = Instant::now() + IDLE;
                let mut g = lock(&sh.released);
                while !*g && Instant::now() < until {
                    g = sh
                        .release
                        .wait_timeout(g, until.saturating_duration_since(Instant::now()))
                        .unwrap_or_else(PoisonError::into_inner)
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
        target,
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
