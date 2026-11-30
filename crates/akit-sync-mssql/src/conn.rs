//! The connection params of the source and the sink (fit's `conn.go`): `akit_config`'s
//! [`MssqlConn`] made a client's [`Config`], the password read from the environment and the CA
//! file checked when the connector is made, as fit checks them when it provisions the module;
//! and the dial on the connector's engine.
//!
//! `auth` (Kerberos, NTLM, Entra ID) comes with I206b: until then a connector given it is refused.

use akit_config::sync::{MssqlConn, MssqlEncrypt};
use akit_sync::{Ctx, Registry};
use akit_sync_net::{Net, TlsFiles, host_port, tls_config};

use crate::wire::{Config, Conn, Encrypt};

/// The program name the server shows for the connectors' sessions.
pub const APP_NAME: &str = "akit-sync";

/// Whether `s` is an environment variable's name (fit's `envName`).
fn env_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c == b'_' || c.is_ascii_alphabetic())
        && b.all(|c| c == b'_' || c.is_ascii_alphanumeric())
}

/// The client's config of `p` (fit's `WireConfig`): the address (its default when left out)
/// checked, the password read from `password_env`, the timeout, the encryption, and the CA file
/// read and checked now, so that a bad one fails the connector when it is made, not at its
/// first dial.
///
/// # Errors
///
/// Every param that is wrong, joined with `; `: an address that is not a host and port, a
/// password variable that is not set, `ca_file` or `server_name` with `encrypt` off, a CA file
/// that cannot be read or holds no certificate, a missing username, and `auth`, which is not yet
/// (I206b).
pub fn wire_config(p: &MssqlConn) -> Result<Config, String> {
    let mut errs: Vec<String> = Vec::new();
    let mut c = Config {
        address: p.address().to_owned(),
        user: p.username.clone(),
        database: p.database.clone(),
        app_name: APP_NAME.to_owned(),
        timeout: p.timeout(),
        server_name: p.server_name.clone(),
        encrypt: match p.encrypt {
            MssqlEncrypt::On => Encrypt::On,
            MssqlEncrypt::Strict => Encrypt::Strict,
            MssqlEncrypt::Off => Encrypt::Off,
        },
        ..Config::default()
    };
    if host_port(&c.address).is_err() {
        errs.push(format!("address: {:?} is not a host and port", c.address));
    }
    if !p.password_env.is_empty() {
        if !env_name(&p.password_env) {
            errs.push(format!(
                "password_env: {:?} is not an environment variable's name",
                p.password_env
            ));
        } else {
            c.password = std::env::var(&p.password_env).unwrap_or_default();
            if c.password.is_empty() {
                errs.push(format!(
                    "password_env: the environment variable {} is not set, or empty",
                    p.password_env
                ));
            }
        }
    }
    match &p.auth {
        Some(a) => errs.push(format!(
            "auth: method {} is not yet: akit's I206b (Kerberos, NTLM and Entra ID logins)",
            a.method
        )),
        None if c.user.is_empty() => {
            errs.push("username: the SQL login is needed, unless auth says another".to_owned());
        }
        None => {}
    }
    if c.encrypt == Encrypt::Off {
        for (name, value) in [("ca_file", &p.ca_file), ("server_name", &p.server_name)] {
            if !value.is_empty() {
                errs.push(format!("{name}: {name} needs encrypt on or strict"));
            }
        }
    } else if !p.ca_file.is_empty() {
        c.tls = TlsFiles {
            ca_file: p.ca_file.clone(),
            ..TlsFiles::default()
        };
        if let Err(e) = tls_config(&c.tls) {
            errs.push(format!("ca_file: {e}"));
        }
    }
    if errs.is_empty() {
        Ok(c)
    } else {
        Err(format!("mssql: {}", errs.join("; ")))
    }
}

/// The engine a connector's connections are dialled by: the role's when the registry has one,
/// else one of the connector's own. A connector makes it once and keeps it; an engine of its own
/// stops once the last [`Net`] holding it goes, so it must outlive the connections.
///
/// # Errors
///
/// An engine of its own that cannot start.
pub fn net(registry: &Registry) -> Result<Net, String> {
    Net::of(registry)
}

/// Connects and logs in with `cfg`, on `net`'s engine, within `cfg.timeout` or until `ctx`
/// ends.
///
/// # Errors
///
/// The client's error, as text: a server that cannot be reached, a login refused, the pipeline
/// stopping.
pub fn dial(net: &Net, cfg: &Config, ctx: &Ctx) -> Result<Conn, String> {
    Conn::dial(net, cfg, ctx).map_err(|e| e.to_string())
}
