//! The connection params of the source and the sink (fit's `conn.go`): `akit_config`'s
//! [`MssqlConn`] made a client's [`Config`], the password and the secrets read from the
//! environment and the CA file checked when the connector is made, as fit checks them when it
//! provisions the module; and the dial on the connector's engine.
//!
//! `auth` (fit's `authConfig`) makes the login other than SQL authentication's:
//!
//! - `entra`: Microsoft Entra ID, an access token in LOGIN7's FEDAUTH: a token read from
//!   `token_env` or `token_file` at each connection, or [`EntraClient`]'s (a service principal's
//!   secret or certificate, or the host's managed identity), kept until five minutes before it
//!   expires. No username or password; `encrypt off` refused, the token would go in clear.
//! - `kerberos`: Windows authentication by a Kerberos ticket in SPNEGO, mutually authenticated
//!   ([`krb5::kerberos`]): the principal's key from `password_env` or `keytab_file`.
//! - `ntlm`: Windows authentication by NTLMv2 ([`Ntlm`]), `username` `DOMAIN\user` and
//!   `password_env` its password. Weaker than Kerberos: the server is not authenticated, and
//!   neither a MIC nor signing is offered.

use std::sync::Arc;

use akit_config::sync::{MssqlAuth, MssqlConn, MssqlEncrypt};
use akit_sync::{Ctx, Registry};
use akit_sync_net::{Net, TlsFiles, host_port, tls_config};

use crate::wire::entra::{ClientCertificate, EntraClient, Env, process_env};
use crate::wire::krb5::{self, KerberosConfig};
use crate::wire::{AccessToken, Config, Conn, Encrypt, Ntlm, Sspi, SspiFactory, parse_ntlm_user};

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
/// checked, the password read from `password_env`, the timeout, the encryption, the CA file
/// read and checked now, so that a bad one fails the connector when it is made, not at its
/// first dial, and `auth`'s login, its requests (Entra ID's token endpoints, Kerberos's KDCs) on
/// `net`'s engine.
///
/// # Errors
///
/// Every param that is wrong, joined with `; `: an address that is not a host and port, a
/// password variable that is not set, `ca_file` or `server_name` with `encrypt` off, a CA file
/// that cannot be read or holds no certificate, a missing username, and `auth`'s, as fit's.
pub fn wire_config(p: &MssqlConn, net: &Net) -> Result<Config, String> {
    wire_config_with(p, net, &process_env())
}

/// [`wire_config`], the environment read through `env` (the tests', which cannot set the
/// process's: Rust's `set_var` is `unsafe`, which akit forbids).
pub(crate) fn wire_config_with(p: &MssqlConn, net: &Net, env: &Env) -> Result<Config, String> {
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
            c.password = env(&p.password_env).unwrap_or_default();
            if c.password.is_empty() {
                errs.push(format!(
                    "password_env: the environment variable {} is not set, or empty",
                    p.password_env
                ));
            }
        }
    }
    match &p.auth {
        Some(a) => auth_config(p, a, net, env, &mut c, &mut errs),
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

/// `auth`'s params of each method; the others' are refused.
const ENTRA_PARAMS: [&str; 8] = [
    "tenant_id",
    "client_id",
    "client_secret_env",
    "client_certificate_file",
    "managed_identity",
    "token_env",
    "token_file",
    "authority",
];
const KERBEROS_PARAMS: [&str; 5] = ["realm", "kdc", "krb5_conf", "keytab_file", "spn"];

/// Checks `auth` and sets `c`'s login from it (fit's `authConfig`).
fn auth_config(
    p: &MssqlConn,
    a: &MssqlAuth,
    net: &Net,
    env: &Env,
    c: &mut Config,
    errs: &mut Vec<String>,
) {
    let method = a.method.as_str();
    let own: &[&str] = match method {
        "entra" => &ENTRA_PARAMS,
        "kerberos" => &KERBEROS_PARAMS,
        "ntlm" => &[],
        _ => {
            errs.push(format!(
                "auth.method: {method:?} is not one of entra, kerberos, ntlm"
            ));
            return;
        }
    };
    let given = [
        ("tenant_id", !a.tenant_id.is_empty()),
        ("client_id", !a.client_id.is_empty()),
        ("client_secret_env", !a.client_secret_env.is_empty()),
        (
            "client_certificate_file",
            !a.client_certificate_file.is_empty(),
        ),
        ("managed_identity", a.managed_identity),
        ("token_env", !a.token_env.is_empty()),
        ("token_file", !a.token_file.is_empty()),
        ("authority", !a.authority.is_empty()),
        ("realm", !a.realm.is_empty()),
        ("kdc", !a.kdc.is_empty()),
        ("krb5_conf", !a.krb5_conf.is_empty()),
        ("keytab_file", !a.keytab_file.is_empty()),
        ("spn", !a.spn.is_empty()),
    ];
    for (name, set) in given {
        if set && !own.contains(&name) {
            errs.push(format!(
                "auth.{name}: {name} is not a param of method {method}"
            ));
        }
    }
    if method != "entra" && c.user.is_empty() {
        errs.push(format!("username: method {method} needs username"));
    }
    match method {
        "entra" => {
            if !p.username.is_empty() || !p.password_env.is_empty() {
                errs.push(
                    "username: method entra takes no username or password_env: the token names the identity"
                        .to_owned(),
                );
            }
            if c.encrypt == Encrypt::Off {
                errs.push(
                    "encrypt: method entra needs encrypt on or strict: the token would go in clear"
                        .to_owned(),
                );
            }
            match entra_token(a, net, env) {
                Ok(t) => c.access_token = Some(t),
                Err(e) => errs.push(format!("auth: {e}")),
            }
            c.user.clear();
            c.password.clear();
        }
        "kerberos" => match kerberos_sspi(a, c, &p.password_env, net) {
            Ok(f) => {
                c.user.clear();
                c.password.clear();
                c.spn.clone_from(&a.spn);
                c.sspi = Some(f);
            }
            Err(e) => errs.push(format!("auth: {e}")),
        },
        _ => {
            if p.password_env.is_empty() {
                errs.push("password_env: method ntlm needs password_env".to_owned());
            }
            let (domain, user) = parse_ntlm_user(&c.user);
            let n = Ntlm {
                domain: domain.to_owned(),
                user: user.to_owned(),
                password: std::mem::take(&mut c.password),
                workstation: String::new(),
            };
            c.user.clear();
            c.sspi = Some(Arc::new(move || Box::new(n.clone()) as Box<dyn Sspi>));
        }
    }
}

/// Method entra's access token (fit's `entraToken`): from the environment or a file, read at
/// each connection, or [`EntraClient`]'s.
fn entra_token(a: &MssqlAuth, net: &Net, env: &Env) -> Result<AccessToken, String> {
    let sources = [
        !a.token_env.is_empty(),
        !a.token_file.is_empty(),
        a.managed_identity,
        !a.client_secret_env.is_empty(),
        !a.client_certificate_file.is_empty(),
    ]
    .into_iter()
    .filter(|s| *s)
    .count();
    if sources != 1 {
        return Err(format!(
            "method entra takes one of token_env, token_file, managed_identity, client_secret_env and client_certificate_file, not {sources}"
        ));
    }
    if !a.token_env.is_empty() {
        if !env_name(&a.token_env) {
            return Err(format!(
                "token_env {:?} is not an environment variable's name",
                a.token_env
            ));
        }
        let (name, env) = (a.token_env.clone(), Arc::clone(env));
        return Ok(Arc::new(move |_: &Ctx| {
            match env(&name).map(|t| t.trim().to_owned()) {
                Some(t) if !t.is_empty() => Ok(t),
                _ => Err(format!(
                    "the environment variable {name} is not set, or empty"
                )),
            }
        }));
    }
    if !a.token_file.is_empty() {
        let path = a.token_file.clone();
        return Ok(Arc::new(move |_: &Ctx| {
            std::fs::read_to_string(&path)
                .map(|t| t.trim().to_owned())
                .map_err(|e| format!("{path}: {e}"))
        }));
    }
    if !a.managed_identity && (a.tenant_id.is_empty() || a.client_id.is_empty()) {
        return Err("a service principal needs tenant_id and client_id".to_owned());
    }
    let mut e = EntraClient::new(net).with_env(Arc::clone(env));
    e.tenant_id.clone_from(&a.tenant_id);
    e.client_id.clone_from(&a.client_id);
    e.managed_identity = a.managed_identity;
    e.authority.clone_from(&a.authority);
    if !a.client_secret_env.is_empty() {
        if !env_name(&a.client_secret_env) {
            return Err(format!(
                "client_secret_env {:?} is not an environment variable's name",
                a.client_secret_env
            ));
        }
        e.client_secret = env(&a.client_secret_env).unwrap_or_default();
        if e.client_secret.is_empty() {
            return Err(format!(
                "the environment variable {} is not set, or empty",
                a.client_secret_env
            ));
        }
    } else if !a.client_certificate_file.is_empty() {
        let path = &a.client_certificate_file;
        let pem =
            std::fs::read(path).map_err(|e| format!("client_certificate_file: {path}: {e}"))?;
        e.certificate = Some(
            ClientCertificate::from_pem(&pem)
                .map_err(|e| format!("client_certificate_file: {path}: {e}"))?,
        );
    }
    let e = Arc::new(e);
    Ok(Arc::new(move |ctx: &Ctx| e.token(ctx)))
}

/// Method kerberos's SSPI (fit's `kerberosClient`), [`krb5::kerberos`]'s: the principal from
/// `username` (`user` or `user@REALM`), the realm and KDCs from `realm` and `kdc` or krb5.conf,
/// the key from the keytab or the password. The files are read now.
fn kerberos_sspi(
    a: &MssqlAuth,
    c: &Config,
    password_env: &str,
    net: &Net,
) -> Result<SspiFactory, String> {
    // As fit: the realm and KDCs first (krb5.conf read when either is left out), then the key,
    // named by its params.
    let at_realm = c.user.split_once('@').map_or("", |(_, r)| r);
    if (a.realm.is_empty() && at_realm.is_empty()) || a.kdc.is_empty() {
        let path = if a.krb5_conf.is_empty() {
            krb5::DEFAULT_KRB5_CONF
        } else {
            &a.krb5_conf
        };
        krb5::load_krb5_conf(path)
            .map_err(|e| format!("kerberos needs realm and kdc, or a krb5.conf: {e}"))?;
    }
    match (a.keytab_file.is_empty(), password_env.is_empty()) {
        (false, false) => {
            return Err("kerberos takes keytab_file or password_env, not both".to_owned());
        }
        (true, _) if c.password.is_empty() => {
            return Err("kerberos needs keytab_file or password_env".to_owned());
        }
        _ => {}
    }
    let cfg = KerberosConfig {
        user: c.user.clone(),
        password: c.password.clone(),
        keytab: a.keytab_file.clone(),
        realm: a.realm.clone(),
        kdc: a.kdc.clone(),
        krb5_conf: a.krb5_conf.clone(),
        spn: a.spn.clone(),
        timeout: c.timeout,
    };
    krb5::kerberos(net.clone(), &cfg).map_err(|e| e.to_string())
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
