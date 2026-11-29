//! Bounds for the tests of a peer that stops reading: what the kernel may hold for akit, and the
//! sockets a test owns pinned small. Included on its own by `#[path]` (it is not one of
//! `support`'s modules): the tests that stall a peer in akit-listener, akit-proxy, akit-admin,
//! akit-tunnel and akit-assistant, each with `akio-sys` as a dev-dependency.
//!
//! Linux autotunes a TCP socket's send buffer up to `net.ipv4.tcp_wmem[2]` whatever its peer
//! does, and its receive buffer up to `net.ipv4.tcp_rmem[2]` as the application reads (16 MiB
//! each on gpu51): a loopback sender to a peer that reads nothing absorbed 16.6 MB there, and
//! 0.45 MB once its own `SO_SNDBUF` was pinned to 64 KiB (0.27 MB with both ends pinned). A size
//! set turns autotuning off for that socket. So a test pins every socket it owns with [`small`]
//! (its clients, its stand-ins' listeners, what they accept), and bounds what akit's own
//! sockets, which it cannot pin, may hold by those ceilings: [`bound`]. Its payload is then at
//! least twice that bound ([`payload`]), so that "held back" still means something.
#![allow(dead_code)]

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

/// The send and receive buffer sizes [`small`] sets (Linux doubles them for its bookkeeping).
pub(crate) const SMALL: usize = 64 << 10;

/// The ceiling of an autotuned buffer where `/proc` does not tell it: macOS's
/// `kern.ipc.maxsockbuf` (8 MiB), past its `net.inet.tcp.autosndbufmax` and `autorcvbufmax`
/// (4 MiB each by default).
pub(crate) const FALLBACK_MAX: usize = 8 << 20;

/// What the test's own pinned sockets may hold between them, all of them on a path together:
/// a few times [`SMALL`] doubled, each.
pub(crate) const PINNED: usize = 1 << 20;

/// Pins `s`'s send and receive buffers to [`SMALL`].
pub(crate) fn small(s: &impl AsFd) {
    akio_sys::set_buffer_sizes(s, Some(SMALL), Some(SMALL)).expect("pinning a socket's buffers");
}

/// A listener on a port of 127.0.0.1 the system chooses, pinned: on Linux what it accepts
/// inherits its sizes (macOS keeps its own receive size: pin the accepted socket too).
pub(crate) fn listener() -> TcpListener {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    small(&l);
    l
}

/// A connection to `addr`, pinned.
pub(crate) fn connect(addr: SocketAddr) -> TcpStream {
    let c = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap();
    small(&c);
    c
}

/// The third field of `/proc/sys/net/ipv4/<name>`, or [`FALLBACK_MAX`].
fn ceiling(name: &str) -> usize {
    std::fs::read_to_string(format!("/proc/sys/net/ipv4/{name}"))
        .ok()
        .and_then(|v| v.split_whitespace().nth(2)?.parse().ok())
        .unwrap_or(FALLBACK_MAX)
}

/// How far the kernel may grow a TCP socket's send and receive buffers: `tcp_wmem[2]` and
/// `tcp_rmem[2]` on Linux, [`FALLBACK_MAX`] elsewhere.
pub(crate) fn ceilings() -> (usize, usize) {
    (ceiling("tcp_wmem"), ceiling("tcp_rmem"))
}

/// What a stalled peer may leave held, at most, before the writer stops: for each of `hops`
/// passes through akit, the socket akit reads on and the one it writes on, each grown to its
/// ceiling, plus `allowance` (what akit itself keeps: its watermarks, frames, windows) and
/// [`PINNED`].
pub(crate) fn bound(hops: usize, allowance: usize) -> usize {
    let (send, recv) = ceilings();
    hops * (send + recv) + allowance + PINNED
}

/// A payload of at least `least`, and at least twice `bound`, in whole `piece`s.
pub(crate) fn payload(bound: usize, piece: usize, least: usize) -> usize {
    (2 * bound).max(least).div_ceil(piece) * piece
}

/// The value `count` settles at once a writer stalls: it has moved past 0 and not moved for a
/// sample of 200 ms. Fails if it has not settled within `limit`.
pub(crate) fn settled(what: &str, limit: Duration, count: impl Fn() -> usize) -> usize {
    let deadline = Instant::now() + limit;
    let mut last = count();
    loop {
        assert!(
            Instant::now() < deadline,
            "{what}: still moving after {limit:?}, at {last}"
        );
        std::thread::sleep(Duration::from_millis(200));
        let now = count();
        if now == last && now > 0 {
            return now;
        }
        last = now;
    }
}
