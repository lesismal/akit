//! The accepting side of the initiator's exchange (fit's `acceptor.go`): a service checking a
//! client's AP-REQ with the keys of its keytab and answering the AP-REP. What a server does,
//! here for tests of clients (a fake TDS server's SSPI against a KDC's tickets).

use akio_crypto::der::{Reader, Writer};

use super::Error;
use super::crypto::{decrypt, encrypt};
use super::gss::{
    NEG_ACCEPT_COMPLETED, OID_KRB5, OID_MS_KRB5, OID_SPNEGO, TAG_NEG_INIT, TAG_NEG_RESP, gss_token,
    unframe,
};
use super::keytab::Keytab;
use super::msg::{
    APP_AP_REP, APP_AP_REQ, APP_AUTHENTICATOR, APP_ENC_AP_REP_PART, APP_ENC_TICKET_PART,
    APP_TICKET, ERR_MALFORMED, Stamp, TAG_ENUMERATED, USAGE_AP_REP_PART, USAGE_AP_REQ_AUTH,
    USAGE_TICKET, add_encrypted, add_int, add_octets, add_time, app, app_tag, ctx_tag, fields,
};

/// The default [`Acceptor::skew`]: five minutes.
pub const DEFAULT_SKEW: i64 = 300;

fn malformed() -> Error {
    Error::msg(ERR_MALFORMED)
}

/// A service accepting Kerberos AP-REQs with the keys of its keytab.
#[derive(Debug, Clone, Default)]
pub struct Acceptor {
    /// The service's keys.
    pub keytab: Keytab,
    /// The clock difference allowed, in seconds; [`DEFAULT_SKEW`] when 0.
    pub skew: i64,
    /// Seconds added to the system's clock: the tests' clock.
    pub(super) offset: i64,
}

impl Acceptor {
    /// An acceptor of `keytab`'s keys.
    #[must_use]
    pub fn new(keytab: Keytab) -> Acceptor {
        Acceptor {
            keytab,
            ..Acceptor::default()
        }
    }

    /// Checks a NegTokenInit (or a bare Kerberos GSS-API token) and returns the NegTokenResp
    /// to send back and the client's principal, `name@REALM`.
    ///
    /// # Errors
    ///
    /// A token that is not an AP-REQ, a ticket of a key not in the keytab, expired, or an
    /// authenticator not the ticket's client's or outside the skew.
    pub fn accept(&self, tok: &[u8]) -> Result<(Vec<u8>, String), Error> {
        let (mut oid, mut inner) = unframe(tok).ok_or_else(malformed)?;
        if oid == OID_SPNEGO {
            let init = Reader::new(inner)
                .read(TAG_NEG_INIT)
                .map_err(|_| malformed())?;
            let f = fields(init).ok_or_else(malformed)?;
            let mech = f
                .octets(2)
                .ok_or_else(|| Error::msg("krb5: a NegTokenInit without a mechanism token"))?;
            (oid, inner) = unframe(mech).ok_or_else(malformed)?;
        }
        let ap = match inner {
            [1, 0, rest @ ..] if oid == OID_KRB5 || oid == OID_MS_KRB5 => rest,
            _ => return Err(Error::msg("krb5: not a Kerberos AP-REQ")),
        };
        let (rep, client) = self.ap_req(ap)?;
        let mut mech_tok = vec![2, 0];
        mech_tok.extend_from_slice(&rep);
        let mech = gss_token(OID_KRB5, &mech_tok);
        let mut w = Writer::new();
        w.nested(TAG_NEG_RESP, |w| {
            w.sequence(|w| {
                w.nested(ctx_tag(0), |w| {
                    w.tlv(
                        TAG_ENUMERATED,
                        &[u8::try_from(NEG_ACCEPT_COMPLETED).unwrap_or(0)],
                    );
                });
                w.nested(ctx_tag(1), |w| w.oid(OID_KRB5));
                add_octets(w, 2, &mech);
            });
        });
        Ok((w.into_vec(), client))
    }

    /// Checks an AP-REQ: the AP-REP and the client.
    fn ap_req(&self, b: &[u8]) -> Result<(Vec<u8>, String), Error> {
        let f = app(b, APP_AP_REQ)?;
        let tin = Reader::new(f.get(3).ok_or_else(malformed)?)
            .read(app_tag(APP_TICKET))
            .map_err(|_| malformed())?;
        let tf = fields(tin).ok_or_else(malformed)?;
        let realm = tf.string(1).unwrap_or_default();
        let (Some(sname), Some(tenc)) = (tf.principal(2), tf.encrypted(3)) else {
            return Err(malformed());
        };
        let key = self
            .keytab
            .key(&realm, &sname.parts, tenc.etype)
            .ok_or_else(|| {
                Error::msg(format!(
                    "krb5: the keytab has no key of {sname}@{realm} of encryption type {}",
                    tenc.etype
                ))
            })?;
        let plain = decrypt(&key, USAGE_TICKET, &tenc.cipher)?;
        let pf = app(&plain, APP_ENC_TICKET_PART)?;
        let (Some(sk), Some(crealm), Some(cname), Some(end)) =
            (pf.key(1), pf.string(2), pf.principal(3), pf.time(7))
        else {
            return Err(malformed());
        };
        let now = Stamp::now().add_secs(self.offset);
        let skew = if self.skew <= 0 {
            DEFAULT_SKEW
        } else {
            self.skew
        };
        if now.secs > end.secs.saturating_add(skew) {
            return Err(Error::msg("krb5: the ticket has expired"));
        }
        let aenc = f.encrypted(4).ok_or_else(malformed)?;
        let auth = decrypt(&sk, USAGE_AP_REQ_AUTH, &aenc.cipher)?;
        let af = app(&auth, APP_AUTHENTICATOR)?;
        let arealm = af.string(1).unwrap_or_default();
        let aname = af.principal(2).unwrap_or_default();
        let (Some(cusec), Some(ctime)) = (af.int(4), af.time(5)) else {
            return Err(malformed());
        };
        if arealm != crealm || aname.to_string() != cname.to_string() {
            return Err(Error::msg(
                "krb5: the authenticator's client is not the ticket's",
            ));
        }
        if now.secs.saturating_sub(ctime.secs).saturating_abs() > skew {
            return Err(Error::msg(
                "krb5: the authenticator's time is outside the allowed skew",
            ));
        }
        let mut p = Writer::new();
        p.nested(app_tag(APP_ENC_AP_REP_PART), |p| {
            p.sequence(|p| {
                add_time(p, 0, ctime);
                add_int(p, 1, cusec);
            });
        });
        let ct = encrypt(&sk, USAGE_AP_REP_PART, p.as_bytes())?;
        let mut r = Writer::new();
        r.nested(app_tag(APP_AP_REP), |r| {
            r.sequence(|r| {
                add_int(r, 0, 5);
                add_int(r, 1, i64::from(APP_AP_REP));
                add_encrypted(r, 2, sk.etype, &ct);
            });
        });
        Ok((r.into_vec(), format!("{cname}@{crealm}")))
    }
}
