//! The connectors' transport: `akit-sync-net`'s stream, an akio connection on the role's engine,
//! over TCP or TLS.

use std::sync::OnceLock;
use std::time::Instant;

use akit_config::sync::RedisConn;
use akit_sync::{Ctx, Registry};
use akit_sync_net::{Dial, Limits, Net, Stream, TlsFiles, tls_config};

use crate::client::{Dialer, NetError, Parse, Transport};
use crate::resp::{DEFAULT_MAX_BYTES, Reply};

/// Dials a connector's server with the role's engine, or one of its own made at the first dial
/// (so that loading the module, as `akit validate` does, starts none).
struct NetDialer {
    registry: Registry,
    net: OnceLock<Net>,
    dial: Dial,
}

struct NetTransport(Stream);

fn net_err(e: akit_sync_net::NetError) -> NetError {
    match e {
        akit_sync_net::NetError::Broken(why) => NetError::Broken(why),
        akit_sync_net::NetError::Timeout => NetError::Timeout,
        akit_sync_net::NetError::Stopped => NetError::Stopped,
        // The client never interrupts a wait, so this one is not its own: the reply in flight
        // is lost to it, and the connection with it.
        akit_sync_net::NetError::Interrupted => NetError::Broken(e.to_string()),
    }
}

impl Transport for NetTransport {
    fn send(&mut self, b: Vec<u8>) -> Result<(), NetError> {
        self.0.send_owned(b).map_err(net_err)
    }

    fn read(
        &mut self,
        ctx: &Ctx,
        deadline: Instant,
        parse: &mut Parse<'_>,
    ) -> Result<Reply, NetError> {
        // What was sent goes out before the reply is waited for, no faster than the server
        // reads it (rule 8).
        self.0.flush(ctx, deadline).map_err(net_err)?;
        self.0
            .read(ctx, deadline, |buf| parse(buf))
            .map_err(net_err)
    }

    fn close(&mut self) {
        self.0.close();
    }
}

impl Dialer for NetDialer {
    fn dial(&self, ctx: &Ctx, deadline: Instant) -> Result<Box<dyn Transport>, NetError> {
        let net = match self.net.get() {
            Some(n) => n,
            None => {
                let n = Net::of(&self.registry).map_err(NetError::Broken)?;
                self.net.get_or_init(|| n)
            }
        };
        let s = Stream::dial(net, &self.dial, ctx, deadline).map_err(net_err)?;
        Ok(Box::new(NetTransport(s)))
    }
}

/// The dialer of `c`'s connections, on `registry`'s engine (or one of its own), its TLS files
/// read now.
///
/// # Errors
///
/// A TLS file that cannot be read.
pub fn dialer(c: &RedisConn, registry: &Registry) -> Result<Box<dyn Dialer>, String> {
    let tls = if c.tls {
        let files = TlsFiles {
            ca_file: c.ca_file.clone(),
            cert_file: c.cert_file.clone(),
            key_file: c.key_file.clone(),
        };
        Some(tls_config(&files).map_err(|e| {
            let field = if e.contains(&c.ca_file) && !c.ca_file.is_empty() {
                "ca_file"
            } else {
                "cert_file"
            };
            format!("{field}: {e}")
        })?)
    } else {
        None
    };
    let dial = Dial {
        address: c.address().to_owned(),
        tls,
        server_name: c.server_name.clone(),
        connect_timeout: c.timeout(),
        limits: Limits {
            // A reply is at most fit's 256 MiB; the reads held past a MiB.
            max_inbox: DEFAULT_MAX_BYTES.saturating_add(16 << 20),
            ..Limits::default()
        },
    };
    Ok(Box::new(NetDialer {
        registry: registry.clone(),
        net: OnceLock::new(),
        dial,
    }))
}
