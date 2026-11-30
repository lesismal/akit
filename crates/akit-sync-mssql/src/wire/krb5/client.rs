//! The client of the KDC (fit's `client.go`): a ticket-granting ticket (AS-REQ, by password with
//! encrypted-timestamp pre-authentication, or by keytab), service tickets (TGS-REQ), and the
//! AP-REQ of a ticket. The KDC is reached over TCP through [`akit_sync_net`], each exchange
//! within the client's timeout and its caller's [`Ctx`], on the caller's thread.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use akio_crypto::der::Writer;
use akit_sync::Ctx;
use akit_sync_net::{Dial, Limits, Net, Stream, host_port};

use super::Error;
use super::crypto::{
    ETYPE_AES128, ETYPE_AES256, Key, checksum, checksum_type, decrypt, encrypt, key_size,
    string_to_key,
};
use super::keytab::Keytab;
use super::msg::{
    APP_AP_REQ, APP_AS_REP, APP_AS_REQ, APP_AUTHENTICATOR, APP_ENC_AS_REP_PART,
    APP_ENC_TGS_REP_PART, APP_KRB_ERROR, APP_TGS_REP, APP_TGS_REQ, APP_TICKET, ERR_MALFORMED,
    ERR_PREAUTH_REQUIRED, Encrypted, EtypeInfo, Fields, MAX_MESSAGE, NAME_TYPE_PRINCIPAL,
    NAME_TYPE_SRV_INST, PA_ENC_TS, PA_ETYPE_INFO2, PA_TGS_REQ, PaData, Principal, Stamp,
    USAGE_AS_REP_PART, USAGE_PA_ENC_TS, USAGE_TGS_REP_PART, USAGE_TGS_REQ_AUTH,
    USAGE_TGS_REQ_CHECKSUM, add_bits, add_encrypted, add_int, add_octets, add_principal,
    add_string, add_time, app, app_tag, ctx_tag, int, read_error, read_etype_info2, read_pa_data,
    tag_of,
};

/// The default [`ClientConfig::timeout`].
pub const DEFAULT_KDC_TIMEOUT: Duration = Duration::from_secs(10);
/// The KDC's port, when a KDC's address names none.
pub const KDC_PORT: u16 = 88;
/// The most service tickets a client keeps: past it, they are all got again.
const MAX_TICKETS: usize = 64;
/// How long before its end a ticket is got again.
const RENEW_BEFORE: i64 = 60;

/// The encryption types asked for, the strongest first.
const ETYPES: [i32; 2] = [ETYPE_AES256, ETYPE_AES128];

/// What a [`Client`] is made with.
#[derive(Clone, Default)]
pub struct ClientConfig {
    /// The principal's realm.
    pub realm: String,
    /// The principal's name without its realm: `user`, or `service/host`.
    pub user: String,
    /// The principal's password; its key is made with the salt and iterations the KDC gives.
    pub password: String,
    /// The principal's keys, in place of a password.
    pub keytab: Option<Keytab>,
    /// The KDCs' `host:port` (port 88 when left out), tried in turn.
    pub kdcs: Vec<String>,
    /// Bounds each exchange with a KDC, connecting included; 10 s when zero.
    pub timeout: Duration,
}

impl fmt::Debug for ClientConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientConfig")
            .field("realm", &self.realm)
            .field("user", &self.user)
            .field("keytab", &self.keytab.is_some())
            .field("kdcs", &self.kdcs)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

/// A ticket and its session key.
#[derive(Clone)]
pub struct Ticket {
    /// The Ticket, DER with its APPLICATION 1 tag.
    pub(super) raw: Vec<u8>,
    /// Its session key.
    pub key: Key,
    /// When it ends.
    pub end: Stamp,
    /// Its service's realm.
    pub realm: String,
    /// Its service.
    pub name: Principal,
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ticket")
            .field("name", &self.name)
            .field("realm", &self.realm)
            .field("end", &self.end)
            .finish_non_exhaustive()
    }
}

/// The tickets a client holds.
#[derive(Default)]
pub(super) struct State {
    pub(super) tgt: Option<Ticket>,
    pub(super) tickets: HashMap<String, Ticket>,
}

/// Gets tickets for one principal, and keeps them until a minute before they end; shared by
/// the logins of a connector (behind an `Arc`), one exchange with the KDC at a time.
pub struct Client {
    pub(super) cfg: ClientConfig,
    net: Net,
    pub(super) state: Mutex<State>,
    /// Seconds added to the system's clock: the tests' clock.
    pub(super) offset: AtomicI64,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

/// A service principal name, `service/host[:port][@REALM]`, read into its principal (of the
/// type NT-SRV-INST, as Active Directory and SQL Server write it: the host and port one part)
/// and its realm (empty when it names none).
///
/// # Errors
///
/// When it is not `service/host`.
pub fn parse_spn(spn: &str) -> Result<(Principal, String), Error> {
    let (name, realm) = spn.split_once('@').unwrap_or((spn, ""));
    match name.split_once('/') {
        Some((svc, host)) if !svc.is_empty() && !host.is_empty() => Ok((
            Principal {
                name_type: NAME_TYPE_SRV_INST,
                parts: vec![svc.to_owned(), host.to_owned()],
            },
            realm.to_owned(),
        )),
        _ => Err(Error::msg(format!(
            "krb5: the SPN {spn:?} is not service/host"
        ))),
    }
}

/// A random 31-bit number.
fn nonce() -> Result<i64, Error> {
    let mut b = [0u8; 4];
    akio_crypto::rand::fill_random(&mut b)
        .map_err(|e| Error::msg(format!("krb5: no random bytes: {e}")))?;
    Ok(i64::from(u32::from_be_bytes(b) >> 1))
}

/// A KDC-REQ: an AS-REQ or TGS-REQ of its pre-authentication data and body.
pub(super) fn kdc_req(tag: u8, pa: &[PaData], body: &[u8]) -> Vec<u8> {
    let mut w = Writer::new();
    w.nested(app_tag(tag), |w| {
        w.sequence(|w| {
            add_int(w, 1, 5);
            add_int(w, 2, i64::from(tag));
            if !pa.is_empty() {
                w.nested(ctx_tag(3), |w| {
                    w.sequence(|w| {
                        for p in pa {
                            w.sequence(|w| {
                                add_int(w, 1, p.typ);
                                add_octets(w, 2, &p.value);
                            });
                        }
                    });
                });
            }
            w.nested(ctx_tag(4), |w| w.raw(body));
        });
    });
    w.into_vec()
}

fn malformed() -> Error {
    Error::msg(ERR_MALFORMED)
}

impl Client {
    /// A client of `cfg`, its KDCs dialled with `net`.
    #[must_use]
    pub fn new(net: Net, cfg: ClientConfig) -> Client {
        Client {
            cfg,
            net,
            state: Mutex::new(State::default()),
            offset: AtomicI64::new(0),
        }
    }

    /// The clock.
    pub(super) fn now(&self) -> Stamp {
        Stamp::now().add_secs(self.offset.load(Ordering::Relaxed))
    }

    /// The client's principal.
    pub(super) fn principal(&self) -> Principal {
        Principal {
            name_type: NAME_TYPE_PRINCIPAL,
            parts: self.cfg.user.split('/').map(str::to_owned).collect(),
        }
    }

    /// A ticket for the service `spn`, getting a ticket-granting ticket first when there is
    /// none good.
    ///
    /// # Errors
    ///
    /// A bad SPN, a service of another realm, the KDC's refusal (a [`super::KdcError`] in
    /// [`Error::kdc_error`]), a wrong password, no KDC answering, or `ctx` done.
    pub fn service_ticket(&self, ctx: &Ctx, spn: &str) -> Result<Ticket, Error> {
        let (sname, realm) = parse_spn(spn)?;
        let realm = if realm.is_empty() {
            self.cfg.realm.as_str()
        } else {
            realm.as_str()
        };
        if realm != self.cfg.realm {
            return Err(Error::msg(format!(
                "krb5: the service's realm {realm} is not the client's {}: cross-realm tickets are not supported",
                self.cfg.realm
            )));
        }
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let soon = self.now().add_secs(RENEW_BEFORE);
        if let Some(t) = st.tickets.get(spn).filter(|t| soon < t.end) {
            return Ok(t.clone());
        }
        let tgt = match st.tgt.clone().filter(|t| soon < t.end) {
            Some(t) => t,
            None => {
                st.tgt = None;
                let t = self.login(ctx)?;
                st.tgt = Some(t.clone());
                t
            }
        };
        let t = self.tgs(ctx, &tgt, &sname)?;
        if st.tickets.len() >= MAX_TICKETS {
            st.tickets.clear();
        }
        st.tickets.insert(spn.to_owned(), t.clone());
        Ok(t)
    }

    /// A KDC-REQ-BODY.
    fn req_body(&self, cname: Option<&Principal>, sname: &Principal, n: i64) -> Vec<u8> {
        let mut w = Writer::new();
        let till = self.now().add_secs(86_400);
        w.sequence(|w| {
            add_bits(w, 0, 0);
            if let Some(c) = cname {
                add_principal(w, 1, c);
            }
            add_string(w, 2, &self.cfg.realm);
            add_principal(w, 3, sname);
            add_time(w, 5, till);
            add_int(w, 7, n);
            w.nested(ctx_tag(8), |w| {
                w.sequence(|w| {
                    for e in ETYPES {
                        int(w, i64::from(e));
                    }
                });
            });
        });
        w.into_vec()
    }

    /// A ticket-granting ticket: an AS-REQ without pre-authentication, which tells the key's
    /// salt, then one with the encrypted timestamp when the KDC asks for it.
    pub(super) fn login(&self, ctx: &Ctx) -> Result<Ticket, Error> {
        if self.cfg.realm.is_empty() || self.cfg.user.is_empty() {
            return Err(Error::msg("krb5: no realm or no principal"));
        }
        if self.cfg.password.is_empty() && self.cfg.keytab.is_none() {
            return Err(Error::msg("krb5: neither a password nor a keytab"));
        }
        let cname = self.principal();
        let tgs = Principal {
            name_type: NAME_TYPE_SRV_INST,
            parts: vec!["krbtgt".to_owned(), self.cfg.realm.clone()],
        };
        let mut info: Vec<EtypeInfo> = Vec::new();
        let mut pa: Vec<PaData> = Vec::new();
        for attempt in 0..2 {
            let n = nonce()?;
            let req = kdc_req(APP_AS_REQ, &pa, &self.req_body(Some(&cname), &tgs, n));
            let resp = self.exchange(ctx, &req)?;
            if tag_of(&resp) != Some(APP_KRB_ERROR) {
                return self.as_rep(&resp, n, info);
            }
            let e = read_error(&resp)?;
            if e.code != ERR_PREAUTH_REQUIRED || attempt > 0 {
                return Err(Error::kdc("", e));
            }
            for p in &e.pa_data {
                if p.typ == PA_ETYPE_INFO2 {
                    info = read_etype_info2(&p.value).unwrap_or_default();
                }
            }
            let key = self.key(&info)?;
            pa = vec![PaData {
                typ: PA_ENC_TS,
                value: self.enc_timestamp(&key)?,
            }];
        }
        Err(Error::msg(
            "krb5: the KDC asks for pre-authentication again",
        ))
    }

    /// The client's key of the first encryption type the KDC's `info` (or the client's list,
    /// without info) names that the client has: from the keytab, or the password with the
    /// info's salt, the realm and the name's parts by default.
    pub(super) fn key(&self, info: &[EtypeInfo]) -> Result<Key, Error> {
        let mine: Vec<EtypeInfo>;
        let info = if info.is_empty() {
            mine = ETYPES
                .iter()
                .map(|&etype| EtypeInfo {
                    etype,
                    ..EtypeInfo::default()
                })
                .collect();
            &mine
        } else {
            info
        };
        let parts = self.principal().parts;
        for i in info {
            if key_size(i.etype) == 0 {
                continue;
            }
            if let Some(kt) = &self.cfg.keytab {
                if let Some(k) = kt.key(&self.cfg.realm, &parts, i.etype) {
                    return Ok(k);
                }
                continue;
            }
            let salt = i
                .salt
                .clone()
                .unwrap_or_else(|| format!("{}{}", self.cfg.realm, parts.concat()));
            return string_to_key(i.etype, &self.cfg.password, &salt, i.iterations);
        }
        if self.cfg.keytab.is_some() {
            return Err(Error::msg(format!(
                "krb5: the keytab has no AES key of {}@{}",
                self.cfg.user, self.cfg.realm
            )));
        }
        Err(Error::msg(
            "krb5: the KDC offers no AES encryption type for the principal",
        ))
    }

    /// PA-ENC-TIMESTAMP's value: the time, encrypted.
    fn enc_timestamp(&self, k: &Key) -> Result<Vec<u8>, Error> {
        let now = self.now();
        let mut w = Writer::new();
        w.sequence(|w| {
            add_time(w, 0, now);
            add_int(w, 1, i64::from(now.micros));
        });
        let ct = encrypt(k, USAGE_PA_ENC_TS, w.as_bytes())?;
        let mut e = Writer::new();
        e.sequence(|e| {
            add_int(e, 0, i64::from(k.etype));
            add_octets(e, 2, &ct);
        });
        Ok(e.into_vec())
    }

    /// An AS-REP read, its part decrypted with the client's key.
    pub(super) fn as_rep(
        &self,
        b: &[u8],
        n: i64,
        mut info: Vec<EtypeInfo>,
    ) -> Result<Ticket, Error> {
        let f = app(b, APP_AS_REP)
            .map_err(|e| Error::msg(format!("krb5: the KDC's answer to the AS-REQ: {e}")))?;
        // The AS-REP's own ETYPE-INFO2, when the KDC asked for no pre-authentication, has the
        // salt.
        if let Some(list) = f.get(2).and_then(read_pa_data) {
            for p in list {
                if p.typ == PA_ETYPE_INFO2 {
                    info = read_etype_info2(&p.value).unwrap_or_default();
                }
            }
        }
        let enc = f.encrypted(6).ok_or_else(malformed)?;
        let one = info
            .into_iter()
            .rfind(|i| i.etype == enc.etype)
            .unwrap_or(EtypeInfo {
                etype: enc.etype,
                ..EtypeInfo::default()
            });
        let key = self.key(&[one])?;
        read_rep(&f, &enc, &key, USAGE_AS_REP_PART, n)
    }

    /// A service ticket, asked for with the ticket-granting ticket.
    pub(super) fn tgs(&self, ctx: &Ctx, tgt: &Ticket, sname: &Principal) -> Result<Ticket, Error> {
        let n = nonce()?;
        let body = self.req_body(None, sname, n);
        let ck = checksum(&tgt.key, USAGE_TGS_REQ_CHECKSUM, &body)?;
        let ap = self.ap_req(
            tgt,
            USAGE_TGS_REQ_AUTH,
            0,
            checksum_type(tgt.key.etype),
            Some(&ck),
            self.now(),
        )?;
        let req = kdc_req(
            APP_TGS_REQ,
            &[PaData {
                typ: PA_TGS_REQ,
                value: ap,
            }],
            &body,
        );
        let resp = self.exchange(ctx, &req)?;
        if tag_of(&resp) == Some(APP_KRB_ERROR) {
            let e = read_error(&resp)?;
            return Err(Error::kdc(&format!("asking for a ticket to {sname}: "), e));
        }
        let f = app(&resp, APP_TGS_REP)
            .map_err(|e| Error::msg(format!("krb5: the KDC's answer to the TGS-REQ: {e}")))?;
        let enc = f.encrypted(6).ok_or_else(malformed)?;
        read_rep(&f, &enc, &tgt.key, USAGE_TGS_REP_PART, n)
    }

    /// An AP-REQ of a ticket, its authenticator encrypted with the ticket's session key, with a
    /// checksum of a type and the time `now`.
    pub(super) fn ap_req(
        &self,
        t: &Ticket,
        usage: u32,
        options: u32,
        cksum_type: i32,
        cksum: Option<&[u8]>,
        now: Stamp,
    ) -> Result<Vec<u8>, Error> {
        let mut a = Writer::new();
        a.nested(app_tag(APP_AUTHENTICATOR), |a| {
            a.sequence(|a| {
                add_int(a, 0, 5);
                add_string(a, 1, &self.cfg.realm);
                add_principal(a, 2, &self.principal());
                if let Some(ck) = cksum {
                    a.nested(ctx_tag(3), |a| {
                        a.sequence(|a| {
                            add_int(a, 0, i64::from(cksum_type));
                            add_octets(a, 1, ck);
                        });
                    });
                }
                add_int(a, 4, i64::from(now.micros));
                add_time(a, 5, now);
            });
        });
        let ct = encrypt(&t.key, usage, a.as_bytes())?;
        let mut w = Writer::new();
        w.nested(app_tag(APP_AP_REQ), |w| {
            w.sequence(|w| {
                add_int(w, 0, 5);
                add_int(w, 1, i64::from(APP_AP_REQ));
                add_bits(w, 2, options);
                w.nested(ctx_tag(3), |w| w.raw(&t.raw));
                add_encrypted(w, 4, t.key.etype, &ct);
            });
        });
        Ok(w.into_vec())
    }

    /// `msg` sent to the KDCs in turn, over TCP (a 4-byte length before each message): the
    /// first answer.
    pub(super) fn exchange(&self, ctx: &Ctx, msg: &[u8]) -> Result<Vec<u8>, Error> {
        if self.cfg.kdcs.is_empty() {
            return Err(Error::msg(format!(
                "krb5: no KDC for the realm {}",
                self.cfg.realm
            )));
        }
        let timeout = if self.cfg.timeout.is_zero() {
            DEFAULT_KDC_TIMEOUT
        } else {
            self.cfg.timeout
        };
        let mut errs = Vec::new();
        for kdc in &self.cfg.kdcs {
            let addr = kdc_address(kdc);
            match self.exchange_with(ctx, &addr, msg, timeout) {
                Ok(b) => return Ok(b),
                Err(e) => errs.push(format!("{addr}: {e}")),
            }
            if ctx.is_done() {
                break;
            }
        }
        Err(Error::msg(format!(
            "krb5: no KDC answered: {}",
            errs.join("; ")
        )))
    }

    fn exchange_with(
        &self,
        ctx: &Ctx,
        addr: &str,
        msg: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, String> {
        let deadline = Instant::now()
            .checked_add(timeout)
            .unwrap_or_else(Instant::now);
        let hold_at = 64 << 10;
        let d = Dial {
            address: addr.to_owned(),
            connect_timeout: timeout,
            limits: Limits {
                max_inbox: MAX_MESSAGE.saturating_add(4).saturating_add(hold_at),
                hold_at,
                ..Limits::default()
            },
            ..Dial::default()
        };
        let s = Stream::dial(&self.net, &d, ctx, deadline).map_err(|e| e.to_string())?;
        let len = u32::try_from(msg.len()).map_err(|_| "a request too large".to_owned())?;
        let mut framed = Vec::with_capacity(msg.len().saturating_add(4));
        framed.extend_from_slice(&len.to_be_bytes());
        framed.extend_from_slice(msg);
        s.send_owned(framed).map_err(|e| e.to_string())?;
        let answer = s
            .read(ctx, deadline, |b| {
                let Some(&[x, y, z, w]) = b.get(..4) else {
                    return Ok(None);
                };
                let n = u32::from_be_bytes([x, y, z, w]);
                let n = usize::try_from(n).unwrap_or(usize::MAX);
                if n > MAX_MESSAGE {
                    return Err(format!("an answer of {n} bytes"));
                }
                let end = n.saturating_add(4);
                Ok(b.get(4..end).map(|a| (a.to_vec(), end)))
            })
            .map_err(|e| e.to_string())?;
        s.close();
        Ok(answer)
    }
}

/// A KDC's address with its port, 88 when it names none.
pub(super) fn kdc_address(kdc: &str) -> String {
    let bare_v6 = !kdc.starts_with('[') && kdc.matches(':').count() > 1;
    if host_port(kdc).is_ok() && !bare_v6 {
        kdc.to_owned()
    } else if kdc.contains(':') {
        format!("[{kdc}]:{KDC_PORT}")
    } else {
        format!("{kdc}:{KDC_PORT}")
    }
}

/// A KDC-REP's ticket and decrypted part: the session key, checked against the nonce asked
/// with.
pub(super) fn read_rep(
    f: &Fields<'_>,
    enc: &Encrypted,
    key: &Key,
    usage: u32,
    n: i64,
) -> Result<Ticket, Error> {
    let ticket = f.get(5).ok_or_else(malformed)?;
    let raw = akio_crypto::der::Reader::new(ticket)
        .read_element(app_tag(APP_TICKET))
        .map_err(|_| malformed())?;
    if enc.etype != key.etype {
        return Err(Error::msg(super::crypto::ERR_ETYPE));
    }
    let plain = decrypt(key, usage, &enc.cipher)?;
    // Some KDCs tag an AS-REP's part as a TGS-REP's.
    let tag = tag_of(&plain)
        .filter(|&t| t == APP_ENC_AS_REP_PART || t == APP_ENC_TGS_REP_PART)
        .ok_or_else(malformed)?;
    let pf = app(&plain, tag)?;
    let Some(sk) = pf.key(0) else {
        return Err(Error::msg(format!(
            "krb5: the session key is missing or not AES: {}",
            super::crypto::ERR_ETYPE
        )));
    };
    let (Some(got), Some(end)) = (pf.int(2), pf.time(7)) else {
        return Err(malformed());
    };
    if got != n {
        return Err(Error::msg(
            "krb5: the KDC's answer is not to this request (another nonce)",
        ));
    }
    Ok(Ticket {
        raw: raw.to_vec(),
        key: sk,
        end,
        realm: pf.string(9).unwrap_or_default(),
        name: pf.principal(10).unwrap_or_default(),
    })
}
