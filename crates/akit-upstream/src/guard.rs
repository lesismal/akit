//! Internal-address guard for upstreams with `deny_internal` (I233): refuses loopback,
//! link-local (including cloud metadata services), unspecified, multicast, and host-local
//! addresses before any request bytes are sent.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// Error message returned when `deny_internal` refuses a connection target.
pub const ERR_INTERNAL: &str = "upstream: the address is loopback, link-local, unspecified, \
    multicast or the host's own, which deny_internal refuses";

/// Unmaps an IPv4-mapped IPv6 address (`::ffff:a.b.c.d`) into IPv4.
#[must_use]
pub fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        IpAddr::V4(_) => ip,
    }
}

/// Whether `ip` falls in an internal range refused by `deny_internal`:
/// `0.0.0.0/8`, `127.0.0.0/8`, `169.254.0.0/16`, `224.0.0.0/4`, `255.255.255.255/32`,
/// `100.100.100.200/32` (Alibaba Cloud metadata), `::/128`, `::1/128`, `fe80::/10`,
/// `ff00::/8`, or `fd00:ec2::254/128` (AWS IPv6 metadata).
#[must_use]
pub fn is_internal_ip(ip: IpAddr) -> bool {
    match unmap(ip) {
        IpAddr::V4(v4) => {
            let [a, b, c, d] = v4.octets();
            a == 0
                || a == 127
                || (a == 169 && b == 254)
                || (a & 0xf0) == 224
                || v4 == Ipv4Addr::BROADCAST
                || (a == 100 && b == 100 && c == 100 && d == 200)
        }
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            v6 == Ipv6Addr::UNSPECIFIED
                || v6 == Ipv6Addr::LOCALHOST
                || (segs[0] & 0xffc0) == 0xfe80
                || (segs[0] & 0xff00) == 0xff00
                || v6 == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254)
        }
    }
}

/// Whether a peer `remote` (with optional `local` socket address) is refused by `deny_internal`.
#[must_use]
pub fn is_refused_peer(remote: IpAddr, local: Option<IpAddr>) -> bool {
    let remote = unmap(remote);
    is_internal_ip(remote) || local.is_some_and(|l| unmap(l) == remote)
}

/// An `io::Error` representing a `deny_internal` refusal.
#[must_use]
pub fn internal_io_error() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, ERR_INTERNAL)
}

/// Formats `sa` as an HTTP authority (`1.2.3.4:80` or `[2001:db8::1]:80`).
#[must_use]
pub fn authority(sa: SocketAddr) -> String {
    match sa {
        SocketAddr::V4(v4) => format!("{}:{}", v4.ip(), v4.port()),
        SocketAddr::V6(v6) => format!("[{}]:{}", v6.ip(), v6.port()),
    }
}

/// Splits `host:port` or `[v6]:port` into `(host, port)`.
#[must_use]
pub fn split_host_port(address: &str) -> Option<(&str, u16)> {
    let (host, port) = address.rsplit_once(':')?;
    let port = port.parse().ok()?;
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    Some((host, port))
}

/// Resolves `host:port` off the I/O thread via `akio::dns::resolve` and returns the first
/// non-internal [`SocketAddr`], or [`internal_io_error`] if every resolved address is internal.
pub fn resolve_external(
    host: &str,
    port: u16,
    done: impl FnOnce(io::Result<SocketAddr>) + Send + 'static,
) {
    akio::dns::resolve(host, port, move |res| match res {
        Err(e) => done(Err(e)),
        Ok(addrs) => match addrs.into_iter().find(|sa| !is_internal_ip(sa.ip())) {
            Some(sa) => done(Ok(sa)),
            None => done(Err(internal_io_error())),
        },
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn internal_ranges_refused() {
        for blocked in [
            "0.0.0.0",
            "0.1.2.3",
            "127.0.0.1",
            "127.255.255.254",
            "169.254.169.254",
            "224.0.0.1",
            "255.255.255.255",
            "100.100.100.200",
            "::",
            "::1",
            "fe80::1",
            "ff02::1",
            "fd00:ec2::254",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
        ] {
            let ip: IpAddr = blocked.parse().unwrap();
            assert!(is_internal_ip(ip), "{blocked} should be internal");
        }
        for allowed in ["93.184.216.34", "10.0.0.5", "192.0.2.1", "2001:db8::1"] {
            let ip: IpAddr = allowed.parse().unwrap();
            assert!(!is_internal_ip(ip), "{allowed} should be allowed");
        }
        let me: IpAddr = "10.0.0.5".parse().unwrap();
        assert!(is_refused_peer(me, Some(me)));
        assert!(!is_refused_peer(me, Some("10.0.0.6".parse().unwrap())));
    }

    #[test]
    fn deny_internal_blocks_loopback_pool_send() {
        let engine =
            std::sync::Arc::new(akio::Engine::builder().client_threads(1).build().unwrap());
        engine.start().unwrap();
        let slot = crate::EngineSlot::new();
        slot.set(std::sync::Arc::clone(&engine));
        for addr in ["127.0.0.1:9", "localhost:9"] {
            let cfg = akit_config::from_json(
                &format!(
                    r#"{{"upstreams": [{{"name": "u", "addresses": [{addr:?}], "deny_internal": true, "max_fails": 0}}]}}"#
                ),
                None,
            )
            .unwrap();
            let pool = crate::Pool::new(&cfg.upstreams[0], slot.clone());
            assert!(pool.deny_internal());
            let (tx, rx) = channel();
            pool.send(0, akio_http::client::ClientRequest::get("/"), move |r| {
                let _ = tx.send(r);
            });
            let res = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let err = res.unwrap_err().to_string();
            assert!(err.contains("deny_internal"), "{addr}: {err}");
        }
        engine.shutdown();
        engine.wait();
    }
}
