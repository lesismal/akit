//! The connection params of the source (and, with I183, the sink) (fit's `conn.go`):
//! `akit_config`'s [`MysqlConn`] made a client's [`Config`], the password read from the
//! environment and the TLS and key files read when the connector is made, as fit checks them when
//! it provisions the module.

use akit_config::sync::MysqlConn;
use akit_sync_net::{TlsFiles, host_port, tls_config};

use crate::wire::{Config, parse_public_key};

/// Reads an environment variable: the process's, or the tests' (Rust's `set_var` is `unsafe`,
/// which akit forbids).
pub type Env = dyn Fn(&str) -> Option<String> + Sync;

/// The process's environment.
#[must_use]
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// The client's config of `p` (fit's `wireConfig`): the address (its default when left out)
/// checked, the password read from `password_env`, the timeout, the server's RSA key read, and
/// with `tls` the CA, the client certificate and its key read now, so that a bad one fails the
/// connector when it is made, not at its first dial. Times are in UTC, as fit's.
///
/// # Errors
///
/// Every param that is wrong, joined with `; `: an address that is not a host and port, a
/// password variable that is not set or empty, a file that cannot be read or holds no PEM of
/// what it should.
pub fn wire_config(p: &MysqlConn, env: &Env) -> Result<Config, String> {
    let mut errs: Vec<String> = Vec::new();
    let mut c = Config {
        address: p.address().to_owned(),
        user: p.username.clone(),
        database: p.database.clone(),
        timeout: p.timeout(),
        server_name: p.server_name.clone(),
        ..Config::default()
    };
    if host_port(&c.address).is_err() {
        errs.push(format!("address: {:?} is not a host and port", c.address));
    }
    if !p.password_env.is_empty() {
        match env(&p.password_env) {
            Some(v) if !v.is_empty() => c.password = v,
            _ => errs.push(format!(
                "password_env: the environment variable {} is not set, or empty",
                p.password_env
            )),
        }
    }
    if !p.server_public_key_file.is_empty() {
        let f = &p.server_public_key_file;
        match std::fs::read(f) {
            Ok(pem) => match parse_public_key(&pem) {
                Ok(k) => c.server_public_key = Some(k),
                Err(e) => errs.push(format!("server_public_key_file: {f}: {e}")),
            },
            Err(e) => errs.push(format!("server_public_key_file: {f}: {e}")),
        }
    }
    if p.tls {
        let files = TlsFiles {
            ca_file: p.ca_file.clone(),
            cert_file: p.cert_file.clone(),
            key_file: p.key_file.clone(),
        };
        match tls_config(&files) {
            Ok(t) => c.tls = Some(t),
            Err(e) => errs.push(format!("tls: {e}")),
        }
    }
    if errs.is_empty() {
        Ok(c)
    } else {
        Err(format!("mysql: {}", errs.join("; ")))
    }
}
