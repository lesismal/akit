//! The GSS-API initiator in SPNEGO (fit's `gss.go`, RFC 4121, RFC 4178): the AP-REQ in a
//! NegTokenInit, mutual authentication required, and the server's NegTokenResp's AP-REP
//! checked. Its methods are TDS's SSPI exchange ([`Sspi`]).

use std::fmt;
use std::sync::Arc;

use akio_crypto::der::{Reader, Writer, tag};
use akit_sync::Ctx;

use super::super::conn::Sspi;
use super::Error;
use super::client::{Client, Ticket};
use super::msg::{
    APP_AP_REP, APP_ENC_AP_REP_PART, APP_KRB_ERROR, ERR_MALFORMED, Stamp, TAG_ENUMERATED,
    USAGE_AP_REP_PART, USAGE_AP_REQ_AUTH, add_octets, app, ctx_tag, read_error, read_int, tag_of,
};

/// Kerberos 5's OID, 1.2.840.113554.1.2.2.
pub(super) const OID_KRB5: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x02];
/// Microsoft's Kerberos 5 OID, 1.2.840.48018.1.2.2, which Windows answers with.
pub(super) const OID_MS_KRB5: &[u8] = &[0x2a, 0x86, 0x48, 0x82, 0xf7, 0x12, 0x01, 0x02, 0x02];
/// SPNEGO's OID, 1.3.6.1.5.5.2.
pub(super) const OID_SPNEGO: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x02];

/// The GSS-API context flags the AP-REQ's checksum asks for: mutual authentication, integrity
/// and confidentiality.
const GSS_FLAGS: u32 = 0x02 | 0x10 | 0x20;
/// The AP-REQ's mutual-required option.
pub(super) const AP_OPTION_MUTUAL: u32 = 0x2000_0000;
/// RFC 4121's checksum type.
pub(super) const CKSUM_GSS: i32 = 0x8003;

// The SPNEGO negotiation states.
pub(super) const NEG_ACCEPT_COMPLETED: i64 = 0;
const NEG_REJECT: i64 = 2;

/// NegTokenInit's tag, `[0]`, and NegTokenResp's, `[1]`.
pub(super) const TAG_NEG_INIT: u8 = 0xa0;
pub(super) const TAG_NEG_RESP: u8 = 0xa1;
/// RFC 2743's InitialContextToken's tag, `[APPLICATION 0]`.
const TAG_GSS: u8 = 0x60;

fn malformed() -> Error {
    Error::msg(ERR_MALFORMED)
}

/// A mechanism's OID, dotted.
fn oid_text(oid: &[u8]) -> String {
    akio_crypto::der::oid::to_string(oid).unwrap_or_else(|| "(not an OID)".to_owned())
}

/// A token framed as RFC 2743's InitialContextToken: `[APPLICATION 0]` of the mechanism's OID
/// and the token.
pub(super) fn gss_token(oid: &[u8], inner: &[u8]) -> Vec<u8> {
    let mut w = Writer::new();
    w.nested(TAG_GSS, |w| {
        w.oid(oid);
        w.raw(inner);
    });
    w.into_vec()
}

/// A GSS-API framed token's OID and the rest.
pub(super) fn unframe(b: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut r = Reader::new(Reader::new(b).read(TAG_GSS).ok()?);
    let oid = r.read_oid().ok()?;
    Some((oid, r.remaining()))
}

/// The initiator of a GSS-API security context in SPNEGO with Kerberos 5, as Windows'
/// Negotiate package takes it: [`Sspi::start`]'s token is a NegTokenInit with the AP-REQ,
/// mutual authentication required; [`Sspi::next`] checks the server's NegTokenResp, its AP-REP.
/// One per login.
pub struct Initiator {
    pub(super) client: Arc<Client>,
    /// The SPN asked for in place of the one the connection gives, when not empty.
    pub(super) spn: String,
    pub(super) ticket: Option<Ticket>,
    pub(super) ctime: Stamp,
    pub(super) done: bool,
}

impl fmt::Debug for Initiator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Initiator")
            .field("spn", &self.spn)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

impl Initiator {
    /// An initiator of `client`'s tickets; `spn`, when not empty, in place of the one the
    /// connection gives.
    #[must_use]
    pub fn new(client: Arc<Client>, spn: &str) -> Initiator {
        Initiator {
            client,
            spn: spn.to_owned(),
            ticket: None,
            ctime: Stamp::default(),
            done: false,
        }
    }

    /// The NegTokenInit for the service `spn`.
    ///
    /// # Errors
    ///
    /// No service ticket ([`Client::service_ticket`]).
    pub fn start_token(&mut self, ctx: &Ctx, spn: &str) -> Result<Vec<u8>, Error> {
        let spn = if self.spn.is_empty() { spn } else { &self.spn };
        let t = self.client.service_ticket(ctx, spn)?;
        // RFC 4121's checksum: the length of the channel bindings (none), their MD5 (zeros),
        // the flags.
        let mut ck = 16u32.to_le_bytes().to_vec();
        ck.extend_from_slice(&[0; 16]);
        ck.extend_from_slice(&GSS_FLAGS.to_le_bytes());
        let now = self.client.now();
        let ap = self.client.ap_req(
            &t,
            USAGE_AP_REQ_AUTH,
            AP_OPTION_MUTUAL,
            CKSUM_GSS,
            Some(&ck),
            now,
        )?;
        (self.ticket, self.ctime, self.done) = (Some(t), now, false);
        let mut mech_tok = vec![1, 0];
        mech_tok.extend_from_slice(&ap);
        let mech = gss_token(OID_KRB5, &mech_tok);
        let mut w = Writer::new();
        w.nested(TAG_NEG_INIT, |w| {
            w.sequence(|w| {
                w.nested(ctx_tag(0), |w| w.sequence(|w| w.oid(OID_KRB5)));
                add_octets(w, 2, &mech);
            });
        });
        Ok(gss_token(OID_SPNEGO, w.as_bytes()))
    }

    /// Checks the server's answer: a NegTokenResp holding the AP-REP (or a bare Kerberos
    /// token, or the AP-REP alone). Once it has, a later answer is not looked at.
    ///
    /// # Errors
    ///
    /// An answer before the AP-REQ, the server's rejection or KRB-ERROR, another mechanism, or
    /// an AP-REP that does not answer the AP-REQ (mutual authentication failed).
    pub fn check_answer(&mut self, tok: &[u8]) -> Result<(), Error> {
        if self.ticket.is_none() {
            return Err(Error::msg("krb5: an answer before the AP-REQ"));
        }
        if self.done {
            return Ok(());
        }
        let mut resp = tok;
        if tok.first() == Some(&TAG_NEG_RESP) {
            let r = Reader::new(tok)
                .read(TAG_NEG_RESP)
                .map_err(|_| malformed())?;
            let f = super::msg::fields(r).ok_or_else(malformed)?;
            if let Some(st) = f.get(0) {
                let v = Reader::new(st)
                    .read(TAG_ENUMERATED)
                    .map_err(|_| malformed())?;
                let state = enum_value(v).ok_or_else(malformed)?;
                if state == NEG_REJECT {
                    return Err(Error::msg(
                        "krb5: the server rejected the SPNEGO negotiation",
                    ));
                }
            }
            if let Some(m) = f.get(1) {
                let oid = Reader::new(m).read_oid().unwrap_or_default();
                if oid != OID_KRB5 && oid != OID_MS_KRB5 {
                    return Err(Error::msg(format!(
                        "krb5: the server chose the mechanism {}, not Kerberos",
                        oid_text(oid)
                    )));
                }
            }
            let Some(rt) = f.octets(2) else {
                // accept-completed without a token: nothing to check.
                self.done = true;
                return Ok(());
            };
            resp = rt;
        }
        if let Some((oid, inner)) = unframe(resp) {
            if oid != OID_KRB5 && oid != OID_MS_KRB5 {
                return Err(Error::msg(format!(
                    "krb5: a token of the mechanism {}",
                    oid_text(oid)
                )));
            }
            match inner {
                [3, 0, rest @ ..] => {
                    let e = read_error(rest)?;
                    return Err(Error::kdc("the server refused the ticket: ", e));
                }
                [2, 0, rest @ ..] => resp = rest,
                _ => return Err(malformed()),
            }
        }
        self.check_ap_rep(resp)?;
        self.done = true;
        Ok(())
    }

    /// Checks the AP-REP: its part, decrypted with the session key, holds the authenticator's
    /// time.
    pub(super) fn check_ap_rep(&self, b: &[u8]) -> Result<(), Error> {
        let Some(t) = &self.ticket else {
            return Err(Error::msg("krb5: an answer before the AP-REQ"));
        };
        if tag_of(b) == Some(APP_KRB_ERROR) {
            let e = read_error(b)?;
            return Err(Error::kdc("the server refused the ticket: ", e));
        }
        let f = app(b, APP_AP_REP)?;
        let enc = f.encrypted(2).ok_or_else(malformed)?;
        let plain = super::crypto::decrypt(&t.key, USAGE_AP_REP_PART, &enc.cipher)?;
        let pf = app(&plain, APP_ENC_AP_REP_PART)?;
        match (pf.time(0), pf.int(1)) {
            (Some(ctime), Some(cusec))
                if ctime.secs == self.ctime.secs && cusec == i64::from(self.ctime.micros) =>
            {
                Ok(())
            }
            _ => Err(Error::msg(
                "krb5: the server's AP-REP does not answer the AP-REQ: mutual authentication failed",
            )),
        }
    }
}

/// An ENUMERATED's value, read as an INTEGER's.
fn enum_value(contents: &[u8]) -> Option<i64> {
    let mut w = Writer::new();
    w.tlv(tag::INTEGER, contents);
    read_int(w.as_bytes())
}

impl Sspi for Initiator {
    fn start(&mut self, ctx: &Ctx, spn: &str) -> Result<Vec<u8>, String> {
        self.start_token(ctx, spn).map_err(|e| e.to_string())
    }

    fn next(&mut self, _ctx: &Ctx, input: &[u8]) -> Result<Option<Vec<u8>>, String> {
        self.check_answer(input).map_err(|e| e.to_string())?;
        Ok(None)
    }
}
