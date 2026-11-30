//! What the source and the sink share of a connection: the client's [`Config`] of the
//! connection params ([`PostgresConn`]), and the engine connections are dialled with, made once.

use std::sync::{Arc, Mutex, PoisonError};

use akit_config::sync::PostgresConn;
use akit_sync::Registry;
use akit_sync_net::{Net, TlsFiles};

use crate::wire::{ChannelBinding, Config, SslMode, TlsOptions};

/// The client's config of `k`, the password and the TLS files read now; a plain connection
/// (not replication), with the client's timeouts.
pub(crate) fn wire_config(k: &PostgresConn) -> Result<Config, String> {
    let mut cfg = Config {
        address: k.address().to_owned(),
        user: k.user.clone(),
        database: k.database.clone(),
        ssl_mode: SslMode::parse(k.sslmode()).map_err(|e| e.to_string())?,
        channel_binding: ChannelBinding::parse(k.channel_binding()).map_err(|e| e.to_string())?,
        application_name: "akit-sync".into(),
        params: [
            ("DateStyle", "ISO"),
            ("TimeZone", "UTC"),
            ("extra_float_digits", "3"),
            ("bytea_output", "hex"),
            ("IntervalStyle", "postgres"),
        ]
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect(),
        ..Config::default()
    };
    if !k.password_env.is_empty() {
        cfg.password = std::env::var(&k.password_env).unwrap_or_default();
        if cfg.password.is_empty() {
            return Err(format!(
                "password_env: the environment variable {} is not set, or empty",
                k.password_env
            ));
        }
    }
    if cfg.ssl_mode != SslMode::Disable {
        let ca = TlsOptions::from_files(&TlsFiles {
            ca_file: k.ca_file.clone(),
            ..TlsFiles::default()
        })
        .map_err(|e| format!("ca_file: {e}"))?;
        let cert = TlsOptions::from_files(&TlsFiles {
            cert_file: k.cert_file.clone(),
            key_file: k.key_file.clone(),
            ..TlsFiles::default()
        })
        .map_err(|e| format!("cert_file: {e}"))?;
        cfg.tls = TlsOptions {
            roots: ca.roots,
            client_cert: cert.client_cert,
            server_name: k.server_name.clone(),
        };
    }
    Ok(cfg)
}

/// The registry's engine (or one of the connector's own), made at the first dial and kept.
pub(crate) type NetOf = Arc<dyn Fn() -> Result<Net, String> + Send + Sync>;

/// A [`NetOf`] of `reg`.
pub(crate) fn net_of(reg: &Registry) -> NetOf {
    let reg = reg.clone();
    let net: Mutex<Option<Net>> = Mutex::new(None);
    Arc::new(move || {
        let mut g = net.lock().unwrap_or_else(PoisonError::into_inner);
        match &*g {
            Some(n) => Ok(n.clone()),
            None => {
                let n = Net::of(&reg)?;
                *g = Some(n.clone());
                Ok(n)
            }
        }
    })
}
