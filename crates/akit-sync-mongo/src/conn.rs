//! What the source and the sink share (fit's `sync/mongo/conn.go`): the client made of the
//! connection params ([`MongoConn`], read by akit-config), the password read from the
//! environment and the TLS files checked when the module loads.

use akit_config::sync::{DEFAULT_MONGO_TIMEOUT, MongoConn};
use akit_sync::Registry;
use akit_sync_net::Net;

use crate::wire::{Client, Options, Tls, parse_uri, tls_config, with_port};

/// The name a client gives in `hello` when the connection string names none.
pub const APP_NAME: &str = "akit-sync";

/// The client's options made of `p`: the connection string read (a password in it refused), the
/// params over what it sets, the password read from `password_env` and the TLS files read once to
/// check them. Errors name the params' fields, as fit's.
///
/// # Errors
///
/// What is wrong with the params, the environment or the files.
pub fn options(p: &MongoConn) -> Result<Options, String> {
    let mut o = if p.uri.is_empty() {
        Options {
            hosts: p.hosts.iter().map(|h| with_port(h)).collect(),
            ..Options::default()
        }
    } else {
        let o = parse_uri(&p.uri).map_err(|e| format!("uri: {e}"))?;
        if !o.password.is_empty() {
            return Err(
                "uri: the connection string holds a password: name the environment variable holding it with password_env"
                    .to_owned(),
            );
        }
        o
    };
    if !p.replica_set.is_empty() {
        o.replica_set.clone_from(&p.replica_set);
    }
    if !p.auth_source.is_empty() {
        o.auth_source.clone_from(&p.auth_source);
    }
    if !p.username.is_empty() {
        if !o.username.is_empty() {
            return Err("username: the connection string names a user already".to_owned());
        }
        o.username.clone_from(&p.username);
    }
    if p.password_env.is_empty() {
        if !o.username.is_empty() {
            return Err("uri: the connection string's user needs password_env".to_owned());
        }
    } else {
        if o.username.is_empty() {
            return Err(
                "password_env: password_env needs a user: username, or the user in uri".to_owned(),
            );
        }
        o.password = std::env::var(&p.password_env).unwrap_or_default();
        if o.password.is_empty() {
            return Err(format!(
                "password_env: the environment variable {} is not set, or empty",
                p.password_env
            ));
        }
    }
    if !p.connect_timeout.is_zero() {
        o.connect_timeout = p.connect_timeout;
    }
    if !p.timeout.is_zero() {
        o.timeout = p.timeout;
    }
    if o.timeout.is_zero() {
        o.timeout = DEFAULT_MONGO_TIMEOUT;
    }
    if p.max_conns > 0 {
        o.max_conns = p.max_conns;
    }
    if o.app_name.is_empty() {
        APP_NAME.clone_into(&mut o.app_name);
    }
    // The params' TLS replaces the connection string's.
    if p.tls {
        o.tls = Some(Tls {
            ca_file: p.ca_file.clone(),
            cert_key_file: p.cert_file.clone(),
            key_file: p.key_file.clone(),
            server_name: p.server_name.clone(),
        });
    }
    if let Some(t) = &o.tls {
        tls_config(t).map_err(|e| {
            let field = if p.tls { "ca_file" } else { "uri" };
            format!("{field}: {e}")
        })?;
    }
    Ok(o.with_defaults())
}

/// A client of `p` on the registry's engine (or one of the connector's own): nothing is sent
/// until it is first used.
///
/// # Errors
///
/// What [`options`] refuses, or an engine of its own that cannot start.
pub fn new_client(registry: &Registry, p: &MongoConn) -> Result<Client, String> {
    let o = options(p)?;
    let net = Net::of(registry)?;
    Client::new(net, o).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn conn(uri: &str) -> MongoConn {
        MongoConn {
            uri: uri.to_owned(),
            ..MongoConn::default()
        }
    }

    #[test]
    fn options_of_the_params() {
        let o = options(&conn(
            "mongodb://h1,h2:27018/?replicaSet=rs&appName=me&socketTimeoutMS=5000",
        ))
        .unwrap();
        assert_eq!(o.hosts, ["h1:27017", "h2:27018"]);
        assert_eq!((o.replica_set.as_str(), o.app_name.as_str()), ("rs", "me"));
        assert_eq!(o.timeout, Duration::from_secs(5));
        assert_eq!((o.max_conns, o.auth_source.as_str()), (4, "admin"));
        let o = options(&MongoConn {
            hosts: vec!["a".into()],
            replica_set: "r".into(),
            timeout: Duration::from_secs(7),
            max_conns: 9,
            connect_timeout: Duration::from_secs(3),
            ..MongoConn::default()
        })
        .unwrap();
        assert_eq!(o.hosts, ["a:27017"]);
        assert_eq!(
            (o.timeout, o.connect_timeout, o.max_conns),
            (Duration::from_secs(7), Duration::from_secs(3), 9)
        );
        assert_eq!(
            (o.replica_set.as_str(), o.app_name.as_str()),
            ("r", APP_NAME)
        );
        assert_eq!(
            options(&conn("mongodb://h")).unwrap().timeout,
            DEFAULT_MONGO_TIMEOUT
        );
    }

    #[test]
    fn what_is_refused() {
        // A variable every process has stands in for the password: akit sets none (`set_var`
        // is unsafe).
        let o = options(&MongoConn {
            hosts: vec!["h".into()],
            username: "u".into(),
            password_env: "PATH".into(),
            ..MongoConn::default()
        })
        .unwrap();
        assert_eq!(o.password, std::env::var("PATH").unwrap());
        for (p, want) in [
            (conn("mongodb://u:pw@h"), "holds a password"),
            (conn("mongodb://u@h"), "needs password_env"),
            (
                MongoConn {
                    uri: "mongodb://u@h".into(),
                    username: "v".into(),
                    password_env: "X".into(),
                    ..MongoConn::default()
                },
                "names a user already",
            ),
            (
                MongoConn {
                    hosts: vec!["h".into()],
                    password_env: "AKIT_SYNC_MONGO_TEST_PW".into(),
                    ..MongoConn::default()
                },
                "needs a user",
            ),
            (
                MongoConn {
                    hosts: vec!["h".into()],
                    username: "u".into(),
                    password_env: "AKIT_SYNC_MONGO_UNSET_VARIABLE".into(),
                    ..MongoConn::default()
                },
                "is not set, or empty",
            ),
            (
                MongoConn {
                    hosts: vec!["h".into()],
                    tls: true,
                    ca_file: "/nonexistent/ca.pem".into(),
                    ..MongoConn::default()
                },
                "ca_file:",
            ),
            (conn("mongodb+srv://h"), "uri:"),
            (conn("mongodb://h/?tlsInsecure=true"), "uri:"),
        ] {
            let e = options(&p).unwrap_err();
            assert!(e.contains(want), "{p:?}: {e}");
        }
    }
}
