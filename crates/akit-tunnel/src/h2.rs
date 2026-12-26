//! HTTP/2 links (I223, fit's `tunnel/internal/transport/h2`): `h2://host:port/path` over TLS
//! (ALPN `h2`) and `h2c://host:port/path` in the clear (prior knowledge), for networks or
//! reverse proxies that carry HTTP/2.
//!
//! Each link is one HTTP/2 `POST` stream on its own connection. The client sends the request
//! head without `END_STREAM`, keeping the request body open for client->hub frames; the hub
//! answers `200 OK` without `END_STREAM`, keeping the response body open for hub->client frames.
//! Nothing else is added to either stream: what one side writes is what the other reads, so akit
//! and fit link with each other byte for byte.
//!
//! Everything runs on `akio-http`'s streaming callbacks and `akio::timer`: nothing blocks an I/O
//! thread (rule 1). Backpressure maps onto HTTP/2 flow control (`BodyStream` / `BodyReads` on the
//! hub, `H2Upload` / `H2Stream` on the dialer).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use akio_http::client::ClientRequest;
use akio_http::h2client::{H2Client, H2Event, H2Options, H2Stream, H2Upload};
use akio_http::{
    BodyEvent, BodyMode, BodyReads, BodyStream, Context, H2Config, Headers, HttpConfig, Method,
    Request, Service,
};

use crate::crypt::Coder;
use crate::link::{Link, Router, Wire};

/// The TLS application protocol of `h2`.
pub const ALPN: &str = "h2";

/// The default path of an `h2` or `h2c` listener or endpoint.
pub const DEFAULT_PATH: &str = akit_config::roles::DEFAULT_TUNNEL_WS_PATH;

/// Largest request/response header list accepted on an HTTP/2 tunnel listener or dial.
pub const MAX_HEADER_BYTES: usize = 16 << 10;

/// Longest time the opening handshake may take.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Retires an HTTP/2 connection that carries no stream for this long.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(300);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The HTTP/2 server settings of a hub's `h2` or `h2c` listener: HTTP/2 only, bounded headers,
/// no body timeout (links stay open indefinitely).
#[must_use]
pub fn http_config() -> HttpConfig {
    let mut h2 = H2Config::default();
    h2.max_concurrent_streams = 16;
    h2.initial_window = 1 << 20;
    h2.conn_window = 4 << 20;
    h2.max_header_list = u32::try_from(MAX_HEADER_BYTES).unwrap_or(u32::MAX);
    h2.max_body_bytes = 0;
    h2.max_pending_bytes = crate::msg::LINK_QUEUE;
    h2.max_conn_pending_bytes = crate::msg::LINK_QUEUE;

    let mut c = HttpConfig::default();
    c.http1 = false;
    c.h2 = Some(h2);
    c.max_header_bytes = MAX_HEADER_BYTES;
    c.max_body_bytes = 0;
    c.head_timeout = Some(HANDSHAKE_TIMEOUT);
    c.keep_alive_timeout = Some(IDLE_TIMEOUT);
    c.body_timeout = None;
    c
}

/// How a hub takes a link an HTTP/2 stream opened: its peer and wire, the link or `None` to
/// refuse it.
pub type Accept = Arc<dyn Fn(SocketAddr, Arc<dyn Wire>) -> Option<Arc<Link>> + Send + Sync>;

/// What a dial ends in: the link, started, or why not.
pub type Dialed = Box<dyn FnOnce(Result<Arc<Link>, String>) + Send>;

/// A hub's side of an HTTP/2 link stream.
struct H2ServerWire {
    stream: Mutex<Option<BodyStream>>,
    reads: Option<BodyReads>,
    peer: String,
}

impl std::fmt::Debug for H2ServerWire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("H2ServerWire")
            .field("peer", &self.peer)
            .finish_non_exhaustive()
    }
}

impl Wire for H2ServerWire {
    fn send(&self, b: &[u8]) -> bool {
        let st = lock(&self.stream);
        st.as_ref().is_some_and(|s| s.write(b).is_ok())
    }

    fn close(&self) {
        // Dropping BodyStream unfinished resets the HTTP/2 stream.
        let _ = lock(&self.stream).take();
    }

    fn close_after_send(&self) {
        if let Some(s) = lock(&self.stream).take() {
            s.finish();
        }
    }

    fn peer(&self) -> String {
        self.peer.clone()
    }

    fn hold_reads(&self, hold: bool) {
        if let Some(r) = &self.reads {
            r.hold(hold);
        }
    }

    fn queued(&self) -> usize {
        lock(&self.stream)
            .as_ref()
            .map_or(0, BodyStream::queued_bytes)
    }

    fn on_drain(&self, f: Box<dyn FnOnce() + Send>) {
        let st = lock(&self.stream);
        if let Some(s) = st.as_ref() {
            s.on_drain(f);
        } else {
            drop(st);
            f();
        }
    }
}

/// Ensures `Link::on_closed` fires even if the HTTP/2 stream is reset or the TCP connection
/// drops without delivering `BodyEvent::End`.
struct BodyGuard {
    link: Option<Arc<Link>>,
}

impl Drop for BodyGuard {
    fn drop(&mut self) {
        if let Some(l) = self.link.take() {
            l.on_closed(Some("h2: stream closed".to_owned()));
        }
    }
}

/// A hub's HTTP/2 service: `POST <path>` opens a link; other paths get 404, other methods 405.
pub struct H2Service {
    path: String,
    accept: Accept,
}

impl std::fmt::Debug for H2Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("H2Service")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// Builds the hub's HTTP/2 service for `path`.
#[must_use]
pub fn service(path: String, accept: Accept) -> H2Service {
    let path = if path.is_empty() {
        DEFAULT_PATH.to_owned()
    } else {
        path
    };
    H2Service { path, accept }
}

impl Service for H2Service {
    fn body_mode(&self, req: &Request) -> BodyMode {
        if req.method == Method::Post && req.path() == self.path {
            BodyMode::Stream
        } else {
            BodyMode::Buffered
        }
    }

    fn streams_bodies(&self) -> bool {
        true
    }

    fn call(&self, ctx: &mut Context) {
        if ctx.path() != self.path {
            ctx.text(404, "404 page not found\n");
            return;
        }
        if *ctx.method() != Method::Post {
            ctx.text(405, "405 method not allowed\n");
            return;
        }
        let peer = ctx.peer();
        let reads = ctx.body_reads();
        let Some(stream) = ctx.stream_response(200, Headers::new()) else {
            return;
        };
        let wire = Arc::new(H2ServerWire {
            stream: Mutex::new(Some(stream)),
            reads,
            peer: peer.to_string(),
        });
        let Some(link) = (self.accept)(peer, Arc::clone(&wire) as Arc<dyn Wire>) else {
            wire.close();
            return;
        };
        let mut guard = BodyGuard { link: Some(link) };
        ctx.on_body(move |_ctx, ev| match ev {
            BodyEvent::Chunk(b) => {
                if let Some(l) = &guard.link {
                    l.on_data(b);
                }
            }
            BodyEvent::End(_) => {
                if let Some(l) = guard.link.take() {
                    l.on_closed(None);
                }
            }
            BodyEvent::TooLarge => {
                if let Some(l) = guard.link.take() {
                    l.on_closed(Some("h2: request body too large".to_owned()));
                }
            }
        });
    }
}

/// A dialer's side of an HTTP/2 link stream.
struct H2ClientWire {
    client: H2Client,
    up: H2Upload,
    stream: H2Stream,
    peer: String,
    closed: AtomicBool,
}

impl std::fmt::Debug for H2ClientWire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("H2ClientWire")
            .field("peer", &self.peer)
            .finish_non_exhaustive()
    }
}

impl Wire for H2ClientWire {
    fn send(&self, b: &[u8]) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        self.up.write(b)
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.up.cancel();
        self.client.close();
    }

    fn close_after_send(&self) {
        self.closed.store(true, Ordering::Release);
        let _ = self.up.finish();
        let client = self.client.clone();
        let _ = akio::timer::after_send(Duration::from_secs(2), move || client.close());
    }

    fn peer(&self) -> String {
        self.peer.clone()
    }

    fn hold_reads(&self, hold: bool) {
        self.stream.hold_reads(hold);
    }

    fn queued(&self) -> usize {
        self.up.queued_bytes()
    }

    fn on_drain(&self, f: Box<dyn FnOnce() + Send>) {
        self.up.on_drain(f);
    }
}

type DoneSlot = Arc<Mutex<Option<Dialed>>>;

fn finish(slot: &DoneSlot, r: Result<Arc<Link>, String>) -> bool {
    match lock(slot).take() {
        Some(done) => {
            done(r);
            true
        }
        None => false,
    }
}

struct OpenState {
    up: Option<H2Upload>,
    head_status: Option<u16>,
    link: Option<Arc<Link>>,
    early: Vec<Vec<u8>>,
    ended: Option<Option<String>>,
}

impl OpenState {
    fn new() -> OpenState {
        OpenState {
            up: None,
            head_status: None,
            link: None,
            early: Vec::new(),
            ended: None,
        }
    }
}

fn try_open(
    state: &Arc<Mutex<OpenState>>,
    client: &H2Client,
    peer: &str,
    router: &Arc<dyn Router>,
    coder: &Option<Coder>,
    done: &DoneSlot,
) {
    let ready = {
        let mut st = lock(state);
        if st.link.is_some() {
            return;
        }
        let Some(status) = st.head_status else {
            return;
        };
        if status != 200 {
            let up = st.up.take();
            drop(st);
            if let Some(u) = up {
                u.cancel();
            }
            client.close();
            finish(
                done,
                Err(format!("h2: the hub answered {status}, want 200")),
            );
            return;
        }
        let Some(up) = st.up.take() else {
            return;
        };
        let stream = up.stream();
        let wire = Arc::new(H2ClientWire {
            client: client.clone(),
            up,
            stream,
            peer: peer.to_owned(),
            closed: AtomicBool::new(false),
        });
        let link = Link::new(
            Arc::clone(&wire) as Arc<dyn Wire>,
            Arc::clone(router),
            coder.clone(),
        );
        let early = std::mem::take(&mut st.early);
        let ended = st.ended.take();
        if ended.is_none() {
            st.link = Some(Arc::clone(&link));
        }
        (link, early, ended)
    };
    let (link, early, ended) = ready;
    if finish(done, Ok(Arc::clone(&link))) {
        for chunk in early {
            link.on_data(&chunk);
        }
        if let Some(err) = ended {
            link.on_closed(err);
        }
    } else {
        // Timed out before opening completed.
        link.close();
    }
}

/// Dials an `h2://` (with `tls`) or `h2c://` (`tls = None`) hub at `host:port` + `path`, opens a
/// streaming `POST` request, and calls `done` with the link once the hub answers `200 OK` (or an
/// error on failure or timeout). Never blocks an I/O thread.
#[allow(clippy::too_many_arguments)]
pub fn dial(
    engine: &Arc<akio::Engine>,
    host: &str,
    port: u16,
    path: &str,
    tls: Option<akio::tls::ClientConfig>,
    within: Duration,
    router: Arc<dyn Router>,
    coder: Option<Coder>,
    done: Dialed,
) {
    let within = if within.is_zero() {
        HANDSHAKE_TIMEOUT
    } else {
        within
    };
    let mut opts = H2Options::default();
    opts.initial_window = 1 << 20;
    opts.conn_window = 4 << 20;
    opts.max_header_list = u32::try_from(MAX_HEADER_BYTES).unwrap_or(u32::MAX);
    opts.max_queued_bytes = crate::msg::LINK_QUEUE;
    opts.happy_eyeballs.connect_timeout = within;

    let scheme = if tls.is_some() { "https" } else { "http" };
    let host_port = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let path = if path.is_empty() { DEFAULT_PATH } else { path };
    let url = format!("{scheme}://{host_port}{path}");
    let peer = host_port;

    let slot: DoneSlot = Arc::new(Mutex::new(Some(done)));
    let slot_cb = Arc::clone(&slot);
    let tls_arg = tls.map(|cfg| (cfg, host));

    H2Client::connect(engine, host, port, tls_arg, opts, move |res| {
        let client = match res {
            Ok(c) => c,
            Err(e) => {
                finish(&slot_cb, Err(format!("h2: {e}")));
                return;
            }
        };
        let state = Arc::new(Mutex::new(OpenState::new()));
        let req = ClientRequest::post(&url, Vec::new())
            .header("content-type", "application/octet-stream")
            .header("user-agent", "akit");

        let state_ev = Arc::clone(&state);
        let client_ev = client.clone();
        let peer_ev = peer.clone();
        let router_ev = Arc::clone(&router);
        let coder_ev = coder.clone();
        let slot_ev = Arc::clone(&slot_cb);

        let up = client.open(req, move |ev| match ev {
            H2Event::Head { status, .. } => {
                lock(&state_ev).head_status = Some(status);
                try_open(
                    &state_ev, &client_ev, &peer_ev, &router_ev, &coder_ev, &slot_ev,
                );
            }
            H2Event::Data(b) => {
                let link = {
                    let mut st = lock(&state_ev);
                    if let Some(l) = &st.link {
                        Some(Arc::clone(l))
                    } else {
                        st.early.push(b.to_vec());
                        None
                    }
                };
                if let Some(l) = link {
                    l.on_data(b);
                }
            }
            H2Event::Trailers(_) => {}
            H2Event::End => {
                let link = {
                    let mut st = lock(&state_ev);
                    st.ended = Some(None);
                    st.link.take()
                };
                if let Some(l) = link {
                    l.on_closed(None);
                } else {
                    client_ev.close();
                    finish(
                        &slot_ev,
                        Err("h2: the hub closed before answering".to_owned()),
                    );
                }
            }
            H2Event::Error(e) => {
                let msg = format!("h2: {e}");
                let link = {
                    let mut st = lock(&state_ev);
                    st.ended = Some(Some(msg.clone()));
                    st.link.take()
                };
                if let Some(l) = link {
                    l.on_closed(Some(msg));
                } else {
                    client_ev.close();
                    finish(&slot_ev, Err(msg));
                }
            }
        });

        // Arm the handshake timeout before storing `up` so a hung server never leaks a stream.
        let stream_for_timer = up.stream();
        let client_for_timer = client.clone();
        let slot_for_timer = Arc::clone(&slot_cb);
        let _ = akio::timer::after_send(within, move || {
            if finish(
                &slot_for_timer,
                Err("h2: the hub did not answer in time".to_owned()),
            ) {
                stream_for_timer.cancel();
                client_for_timer.close();
            }
        });

        lock(&state).up = Some(up);
        try_open(&state, &client, &peer, &router, &coder, &slot_cb);
    });
}
