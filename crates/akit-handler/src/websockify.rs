//! `websockify`: bridges a WebSocket to a TCP service (noVNC, web terminals, game clients).
//!
//! Accepts HTTP/1.1 WebSocket upgrades and HTTP/2+ extended `CONNECT` (`:protocol: websocket`),
//! checks `Origin` and optional query token, bounds concurrent bridges (`max_conns`), dials the
//! configured target (`address`, `upstream`, or `tokens` table) asynchronously via `akio` before
//! accepting the WebSocket handshake, and relays frames/bytes bidirectionally in `binary`
//! (default) or `base64` subprotocol mode with backpressure and idle timeout.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use akio::{Acceptor, Conn, DialOptions, Engine, Error as AkioError, Handler as ConnHandler};
use akio_http::ws::{MessageRef, WsConfig, WsHandler, WsSender, select_subprotocol};
use akio_http::{Context, Headers, Method, Response, Service, Version, WsOptions};
use akit_runtime::{Handler, HandlerParams, Provision, ProvisionError, Provisioned};
use akit_upstream::{EngineSlot, Pool};

/// Watermark for cross-side backpressure (64 KiB).
const WATERMARK: usize = 64 << 10;
/// Maximum upstream dial attempts per WebSocket request.
const MAX_ATTEMPTS: usize = 3;
/// Subprotocols offered to WebSocket clients.
const SUBPROTOCOLS: &[&str] = &["binary", "base64"];

/// Provision the `http.handlers.websockify` module.
pub(crate) fn new(
    p: &Provision<'_, HandlerParams>,
) -> Result<Provisioned<dyn Handler>, ProvisionError> {
    let HandlerParams::Websockify(w) = p.params() else {
        return Err(ProvisionError::new(
            "the websockify handler's params are not websockify's",
        ));
    };
    let pool = if !w.upstream.is_empty() {
        let Some(pool) = p.env().upstream(&w.upstream) else {
            return Err(ProvisionError::field(
                "upstream",
                format!("there is no upstream named {:?}", w.upstream),
            ));
        };
        Some(pool.clone())
    } else {
        None
    };

    let mut any_origin = false;
    let mut origins = HashSet::new();
    for o in &w.origins {
        if o == "*" {
            any_origin = true;
        } else {
            origins.insert(o.clone());
        }
    }
    let tries = pool
        .as_ref()
        .map_or(1, |pl| pl.addresses().len().clamp(1, MAX_ATTEMPTS));
    let state = Arc::new(Shared {
        engine: p.env().engine().clone(),
        address: w.address.clone(),
        pool,
        tokens: w.tokens.clone(),
        token_param: w.token_param.clone(),
        any_origin,
        origins,
        connect_timeout: w.connect_timeout,
        idle_timeout: w.idle_timeout,
        max_conns: w.max_conns,
        max_frame_bytes: usize::try_from(w.max_frame_bytes).unwrap_or(usize::MAX),
        tries,
        conns: AtomicUsize::new(0),
        epoch: Instant::now(),
    });
    Ok(Provisioned::new(
        Arc::new(WebsockifyHandler { state }) as Arc<dyn Handler>
    ))
}

struct Shared {
    engine: EngineSlot,
    address: String,
    pool: Option<Pool>,
    tokens: BTreeMap<String, String>,
    token_param: String,
    any_origin: bool,
    origins: HashSet<String>,
    connect_timeout: Duration,
    idle_timeout: Duration,
    max_conns: usize,
    max_frame_bytes: usize,
    tries: usize,
    conns: AtomicUsize,
    epoch: Instant,
}

impl Shared {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn origin_allowed(&self, ctx: &Context) -> bool {
        let headers = &ctx.req().headers;
        let mut all = headers.get_all("origin");
        let Some(first) = all.next() else {
            return true;
        };
        if self.any_origin {
            return true;
        }
        if all.next().is_some() {
            return false;
        }
        if self.origins.is_empty() {
            return same_origin(first, headers.get("host"));
        }
        let norm = first.trim_end_matches('/').to_ascii_lowercase();
        self.origins.contains(&norm)
    }
}

struct WebsockifyHandler {
    state: Arc<Shared>,
}

impl Handler for WebsockifyHandler {}

impl Service for WebsockifyHandler {
    fn call(&self, ctx: &mut Context) {
        if !is_handshake(ctx) {
            let mut resp = Response::text(
                426,
                "426 Upgrade Required: a WebSocket handshake is expected\n",
            );
            resp.headers.set("Sec-WebSocket-Version", "13");
            if ctx.req().version == Version::Http11 || ctx.req().version == Version::Http10 {
                resp.headers.set("Upgrade", "websocket");
            }
            ctx.respond(resp);
            return;
        }
        if !self.state.origin_allowed(ctx) {
            ctx.text(403, "403 Forbidden\n");
            return;
        }
        let target_addr = if !self.state.tokens.is_empty() {
            let tok = query_value(ctx.req().query().unwrap_or(""), &self.state.token_param);
            let Some(addr) = self.state.tokens.get(&tok) else {
                ctx.text(403, "403 Forbidden\n");
                return;
            };
            addr.clone()
        } else {
            self.state.address.clone()
        };

        let Some(engine) = self.state.engine.get().cloned() else {
            ctx.text(503, "503 Service Unavailable\n");
            return;
        };

        // Reserve a connection slot up to `max_conns`.
        let prev = self.state.conns.fetch_add(1, Ordering::AcqRel);
        if prev >= self.state.max_conns {
            self.state.conns.fetch_sub(1, Ordering::AcqRel);
            ctx.text(503, "503 Service Unavailable\n");
            return;
        }

        let subprotocols: Vec<String> = SUBPROTOCOLS.iter().map(|s| (*s).to_owned()).collect();
        let b64 = select_subprotocol(
            ctx.req().headers.get_all("sec-websocket-protocol"),
            &subprotocols,
        )
        .as_deref()
            == Some("base64");

        let client_ip = ctx.req().peer.ip();
        let req_path = ctx.req().path().to_owned();
        let req_query = ctx.req().query().unwrap_or("").to_owned();
        let req_headers = ctx.req().headers.clone();

        let bridge = Arc::new(Bridge {
            shared: Arc::clone(&self.state),
            engine,
            b64,
            direct_addr: target_addr,
            client_ip,
            req_path,
            req_query,
            req_headers,
            inner: Mutex::new(BridgeInner {
                target: None,
                ws: None,
                pending_from_target: Vec::new(),
                target_ended: false,
                ws_ended: false,
                attempt: 0,
                backend: None,
                done: false,
            }),
            last_ms: AtomicU64::new(self.state.now_ms()),
            idle_closing: AtomicBool::new(false),
        });

        let mut cfg = WsConfig::default();
        cfg.max_message_bytes = self.state.max_frame_bytes;
        cfg.permessage_deflate = false;
        let mut opts = WsOptions::default();
        opts.config = cfg;
        opts.protocols = subprotocols;
        opts.origin_allowed = Some(|_| true);

        let ws_h = ClientWsHandler {
            bridge: Arc::clone(&bridge),
            carry: [0; 3],
            ncarry: 0,
        };
        // If upgrade fails, `bridge` drops here and releases the `conns` slot.
        let _ = ctx.upgrade_websocket(ws_h, &opts);
    }
}

struct Bridge {
    shared: Arc<Shared>,
    engine: Arc<Engine>,
    b64: bool,
    direct_addr: String,
    client_ip: std::net::IpAddr,
    req_path: String,
    req_query: String,
    req_headers: Headers,
    inner: Mutex<BridgeInner>,
    last_ms: AtomicU64,
    idle_closing: AtomicBool,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.shared.conns.fetch_sub(1, Ordering::AcqRel);
    }
}

struct BridgeInner {
    target: Option<Conn<TargetHandler>>,
    ws: Option<WsSender>,
    pending_from_target: Vec<u8>,
    target_ended: bool,
    ws_ended: bool,
    attempt: usize,
    backend: Option<usize>,
    done: bool,
}

impl Bridge {
    fn touch(&self) {
        self.last_ms.store(self.shared.now_ms(), Ordering::Relaxed);
    }

    fn start_dial(me: Arc<Bridge>) {
        let (addr_str, timeout, deny_internal) = if let Some(pool) = &me.shared.pool {
            let backend = {
                let mut g = me.inner.lock().unwrap_or_else(PoisonError::into_inner);
                if g.done {
                    return;
                }
                g.attempt = g.attempt.saturating_add(1);
                let keys = akit_upstream::Keys {
                    peer: Some(me.client_ip),
                    path: &me.req_path,
                    query: &me.req_query,
                    headers: Some(&me.req_headers),
                };
                let b = pool.pick_for(&keys);
                g.backend = Some(b);
                b
            };
            let Some(addr) = pool.address(backend) else {
                Bridge::dial_failed(
                    me,
                    io::Error::new(io::ErrorKind::NotFound, "upstream has no backends"),
                );
                return;
            };
            (
                addr.to_owned(),
                pool.connect_timeout(),
                pool.deny_internal(),
            )
        } else {
            (me.direct_addr.clone(), me.shared.connect_timeout, false)
        };

        // Fast path: literal IP:port without DNS resolution.
        if let Ok(sock) = addr_str.parse::<SocketAddr>() {
            if deny_internal && akit_upstream::guard::is_internal_ip(sock.ip()) {
                Bridge::dial_failed(me, akit_upstream::guard::internal_io_error());
                return;
            }
            Bridge::dial_sock(me, sock, timeout);
            return;
        }

        // Resolve hostname off the I/O thread via akio's async DNS resolver (rule 1).
        let Some((host, port)) = akit_upstream::guard::split_host_port(&addr_str) else {
            Bridge::dial_failed(
                me,
                io::Error::new(io::ErrorKind::InvalidInput, "invalid host:port"),
            );
            return;
        };
        let me_resolve = Arc::clone(&me);
        akio::dns::resolve(host, port, move |res| match res {
            Ok(mut addrs) => {
                if deny_internal {
                    addrs.retain(|a| !akit_upstream::guard::is_internal_ip(a.ip()));
                }
                if let Some(&first) = addrs.first() {
                    Bridge::dial_sock(me_resolve, first, timeout);
                } else {
                    Bridge::dial_failed(
                        me_resolve,
                        if deny_internal {
                            akit_upstream::guard::internal_io_error()
                        } else {
                            io::Error::new(io::ErrorKind::NotFound, "no addresses resolved")
                        },
                    );
                }
            }
            Err(e) => Bridge::dial_failed(me_resolve, e),
        });
    }

    fn dial_sock(me: Arc<Bridge>, sock: SocketAddr, timeout: Duration) {
        let acceptor = TargetAcceptor {
            bridge: Arc::clone(&me),
        };
        let me_err = Arc::clone(&me);
        let opts = DialOptions::new().connect_timeout(timeout);
        me.engine.dial_with(sock, opts, acceptor, move |err| {
            Bridge::dial_failed(me_err, err);
        });
    }

    fn dial_failed(me: Arc<Bridge>, err: io::Error) {
        let (retry, backend, ws) = {
            let mut g = me.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if g.done || g.ws_ended {
                return;
            }
            let backend = g.backend.take();
            let can_retry = me.shared.pool.is_some() && g.attempt < me.shared.tries;
            if can_retry {
                (true, backend, None)
            } else {
                g.done = true;
                (false, backend, g.ws.clone())
            }
        };
        if let (Some(pool), Some(b)) = (&me.shared.pool, backend) {
            pool.stream_done(b, true);
        }
        if retry {
            Bridge::start_dial(me);
            return;
        }
        if let Some(w) = ws {
            let reason = if err.kind() == io::ErrorKind::TimedOut {
                "connect timeout"
            } else {
                "target unreachable"
            };
            w.close(1011, reason);
        }
    }

    fn target_opened(me: &Arc<Bridge>, handle: Conn<TargetHandler>) {
        let ws = {
            let mut g = me.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if g.done || g.ws_ended {
                handle.close();
                return;
            }
            g.target = Some(handle);
            g.ws.clone()
        };
        if let Some(w) = ws {
            me.touch();
            w.hold_reads(false);
            Bridge::schedule_idle(Arc::clone(me), me.shared.idle_timeout);
        }
    }

    fn ws_opened(me: &Arc<Bridge>, ws: &WsSender) {
        ws.set_relayed(true);
        ws.hold_reads(true);
        me.touch();
        {
            let mut g = me.inner.lock().unwrap_or_else(PoisonError::into_inner);
            g.ws = Some(ws.clone());
        }
        Bridge::start_dial(Arc::clone(me));
    }

    fn schedule_idle(me: Arc<Bridge>, delay: Duration) {
        let me_timer = Arc::clone(&me);
        let _ = akio::timer::after_send(delay, move || {
            Bridge::check_idle(me_timer);
        });
    }

    fn check_idle(me: Arc<Bridge>) {
        let (done, ws, target) = {
            let g = me.inner.lock().unwrap_or_else(PoisonError::into_inner);
            (
                g.done || (g.ws_ended && g.target_ended),
                g.ws.clone(),
                g.target.clone(),
            )
        };
        if done {
            return;
        }
        let idle_ms = u64::try_from(me.shared.idle_timeout.as_millis()).unwrap_or(u64::MAX);
        let elapsed = me
            .shared
            .now_ms()
            .saturating_sub(me.last_ms.load(Ordering::Relaxed));
        if elapsed < idle_ms {
            let rem = Duration::from_millis(idle_ms.saturating_sub(elapsed).max(1));
            Bridge::schedule_idle(me, rem);
            return;
        }
        if me.idle_closing.swap(true, Ordering::AcqRel) {
            if let Some(w) = ws {
                w.abort();
            }
            if let Some(t) = target {
                t.close();
            }
            return;
        }
        if let Some(w) = ws {
            w.close(1001, "idle timeout");
        }
        if let Some(t) = target {
            t.close();
        }
        let idle = me.shared.idle_timeout;
        Bridge::schedule_idle(me, idle);
    }

    fn send_to_ws(&self, ws: &WsSender, data: &[u8]) {
        if self.b64 {
            let enc = b64_encode(data);
            let _ = ws.send_text(&enc);
        } else {
            let _ = ws.send_binary(data);
        }
    }

    fn from_target(me: &Arc<Bridge>, data: &[u8]) {
        me.touch();
        let (ws, target) = {
            let mut g = me.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if g.ws_ended || g.done {
                return;
            }
            match &g.ws {
                Some(ws) => (Some(ws.clone()), g.target.clone()),
                None => {
                    g.pending_from_target.extend_from_slice(data);
                    return;
                }
            }
        };
        if let Some(ws) = ws {
            me.send_to_ws(&ws, data);
            if ws.queued_bytes() > WATERMARK {
                if let Some(t) = target {
                    t.hold_reads(true);
                    let t_resume = t.clone();
                    ws.on_drain(move || {
                        t_resume.hold_reads(false);
                    });
                }
            }
        }
    }

    fn from_client(me: &Arc<Bridge>, data: &[u8]) {
        me.touch();
        let (target, ws) = {
            let g = me.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if g.target_ended || g.done {
                return;
            }
            (g.target.clone(), g.ws.clone())
        };
        if let Some(t) = target {
            let _ = t.send(data);
            if t.queued_bytes() > WATERMARK {
                if let Some(w) = ws {
                    w.hold_reads(true);
                    let w_resume = w.clone();
                    t.on_drain(move || {
                        w_resume.hold_reads(false);
                    });
                }
            }
        }
    }

    fn target_closed(me: &Arc<Bridge>) {
        let (ws, backend) = {
            let mut g = me.inner.lock().unwrap_or_else(PoisonError::into_inner);
            g.target_ended = true;
            g.target = None;
            let b = if g.ws_ended {
                g.done = true;
                g.backend.take()
            } else {
                None
            };
            (g.ws.clone(), b)
        };
        if let (Some(pool), Some(b)) = (&me.shared.pool, backend) {
            pool.stream_done(b, false);
        }
        if let Some(w) = ws {
            w.close(1000, "");
        }
    }

    fn ws_closed(me: &Arc<Bridge>) {
        let (target, backend) = {
            let mut g = me.inner.lock().unwrap_or_else(PoisonError::into_inner);
            g.ws_ended = true;
            g.ws = None;
            let b = if g.target_ended {
                g.done = true;
                g.backend.take()
            } else {
                None
            };
            (g.target.clone(), b)
        };
        if let (Some(pool), Some(b)) = (&me.shared.pool, backend) {
            pool.stream_done(b, false);
        }
        if let Some(t) = target {
            t.close_after_send();
        }
    }
}

struct TargetAcceptor {
    bridge: Arc<Bridge>,
}

impl Acceptor for TargetAcceptor {
    type Handler = TargetHandler;

    fn on_open(&self, c: &Conn<Self::Handler>) -> Self::Handler {
        Bridge::target_opened(&self.bridge, c.clone());
        TargetHandler {
            bridge: Arc::clone(&self.bridge),
        }
    }
}

struct TargetHandler {
    bridge: Arc<Bridge>,
}

impl ConnHandler for TargetHandler {
    fn on_data(&mut self, _c: &Conn<Self>, data: &[u8]) {
        if !data.is_empty() {
            Bridge::from_target(&self.bridge, data);
        }
    }

    fn on_close(&mut self, _c: &Conn<Self>, _err: Option<AkioError>) {
        Bridge::target_closed(&self.bridge);
    }
}

struct ClientWsHandler {
    bridge: Arc<Bridge>,
    carry: [u8; 3],
    ncarry: usize,
}

impl WsHandler for ClientWsHandler {
    fn on_open(&mut self, ws: &WsSender) {
        Bridge::ws_opened(&self.bridge, ws);
    }

    fn on_message_ref(&mut self, ws: &WsSender, msg: MessageRef<'_>) {
        let payload = msg.as_bytes();
        if !self.bridge.b64 {
            if !payload.is_empty() {
                Bridge::from_client(&self.bridge, payload);
            }
            return;
        }
        match b64_decode_stream(payload, &mut self.carry, &mut self.ncarry, true) {
            Ok(decoded) => {
                if !decoded.is_empty() {
                    Bridge::from_client(&self.bridge, &decoded);
                }
            }
            Err(()) => {
                ws.close(1007, "invalid base64");
            }
        }
    }

    fn on_close(&mut self, _code: Option<u16>, _reason: &str) {
        Bridge::ws_closed(&self.bridge);
    }
}

/// Whether `ctx` asks to open a WebSocket: HTTP/1.1 GET with Upgrade+Connection, or HTTP/2+ extended CONNECT.
fn is_handshake(ctx: &Context) -> bool {
    let req = ctx.req();
    if matches!(req.version, Version::Http2 | Version::Http3) {
        return req.method == Method::Connect
            && req
                .headers
                .get(":protocol")
                .is_some_and(|p| p.eq_ignore_ascii_case("websocket"));
    }
    req.method == Method::Get
        && has_header_token(req.headers.get_all("upgrade"), "websocket")
        && has_header_token(req.headers.get_all("connection"), "upgrade")
}

fn has_header_token<'a>(mut values: impl Iterator<Item = &'a str>, token: &str) -> bool {
    values.any(|v| {
        v.split(',')
            .any(|item| item.trim().eq_ignore_ascii_case(token))
    })
}

/// Checks whether `origin` matches `host` (same host and port, accounting for default HTTP/HTTPS ports).
fn same_origin(origin: &str, host: Option<&str>) -> bool {
    let Some(host) = host else {
        return false;
    };
    let Some((scheme, rest)) = origin.split_once("://") else {
        return false;
    };
    let origin_host = rest.split('/').next().unwrap_or("");
    let default_port = if scheme.eq_ignore_ascii_case("https") {
        443
    } else if scheme.eq_ignore_ascii_case("http") {
        80
    } else {
        return false;
    };
    normalize_host_port(origin_host, default_port) == normalize_host_port(host, default_port)
}

fn normalize_host_port(s: &str, default_port: u16) -> (String, u16) {
    if let Some(rest) = s.strip_prefix('[') {
        if let Some((h, tail)) = rest.split_once(']') {
            let port = tail
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(default_port);
            return (format!("[{}]", h.to_ascii_lowercase()), port);
        }
    }
    if let Some((h, p)) = s.rsplit_once(':') {
        if !h.contains(':') {
            if let Ok(port) = p.parse::<u16>() {
                return (h.to_ascii_lowercase(), port);
            }
        }
    }
    (s.to_ascii_lowercase(), default_port)
}

/// Extracts the first query parameter value matching `name`, percent-decoding `+` and `%XX`.
fn query_value(raw: &str, name: &str) -> String {
    for part in raw.split('&') {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        if k == name {
            return percent_decode_query(v).unwrap_or_default();
        }
    }
    String::new()
}

fn percent_decode_query(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while let Some(&c) = b.get(i) {
        match c {
            b'+' => {
                out.push(b' ');
                i = i.saturating_add(1);
            }
            b'%' => {
                let hi = hex_val(*b.get(i.saturating_add(1))?)?;
                let lo = hex_val(*b.get(i.saturating_add(2))?)?;
                out.push((hi << 4) | lo);
                i = i.saturating_add(3);
            }
            c => {
                out.push(c);
                i = i.saturating_add(1);
            }
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b.saturating_sub(b'0')),
        b'a'..=b'f' => Some(b.saturating_sub(b'a').saturating_add(10)),
        b'A'..=b'F' => Some(b.saturating_sub(b'A').saturating_add(10)),
        _ => None,
    }
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_char(idx: u32) -> char {
    B64_TABLE
        .get(usize::try_from(idx & 0x3f).unwrap_or(0))
        .copied()
        .map_or('A', char::from)
}

fn b64_encode(src: &[u8]) -> String {
    let mut out = String::with_capacity(src.len().div_ceil(3).saturating_mul(4));
    for chunk in src.chunks(3) {
        let b0 = chunk.first().copied().map_or(0, u32::from);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(b64_char(n >> 18));
        out.push(b64_char(n >> 12));
        if chunk.len() > 1 {
            out.push(b64_char(n >> 6));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(b64_char(n));
        } else {
            out.push('=');
        }
    }
    out
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b.saturating_sub(b'A')),
        b'a'..=b'z' => Some(b.saturating_sub(b'a').saturating_add(26)),
        b'0'..=b'9' => Some(b.saturating_sub(b'0').saturating_add(52)),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn b64_decode_stream(
    payload: &[u8],
    carry: &mut [u8; 3],
    ncarry: &mut usize,
    fin: bool,
) -> Result<Vec<u8>, ()> {
    let total = ncarry.checked_add(payload.len()).ok_or(())?;
    let whole = total & !3;
    if fin && whole != total {
        return Err(());
    }
    if whole == 0 {
        for &b in payload {
            let slot = carry.get_mut(*ncarry).ok_or(())?;
            *slot = b;
            *ncarry = ncarry.saturating_add(1);
        }
        return Ok(Vec::new());
    }
    let mut buf = Vec::with_capacity(whole);
    buf.extend_from_slice(carry.get(..*ncarry).ok_or(())?);
    let take_from_payload = whole.saturating_sub(*ncarry);
    let (head, rem) = payload.split_at_checked(take_from_payload).ok_or(())?;
    buf.extend_from_slice(head);
    *ncarry = rem.len();
    carry.get_mut(..rem.len()).ok_or(())?.copy_from_slice(rem);

    let mut out = Vec::with_capacity((whole >> 2).saturating_mul(3));
    let mut saw_pad = false;
    let (groups, _) = buf.as_chunks::<4>();
    for &[g0, g1, g2, g3] in groups {
        if saw_pad {
            return Err(());
        }
        let a = b64_val(g0).ok_or(())?;
        let b = b64_val(g1).ok_or(())?;
        out.push((a << 2) | (b >> 4));
        if g2 == b'=' {
            if g3 != b'=' {
                return Err(());
            }
            saw_pad = true;
        } else {
            let c = b64_val(g2).ok_or(())?;
            out.push((b << 4) | (c >> 2));
            if g3 == b'=' {
                saw_pad = true;
            } else {
                let d = b64_val(g3).ok_or(())?;
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip_and_invalid() {
        for sample in [&b""[..], b"a", b"ab", b"abc", b"hello world!"] {
            let enc = b64_encode(sample);
            let mut carry = [0; 3];
            let mut ncarry = 0;
            let dec = b64_decode_stream(enc.as_bytes(), &mut carry, &mut ncarry, true)
                .expect("valid base64");
            assert_eq!(dec, sample);
            assert_eq!(ncarry, 0);
        }
        let mut carry = [0; 3];
        let mut ncarry = 0;
        assert!(b64_decode_stream(b"abc", &mut carry, &mut ncarry, true).is_err());
        assert!(b64_decode_stream(b"!!!!", &mut carry, &mut ncarry, true).is_err());
    }

    #[test]
    fn same_origin_and_query_decode() {
        assert!(same_origin("https://example.com", Some("example.com")));
        assert!(same_origin("https://example.com:443", Some("example.com")));
        assert!(!same_origin("https://evil.com", Some("example.com")));
        assert_eq!(query_value("a=1&token=desk%201&b=2", "token"), "desk 1");
        assert_eq!(query_value("a=1", "token"), "");
    }
}
