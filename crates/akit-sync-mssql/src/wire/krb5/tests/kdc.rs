//! An in-process KDC (fit's `kdc_test.go`) and the whole exchange against it: AS-REQ by
//! password and keytab, TGS-REQ, the AP-REQ the acceptor takes and the AP-REP the initiator
//! checks; the KDC's errors and the answers the client refuses.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use akio_crypto::der::Writer;
use akit_sync::Ctx;
use akit_sync_net::Net;

use super::super::client::{ClientConfig, kdc_address};
use super::super::crypto::*;
use super::super::gss::*;
use super::super::keytab::{Keytab, KeytabEntry};
use super::super::msg::*;
use super::super::*;
use super::TempDir;
use super::keytab::{keytab_entry, keytab_file};

pub(super) const FAKE_REALM: &str = "FIT.TEST";
pub(super) const SPN: &str = "MSSQLSvc/db.fit.test:1433";

/// The tests' engine.
pub(super) fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

/// Answers a request in place of the KDC, by its application tag; `None` leaves it to the KDC.
pub(super) type Answer = Arc<dyn Fn(u8, &[u8]) -> Option<Vec<u8>> + Send + Sync>;

/// The identity: what the builders' plaintexts go through unless a test mutates them.
pub(super) fn same(b: Vec<u8>) -> Vec<u8> {
    b
}

/// What the KDC's behaviour is.
#[derive(Default)]
pub(super) struct KdcCfg {
    pub(super) preauth: bool,
    pub(super) salt_in_as: bool,
    pub(super) answer: Option<Answer>,
    pub(super) reqs: Vec<u8>,
}

/// A KDC of the realm FIT.TEST: the user fituser of the password `pw`, the service
/// MSSQLSvc/db.fit.test:1433 of a key, and krbtgt's key.
pub(super) struct Kdc {
    pub(super) user_key: Key,
    pub(super) svc_key: Key,
    pub(super) tgt_key: Key,
    pub(super) etype: i32,
    pub(super) salt: String,
    pub(super) cfg: Mutex<KdcCfg>,
}

/// The KDC listening on a port of its own over TCP.
pub(super) struct FakeKdc {
    pub(super) k: Arc<Kdc>,
    pub(super) addr: String,
    stop: Arc<AtomicBool>,
}

impl std::ops::Deref for FakeKdc {
    type Target = Kdc;
    fn deref(&self) -> &Kdc {
        &self.k
    }
}

impl Drop for FakeKdc {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        drop(TcpStream::connect(&self.addr));
    }
}

pub(super) fn new_kdc(etype: i32) -> FakeKdc {
    let salt = "FIT.TESTfituser".to_owned();
    let k = Arc::new(Kdc {
        user_key: string_to_key(etype, "pw", &salt, 0).unwrap(),
        svc_key: string_to_key(etype, "svc", "x", 0).unwrap(),
        tgt_key: string_to_key(etype, "tgt", "y", 0).unwrap(),
        etype,
        salt,
        cfg: Mutex::new(KdcCfg {
            preauth: true,
            ..KdcCfg::default()
        }),
    });
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap().to_string();
    let stop = Arc::new(AtomicBool::new(false));
    let (k2, stop2) = (Arc::clone(&k), Arc::clone(&stop));
    std::thread::spawn(move || {
        for nc in ln.incoming() {
            if stop2.load(Ordering::SeqCst) {
                return;
            }
            let Ok(nc) = nc else { return };
            let k = Arc::clone(&k2);
            std::thread::spawn(move || k.serve(nc));
        }
    });
    FakeKdc { k, addr, stop }
}

impl FakeKdc {
    pub(super) fn client_config(&self) -> ClientConfig {
        ClientConfig {
            realm: FAKE_REALM.to_owned(),
            user: "fituser".to_owned(),
            password: "pw".to_owned(),
            kdcs: vec![self.addr.clone()],
            timeout: Duration::from_secs(5),
            ..ClientConfig::default()
        }
    }

    pub(super) fn client(&self) -> Arc<Client> {
        Arc::new(Client::new(net(), self.client_config()))
    }

    pub(super) fn set_answer(&self, a: Option<Answer>) {
        self.cfg.lock().unwrap().answer = a;
    }

    pub(super) fn reqs(&self) -> Vec<u8> {
        self.cfg.lock().unwrap().reqs.clone()
    }
}

impl Kdc {
    fn serve(&self, mut nc: TcpStream) {
        let mut h = [0u8; 4];
        if nc.read_exact(&mut h).is_err() {
            return;
        }
        let mut req = vec![0; u32::from_be_bytes(h) as usize];
        if nc.read_exact(&mut req).is_err() {
            return;
        }
        let tag = tag_of(&req).unwrap_or(0);
        let answer = {
            let mut c = self.cfg.lock().unwrap();
            c.reqs.push(tag);
            c.answer.clone()
        };
        let resp = answer
            .and_then(|a| a(tag, &req))
            .unwrap_or_else(|| self.handle(tag, &req));
        let mut out = (resp.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(&resp);
        drop(nc.write_all(&out));
    }

    /// METHOD-DATA with an ETYPE-INFO2 of the KDC's type.
    pub(super) fn etype_info2(&self) -> Vec<u8> {
        let mut info = Writer::new();
        info.sequence(|w| {
            w.sequence(|w| {
                add_int(w, 0, i64::from(self.etype));
                add_string(w, 1, &self.salt);
                add_octets(w, 2, &[0, 0, 0x10, 0]);
            });
        });
        pa_seq(&[PaData {
            typ: PA_ETYPE_INFO2,
            value: info.into_vec(),
        }])
    }

    /// A fresh session key of the KDC's type.
    pub(super) fn session_key(&self) -> Key {
        let mut value = vec![0; key_size(self.etype)];
        akio_crypto::rand::fill_random(&mut value).unwrap();
        Key {
            etype: self.etype,
            value,
        }
    }

    fn handle(&self, tag: u8, req: &[u8]) -> Vec<u8> {
        let Ok(f) = app(req, tag) else {
            return krb_error(40, None);
        };
        let Some(bf) = f.get(4).and_then(fields) else {
            return krb_error(40, None);
        };
        let n = bf.int(7).unwrap_or(0);
        let sname = bf.principal(3).unwrap_or_default();
        let pa = f.get(3).and_then(read_pa_data).unwrap_or_default();
        let end = Stamp::now().add_secs(3600);
        let (preauth, salt_in_as) = {
            let c = self.cfg.lock().unwrap();
            (c.preauth, c.salt_in_as)
        };
        match tag {
            APP_AS_REQ => {
                let cname = bf.principal(1).unwrap_or_default();
                if cname.to_string() != "fituser" {
                    return krb_error(6, None);
                }
                let ts = pa
                    .iter()
                    .find(|p| p.typ == PA_ENC_TS)
                    .map(|p| p.value.clone());
                if preauth && ts.is_none() {
                    return krb_error(ERR_PREAUTH_REQUIRED, Some(&self.etype_info2()));
                }
                if let Some(ts) = ts {
                    let c = fields(&ts).and_then(|ef| ef.octets(2).map(<[u8]>::to_vec));
                    if c.is_none_or(|c| decrypt(&self.user_key, USAGE_PA_ENC_TS, &c).is_err()) {
                        return krb_error(24, None);
                    }
                }
                let sk = self.session_key();
                let tgt = ticket_for(&self.tgt_key, &sname, &cname, &sk, end, &same);
                let padata = salt_in_as.then(|| self.etype_info2());
                rep(
                    APP_AS_REP,
                    APP_ENC_AS_REP_PART,
                    USAGE_AS_REP_PART,
                    &self.user_key,
                    &cname,
                    &sname,
                    &tgt,
                    &sk,
                    n,
                    end,
                    padata.as_deref(),
                    &same,
                )
            }
            APP_TGS_REQ => {
                if pa.len() != 1 || pa[0].typ != PA_TGS_REQ {
                    return krb_error(40, None);
                }
                let Ok(af) = app(&pa[0].value, APP_AP_REQ) else {
                    return krb_error(40, None);
                };
                let Some(tf) = af
                    .get(3)
                    .and_then(|t| {
                        akio_crypto::der::Reader::new(t)
                            .read(app_tag(APP_TICKET))
                            .ok()
                    })
                    .and_then(fields)
                else {
                    return krb_error(40, None);
                };
                let Some(tenc) = tf.encrypted(3) else {
                    return krb_error(40, None);
                };
                let Ok(plain) = decrypt(&self.tgt_key, USAGE_TICKET, &tenc.cipher) else {
                    return krb_error(31, None);
                };
                let Ok(pf) = app(&plain, APP_ENC_TICKET_PART) else {
                    return krb_error(40, None);
                };
                let (Some(tgt_sk), Some(cname)) = (pf.key(1), pf.principal(3)) else {
                    return krb_error(40, None);
                };
                let Some(aenc) = af.encrypted(4) else {
                    return krb_error(40, None);
                };
                if decrypt(&tgt_sk, USAGE_TGS_REQ_AUTH, &aenc.cipher).is_err() {
                    return krb_error(31, None);
                }
                if sname.to_string() != SPN {
                    return krb_error(7, None);
                }
                let sk = self.session_key();
                let st = ticket_for(&self.svc_key, &sname, &cname, &sk, end, &same);
                rep(
                    APP_TGS_REP,
                    APP_ENC_TGS_REP_PART,
                    USAGE_TGS_REP_PART,
                    &tgt_sk,
                    &cname,
                    &sname,
                    &st,
                    &sk,
                    n,
                    end,
                    None,
                    &same,
                )
            }
            _ => krb_error(40, None),
        }
    }

    pub(super) fn svc_keytab(&self) -> Keytab {
        Keytab {
            entries: vec![KeytabEntry {
                realm: FAKE_REALM.to_owned(),
                parts: vec!["MSSQLSvc".to_owned(), "db.fit.test:1433".to_owned()],
                kvno: 2,
                key: self.svc_key.clone(),
            }],
        }
    }
}

pub(super) fn krb_error(code: i64, edata: Option<&[u8]>) -> Vec<u8> {
    let mut w = Writer::new();
    w.nested(app_tag(APP_KRB_ERROR), |w| {
        w.sequence(|w| {
            add_int(w, 0, 5);
            add_int(w, 1, i64::from(APP_KRB_ERROR));
            add_time(w, 4, Stamp::now());
            add_int(w, 5, 0);
            add_int(w, 6, code);
            add_string(w, 9, FAKE_REALM);
            add_principal(w, 10, &krbtgt());
            add_string(w, 11, "fake error");
            if let Some(d) = edata {
                add_octets(w, 12, d);
            }
        });
    });
    w.into_vec()
}

pub(super) fn krbtgt() -> Principal {
    Principal {
        name_type: 2,
        parts: vec!["krbtgt".to_owned(), FAKE_REALM.to_owned()],
    }
}

pub(super) fn fituser() -> Principal {
    Principal {
        name_type: 1,
        parts: vec!["fituser".to_owned()],
    }
}

pub(super) fn svc() -> Principal {
    Principal {
        name_type: 2,
        parts: vec!["MSSQLSvc".to_owned(), "db.fit.test:1433".to_owned()],
    }
}

/// A ticket of `sname` with session key `sk` for `cname`, encrypted with `key`, its plaintext
/// through `mutate`.
pub(super) fn ticket_for(
    key: &Key,
    sname: &Principal,
    cname: &Principal,
    sk: &Key,
    end: Stamp,
    mutate: &dyn Fn(Vec<u8>) -> Vec<u8>,
) -> Vec<u8> {
    let mut p = Writer::new();
    p.nested(app_tag(APP_ENC_TICKET_PART), |p| {
        p.sequence(|p| {
            add_bits(p, 0, 0);
            p.nested(ctx_tag(1), |p| {
                p.sequence(|p| {
                    add_int(p, 0, i64::from(sk.etype));
                    add_octets(p, 1, &sk.value);
                });
            });
            add_string(p, 2, FAKE_REALM);
            add_principal(p, 3, cname);
            add_time(p, 5, Stamp::now());
            add_time(p, 7, end);
        });
    });
    let ct = encrypt(key, USAGE_TICKET, &mutate(p.into_vec())).unwrap();
    let mut t = Writer::new();
    t.nested(app_tag(APP_TICKET), |t| {
        t.sequence(|t| {
            add_int(t, 0, 5);
            add_string(t, 1, FAKE_REALM);
            add_principal(t, 2, sname);
            add_encrypted(t, 3, key.etype, &ct);
        });
    });
    t.into_vec()
}

/// An AS-REP or TGS-REP, its part's plaintext through `mutate`.
#[allow(clippy::too_many_arguments)]
pub(super) fn rep(
    tag: u8,
    part_tag: u8,
    usage: u32,
    reply_key: &Key,
    cname: &Principal,
    sname: &Principal,
    ticket: &[u8],
    sk: &Key,
    n: i64,
    end: Stamp,
    pa: Option<&[u8]>,
    mutate: &dyn Fn(Vec<u8>) -> Vec<u8>,
) -> Vec<u8> {
    let mut p = Writer::new();
    p.nested(app_tag(part_tag), |p| {
        p.sequence(|p| {
            p.nested(ctx_tag(0), |p| {
                p.sequence(|p| {
                    add_int(p, 0, i64::from(sk.etype));
                    add_octets(p, 1, &sk.value);
                });
            });
            p.nested(ctx_tag(1), |p| p.sequence(|_| {}));
            add_int(p, 2, n);
            add_bits(p, 4, 0);
            add_time(p, 5, Stamp::now());
            add_time(p, 7, end);
            add_string(p, 9, FAKE_REALM);
            add_principal(p, 10, sname);
        });
    });
    let ct = encrypt(reply_key, usage, &mutate(p.into_vec())).unwrap();
    let mut b = Writer::new();
    b.nested(app_tag(tag), |b| {
        b.sequence(|b| {
            add_int(b, 0, 5);
            add_int(b, 1, i64::from(tag));
            if let Some(pa) = pa {
                b.nested(ctx_tag(2), |b| b.raw(pa));
            }
            add_string(b, 3, FAKE_REALM);
            add_principal(b, 4, cname);
            b.nested(ctx_tag(5), |b| b.raw(ticket));
            add_encrypted(b, 6, reply_key.etype, &ct);
        });
    });
    b.into_vec()
}

/// A NegTokenResp's response token.
pub(super) fn unwrap_resp(resp: &[u8]) -> Vec<u8> {
    let r = akio_crypto::der::Reader::new(resp)
        .read(TAG_NEG_RESP)
        .unwrap();
    fields(r).unwrap().octets(2).unwrap().to_vec()
}

/// A NegTokenResp of a state, a mechanism and a token.
fn neg_resp(state: u8, oid: Option<&[u8]>, token: Option<&[u8]>) -> Vec<u8> {
    let mut w = Writer::new();
    w.nested(TAG_NEG_RESP, |w| {
        w.sequence(|w| {
            w.nested(ctx_tag(0), |w| w.tlv(TAG_ENUMERATED, &[state]));
            if let Some(o) = oid {
                w.nested(ctx_tag(1), |w| w.oid(o));
            }
            if let Some(t) = token {
                add_octets(w, 2, t);
            }
        });
    });
    w.into_vec()
}

fn err_of<T>(r: Result<T, Error>) -> String {
    match r {
        Ok(_) => "(no error)".to_owned(),
        Err(e) => e.to_string(),
    }
}

#[test]
fn kerberos_exchange() {
    // A password (pre-authentication asked for, the salt from ETYPE-INFO2) and a keytab (no
    // pre-authentication) each get a service ticket, which the acceptor takes, and whose
    // AP-REP the initiator checks; tickets are kept.
    let ctx = Ctx::new();
    for et in [ETYPE_AES256, ETYPE_AES128] {
        let k = new_kdc(et);
        let mut init = Initiator::new(k.client(), "");
        let tok = init.start_token(&ctx, SPN).unwrap();
        let (resp, who) = Acceptor::new(k.svc_keytab()).accept(&tok).unwrap();
        assert_eq!(who, "fituser@FIT.TEST");
        init.check_answer(&resp).unwrap();
        // Done: a second answer is not looked at.
        init.check_answer(b"x").unwrap();
        assert_eq!(k.reqs(), vec![10, 10, 12]);
        // The ticket is kept.
        init.start_token(&ctx, SPN).unwrap();
        assert_eq!(k.reqs().len(), 3);

        // A keytab, without pre-authentication, the salt in the AS-REP.
        let k2 = new_kdc(et);
        {
            let mut c = k2.cfg.lock().unwrap();
            (c.preauth, c.salt_in_as) = (false, true);
        }
        let mut cfg = k2.client_config();
        cfg.password.clear();
        cfg.keytab = Some(Keytab {
            entries: vec![KeytabEntry {
                realm: FAKE_REALM.to_owned(),
                parts: vec!["fituser".to_owned()],
                kvno: 1,
                key: k2.user_key.clone(),
            }],
        });
        Client::new(net(), cfg)
            .service_ticket(&ctx, "MSSQLSvc/db.fit.test:1433@FIT.TEST")
            .unwrap();
        assert_eq!(k2.reqs(), vec![10, 12]);
        // A password and no pre-authentication: the default salt.
        let k3 = new_kdc(et);
        k3.cfg.lock().unwrap().preauth = false;
        k3.client().service_ticket(&ctx, SPN).unwrap();
    }
}

#[test]
fn sspi_factory() {
    // kerberos(): the realm from user@REALM and the KDCs from a krb5.conf; then from the
    // krb5.conf's default realm with a keytab; each login a fresh exchange through the Sspi
    // trait, the logins sharing the tickets.
    let ctx = Ctx::new();
    let k = new_kdc(ETYPE_AES256);
    let dir = TempDir::new();
    let conf = dir.file(
        "krb5.conf",
        format!(
            "[libdefaults]\n default_realm = FIT.TEST\n[realms]\n FIT.TEST = {{\n  kdc = {}\n }}\n",
            k.addr
        )
        .as_bytes(),
    );
    let cfg = KerberosConfig {
        user: "fituser@FIT.TEST".to_owned(),
        password: "pw".to_owned(),
        krb5_conf: conf.clone(),
        ..KerberosConfig::default()
    };
    let make = kerberos(net(), &cfg).unwrap();
    let acc = Acceptor::new(k.svc_keytab());
    for _ in 0..2 {
        let mut s = make();
        let tok = s.start(&ctx, SPN).unwrap();
        let (resp, _) = acc.accept(&tok).unwrap();
        assert_eq!(s.next(&ctx, &resp).unwrap(), None);
    }
    assert_eq!(k.reqs(), vec![10, 10, 12]);
    // The config's SPN in place of the connection's.
    let make = kerberos(
        net(),
        &KerberosConfig {
            spn: SPN.to_owned(),
            ..cfg.clone()
        },
    )
    .unwrap();
    let mut s = make();
    let tok = s.start(&ctx, "MSSQLSvc/elsewhere:1").unwrap();
    acc.accept(&tok).unwrap();
    // A keytab, the realm krb5.conf's default.
    let kt = dir.file(
        "user.keytab",
        &keytab_file(&[keytab_entry(FAKE_REALM, &["fituser"], 1, &k.user_key, 0)]),
    );
    let make = kerberos(
        net(),
        &KerberosConfig {
            user: "fituser".to_owned(),
            keytab: kt.clone(),
            krb5_conf: conf.clone(),
            ..KerberosConfig::default()
        },
    )
    .unwrap();
    let tok = make().start(&ctx, SPN).unwrap();
    acc.accept(&tok).unwrap();
    // The realm and KDCs given: no krb5.conf read.
    let c = kerberos_client(
        net(),
        &KerberosConfig {
            user: "fituser".to_owned(),
            password: "pw".to_owned(),
            realm: FAKE_REALM.to_owned(),
            kdc: vec![k.addr.clone()],
            krb5_conf: dir.0.join("none").to_string_lossy().into_owned(),
            ..KerberosConfig::default()
        },
    )
    .unwrap();
    c.service_ticket(&ctx, SPN).unwrap();
    // Settings refused.
    let missing = dir.0.join("none").to_string_lossy().into_owned();
    for (bad, want) in [
        (
            KerberosConfig {
                user: "u".into(),
                password: "p".into(),
                krb5_conf: missing.clone(),
                ..KerberosConfig::default()
            },
            "krb5.conf",
        ),
        (
            KerberosConfig {
                user: "u@OTHER".into(),
                password: "p".into(),
                krb5_conf: conf.clone(),
                ..KerberosConfig::default()
            },
            "realm and its KDCs",
        ),
        (
            KerberosConfig {
                user: "u".into(),
                password: "p".into(),
                keytab: kt.clone(),
                krb5_conf: conf.clone(),
                ..KerberosConfig::default()
            },
            "not both",
        ),
        (
            KerberosConfig {
                user: "u".into(),
                krb5_conf: conf.clone(),
                ..KerberosConfig::default()
            },
            "a keytab or a password",
        ),
        (
            KerberosConfig {
                user: "@FIT.TEST".into(),
                password: "p".into(),
                krb5_conf: conf.clone(),
                ..KerberosConfig::default()
            },
            "principal's name",
        ),
        (
            KerberosConfig {
                user: "u".into(),
                keytab: missing.clone(),
                krb5_conf: conf.clone(),
                ..KerberosConfig::default()
            },
            "none",
        ),
    ] {
        let e = err_of(kerberos_client(net(), &bad));
        assert!(e.contains(want), "{bad:?}: {e}");
    }
    // The password stays out of Debug.
    assert!(!format!("{cfg:?}").contains("\"pw\""));
    // An SSPI error is the login's.
    let mut s = make();
    assert!(
        s.next(&ctx, b"x")
            .unwrap_err()
            .contains("before the AP-REQ")
    );
    assert!(
        s.start(&ctx, "nohost")
            .unwrap_err()
            .contains("not service/host")
    );
}

#[test]
fn kerberos_failures() {
    // The KDC's errors, a wrong password, an unknown service, a nonce of another request, no
    // KDC, settings missing.
    let ctx = Ctx::new();
    let k = new_kdc(ETYPE_AES256);
    let mut cfg = k.client_config();
    cfg.password = "wrong".to_owned();
    let e = err_of(Client::new(net(), cfg).service_ticket(&ctx, SPN));
    assert!(e.contains("PREAUTH_FAILED"), "{e}");
    let e = err_of(
        k.client()
            .service_ticket(&ctx, "MSSQLSvc/other.fit.test:1433"),
    );
    assert!(e.contains("S_PRINCIPAL_UNKNOWN"), "{e}");
    let mut cfg = k.client_config();
    cfg.user = "nobody".to_owned();
    let e = Client::new(net(), cfg)
        .service_ticket(&ctx, SPN)
        .unwrap_err();
    let ke = e.kdc_error().unwrap();
    assert_eq!((ke.code, ke.text.as_str()), (6, "fake error"));
    for spn in ["nohost", "MSSQLSvc/", "/h", "MSSQLSvc/h@OTHER.REALM"] {
        assert!(k.client().service_ticket(&ctx, spn).is_err(), "{spn}");
    }
    let base = k.client_config();
    for cfg in [
        ClientConfig {
            realm: String::new(),
            ..base.clone()
        },
        ClientConfig {
            user: String::new(),
            ..base.clone()
        },
        ClientConfig {
            password: String::new(),
            ..base.clone()
        },
        ClientConfig {
            kdcs: Vec::new(),
            ..base.clone()
        },
    ] {
        assert!(
            Client::new(net(), cfg.clone())
                .service_ticket(&ctx, "MSSQLSvc/h:1")
                .is_err(),
            "{cfg:?}"
        );
    }
    // A KDC that is not there, then one that is: the second answers.
    let dead = {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        ln.local_addr().unwrap().to_string()
    };
    let mut cfg = k.client_config();
    cfg.kdcs = vec![dead.clone(), k.addr.clone()];
    Client::new(net(), cfg).service_ticket(&ctx, SPN).unwrap();
    // A KDC alone that is not there.
    let mut cfg = k.client_config();
    cfg.kdcs = vec![dead.clone()];
    let e = err_of(Client::new(net(), cfg).service_ticket(&ctx, SPN));
    assert!(e.contains("no KDC answered") && e.contains(&dead), "{e}");
    // The KDC's port.
    assert_eq!(kdc_address("127.0.0.1"), "127.0.0.1:88");
    assert_eq!(kdc_address("kdc.fit.test:750"), "kdc.fit.test:750");
    assert_eq!(kdc_address("::1"), "[::1]:88");
    assert_eq!(kdc_address("[::1]:750"), "[::1]:750");
    // Answers the client cannot take.
    let info = k.etype_info2();
    let kk = Arc::clone(&k.k);
    let cases: Vec<(&str, Answer, &str)> = vec![
        ("garbage", Arc::new(|_, _| Some(vec![0x30, 0])), "malformed"),
        (
            "a bad error",
            Arc::new(|_, _| Some(vec![0x7e, 0])),
            "malformed",
        ),
        (
            "preauth twice",
            Arc::new(move |_, _| Some(krb_error(ERR_PREAUTH_REQUIRED, Some(&info)))),
            "PREAUTH_REQUIRED",
        ),
        (
            "no AES",
            Arc::new(|_, _| {
                let mut i = Writer::new();
                i.sequence(|w| w.sequence(|w| add_int(w, 0, 23)));
                let pa = pa_seq(&[PaData {
                    typ: PA_ETYPE_INFO2,
                    value: i.into_vec(),
                }]);
                Some(krb_error(ERR_PREAUTH_REQUIRED, Some(&pa)))
            }),
            "no AES",
        ),
        (
            "a TGS error",
            Arc::new(|tag, _| (tag == APP_TGS_REQ).then(|| krb_error(37, None))),
            "SKEW",
        ),
        (
            "a TGS-REP of garbage",
            Arc::new(|tag, _| (tag == APP_TGS_REQ).then(|| vec![0x6d, 0])),
            "malformed",
        ),
        (
            "another nonce",
            Arc::new(move |tag, req| {
                if tag != APP_AS_REQ || !req.windows(3).any(|w| w == [2, 1, 2]) {
                    return None;
                }
                let sk = kk.session_key();
                let end = Stamp::now().add_secs(3600);
                let t = ticket_for(&kk.tgt_key, &krbtgt(), &fituser(), &sk, end, &same);
                Some(rep(
                    APP_AS_REP,
                    APP_ENC_AS_REP_PART,
                    USAGE_AS_REP_PART,
                    &kk.user_key,
                    &fituser(),
                    &krbtgt(),
                    &t,
                    &sk,
                    -1,
                    end,
                    None,
                    &same,
                ))
            }),
            "another nonce",
        ),
        (
            "an answer too long",
            Arc::new(|_, _| Some(vec![0; 2 << 20])),
            "bytes",
        ),
    ];
    for (name, answer, want) in cases {
        k.set_answer(Some(answer));
        let e = err_of(k.client().service_ticket(&ctx, SPN));
        assert!(e.contains(want), "{name}: {e}");
    }
    k.set_answer(None);
    // A keytab without the key.
    let mut cfg = k.client_config();
    cfg.password.clear();
    cfg.keytab = Some(Keytab::default());
    let e = err_of(Client::new(net(), cfg).service_ticket(&ctx, SPN));
    assert!(e.contains("keytab has no AES key"), "{e}");
    // A context ended.
    let done = Ctx::new();
    done.cancel();
    let mut cfg = k.client_config();
    cfg.kdcs = vec![dead, k.addr.clone()];
    assert!(Client::new(net(), cfg).service_ticket(&done, SPN).is_err());
}

#[test]
fn acceptor_and_initiator_failures() {
    // Tokens that are not AP-REQs, tickets of keys not in the keytab, expired, a server's
    // rejection, error, or AP-REP of another time.
    let ctx = Ctx::new();
    let k = new_kdc(ETYPE_AES256);
    let mut init = Initiator::new(k.client(), "");
    assert!(err_of(init.check_answer(&[])).contains("before the AP-REQ"));
    assert!(init.start_token(&ctx, "bad").is_err());
    let tok = init.start_token(&ctx, SPN).unwrap();
    let acc = Acceptor::new(k.svc_keytab());
    for bad in [
        Vec::new(),
        gss_token(OID_SPNEGO, &[0xa0, 0]),
        gss_token(OID_SPNEGO, &[0xa0, 2, 0x30, 0]),
        gss_token(OID_KRB5, &[1, 0, 0x30, 0]),
        gss_token(OID_KRB5, &[2, 0]),
    ] {
        assert!(acc.accept(&bad).is_err(), "{bad:x?} accepted");
    }
    let e = err_of(Acceptor::new(Keytab::default()).accept(&tok));
    assert!(e.contains("keytab has no key"), "{e}");
    let late = Acceptor {
        offset: 3 * 3600,
        ..acc.clone()
    };
    assert!(err_of(late.accept(&tok)).contains("expired"));
    let skewed = Acceptor {
        offset: 30 * 60,
        ..acc.clone()
    };
    assert!(err_of(skewed.accept(&tok)).contains("skew"));
    let mut wrong = k.svc_keytab();
    wrong.entries[0].key = k.tgt_key.clone();
    assert!(Acceptor::new(wrong).accept(&tok).is_err(), "a wrong key");
    let (resp, _) = acc.accept(&tok).unwrap();
    // A bare Kerberos token, unwrapped from SPNEGO, is taken too.
    let (_, inner) = unframe(&tok).unwrap();
    let init_tok = akio_crypto::der::Reader::new(inner)
        .read(TAG_NEG_INIT)
        .unwrap();
    let mech = fields(init_tok).unwrap().octets(2).unwrap().to_vec();
    acc.accept(&mech).unwrap();
    // The AP-REP within SPNEGO, framed, and bare.
    let rf = unwrap_resp(&resp);
    for ok in [&resp[..], &rf[..]] {
        init.done = false;
        init.check_answer(ok).unwrap();
    }
    let (_, ap_rep) = unframe(&rf).unwrap();
    init.done = false;
    init.check_answer(&ap_rep[2..]).unwrap();
    init.done = false;
    init.check_answer(&neg_resp(0, None, None)).unwrap();
    // Another AP-REQ's time.
    let mut in2 = Initiator::new(Arc::clone(&init.client), "");
    in2.start_token(&ctx, SPN).unwrap();
    in2.ctime = in2.ctime.add_secs(1);
    let e = err_of(in2.check_answer(&resp));
    assert!(e.contains("mutual authentication failed"), "{e}");
    let mut err_tok = vec![3, 0];
    err_tok.extend_from_slice(&krb_error(41, None));
    let err_tok = gss_token(OID_KRB5, &err_tok);
    for (tok, want) in [
        (neg_resp(2, None, None), "rejected"),
        (
            neg_resp(0, Some(&[0x2a, 0x03]), None),
            "chose the mechanism",
        ),
        (vec![0xa1, 0], "malformed"),
        (vec![0xa1, 5, 0x30, 3, 0xa0, 1, 0], "malformed"),
        (err_tok, "MODIFIED"),
        (krb_error(41, None), "MODIFIED"),
        (gss_token(OID_SPNEGO, &[2, 0]), "mechanism"),
        (gss_token(OID_KRB5, &[2]), "malformed"),
        (gss_token(OID_KRB5, &[4, 0]), "malformed"),
        (gss_token(OID_KRB5, &[3, 0, 0x30]), "malformed"),
        (vec![0x6f, 0], "malformed"),
        (vec![0x30, 0], "malformed"),
        (vec![0x7e, 0], "malformed"),
    ] {
        init.done = false;
        let e = err_of(init.check_answer(&tok));
        assert!(e.contains(want), "{tok:x?}: {e}");
    }
    // A server's KRB-ERROR is the error's.
    init.done = false;
    let e = init.check_answer(&krb_error(41, None)).unwrap_err();
    assert_eq!(e.kdc_error().map(|k| k.code), Some(41));
}

#[test]
fn expired_tickets() {
    // An expired TGT is got again; a TGT whose key is not AES cannot ask.
    let ctx = Ctx::new();
    let k = new_kdc(ETYPE_AES256);
    let c = k.client();
    c.service_ticket(&ctx, SPN).unwrap();
    assert_eq!(k.reqs(), vec![10, 10, 12]);
    c.offset.store(2 * 3600, Ordering::Relaxed);
    c.service_ticket(&ctx, SPN).unwrap();
    assert_eq!(k.reqs().len(), 6);
    c.offset.store(0, Ordering::Relaxed);
    {
        let mut st = c.state.lock().unwrap();
        let tgt = st.tgt.as_mut().unwrap();
        tgt.key = Key {
            etype: 23,
            value: vec![0; 16],
        };
        st.tickets.clear();
    }
    assert!(c.service_ticket(&ctx, SPN).is_err(), "an RC4 TGT");
    // The tickets kept are bounded.
    let c = k.client();
    let t = c.service_ticket(&ctx, SPN).unwrap();
    {
        let mut st = c.state.lock().unwrap();
        for i in 0..63 {
            st.tickets.insert(format!("MSSQLSvc/h{i}:1"), t.clone());
        }
        assert_eq!(st.tickets.len(), 64);
        st.tickets.remove(SPN);
        st.tickets.insert("MSSQLSvc/h63:1".to_owned(), t);
    }
    c.service_ticket(&ctx, SPN).unwrap();
    assert_eq!(c.state.lock().unwrap().tickets.len(), 1);
}
