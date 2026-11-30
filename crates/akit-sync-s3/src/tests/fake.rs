//! A bucket kept in memory behind a stand-in HTTP/1.1 server on a port of 127.0.0.1 the system
//! picks, each connection on a thread of its own, that checks each request's signature (fit's
//! `fakeS3`).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::sigv4::{Headers, Signer, Target, payload_hash};
use crate::times::http_date;
use akit_sync::Time;

use super::lock;

/// How long a connection waits for a request.
const IDLE: Duration = Duration::from_secs(10);

/// A request the server read.
#[derive(Debug, Clone)]
pub(crate) struct Req {
    pub(crate) method: String,
    /// The path as sent, escaped.
    pub(crate) raw_path: String,
    pub(crate) query: String,
    pub(crate) headers: Headers,
    pub(crate) body: Vec<u8>,
}

impl Req {
    pub(crate) fn header(&self, name: &str) -> &str {
        crate::sigv4::header(&self.headers, name)
    }

    /// A query parameter, unescaped.
    pub(crate) fn param(&self, name: &str) -> String {
        for part in self.query.split('&') {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            if unescape(k) == name {
                return unescape(v);
            }
        }
        String::new()
    }
}

/// `%XX` decoded.
pub(crate) fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(n) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(n);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// An answer.
#[derive(Debug, Clone, Default)]
pub(crate) struct Resp {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

/// S3's error.
pub(crate) fn s3_error(status: u16, code: &str) -> Resp {
    Resp {
        status,
        headers: vec![("Content-Type".into(), "application/xml".into())],
        body: format!("<Error><Code>{code}</Code><Message>{code}</Message></Error>").into_bytes(),
    }
}

/// A hook answering a request in place of the bucket, when it returns an answer: the request
/// and its key.
pub(crate) type Hook = Box<dyn FnMut(&Req, &str) -> Option<Resp> + Send>;

/// The bucket's state.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) bucket: String,
    pub(crate) objs: BTreeMap<String, Vec<u8>>,
    pub(crate) types: BTreeMap<String, String>,
    pub(crate) puts: Vec<String>,
    pub(crate) gets: usize,
    pub(crate) fail_put: Option<Box<dyn FnMut(&str) -> bool + Send>>,
    pub(crate) hook: Option<Hook>,
    /// Answers ranged GETs 200 with the whole object.
    pub(crate) whole: bool,
    /// Lists from the start whatever start-after says.
    pub(crate) ignore_after: bool,
    /// Requests are not signed (no access key).
    pub(crate) unsigned: bool,
    /// The signatures that did not match.
    pub(crate) bad_signatures: Vec<String>,
    /// The requests, as `METHOD key`.
    pub(crate) log: Vec<String>,
}

/// The fake; its server stops when it is dropped.
pub(crate) struct Fake {
    pub(crate) st: Arc<Mutex<State>>,
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

pub(crate) fn etag(b: &[u8]) -> String {
    format!("\"{}\"", &payload_hash(b)[..32])
}

fn modified() -> Time {
    Time::utc(
        akit_observe::time::days_from_civil(2026, 11, 8) * 86_400 + 12 * 3600,
        0,
    )
}

impl Fake {
    pub(crate) fn new() -> Fake {
        let st = Arc::new(Mutex::new(State {
            bucket: "logs".into(),
            ..State::default()
        }));
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = l.local_addr().expect("addr");
        let stop = Arc::new(AtomicBool::new(false));
        let (s, st2) = (Arc::clone(&stop), Arc::clone(&st));
        let accept = std::thread::spawn(move || {
            for c in l.incoming() {
                if s.load(Ordering::Acquire) {
                    break;
                }
                let Ok(c) = c else { continue };
                let st = Arc::clone(&st2);
                std::thread::spawn(move || serve(c, &st));
            }
        });
        Fake {
            st,
            addr,
            stop,
            accept: Some(accept),
        }
    }

    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The sink's or the source's params for the fake's bucket, with `extra`.
    pub(crate) fn params(&self, extra: &str) -> String {
        let bucket = lock(&self.st).bucket.clone();
        let mut p = format!(
            r#""endpoint": {:?}, "bucket": {bucket:?}, "access_key_id": "AKFIT", "secret_access_key_env": "AKIT_TEST_S3_SECRET""#,
            self.url()
        );
        if !extra.is_empty() {
            p.push_str(", ");
            p.push_str(extra);
        }
        format!("{{{p}}}")
    }

    pub(crate) fn keys(&self) -> Vec<String> {
        lock(&self.st).objs.keys().cloned().collect()
    }

    pub(crate) fn object(&self, key: &str) -> Option<Vec<u8>> {
        lock(&self.st).objs.get(key).cloned()
    }

    pub(crate) fn put(&self, key: &str, data: &[u8]) {
        lock(&self.st).objs.insert(key.to_owned(), data.to_vec());
    }

    pub(crate) fn hook(&self, h: Option<Hook>) {
        lock(&self.st).hook = h;
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1));
        if let Some(a) = self.accept.take() {
            let _ = a.join();
        }
        let bad = lock(&self.st).bad_signatures.clone();
        if !std::thread::panicking() {
            assert!(bad.is_empty(), "signatures that did not match: {bad:?}");
        }
    }
}

/// `20060102T150405Z` read back.
fn amz_secs(s: &str) -> Option<i64> {
    if s.len() != 16 {
        return None;
    }
    let n = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let days = akit_observe::time::days_from_civil(
        n(0, 4)?,
        u32::try_from(n(4, 6)?).ok()?,
        u32::try_from(n(6, 8)?).ok()?,
    );
    Some(days * 86_400 + n(9, 11)? * 3600 + n(11, 13)? * 60 + n(13, 15)?)
}

fn handle(st: &Mutex<State>, r: &Req) -> Resp {
    let mut g = lock(st);
    if !g.unsigned {
        if payload_hash(&r.body) != r.header("X-Amz-Content-Sha256") {
            return s3_error(400, "XAmzContentSHA256Mismatch");
        }
        let Some(at) = amz_secs(r.header("X-Amz-Date")) else {
            return s3_error(403, "AccessDenied");
        };
        let signer = Signer::new("AKFIT", "secret", "", "us-east-1", "s3");
        let mut h: Headers = r
            .headers
            .iter()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("authorization"))
            .cloned()
            .collect();
        let t = Target {
            method: &r.method,
            path: &r.raw_path,
            query: &r.query,
            host: r.header("Host"),
        };
        signer.sign(&t, &mut h, r.header("X-Amz-Content-Sha256"), at);
        let want = crate::sigv4::header(&h, "Authorization").to_owned();
        if want != r.header("Authorization") {
            let got = r.header("Authorization").to_owned();
            g.bad_signatures.push(format!("{got}, want {want}"));
            return s3_error(403, "SignatureDoesNotMatch");
        }
    }
    let path = unescape(&r.raw_path);
    let prefix = format!("/{}", g.bucket);
    let Some(rest) = path.strip_prefix(&prefix) else {
        return s3_error(404, "NoSuchBucket");
    };
    if !rest.is_empty() && !rest.starts_with('/') {
        return s3_error(404, "NoSuchBucket");
    }
    let key = rest.strip_prefix('/').unwrap_or(rest).to_owned();
    g.log.push(format!("{} {key}", r.method));
    if let Some(mut h) = g.hook.take() {
        let a = h(r, &key);
        if g.hook.is_none() {
            g.hook = Some(h);
        }
        if let Some(a) = a {
            return a;
        }
    }
    match r.method.as_str() {
        "PUT" if !key.is_empty() => {
            if let Some(f) = g.fail_put.as_mut() {
                if f(&key) {
                    return s3_error(503, "SlowDown");
                }
            }
            let ct = r.header("Content-Type").to_owned();
            g.objs.insert(key.clone(), r.body.clone());
            g.types.insert(key.clone(), ct);
            g.puts.push(key);
            Resp {
                status: 200,
                headers: vec![("ETag".into(), etag(&r.body))],
                body: Vec::new(),
            }
        }
        "GET" if key.is_empty() => list(&g, r),
        "GET" => {
            g.gets += 1;
            let Some(data) = g.objs.get(&key) else {
                return s3_error(404, "NoSuchKey");
            };
            let m = r.header("If-Match");
            if !m.is_empty() && m != etag(data) {
                return s3_error(412, "PreconditionFailed");
            }
            let range = r.header("Range");
            let Some((lo, hi)) = range
                .strip_prefix("bytes=")
                .and_then(|x| x.split_once('-'))
                .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
            else {
                return s3_error(400, "InvalidRange");
            };
            if g.whole {
                return Resp {
                    status: 200,
                    headers: Vec::new(),
                    body: data.clone(),
                };
            }
            let size = data.len();
            if lo >= size {
                return s3_error(416, "InvalidRange");
            }
            let hi = hi.min(size - 1);
            Resp {
                status: 206,
                headers: vec![
                    ("ETag".into(), etag(data)),
                    ("Last-Modified".into(), http_date(&modified())),
                    ("Content-Range".into(), format!("bytes {lo}-{hi}/{size}")),
                ],
                body: data[lo..=hi].to_vec(),
            }
        }
        _ => s3_error(405, "MethodNotAllowed"),
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn list(g: &State, r: &Req) -> Resp {
    let max: usize = r.param("max-keys").parse().unwrap_or(1000);
    let mut after = if g.ignore_after {
        String::new()
    } else {
        r.param("start-after")
    };
    let tok = r.param("continuation-token");
    if !tok.is_empty() {
        after = tok;
    }
    let prefix = r.param("prefix");
    let mut keys: Vec<&String> = g
        .objs
        .keys()
        .filter(|k| k.starts_with(&prefix) && **k > after)
        .collect();
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">",
    );
    let truncated = keys.len() > max;
    keys.truncate(max);
    for k in &keys {
        let d = &g.objs[*k];
        out.push_str(&format!(
            "<Contents><Key>{}</Key><Size>{}</Size><ETag>{}</ETag><LastModified>2026-11-08T12:00:00.000Z</LastModified></Contents>",
            xml_escape(k),
            d.len(),
            xml_escape(&etag(d))
        ));
    }
    out.push_str(&format!("<IsTruncated>{truncated}</IsTruncated>"));
    if truncated {
        if let Some(last) = keys.last() {
            out.push_str(&format!(
                "<NextContinuationToken>{}</NextContinuationToken>",
                xml_escape(last)
            ));
        }
    }
    out.push_str("</ListBucketResult>");
    Resp {
        status: 200,
        headers: vec![("Content-Type".into(), "application/xml".into())],
        body: out.into_bytes(),
    }
}

fn serve(c: TcpStream, st: &Mutex<State>) {
    let _ = c.set_read_timeout(Some(IDLE));
    let _ = c.set_write_timeout(Some(IDLE));
    let Ok(mut w) = c.try_clone() else { return };
    let mut r = BufReader::new(c);
    loop {
        let Some(req) = read(&mut r) else { return };
        let a = handle(st, &req);
        let mut head = format!("HTTP/1.1 {} X\r\n", a.status);
        for (k, v) in &a.headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str(&format!("Content-Length: {}\r\n\r\n", a.body.len()));
        // The head and the body in one write: written apart, Nagle holds the body until the
        // client's delayed ACK of the head, 40 ms a request on Linux.
        let mut out = head.into_bytes();
        out.extend_from_slice(&a.body);
        if w.write_all(&out).is_err() {
            return;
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
    let (raw_path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_owned(), q.to_owned()),
        None => (target, String::new()),
    };
    let mut headers = Headers::new();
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
        raw_path,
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
