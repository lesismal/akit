//! `auth`'s params made the client's login (fit's `auth_test.go` of `sync/mssql`): each method's
//! params mapped, the others' and the missing ones refused as fit refuses them.
#![allow(clippy::arithmetic_side_effects)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use akit_config::sync::{
    MssqlAuth, MssqlConn, MssqlEncrypt, MssqlSink as SinkConf, MssqlSource as SourceConf,
};
use akit_sync::{Ctx, Registry};
use akit_sync_net::Net;

use crate::conn::wire_config_with;
use crate::http_fake::{HttpFake, respond, rsa_cert};
use crate::wire::entra::Env;
use crate::wire::{Config, Encrypt};
use crate::{MssqlSink, MssqlSource};

/// The engine the tests' connectors run on.
pub(crate) fn test_net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

fn env_of(vars: &[(&str, &str)]) -> Env {
    let m: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    Arc::new(move |k| m.get(k).cloned())
}

/// The variables fit's test sets.
fn env() -> Env {
    env_of(&[
        ("AKIT_TEST_MSSQL_PASSWORD", "pw"),
        ("AKIT_TEST_MSSQL_SECRET", "s3cret"),
        ("AKIT_TEST_MSSQL_TOKEN", " tok-env \n"),
    ])
}

/// A directory removed when it goes.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "akit-sync-mssql-auth-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn file(&self, name: &str, body: &[u8]) -> String {
        let p = self.0.join(name);
        std::fs::write(&p, body).unwrap();
        p.to_string_lossy().into_owned()
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// A connection's params: SQL authentication's `sa` with encryption off, then `set`.
fn conn(set: impl FnOnce(&mut MssqlConn)) -> MssqlConn {
    let mut c = MssqlConn {
        username: "sa".into(),
        encrypt: MssqlEncrypt::Off,
        ..MssqlConn::default()
    };
    set(&mut c);
    c
}

/// Params of method entra: no username, encryption on, `auth` of `set`.
fn entra(set: impl FnOnce(&mut MssqlAuth)) -> MssqlConn {
    conn(|c| {
        c.username.clear();
        c.encrypt = MssqlEncrypt::On;
        let mut a = MssqlAuth {
            method: "entra".into(),
            ..MssqlAuth::default()
        };
        set(&mut a);
        c.auth = Some(a);
    })
}

/// Params of `method`, `auth` of `set`, the connection's of `with`.
fn method(
    m: &str,
    with: impl FnOnce(&mut MssqlConn),
    set: impl FnOnce(&mut MssqlAuth),
) -> MssqlConn {
    conn(|c| {
        with(c);
        let mut a = MssqlAuth {
            method: m.into(),
            ..MssqlAuth::default()
        };
        set(&mut a);
        c.auth = Some(a);
    })
}

fn provision(p: &MssqlConn) -> Result<Config, String> {
    wire_config_with(p, &test_net(), &env())
}

fn token(c: &Config) -> Result<String, String> {
    (c.access_token.as_ref().unwrap())(&Ctx::new())
}

/// A CHALLENGE of `info`, MS-NLMP's layout.
fn challenge(info: &[u8]) -> Vec<u8> {
    let mut b = b"NTLMSSP\0".to_vec();
    b.extend_from_slice(&2u32.to_le_bytes());
    b.extend_from_slice(&[0, 0, 0, 0, 48, 0, 0, 0]);
    b.extend_from_slice(&0xe288_8215u32.to_le_bytes());
    b.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    b.extend_from_slice(&[0; 8]);
    let n = u16::try_from(info.len()).unwrap();
    b.extend_from_slice(&n.to_le_bytes());
    b.extend_from_slice(&n.to_le_bytes());
    b.extend_from_slice(&48u32.to_le_bytes());
    b.extend_from_slice(info);
    b
}

fn ucs2(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// A field of an AUTHENTICATE message by its offset's place.
fn ntlm_field(m: &[u8], at: usize) -> Vec<u8> {
    let n = usize::from(u16::from_le_bytes([m[at], m[at + 1]]));
    let off = u32::from_le_bytes(m[at + 4..at + 8].try_into().unwrap()) as usize;
    m[off..off + n].to_vec()
}

/// Each method's params make its login.
#[test]
fn auth_params() {
    let dir = Dir::new();
    let tok_file = dir.file("token", b"tok-file\n");
    let (_, pem) = rsa_cert();
    let cert = dir.file("sp.pem", pem.as_bytes());

    let c = provision(&entra(|a| {
        "AKIT_TEST_MSSQL_TOKEN".clone_into(&mut a.token_env);
    }))
    .unwrap();
    assert_eq!(token(&c).unwrap(), "tok-env");
    assert!(c.user.is_empty() && c.password.is_empty() && c.sspi.is_none());
    assert_eq!(c.encrypt, Encrypt::On);

    let c = provision(&entra(|a| a.token_file.clone_from(&tok_file))).unwrap();
    assert_eq!(token(&c).unwrap(), "tok-file");

    let c = provision(&entra(|a| {
        a.tenant_id = "t".into();
        a.client_id = "c".into();
        a.client_secret_env = "AKIT_TEST_MSSQL_SECRET".into();
        a.authority = "https://login.microsoftonline.us".into();
    }))
    .unwrap();
    assert!(c.access_token.is_some());

    let c = provision(&entra(|a| {
        a.tenant_id = "t".into();
        a.client_id = "c".into();
        a.client_certificate_file.clone_from(&cert);
    }))
    .unwrap();
    assert!(c.access_token.is_some());

    let c = provision(&entra(|a| a.managed_identity = true)).unwrap();
    assert!(c.access_token.is_some());

    // Kerberos: the principal, its password or keytab, the realm and KDCs given or krb5.conf's.
    let conf = dir.file(
        "krb5.conf",
        b"[libdefaults]\n default_realm = FIT.TEST\n[realms]\n FIT.TEST = {\n  kdc = kdc.fit.test\n }\n",
    );
    let kt = dir.file("u.keytab", &[5, 2]);
    let c = provision(&method(
        "kerberos",
        |c| {
            c.username = "fituser".into();
            c.password_env = "AKIT_TEST_MSSQL_PASSWORD".into();
        },
        |a| {
            a.realm = "FIT.TEST".into();
            a.kdc = vec!["k1".into()];
            a.spn = "MSSQLSvc/db.fit.test:1433".into();
        },
    ))
    .unwrap();
    assert!(c.sspi.is_some() && c.access_token.is_none());
    assert!(c.user.is_empty() && c.password.is_empty());
    assert_eq!(c.spn, "MSSQLSvc/db.fit.test:1433");
    let c = provision(&method(
        "kerberos",
        |c| c.username = "fituser@FIT.TEST".into(),
        |a| {
            a.krb5_conf.clone_from(&conf);
            a.keytab_file.clone_from(&kt);
        },
    ))
    .unwrap();
    assert!(c.sspi.is_some() && c.spn.is_empty());
    for (p, want) in [
        (
            method(
                "kerberos",
                |_| {},
                |a| {
                    a.realm = "R".into();
                    a.kdc = vec!["k".into()];
                    a.keytab_file = dir.path("none");
                },
            ),
            "none",
        ),
        (
            method(
                "kerberos",
                |_| {},
                |a| {
                    a.krb5_conf.clone_from(&conf);
                    a.realm = "OTHER".into();
                    a.keytab_file.clone_from(&kt);
                },
            ),
            "realm and its KDCs",
        ),
    ] {
        let e = provision(&p).unwrap_err();
        assert!(e.contains(want), "{e}, want {want:?}");
    }

    // NTLM: DOMAIN\user split, the password the account's, its exchange through SSPI.
    let c = provision(&method(
        "ntlm",
        |c| {
            c.username = r"DOM\u".into();
            c.password_env = "AKIT_TEST_MSSQL_PASSWORD".into();
        },
        |_| {},
    ))
    .unwrap();
    assert!(c.user.is_empty() && c.password.is_empty() && c.access_token.is_none());
    let mut s = (c.sspi.as_ref().unwrap())();
    let neg = s.start(&Ctx::new(), "MSSQLSvc/db:1433").unwrap();
    assert!(neg.starts_with(b"NTLMSSP\0") && neg.len() == 32);
    let auth = s
        .next(&Ctx::new(), &challenge(&[2, 0, 2, 0, b'D', 0, 0, 0, 0, 0]))
        .unwrap()
        .unwrap();
    assert_eq!(u32::from_le_bytes(auth[8..12].try_into().unwrap()), 3);
    assert_eq!(ntlm_field(&auth, 28), ucs2("DOM"));
    assert_eq!(ntlm_field(&auth, 36), ucs2("u"));
    // A token that is not a CHALLENGE, refused.
    let e = s.next(&Ctx::new(), b"NTLMSSP\0").unwrap_err();
    assert!(e.contains("not a CHALLENGE"), "{e}");

    // The token's file gone, the variable empty: refused at the connection.
    std::fs::remove_file(&tok_file).unwrap();
    let c = provision(&entra(|a| a.token_file.clone_from(&tok_file))).unwrap();
    assert!(token(&c).is_err());
    let p = entra(|a| "AKIT_TEST_MSSQL_TOKEN".clone_into(&mut a.token_env));
    let c = wire_config_with(&p, &test_net(), &env_of(&[("AKIT_TEST_MSSQL_TOKEN", " ")])).unwrap();
    assert!(token(&c).unwrap_err().contains("not set, or empty"));
}

/// The params mapped onto the token request: tenant, client, secret and authority.
#[test]
fn auth_entra_secret_asks() {
    let srv = HttpFake::start(|r| {
        if r.path == "/tenant-9/oauth2/v2.0/token"
            && r.form("client_id") == "app-9"
            && r.form("client_secret") == "s3cret"
        {
            respond(
                200,
                "OK",
                r#"{"access_token":"sp-token","expires_in":3600}"#,
            )
        } else {
            respond(400, "Bad Request", r#"{"error":"invalid_client"}"#)
        }
    });
    let c = provision(&entra(|a| {
        a.tenant_id = "tenant-9".into();
        a.client_id = "app-9".into();
        a.client_secret_env = "AKIT_TEST_MSSQL_SECRET".into();
        a.authority.clone_from(&srv.url);
    }))
    .unwrap();
    assert_eq!(token(&c).unwrap(), "sp-token");
    // Kept: the server is not asked again.
    drop(srv);
    assert_eq!(token(&c).unwrap(), "sp-token");
}

/// The bad ones, each with what the error names.
#[test]
fn auth_refusals() {
    let dir = Dir::new();
    let not_pem = dir.file("token", b"tok-file\n");
    let kt = dir.file("u.keytab", &[5, 2]);
    let none = dir.path("none");
    let s = |v: &str| v.to_owned();
    let cases: Vec<(MssqlConn, &str)> = vec![
        (conn(|c| c.username.clear()), "SQL login is needed"),
        (method("basic", |_| {}, |_| {}), "is not one of"),
        (
            method(
                "ntlm",
                |c| c.password_env = s("AKIT_TEST_MSSQL_PASSWORD"),
                |a| a.realm = s("R"),
            ),
            "not a param of method ntlm",
        ),
        (method("ntlm", |_| {}, |_| {}), "needs password_env"),
        (
            method(
                "ntlm",
                |c| {
                    c.username.clear();
                    c.password_env = s("AKIT_TEST_MSSQL_PASSWORD");
                },
                |_| {},
            ),
            "needs username",
        ),
        (
            method(
                "entra",
                |c| c.encrypt = MssqlEncrypt::On,
                |a| a.token_env = s("AKIT_TEST_MSSQL_TOKEN"),
            ),
            "takes no username",
        ),
        (
            method(
                "entra",
                |c| c.username.clear(),
                |a| a.token_env = s("AKIT_TEST_MSSQL_TOKEN"),
            ),
            "needs encrypt on",
        ),
        (entra(|_| {}), "not 0"),
        (
            entra(|a| {
                a.token_env = s("X");
                a.token_file = s("y");
            }),
            "not 2",
        ),
        (entra(|a| a.token_env = s("1x")), "token_env"),
        (
            entra(|a| a.client_secret_env = s("AKIT_TEST_MSSQL_SECRET")),
            "needs tenant_id and client_id",
        ),
        (
            entra(|a| {
                a.tenant_id = s("t");
                a.client_id = s("c");
                a.client_secret_env = s("1x");
            }),
            "client_secret_env",
        ),
        (
            entra(|a| {
                a.tenant_id = s("t");
                a.client_id = s("c");
                a.client_secret_env = s("AKIT_TEST_MSSQL_NONE");
            }),
            "not set",
        ),
        (
            entra(|a| {
                a.tenant_id = s("t");
                a.client_id = s("c");
                a.client_certificate_file.clone_from(&not_pem);
            }),
            "client_certificate_file",
        ),
        (
            entra(|a| {
                a.tenant_id = s("t");
                a.client_id = s("c");
                a.client_certificate_file.clone_from(&none);
            }),
            "client_certificate_file",
        ),
        (
            entra(|a| {
                a.token_env = s("AKIT_TEST_MSSQL_TOKEN");
                a.realm = s("R");
            }),
            "not a param of method entra",
        ),
        (
            method(
                "kerberos",
                |_| {},
                |a| {
                    a.realm = s("R");
                    a.kdc = vec![s("k")];
                },
            ),
            "needs keytab_file or password_env",
        ),
        (
            method(
                "kerberos",
                |c| c.password_env = s("AKIT_TEST_MSSQL_PASSWORD"),
                |a| {
                    a.realm = s("R");
                    a.kdc = vec![s("k")];
                    a.keytab_file.clone_from(&kt);
                },
            ),
            "not both",
        ),
        (
            method("kerberos", |_| {}, |a| a.krb5_conf.clone_from(&none)),
            "krb5.conf",
        ),
        (
            method(
                "kerberos",
                |_| {},
                |a| {
                    a.kdc = vec![s("k")];
                    a.krb5_conf.clone_from(&none);
                },
            ),
            "krb5.conf",
        ),
        (
            method(
                "kerberos",
                |_| {},
                |a| {
                    a.realm = s("R");
                    a.kdc = vec![s("k")];
                    a.token_env = s("T");
                },
            ),
            "not a param of method kerberos",
        ),
    ];
    for (i, (p, want)) in cases.iter().enumerate() {
        let e = provision(p).unwrap_err();
        assert!(e.contains(want), "{i}: {e}, want {want:?}");
    }
}

/// The source and the sink take `auth` (fit's `TestAuthSink`), the secrets read from the
/// process's environment: `PATH` is set wherever the tests run.
#[test]
fn auth_connectors() {
    let sink = SinkConf {
        conn: conn(|c| {
            c.username = r"DOM\u".into();
            c.password_env = "PATH".into();
            c.auth = Some(MssqlAuth {
                method: "ntlm".into(),
                ..MssqlAuth::default()
            });
        }),
        ..SinkConf::default()
    };
    MssqlSink::new(&Registry::default(), &sink).unwrap();
    let mut src = SourceConf {
        conn: entra(|a| a.token_env = "PATH".into()),
        ..SourceConf::default()
    };
    src.conn.database = "shop".into();
    MssqlSource::new(&Registry::default(), &src).unwrap();
    src.conn.encrypt = MssqlEncrypt::Off;
    let e = MssqlSource::new(&Registry::default(), &src).unwrap_err();
    assert!(e.contains("needs encrypt on"), "{e}");
}
