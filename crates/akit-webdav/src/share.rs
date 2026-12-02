//! Shares (I218, fit's `handler/webdav/share.go`): a root akit serves over WebDAV, its locks and
//! state and what its requests did, shared by the webdav handlers of every route that serves it
//! and kept across reloads while a config serves it, so that a reload neither drops the locks
//! clients hold nor the dead properties they set, nor starts the counters again. Two routes that
//! serve one directory, one read-only, say, see each other's locks, as they lock the same files.
//!
//! The Admin API's `GET /webdav`, `GET /webdav/locks[?root=]` and `DELETE /webdav/locks/{token}`
//! and the metrics `fit_webdav_*` read them.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use akio_http::{Context, End, Method, Response};
use akio_pool::Pool;
use akio_webdav::{DavState, MemLocks};

/// The methods counted apart, as fit's; the last counts the others.
const METHODS: [&str; 13] = [
    "OPTIONS",
    "GET",
    "HEAD",
    "PUT",
    "DELETE",
    "MKCOL",
    "COPY",
    "MOVE",
    "PROPFIND",
    "PROPPATCH",
    "LOCK",
    "UNLOCK",
    "other",
];

/// The index of "other", the last.
const OTHER: usize = 12;

fn method_index(m: &str) -> usize {
    METHODS
        .iter()
        .take(OTHER)
        .position(|x| *x == m)
        .unwrap_or(OTHER)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A root served, and what every handler of it shares.
pub(crate) struct Share {
    pub(crate) root: String,
    /// The handlers holding it, and the latest config's `max_locks`; under [`SHARES`].
    refs: Mutex<(usize, usize)>,
    /// Every lock of the root, the homes' among them under each home's name.
    pub(crate) locks: Arc<MemLocks>,
    /// The state of the root served whole (dead properties, holds), once a handler made it.
    pub(crate) state: Mutex<Option<DavState>>,
    /// The state of each home with `user_dirs`, by the user's name in lower case.
    pub(crate) homes: Mutex<HashMap<String, DavState>>,
    /// The pool of the handler provisioned last, and its `disk_io_timeout`.
    pool: Mutex<Option<(Arc<Pool>, Duration)>>,
    requests: [AtomicU64; 13],
    uploaded: AtomicU64,
    downloaded: AtomicU64,
    puts: AtomicU64,
    puts_failed: AtomicU64,
    pub(crate) overloaded: AtomicU64,
}

/// The shares, by root.
fn shares() -> &'static Mutex<HashMap<String, Arc<Share>>> {
    static SHARES: OnceLock<Mutex<HashMap<String, Arc<Share>>>> = OnceLock::new();
    SHARES.get_or_init(Mutex::default)
}

/// The share of `root`, made when no config serves it yet, with `max_locks` as its bound: the
/// latest config's.
pub(crate) fn take(root: &str, max_locks: usize, pool: Arc<Pool>, wait: Duration) -> Arc<Share> {
    let mut all = lock(shares());
    let st = all
        .entry(root.to_owned())
        .or_insert_with(|| {
            Arc::new(Share {
                root: root.to_owned(),
                refs: Mutex::new((0, max_locks)),
                locks: Arc::new(MemLocks::new(max_locks)),
                state: Mutex::default(),
                homes: Mutex::default(),
                pool: Mutex::default(),
                requests: Default::default(),
                uploaded: AtomicU64::new(0),
                downloaded: AtomicU64::new(0),
                puts: AtomicU64::new(0),
                puts_failed: AtomicU64::new(0),
                overloaded: AtomicU64::new(0),
            })
        })
        .clone();
    {
        let mut r = lock(&st.refs);
        r.0 = r.0.saturating_add(1);
        r.1 = max_locks;
    }
    st.locks.set_max(max_locks);
    *lock(&st.pool) = Some((pool, wait));
    st
}

/// Gives back a hold on `st`; once none is left, the share, its locks and counters go.
pub(crate) fn give(st: &Arc<Share>) {
    let mut all = lock(shares());
    let mut r = lock(&st.refs);
    r.0 = r.0.saturating_sub(1);
    if r.0 == 0 {
        all.remove(&st.root);
    }
}

impl Share {
    /// Counts a request of `ctx`'s method, and the bytes of a GET's answer.
    pub(crate) fn count(self: &Arc<Self>, ctx: &mut Context) {
        let i = method_index(ctx.method().as_str());
        if let Some(n) = self.requests.get(i) {
            n.fetch_add(1, Relaxed);
        }
        if *ctx.method() == Method::Get {
            let size = Arc::new(AtomicU64::new(0));
            let seen = size.clone();
            ctx.add_response_filter(move |resp: &mut Response, _| {
                if resp.status < 300 {
                    seen.store(resp.body_len(), Relaxed);
                }
            });
            let st = self.clone();
            ctx.on_end(move |e| {
                // A GET cut off before its end is not counted, as fit's finish hook.
                if e == End::Sent {
                    st.downloaded.fetch_add(size.load(Relaxed), Relaxed);
                }
            });
        }
    }

    /// akio-webdav's `on_put`.
    pub(crate) fn put(&self, n: u64, failed: bool) {
        self.uploaded.fetch_add(n, Relaxed);
        if failed {
            self.puts_failed.fetch_add(1, Relaxed);
        } else {
            self.puts.fetch_add(1, Relaxed);
        }
    }
}

fn engine_shares() -> Vec<Arc<Share>> {
    let mut out: Vec<Arc<Share>> = lock(shares()).values().cloned().collect();
    out.sort_by(|a, b| a.root.cmp(&b.root));
    out
}

fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `GET /webdav`: what the shares hold and did, by root.
pub(crate) fn list_shares() -> String {
    let mut out = String::from("[");
    for (i, st) in engine_shares().iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let (handlers, max_locks) = *lock(&st.refs);
        out.push_str("{\"root\":");
        json_str(&mut out, &st.root);
        let _ = write!(
            out,
            ",\"locks_in\":\"memory\",\"handlers\":{handlers},\"locks\":{},\"max_locks\":{max_locks},\"requests\":{{",
            st.locks.len()
        );
        let mut first = true;
        for (m, n) in METHODS.iter().zip(&st.requests) {
            let n = n.load(Relaxed);
            if n > 0 {
                if !first {
                    out.push(',');
                }
                first = false;
                let _ = write!(out, "\"{m}\":{n}");
            }
        }
        let queued = lock(&st.pool).as_ref().map_or(0, |(p, _)| p.stats().queued);
        let _ = write!(
            out,
            "}},\"uploaded_bytes\":{},\"downloaded_bytes\":{},\"puts\":{},\"puts_failed\":{},\"overloaded\":{},\"pool_queued\":{queued}}}",
            st.uploaded.load(Relaxed),
            st.downloaded.load(Relaxed),
            st.puts.load(Relaxed),
            st.puts_failed.load(Relaxed),
            st.overloaded.load(Relaxed),
        );
    }
    out.push(']');
    out
}

/// `2026-12-03T10:00:00Z`, as Go writes a time in UTC.
fn rfc3339(t: SystemTime) -> String {
    let mut v = Vec::new();
    akit_observe::time::rfc3339(&mut v, akit_observe::time::Stamp::of(t), 0);
    String::from_utf8_lossy(&v).into_owned()
}

/// `GET /webdav/locks[?root=]`: the locks of the shares, of `root`'s when it is not empty, by
/// root and path.
pub(crate) fn list_locks(root: &str) -> String {
    let now = Instant::now();
    let wall = SystemTime::now();
    let mut all = Vec::new();
    for st in engine_shares() {
        if !root.is_empty() && st.root != root {
            continue;
        }
        for l in st.locks.list() {
            all.push((st.root.clone(), l));
        }
    }
    all.sort_by(|(ra, a), (rb, b)| {
        ra.cmp(rb)
            .then_with(|| a.root.as_str().cmp(b.root.as_str()))
    });
    let mut out = String::from("[");
    for (i, (root, l)) in all.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"root\":");
        json_str(&mut out, root);
        out.push_str(",\"path\":");
        json_str(&mut out, l.root.as_str());
        out.push_str(",\"token\":");
        json_str(&mut out, &l.token);
        let _ = write!(
            out,
            ",\"depth\":\"{}\",\"scope\":\"{}\"",
            if l.deep { "infinity" } else { "0" },
            if l.exclusive { "exclusive" } else { "shared" }
        );
        if let Some(p) = l.principal.as_deref().filter(|p| !p.is_empty()) {
            out.push_str(",\"principal\":");
            json_str(&mut out, p);
        }
        if let Some(o) = l.owner.as_deref().filter(|o| !o.is_empty()) {
            out.push_str(",\"owner\":");
            json_str(&mut out, o);
        }
        if let Some(at) = l.remaining(now).and_then(|left| wall.checked_add(left)) {
            out.push_str(",\"expires\":");
            json_str(&mut out, &rfc3339(at));
        }
        out.push('}');
    }
    out.push(']');
    out
}

/// `DELETE /webdav/locks/{token}`: removes the lock `token` from whichever share holds it;
/// whether one did.
pub(crate) fn force_unlock(token: &str) -> bool {
    for st in engine_shares() {
        if st.locks.remove(token) {
            akit_observe::info!(
                Webdav,
                "webdav {}: lock {token} removed through the Admin API",
                st.root
            );
            return true;
        }
    }
    false
}

fn escape_label(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// The metrics of the shares, by root, in Prometheus's text format, as fit's `WriteMetrics`.
pub fn write_metrics(out: &mut Vec<u8>) {
    let all = engine_shares();
    if all.is_empty() {
        return;
    }
    let mut s = String::new();
    let family = |s: &mut String, name: &str, kind: &str, help: &str| {
        let _ = writeln!(s, "# HELP {name} {help}\n# TYPE {name} {kind}");
    };
    family(
        &mut s,
        "fit_webdav_requests_total",
        "counter",
        "Requests to webdav handlers, by the root they serve and method.",
    );
    for st in &all {
        let root = escape_label(&st.root);
        for (m, n) in METHODS.iter().zip(&st.requests) {
            let n = n.load(Relaxed);
            if n > 0 {
                let _ = writeln!(
                    s,
                    "fit_webdav_requests_total{{root=\"{root}\",method=\"{m}\"}} {n}"
                );
            }
        }
    }
    family(
        &mut s,
        "fit_webdav_bytes_total",
        "counter",
        "Bytes webdav handlers took in PUT bodies (upload) and sent in answers to GET (download).",
    );
    for st in &all {
        let root = escape_label(&st.root);
        let _ = writeln!(
            s,
            "fit_webdav_bytes_total{{root=\"{root}\",direction=\"upload\"}} {}",
            st.uploaded.load(Relaxed)
        );
        let _ = writeln!(
            s,
            "fit_webdav_bytes_total{{root=\"{root}\",direction=\"download\"}} {}",
            st.downloaded.load(Relaxed)
        );
    }
    family(
        &mut s,
        "fit_webdav_puts_total",
        "counter",
        "Uploads to webdav handlers, by result: ok, the target replaced; failed, given up (the client went, the body passed max_upload_bytes, the disk pool refused it) or failed on the disk, the target left as it was.",
    );
    for st in &all {
        let root = escape_label(&st.root);
        let _ = writeln!(
            s,
            "fit_webdav_puts_total{{root=\"{root}\",result=\"ok\"}} {}",
            st.puts.load(Relaxed)
        );
        let _ = writeln!(
            s,
            "fit_webdav_puts_total{{root=\"{root}\",result=\"failed\"}} {}",
            st.puts_failed.load(Relaxed)
        );
    }
    family(
        &mut s,
        "fit_webdav_locks",
        "gauge",
        "Locks webdav clients hold, by root.",
    );
    for st in &all {
        let _ = writeln!(
            s,
            "fit_webdav_locks{{root=\"{}\"}} {}",
            escape_label(&st.root),
            st.locks.len()
        );
    }
    family(
        &mut s,
        "fit_webdav_overloaded_total",
        "counter",
        "Requests to webdav handlers answered 503 because the disk pool could not take their work up: its queue full, or past disk_io_timeout.",
    );
    for st in &all {
        let _ = writeln!(
            s,
            "fit_webdav_overloaded_total{{root=\"{}\"}} {}",
            escape_label(&st.root),
            st.overloaded.load(Relaxed)
        );
    }
    family(
        &mut s,
        "fit_webdav_pool_queued",
        "gauge",
        "Work of webdav handlers waiting for a worker of the disk pool, by the pool's disk_io_timeout.",
    );
    let mut seen: Vec<Duration> = Vec::new();
    for st in &all {
        if let Some((p, t)) = lock(&st.pool).as_ref() {
            if !seen.contains(t) {
                seen.push(*t);
                let _ = writeln!(
                    s,
                    "fit_webdav_pool_queued{{disk_io_timeout=\"{}\"}} {}",
                    go_duration(*t),
                    p.stats().queued
                );
            }
        }
    }
    out.extend_from_slice(s.as_bytes());
}

/// A duration as Go's `time.Duration.String` writes a whole number of seconds or less: `30s`,
/// `1m0s`, `500ms`.
fn go_duration(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        return format!("{ms}ms");
    }
    let secs = d.as_secs();
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let frac = d.subsec_millis();
    let sec = if frac == 0 {
        format!("{s}s")
    } else {
        format!("{s}.{}s", format!("{frac:03}").trim_end_matches('0'))
    };
    match (h, m) {
        (0, 0) => sec,
        (0, m) => format!("{m}m{sec}"),
        (h, m) => format!("{h}h{m}m{sec}"),
    }
}

/// The Admin API's `/webdav` endpoints: answers a request under `/webdav`, and returns false
/// for a path that is not its own. They answer on the API's thread: the locks and counters are
/// in memory.
pub fn serve_admin(ctx: &mut Context) -> bool {
    let path = ctx.path().to_owned();
    let json = |status: u16, body: String| {
        Response::with_body(status, "application/json", body.into_bytes())
    };
    let err = |status: u16, msg: &str| {
        let mut b = String::from("{\"error\":");
        json_str(&mut b, msg);
        b.push('}');
        json(status, b)
    };
    let read = matches!(ctx.method(), Method::Get | Method::Head);
    let resp = match path.as_str() {
        "/webdav" if read => json(200, list_shares()),
        "/webdav/locks" if read => {
            let root = ctx.req().query_param("root").unwrap_or("").to_owned();
            json(200, list_locks(&root))
        }
        "/webdav" | "/webdav/locks" => err(405, "method not allowed").header("Allow", "GET, HEAD"),
        p => match p.strip_prefix("/webdav/locks/") {
            Some(token) if !token.is_empty() && !token.contains('/') => {
                if *ctx.method() != Method::Delete {
                    err(405, "method not allowed").header("Allow", "DELETE")
                } else {
                    let token = akio_http::message::percent_decode(token)
                        .unwrap_or_else(|| token.to_owned());
                    if force_unlock(&token) {
                        Response::new(204)
                    } else {
                        err(404, "no webdav lock has that token")
                    }
                }
            }
            _ => return false,
        },
    };
    ctx.respond(resp);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_durations() {
        assert_eq!(go_duration(Duration::from_secs(30)), "30s");
        assert_eq!(go_duration(Duration::from_secs(90)), "1m30s");
        assert_eq!(go_duration(Duration::from_secs(60)), "1m0s");
        assert_eq!(go_duration(Duration::from_millis(500)), "500ms");
        assert_eq!(go_duration(Duration::from_millis(1500)), "1.5s");
        assert_eq!(go_duration(Duration::from_secs(3600)), "1h0m0s");
    }
}
