//! The `websockify` handler's params: bridges a WebSocket to a TCP service (`address`, `upstream`,
//! or `tokens` table picked by `token_param`).

use std::collections::BTreeMap;
use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::json::{Kind, Node};

/// Default `connect_timeout` for `websockify`: 10 s.
pub const DEFAULT_WEBSOCKIFY_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Default `idle_timeout` for `websockify`: 10 min.
pub const DEFAULT_WEBSOCKIFY_IDLE_TIMEOUT: Duration = Duration::from_secs(600);
/// Default `max_conns` for `websockify`.
pub const DEFAULT_WEBSOCKIFY_MAX_CONNS: usize = 1024;
/// Default `max_frame_bytes` for `websockify`: 1 MiB.
pub const DEFAULT_WEBSOCKIFY_MAX_FRAME_BYTES: u64 = 1 << 20;
/// Maximum `max_frame_bytes` for `websockify`: 64 MiB.
pub const MAX_WEBSOCKIFY_FRAME_BYTES: u64 = 64 << 20;
/// Default `token_param` for `websockify`.
pub const DEFAULT_WEBSOCKIFY_TOKEN_PARAM: &str = "token";

/// Parameters of the `websockify` handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Websockify {
    /// Fixed TCP target (`host:port`), mutually exclusive with `upstream` and `tokens`.
    pub address: String,
    /// Named upstream whose addresses are dialed with load balancing and retries.
    pub upstream: String,
    /// Token -> TCP target (`host:port`) map, selected by query parameter `token_param`.
    pub tokens: BTreeMap<String, String>,
    /// Query parameter naming a request's token when `tokens` is set; `"token"` by default.
    pub token_param: String,
    /// Allowed `Origin` values (lowercased without trailing `/`, or `"*"`); empty means same-origin.
    pub origins: Vec<String>,
    /// Connect timeout for direct `address` / `tokens` dials; 10 s by default.
    pub connect_timeout: Duration,
    /// Idle timeout before closing an inactive bridge with 1001; 10 min by default.
    pub idle_timeout: Duration,
    /// Maximum concurrent open or opening bridges; 1024 by default.
    pub max_conns: usize,
    /// Maximum WebSocket frame/message size accepted from the client; 1 MiB by default, up to 64 MiB.
    pub max_frame_bytes: u64,
    /// Bridge label name for metrics; defaults to `address`, `upstream`, or `"tokens"`.
    pub name: String,
}

/// The fields of `routes[].handler<websockify>.params`.
pub(crate) const WEBSOCKIFY_FIELDS: &[&str] = &[
    "address",
    "upstream",
    "tokens",
    "token_param",
    "origins",
    "connect_timeout",
    "idle_timeout",
    "max_conns",
    "max_frame_bytes",
    "name",
];

fn check_host_port(addr: &str) -> Result<(), String> {
    let (host, port) = if let Some(rest) = addr.strip_prefix('[') {
        let Some((h, p)) = rest.split_once(']') else {
            return Err(format!("{addr:?} is not a host and port"));
        };
        let Some(p) = p.strip_prefix(':') else {
            return Err(format!("{addr:?} is not a host and port"));
        };
        (h, p)
    } else {
        let Some((h, p)) = addr.rsplit_once(':') else {
            return Err(format!("{addr:?} is not a host and port"));
        };
        if h.contains(':') {
            return Err(format!("{addr:?} is not a host and port"));
        }
        (h, p)
    };
    if host.is_empty() {
        return Err(format!("{addr:?} has no host"));
    }
    match port.parse::<u16>() {
        Ok(p) if p > 0 => Ok(()),
        _ => Err(format!(
            "the port of {addr:?} is not a number from 1 to 65535"
        )),
    }
}

fn duration_or(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, default: Duration) -> Duration {
    let Some(v) = o.take(key) else {
        return default;
    };
    let at = o.at(key);
    let Some(dur) = d.duration(v, &at) else {
        return default;
    };
    if dur.is_zero() { default } else { dur }
}

fn usize_or(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, default: usize) -> usize {
    let Some(v) = o.take(key) else {
        return default;
    };
    let at = o.at(key);
    let Some(n) = d.int(v, &at, 0, i64::MAX) else {
        return default;
    };
    if n == 0 {
        return default;
    }
    usize::try_from(n).unwrap_or(usize::MAX)
}

fn u64_range_or(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, default: u64, max: u64) -> u64 {
    let Some(v) = o.take(key) else {
        return default;
    };
    let at = o.at(key);
    let Some(n) = d.int(v, &at, 0, i64::try_from(max).unwrap_or(i64::MAX)) else {
        return default;
    };
    if n == 0 {
        return default;
    }
    u64::try_from(n).unwrap_or(default)
}

/// Reads the `websockify` handler's params.
pub(crate) fn websockify(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    module_off: usize,
    path: &str,
) -> Option<Websockify> {
    let Some(n) = params else {
        d.error(module_off, path, "set one of address, upstream and tokens");
        return None;
    };
    let mut o = d.object(n, path)?;
    let mut set = 0u8;

    let address = match o.take("address") {
        Some(v) => {
            let at = o.at("address");
            let s = d.string(v, &at).unwrap_or_default();
            if !s.is_empty() {
                set = set.saturating_add(1);
                if let Err(msg) = check_host_port(&s) {
                    d.error(v.off, &at, msg);
                }
            }
            s
        }
        None => String::new(),
    };

    let upstream = match o.take("upstream") {
        Some(v) => {
            let at = o.at("upstream");
            let s = d.string(v, &at).unwrap_or_default();
            if !s.is_empty() {
                set = set.saturating_add(1);
            }
            s
        }
        None => String::new(),
    };

    let mut tokens = BTreeMap::new();
    if let Some(v) = o.take("tokens") {
        let at = o.at("tokens");
        match &v.kind {
            Kind::Object(entries) => {
                if !entries.is_empty() {
                    set = set.saturating_add(1);
                }
                for m in entries {
                    let k = &m.key;
                    let val = &m.value;
                    let entry_at = crate::error::join_field(&at, k);
                    if k.is_empty() {
                        d.error(val.off, &at, "a token is empty");
                        continue;
                    }
                    if let Some(addr) = d.string(val, &entry_at) {
                        if let Err(msg) = check_host_port(&addr) {
                            d.error(val.off, &entry_at, msg);
                        } else {
                            tokens.insert(k.clone(), addr);
                        }
                    }
                }
            }
            other => {
                d.error(
                    v.off,
                    &at,
                    format!("expected an object, got {}", other.name()),
                );
            }
        }
    }

    if set != 1 {
        d.error(n.off, path, "set one of address, upstream and tokens");
    }

    let token_param = match o.take("token_param") {
        Some(v) => {
            let at = o.at("token_param");
            let s = d.string(v, &at).unwrap_or_default();
            if s.is_empty() {
                DEFAULT_WEBSOCKIFY_TOKEN_PARAM.to_owned()
            } else {
                s
            }
        }
        None => DEFAULT_WEBSOCKIFY_TOKEN_PARAM.to_owned(),
    };

    let mut origins = Vec::new();
    if let Some(v) = o.take("origins") {
        let at = o.at("origins");
        for (off, raw) in d.strings(v, &at) {
            if raw == "*" {
                origins.push("*".to_owned());
                continue;
            }
            let norm = raw.trim_end_matches('/').to_ascii_lowercase();
            if !norm.contains("://") {
                d.error(
                    off,
                    &at,
                    format!("{raw:?} is not an origin, as https://example.com"),
                );
                continue;
            }
            origins.push(norm);
        }
    }

    let connect_timeout = duration_or(
        d,
        &mut o,
        "connect_timeout",
        DEFAULT_WEBSOCKIFY_CONNECT_TIMEOUT,
    );
    let idle_timeout = duration_or(d, &mut o, "idle_timeout", DEFAULT_WEBSOCKIFY_IDLE_TIMEOUT);
    let max_conns = usize_or(d, &mut o, "max_conns", DEFAULT_WEBSOCKIFY_MAX_CONNS);
    let max_frame_bytes = u64_range_or(
        d,
        &mut o,
        "max_frame_bytes",
        DEFAULT_WEBSOCKIFY_MAX_FRAME_BYTES,
        MAX_WEBSOCKIFY_FRAME_BYTES,
    );

    let name = match o.take("name") {
        Some(v) => {
            let at = o.at("name");
            d.string(v, &at).unwrap_or_default()
        }
        None => String::new(),
    };
    let name = if !name.is_empty() {
        name
    } else if !address.is_empty() {
        address.clone()
    } else if !upstream.is_empty() {
        upstream.clone()
    } else {
        "tokens".to_owned()
    };

    o.finish(d, WEBSOCKIFY_FIELDS, &[]);

    Some(Websockify {
        address,
        upstream,
        tokens,
        token_param,
        origins,
        connect_timeout,
        idle_timeout,
        max_conns,
        max_frame_bytes,
        name,
    })
}
