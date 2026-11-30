//! A Kerberos 5 client (RFC 4120, fit's `sync/mssql/wire/krb5`, I206b), enough for a SQL Server
//! login: a ticket-granting ticket from the KDC (AS-REQ, by password with encrypted-timestamp
//! pre-authentication, or by keytab), a service ticket (TGS-REQ), and the AP-REQ a service
//! takes, as a GSS-API token in SPNEGO (RFC 4121, RFC 4178), the reply's AP-REP checked
//! (mutual authentication). Its encryption types are AES's, aes256- and
//! aes128-cts-hmac-sha1-96 (RFC 3962), on akio-crypto's AES, HMAC-SHA1 and PBKDF2; its DER is
//! akio-crypto's reader and writer.
//!
//! The KDC is reached over TCP with [`akit_sync_net`], on the caller's thread (a pipeline's,
//! never an I/O thread), each exchange bounded by its timeout and ended by the caller's
//! [`Ctx`](akit_sync::Ctx); an answer is at most 1 MiB. Left out, as fit leaves them out: RC4 and DES,
//! cross-realm referrals, FAST, PKINIT, UDP, DNS lookups of KDCs, renewals (a ticket that ends
//! is got again).
//!
//! - [`kerberos`]: a [`KerberosConfig`] made into the TDS connection's [`SspiFactory`].
//! - [`Client`]: the tickets of one principal; [`Initiator`]: one login's SSPI exchange.
//! - [`Keytab`] and [`Krb5Conf`]: the files.
//! - [`Acceptor`]: the service's side, for tests and fake servers.

mod acceptor;
mod client;
mod crypto;
mod gss;
mod keytab;
mod msg;

#[cfg(test)]
mod tests;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use akit_sync_net::Net;

use super::conn::{Sspi, SspiFactory};

pub use acceptor::{Acceptor, DEFAULT_SKEW};
pub use client::{Client, ClientConfig, DEFAULT_KDC_TIMEOUT, KDC_PORT, Ticket, parse_spn};
pub use crypto::{ETYPE_AES128, ETYPE_AES256, Key, string_to_key};
pub use gss::Initiator;
pub use keytab::{
    Keytab, KeytabEntry, Krb5Conf, MAX_FILE, load_keytab, load_krb5_conf, parse_keytab,
    parse_krb5_conf,
};
pub use msg::{KdcError, Principal, Stamp};

/// Where the realm and KDCs are read from when [`KerberosConfig`] leaves them out.
pub const DEFAULT_KRB5_CONF: &str = "/etc/krb5.conf";

/// What Kerberos failed with: why, and the KDC's (or the server's) KRB-ERROR when it was one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    message: String,
    kdc: Option<KdcError>,
}

impl Error {
    /// An error of a message.
    pub(crate) fn msg(s: impl Into<String>) -> Error {
        Error {
            message: s.into(),
            kdc: None,
        }
    }

    /// A KRB-ERROR, after `context`.
    pub(crate) fn kdc(context: &str, e: KdcError) -> Error {
        Error {
            message: format!("{context}{e}"),
            kdc: Some(e),
        }
    }

    /// The KRB-ERROR it is, when it is one.
    #[must_use]
    pub fn kdc_error(&self) -> Option<&KdcError> {
        self.kdc.as_ref()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// Integrated authentication with Kerberos (fit's `auth.method = kerberos`).
#[derive(Clone, Default)]
pub struct KerberosConfig {
    /// The principal: `user`, or `user@REALM`.
    pub user: String,
    /// Its password; empty when `keytab` is given.
    pub password: String,
    /// A keytab file holding the principal's AES keys, in place of the password.
    pub keytab: String,
    /// The principal's realm; `user`'s `@REALM`, or `krb5_conf`'s `default_realm`, when empty.
    pub realm: String,
    /// The realm's KDCs, `host` or `host:port` (88), tried in turn over TCP; `krb5_conf`'s
    /// when empty.
    pub kdc: Vec<String>,
    /// The krb5.conf read when the realm or the KDCs are left out; [`DEFAULT_KRB5_CONF`] when
    /// empty.
    pub krb5_conf: String,
    /// The server's service principal name, as `MSSQLSvc/host.example.com:1433`; the
    /// connection's ([`Config::spn`](super::Config::spn), or `MSSQLSvc/` with its host and
    /// port) when empty.
    pub spn: String,
    /// Bounds each exchange with a KDC; [`DEFAULT_KDC_TIMEOUT`] when zero.
    pub timeout: Duration,
}

impl fmt::Debug for KerberosConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KerberosConfig")
            .field("user", &self.user)
            .field("keytab", &self.keytab)
            .field("realm", &self.realm)
            .field("kdc", &self.kdc)
            .field("krb5_conf", &self.krb5_conf)
            .field("spn", &self.spn)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

/// `cfg`'s [`Client`]: the principal and realm from `user` (or `realm`, or krb5.conf's
/// default), the KDCs from `kdc` or krb5.conf, the key from the keytab or the password. It
/// reads the files, so it is called when a connector is made, not on an I/O thread.
///
/// # Errors
///
/// No realm or KDCs (and no krb5.conf naming them), both or neither of a keytab and a password,
/// or a keytab that cannot be read.
pub fn kerberos_client(net: Net, cfg: &KerberosConfig) -> Result<Client, Error> {
    let (name, at_realm) = cfg.user.split_once('@').unwrap_or((&cfg.user, ""));
    let mut realm = if cfg.realm.is_empty() {
        at_realm.to_owned()
    } else {
        cfg.realm.clone()
    };
    let mut kdcs = cfg.kdc.clone();
    if realm.is_empty() || kdcs.is_empty() {
        let path = if cfg.krb5_conf.is_empty() {
            DEFAULT_KRB5_CONF
        } else {
            &cfg.krb5_conf
        };
        let conf = load_krb5_conf(path).map_err(|e| {
            Error::msg(format!("kerberos needs realm and kdc, or a krb5.conf: {e}"))
        })?;
        if realm.is_empty() {
            realm = conf.default_realm;
        }
        if kdcs.is_empty() {
            kdcs = conf.kdcs.get(&realm).cloned().unwrap_or_default();
        }
    }
    if realm.is_empty() || kdcs.is_empty() {
        return Err(Error::msg(
            "kerberos needs the realm and its KDCs: realm and kdc, or a krb5.conf naming them",
        ));
    }
    if name.is_empty() {
        return Err(Error::msg("kerberos needs the principal's name"));
    }
    let mut c = ClientConfig {
        realm,
        user: name.to_owned(),
        kdcs,
        timeout: cfg.timeout,
        ..ClientConfig::default()
    };
    match (cfg.keytab.is_empty(), cfg.password.is_empty()) {
        (false, false) => {
            return Err(Error::msg(
                "kerberos takes a keytab or a password, not both",
            ));
        }
        (false, true) => c.keytab = Some(load_keytab(&cfg.keytab)?),
        (true, false) => cfg.password.clone_into(&mut c.password),
        (true, true) => return Err(Error::msg("kerberos needs a keytab or a password")),
    }
    Ok(Client::new(net, c))
}

/// `cfg` made into the connection's [`SspiFactory`] ([`Config::sspi`](super::Config::sspi)):
/// a fresh [`Initiator`] per login, the logins sharing one [`Client`] and so its tickets.
///
/// # Errors
///
/// As [`kerberos_client`].
pub fn kerberos(net: Net, cfg: &KerberosConfig) -> Result<SspiFactory, Error> {
    let client = Arc::new(kerberos_client(net, cfg)?);
    let spn = cfg.spn.clone();
    Ok(Arc::new(move || {
        Box::new(Initiator::new(Arc::clone(&client), &spn)) as Box<dyn Sspi>
    }))
}
