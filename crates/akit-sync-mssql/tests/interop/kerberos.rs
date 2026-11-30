//! fit's `mssql_kerberos_test.go`: Kerberos logins with tickets of `tests/mssql.sh`'s MIT KDC
//! (realm AKIT.TEST, `tests/krb5`), by a password with pre-authentication (`akituser`) and by a
//! keytab (`akitkt`): to a TDS server in the test that accepts them with the SPN's keytab, and to
//! SQL Server 2022, given the SPN's keytab by `mssql.sh`, which takes the ticket and answers the
//! AP-REP (checked by the client), then refuses the login with 18452: with no Active Directory,
//! SQL Server on Linux has no Windows login to map the principal to. A login through to the end
//! needs AD (or Samba's) and is not tested.
//!
//! The KDC is named by `AKIT_SYNC_KRB5_KDC`, the keytabs' directory by `AKIT_SYNC_KRB5_KEYTABS`,
//! the server holding the SPN's keytab by `AKIT_SYNC_MSSQL_KRB5` (`version=host:port`).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use akit_config::sync::{MssqlAuth, MssqlConn, MssqlEncrypt};
use akit_sync::Ctx;
use akit_sync_mssql::wire::krb5::{Acceptor, Client, ClientConfig, Initiator, Keytab, load_keytab};
use akit_sync_mssql::wire::{Config, Conn, Encrypt, Sspi, SspiFactory};
use akit_sync_net::Net;

use crate::{env, guard, skip};

/// The principals of the KDC (`tests/krb5/kdc.sh`).
const REALM: &str = "AKIT.TEST";
const PASSWORD: &str = "Akit-krb5-pw";
const SPN: &str = "MSSQLSvc/mssql.fit.test:1433";

/// The KDC's address and the keytabs' directory; `None`, the test skipped.
fn krb5_env(test: &str) -> Option<(String, String)> {
    let Some(kdc) = env("AKIT_SYNC_KRB5_KDC") else {
        skip(
            test,
            "no KDC: AKIT_SYNC_KRB5_KDC is not set (crates/akit-sync-mssql/tests/mssql.sh prints it)",
        );
        return None;
    };
    let Some(keytabs) = env("AKIT_SYNC_KRB5_KEYTABS") else {
        skip(
            test,
            "AKIT_SYNC_KRB5_KEYTABS is not set (mssql.sh prints it)",
        );
        return None;
    };
    Some((kdc, keytabs))
}

fn keytab(dir: &str, name: &str) -> Keytab {
    let p = Path::new(dir).join(name);
    load_keytab(&p.to_string_lossy()).unwrap_or_else(|e| panic!("{e}"))
}

/// A client of akituser's password (pre-authentication required) and one of akitkt's keytab.
fn clients(kdc: &str, keytabs: &str) -> Vec<(&'static str, Arc<Client>)> {
    let base = ClientConfig {
        realm: REALM.to_owned(),
        kdcs: vec![kdc.to_owned()],
        timeout: Duration::from_secs(30),
        ..ClientConfig::default()
    };
    let net = Net::own().unwrap();
    vec![
        (
            "password",
            Arc::new(Client::new(
                net.clone(),
                ClientConfig {
                    user: "akituser".to_owned(),
                    password: PASSWORD.to_owned(),
                    ..base.clone()
                },
            )),
        ),
        (
            "keytab",
            Arc::new(Client::new(
                net,
                ClientConfig {
                    user: "akitkt".to_owned(),
                    keytab: Some(keytab(keytabs, "akitkt.keytab")),
                    ..base
                },
            )),
        ),
    ]
}

/// An initiator counting the server tokens it took (the AP-REPs it checked).
struct Checked {
    init: Initiator,
    checked: Arc<AtomicUsize>,
}

impl Sspi for Checked {
    fn start(&mut self, ctx: &Ctx, spn: &str) -> Result<Vec<u8>, String> {
        self.init.start(ctx, spn)
    }

    fn next(&mut self, ctx: &Ctx, input: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let out = self.init.next(ctx, input)?;
        self.checked.fetch_add(1, Ordering::SeqCst);
        Ok(out)
    }
}

/// A factory of [`Checked`] initiators of `client`, and their count.
fn checked(client: &Arc<Client>) -> (SspiFactory, Arc<AtomicUsize>) {
    let n = Arc::new(AtomicUsize::new(0));
    let (c, n2) = (Arc::clone(client), Arc::clone(&n));
    let f: SspiFactory = Arc::new(move || {
        Box::new(Checked {
            init: Initiator::new(Arc::clone(&c), ""),
            checked: Arc::clone(&n2),
        }) as Box<dyn Sspi>
    });
    (f, n)
}

/// fit's `TestMSSQLKerberosKDC`: tickets of the KDC, by password and by keytab, taken by a TDS
/// server in the test with the SPN's keytab, which answers the AP-REP the client checks.
#[test]
fn mssql_kerberos_kdc() {
    let Some((kdc, keytabs)) = krb5_env("mssql_kerberos_kdc") else {
        return;
    };
    let svc = keytab(&keytabs, "mssql.keytab");
    for (name, client) in clients(&kdc, &keytabs) {
        eprintln!("{name}");
        let ctx = guard(Duration::from_secs(2 * 60));
        let (addr, who) = fake_kerberos_server(Acceptor::new(svc.clone()));
        let (sspi, n) = checked(&client);
        let cfg = Config {
            address: addr,
            encrypt: Encrypt::Off,
            spn: SPN.to_owned(),
            sspi: Some(sspi),
            timeout: Duration::from_secs(30),
            ..Config::default()
        };
        let c =
            Conn::dial(&Net::own().unwrap(), &cfg, &ctx).unwrap_or_else(|e| panic!("{name}: {e}"));
        drop(c);
        let got = who.recv_timeout(Duration::from_secs(60)).unwrap();
        let user = if name == "password" {
            "akituser"
        } else {
            "akitkt"
        };
        assert_eq!(got, format!("{user}@{REALM}"), "{name}");
        assert_eq!(n.load(Ordering::SeqCst), 1, "{name}: the AP-REPs checked");
    }
}

/// The server holding the SPN's keytab; `None`, the test skipped.
fn krb5_server(test: &str) -> Option<String> {
    let Some(srv) = env("AKIT_SYNC_MSSQL_KRB5") else {
        skip(
            test,
            "no SQL Server with the SPN's keytab: AKIT_SYNC_MSSQL_KRB5 is not set (mssql.sh prints it)",
        );
        return None;
    };
    let (_, addr) = srv
        .split_once('=')
        .unwrap_or_else(|| panic!("AKIT_SYNC_MSSQL_KRB5: {srv:?} is not version=host:port"));
    Some(addr.to_owned())
}

/// fit's `TestMSSQLKerberosServer`: SQL Server 2022 takes the KDC's ticket and answers the
/// AP-REP, which the client checks, then refuses the login (18452, an untrusted domain).
#[test]
fn mssql_kerberos_server() {
    let Some((kdc, keytabs)) = krb5_env("mssql_kerberos_server") else {
        return;
    };
    let Some(addr) = krb5_server("mssql_kerberos_server") else {
        return;
    };
    for (name, client) in clients(&kdc, &keytabs) {
        eprintln!("{name}");
        let ctx = guard(Duration::from_secs(3 * 60));
        let (sspi, n) = checked(&client);
        let cfg = Config {
            address: addr.clone(),
            encrypt: Encrypt::Off,
            spn: SPN.to_owned(),
            database: "master".to_owned(),
            sspi: Some(sspi),
            timeout: Duration::from_secs(60),
            ..Config::default()
        };
        let e = match Conn::dial(&Net::own().unwrap(), &cfg, &ctx) {
            Ok(_) => panic!("{name}: logged in without Active Directory"),
            Err(e) => e.to_string(),
        };
        assert!(e.contains("18452"), "{name}: {e}");
        assert_eq!(
            n.load(Ordering::SeqCst),
            1,
            "{name}: {e}: the AP-REPs checked"
        );
    }
}

/// The connector's path (`auth.method = kerberos`, the key from `keytab_file`, the realm and
/// KDC given): its config made into the client's, the login refused by SQL Server 2022 with
/// 18452 after the exchange (an AP-REP failing its check would be the SSPI's error instead).
#[test]
fn mssql_kerberos_connector() {
    let Some((kdc, keytabs)) = krb5_env("mssql_kerberos_connector") else {
        return;
    };
    let Some(addr) = krb5_server("mssql_kerberos_connector") else {
        return;
    };
    let ctx = guard(Duration::from_secs(3 * 60));
    let p = MssqlConn {
        address: addr,
        username: "akitkt".to_owned(),
        database: "master".to_owned(),
        encrypt: MssqlEncrypt::Off,
        timeout: Duration::from_secs(60),
        auth: Some(MssqlAuth {
            method: "kerberos".to_owned(),
            realm: REALM.to_owned(),
            kdc: vec![kdc],
            keytab_file: Path::new(&keytabs)
                .join("akitkt.keytab")
                .to_string_lossy()
                .into_owned(),
            spn: SPN.to_owned(),
            ..MssqlAuth::default()
        }),
        ..MssqlConn::default()
    };
    let net = Net::own().unwrap();
    let cfg = akit_sync_mssql::conn::wire_config(&p, &net).unwrap();
    let e = match akit_sync_mssql::conn::dial(&net, &cfg, &ctx) {
        Ok(_) => panic!("logged in without Active Directory"),
        Err(e) => e,
    };
    assert!(e.contains("18452"), "{e}");
}

/// A TDS message read: its packets' payloads up to the one ending it.
fn read_msg(nc: &mut TcpStream) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut h = [0u8; 8];
        nc.read_exact(&mut h).ok()?;
        let n = usize::from(u16::from_be_bytes([h[2], h[3]])).checked_sub(8)?;
        let mut b = vec![0; n];
        nc.read_exact(&mut b).ok()?;
        out.extend_from_slice(&b);
        if h[1] & 1 != 0 {
            return Some(out);
        }
    }
}

/// A TDS message of one packet (a reply) sent.
fn send_msg(nc: &mut TcpStream, b: &[u8]) {
    let mut p = vec![4, 1, 0, 0, 0, 0, 1, 0];
    p[2..4].copy_from_slice(&((8 + b.len()) as u16).to_be_bytes());
    p.extend_from_slice(b);
    drop(nc.write_all(&p));
}

/// A TDS server of one login: no encryption, LOGIN7's SSPI token taken by `acc`, its answer
/// sent with a LOGINACK. The client's principal comes on the channel (empty when the login
/// was not taken).
fn fake_kerberos_server(acc: Acceptor) -> (String, mpsc::Receiver<String>) {
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap().to_string();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut nc, _)) = ln.accept() else {
            return;
        };
        drop(nc.set_read_timeout(Some(Duration::from_secs(60))));
        let who = serve_login(&mut nc, &acc);
        let taken = who.is_some();
        drop(tx.send(who.unwrap_or_default()));
        if taken {
            drop(read_msg(&mut nc));
        }
    });
    (addr, rx)
}

/// The fake's login: the client's principal, `None` when it was not taken.
fn serve_login(nc: &mut TcpStream, acc: &Acceptor) -> Option<String> {
    read_msg(nc)?;
    // VERSION, then ENCRYPTION not supported.
    send_msg(
        nc,
        &[
            0, 0, 11, 0, 6, 1, 0, 17, 0, 1, 0xff, 16, 0, 0x10, 0x2d, 0, 0, 2,
        ],
    );
    let login = read_msg(nc).filter(|l| l.len() >= 94 && l[25] & 0x80 != 0)?;
    let ib = usize::from(u16::from_le_bytes([login[78], login[79]]));
    let cb = usize::from(u16::from_le_bytes([login[80], login[81]]));
    let tok = login.get(ib..ib + cb)?;
    let (reply, client) = acc
        .accept(tok)
        .map_err(|e| eprintln!("the acceptor: {e}"))
        .ok()?;
    let mut b = vec![0xed];
    b.extend_from_slice(&(reply.len() as u16).to_le_bytes());
    b.extend_from_slice(&reply);
    // LOGINACK: interface, TDS 7.4, the program's name, its version.
    let mut ack = vec![1, 0x74, 0, 0, 4, 4];
    for c in "fake".encode_utf16() {
        ack.extend_from_slice(&c.to_le_bytes());
    }
    ack.extend_from_slice(&[16, 0, 0, 0]);
    b.push(0xad);
    b.extend_from_slice(&(ack.len() as u16).to_le_bytes());
    b.extend_from_slice(&ack);
    b.extend_from_slice(&[0xfd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    send_msg(nc, &b);
    Some(client)
}
