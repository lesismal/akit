//! KCP links (I223, fit's `tunnel/internal/transport/kcp`): `kcp://host:port` is one KCP
//! conversation on a UDP binding of akio's engine (`akio-kcp`), reliable and ordered as TCP is
//! but over UDP, wire compatible with `kcp-go` and `kcptun` (`fast3` in stream mode).
//!
//! KCP has no handshake and no close: a conversation is ready as soon as it is made, and ends
//! when either side stops answering (dead link) or closes it. A hub listener's session opens when
//! the peer's first segment arrives (when the node or proxy sends its first frame). The
//! conversation's datagrams are not encrypted by KCP itself: a link's frames are sealed by the
//! hub's `body_password`, which a `kcp` listener off a loopback address needs.
//!
//! Everything runs on `akio-kcp`'s callbacks and `akio::timer`: nothing blocks an I/O thread
//! (rule 1). Sends past `akio-kcp`'s `write_queue` wait in the wire's own bounded queue
//! ([`OVERFLOW`]) until `on_writable` drains it and wakes `on_drain` waiters.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use akio_kcp::{CloseReason, KcpConfig, KcpError, KcpHandler, KcpServer, Session};

use crate::crypt::Coder;
use crate::link::{Link, Router, Wire};

/// How long [`Wire::close_after_send`] waits for queued segments to be acknowledged before
/// closing the session anyway (fit's `ackWait`).
pub const ACK_WAIT: Duration = Duration::from_secs(10);

/// Largest chunk handed to one `Session::send` call, well below half of KCP's `write_queue`
/// so `on_writable` always makes forward progress.
const MAX_CHUNK: usize = 16 << 10;

/// What a link may queue past KCP's own send queue before a send fails (`msg::LINK_QUEUE`).
pub const OVERFLOW: usize = crate::msg::LINK_QUEUE;

/// Rough bytes-per-segment estimate used to report KCP's in-flight queue in [`Wire::queued`].
const SEGMENT_BYTES: usize = 1400;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The KCP settings of a link: `kcptun`'s `fast3` (`nodelay = 1`, 10 ms interval, resend after 2,
/// no congestion control), in stream mode, matching fit's `fibkcp.Config`.
#[must_use]
pub fn config() -> KcpConfig {
    let mut c = KcpConfig::fast();
    c.stream = true;
    c.send_window = 256;
    c.recv_window = 256;
    c
}

#[derive(Default)]
struct WireState {
    pending: VecDeque<Vec<u8>>,
    pending_bytes: usize,
    waiters: Vec<Box<dyn FnOnce() + Send>>,
    closed: bool,
    closing: bool,
}

/// A link's KCP session.
pub struct KcpWire {
    session: Session,
    st: Mutex<WireState>,
}

impl std::fmt::Debug for KcpWire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KcpWire")
            .field("peer", &self.session.remote_addr())
            .finish_non_exhaustive()
    }
}

impl KcpWire {
    fn new(session: &Session) -> KcpWire {
        KcpWire {
            session: session.clone(),
            st: Mutex::new(WireState::default()),
        }
    }

    fn writable(&self) {
        let waiters = {
            let mut st = lock(&self.st);
            while let Some(b) = st.pending.pop_front() {
                let n = b.len();
                match self.session.send(&b) {
                    Ok(()) => st.pending_bytes = st.pending_bytes.saturating_sub(n),
                    Err(KcpError::Full) => {
                        st.pending.push_front(b);
                        return;
                    }
                    Err(_) => {
                        st.pending.clear();
                        st.pending_bytes = 0;
                        st.closed = true;
                        break;
                    }
                }
            }
            std::mem::take(&mut st.waiters)
        };
        for w in waiters {
            w();
        }
    }

    fn mark_closed(&self) {
        let waiters = {
            let mut st = lock(&self.st);
            st.closed = true;
            st.pending.clear();
            st.pending_bytes = 0;
            std::mem::take(&mut st.waiters)
        };
        for w in waiters {
            w();
        }
    }
}

impl Wire for KcpWire {
    fn send(&self, b: &[u8]) -> bool {
        let mut st = lock(&self.st);
        if st.closed || st.closing {
            return false;
        }
        if st.pending.is_empty() {
            let mut off = 0usize;
            while off < b.len() {
                let end = off.saturating_add(MAX_CHUNK).min(b.len());
                let Some(chunk) = b.get(off..end) else {
                    break;
                };
                match self.session.send(chunk) {
                    Ok(()) => off = end,
                    Err(KcpError::Full) => {
                        let rest = b.get(off..).unwrap_or(&[]);
                        let total = st.pending_bytes.saturating_add(rest.len());
                        if total > OVERFLOW {
                            return false;
                        }
                        st.pending_bytes = total;
                        for c in rest.chunks(MAX_CHUNK) {
                            st.pending.push_back(c.to_vec());
                        }
                        return true;
                    }
                    Err(_) => {
                        st.closed = true;
                        return false;
                    }
                }
            }
            return true;
        }
        let total = st.pending_bytes.saturating_add(b.len());
        if total > OVERFLOW {
            return false;
        }
        st.pending_bytes = total;
        for c in b.chunks(MAX_CHUNK) {
            st.pending.push_back(c.to_vec());
        }
        true
    }

    fn close(&self) {
        self.mark_closed();
        let session = self.session.clone();
        // akio-kcp's Session::close invokes KcpHandler::on_close synchronously on the calling
        // thread, which would re-enter caller locks held across Link::close (e.g. Node/Proxy::stop).
        // Dispatch off-thread so KcpWire::close matches the async close contract of TCP/QUIC/WS/H2.
        let _ = akio::timer::after_send(Duration::ZERO, move || session.close());
    }

    fn close_after_send(&self) {
        let empty = {
            let mut st = lock(&self.st);
            if st.closed {
                return;
            }
            st.closing = true;
            st.pending.is_empty() && self.session.wait_send() == 0
        };
        if empty {
            self.close();
            return;
        }
        let session = self.session.clone();
        let deadline = Instant::now()
            .checked_add(ACK_WAIT)
            .unwrap_or_else(Instant::now);
        poll_close(session, deadline);
    }

    fn peer(&self) -> String {
        self.session.remote_addr().to_string()
    }

    fn hold_reads(&self, _hold: bool) {
        // KCP's receive window paces the peer; akio-kcp has no separate read hold.
    }

    fn queued(&self) -> usize {
        let pending = lock(&self.st).pending_bytes;
        self.session
            .wait_send()
            .saturating_mul(SEGMENT_BYTES)
            .saturating_add(pending)
    }

    fn on_drain(&self, f: Box<dyn FnOnce() + Send>) {
        {
            let mut st = lock(&self.st);
            if !st.pending.is_empty() && !st.closed {
                st.waiters.push(f);
                return;
            }
        }
        f();
    }
}

fn poll_close(session: Session, deadline: Instant) {
    let _ = akio::timer::after_send(Duration::from_millis(50), move || {
        if !session.is_open() {
            return;
        }
        if session.wait_send() == 0 || Instant::now() >= deadline {
            session.close();
        } else {
            poll_close(session, deadline);
        }
    });
}

fn close_err(why: &CloseReason) -> Option<String> {
    match why {
        CloseReason::Closed => None,
        CloseReason::DeadLink => Some("kcp: dead link".to_owned()),
        CloseReason::Replaced => Some("kcp: session replaced".to_owned()),
        CloseReason::Transport => Some("kcp: transport closed".to_owned()),
        _ => Some("kcp: closed".to_owned()),
    }
}

/// How a hub takes a link a KCP session opened: its peer and wire, the link or `None` to refuse
/// it.
pub type Accept = Arc<dyn Fn(SocketAddr, Arc<dyn Wire>) -> Option<Arc<Link>> + Send + Sync>;

/// What a dial ends in: the link, started, or why not.
pub type Dialed = Box<dyn FnOnce(Result<Arc<Link>, String>) + Send>;

struct ServerHandler {
    wire: Arc<KcpWire>,
    link: Option<Arc<Link>>,
}

impl KcpHandler for ServerHandler {
    fn on_message(&mut self, _s: &Session, msg: Vec<u8>) {
        if let Some(l) = &self.link {
            l.on_data(&msg);
        }
    }

    fn on_writable(&mut self, _s: &Session) {
        self.wire.writable();
    }

    fn on_close(&mut self, _s: &Session, why: CloseReason) {
        self.wire.mark_closed();
        if let Some(l) = self.link.take() {
            l.on_closed(close_err(&why));
        }
    }
}

/// A hub's KCP listener server: `fast3` in stream mode, at most `max_sessions`, each link taken
/// by `accept`.
///
/// # Errors
///
/// An invalid KCP configuration.
pub fn server(max_sessions: usize, accept: Accept) -> Result<KcpServer, String> {
    let srv = KcpServer::new(config(), move |s: &Session| {
        let wire = Arc::new(KcpWire::new(s));
        let link = accept(s.remote_addr(), Arc::clone(&wire) as Arc<dyn Wire>);
        if link.is_none() {
            s.close();
        }
        ServerHandler { wire, link }
    })
    .map_err(|e| e.to_string())?;
    Ok(srv.max_sessions(max_sessions))
}

#[derive(Default)]
struct ClientSlot {
    wire: Option<Arc<KcpWire>>,
    link: Option<Arc<Link>>,
    early: Vec<Vec<u8>>,
    closed: Option<CloseReason>,
}

struct ClientHandler {
    slot: Arc<Mutex<ClientSlot>>,
}

impl KcpHandler for ClientHandler {
    fn on_message(&mut self, _s: &Session, msg: Vec<u8>) {
        let link = {
            let mut st = lock(&self.slot);
            if let Some(l) = &st.link {
                Some(Arc::clone(l))
            } else {
                st.early.push(msg);
                return;
            }
        };
        if let Some(l) = link {
            l.on_data(&msg);
        }
    }

    fn on_writable(&mut self, _s: &Session) {
        let wire = lock(&self.slot).wire.clone();
        if let Some(w) = wire {
            w.writable();
        }
    }

    fn on_close(&mut self, _s: &Session, why: CloseReason) {
        let (wire, link) = {
            let mut st = lock(&self.slot);
            st.closed = Some(why.clone());
            (st.wire.clone(), st.link.take())
        };
        if let Some(w) = wire {
            w.mark_closed();
        }
        if let Some(l) = link {
            l.on_closed(close_err(&why));
        }
    }
}

/// Resolves `host` and opens a KCP session to `host:port` on `engine`, calling `done` with the
/// link or why not. Never blocks an I/O thread.
pub fn dial(
    engine: &Arc<akio::Engine>,
    host: &str,
    port: u16,
    router: Arc<dyn Router>,
    coder: Option<Coder>,
    done: Dialed,
) {
    let engine = Arc::clone(engine);
    let name = host.to_owned();
    akio::dns::resolve(host, port, move |res| {
        let addr = match res {
            Ok(addrs) => match addrs.first().copied() {
                Some(a) => a,
                None => {
                    done(Err(format!("tunnel: {name}: no address")));
                    return;
                }
            },
            Err(e) => {
                done(Err(format!("tunnel: {name}: {e}")));
                return;
            }
        };
        let slot = Arc::new(Mutex::new(ClientSlot::default()));
        let handler = ClientHandler {
            slot: Arc::clone(&slot),
        };
        match akio_kcp::dial(&engine, addr, config(), handler) {
            Ok(session) => {
                let wire = Arc::new(KcpWire::new(&session));
                let link = Link::new(Arc::clone(&wire) as Arc<dyn Wire>, router, coder);
                let (early, closed) = {
                    let mut st = lock(&slot);
                    st.wire = Some(Arc::clone(&wire));
                    if let Some(why) = st.closed.clone() {
                        (Vec::new(), Some(why))
                    } else {
                        st.link = Some(Arc::clone(&link));
                        (std::mem::take(&mut st.early), None)
                    }
                };
                if let Some(why) = closed {
                    wire.mark_closed();
                    done(Err(
                        close_err(&why).unwrap_or_else(|| "kcp: closed while opening".to_owned())
                    ));
                    return;
                }
                for msg in early {
                    link.on_data(&msg);
                }
                done(Ok(link));
            }
            Err(e) => done(Err(format!("tunnel: {addr}: {e}"))),
        }
    });
}
