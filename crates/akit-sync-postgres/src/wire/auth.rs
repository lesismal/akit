//! Authentication (fit's `auth.go`): SCRAM-SHA-256 and its -PLUS form bound to the TLS channel
//! (RFC 5802, RFC 7677, RFC 5929's `tls-server-end-point`), MD5 and cleartext passwords when
//! allowed.

use akio_crypto::base64::{STANDARD, STANDARD_NO_PAD};
use akio_crypto::hash::{Md5, Sha256, Sha384, Sha512};
use akio_crypto::mac::Hmac;
use akio_crypto::pkey::SignatureAlgorithm;

use super::{ChannelBinding, Conn, Error, Rd, parse_error};

/// The most iterations a server may ask for, so that a hostile server cannot hold the client in
/// PBKDF2; PostgreSQL's default is 4096.
pub(super) const MAX_SCRAM_ITERATIONS: u32 = 1 << 22;

impl Conn {
    /// Answers the server's authentication requests until `AuthenticationOk`.
    pub(super) fn authenticate(&mut self) -> Result<(), Error> {
        let mut sc: Option<Scram> = None;
        loop {
            let t = self.recv()?;
            if t == b'E' {
                return Err(parse_error(&self.msg).into());
            }
            if t == b'v' {
                // NegotiateProtocolVersion: no options were asked for.
                continue;
            }
            let mut r = Rd(&self.msg);
            let code = match r.u32() {
                Some(code) if t == b'R' => code,
                _ => return Err(self.unexpected(t, "authentication")),
            };
            let body = r.0;
            match code {
                0 => {
                    // AuthenticationOk
                    if self.cfg.channel_binding == ChannelBinding::Require && !self.bound {
                        return Err(Error::ChannelBinding);
                    }
                    if sc.as_ref().is_some_and(|s| !s.done) {
                        return Err(Error::Other(
                            "the server ended SCRAM without proving it knows the password".into(),
                        ));
                    }
                    return Ok(());
                }
                3 => {
                    if !self.cfg.allow_cleartext {
                        return Err(Error::CleartextRefused);
                    }
                    let p = self.cfg.password.clone();
                    self.send_password(&p)?;
                }
                5 => {
                    if !self.cfg.allow_md5 {
                        return Err(Error::Md5Refused);
                    }
                    let Some(salt) = body.get(..4) else {
                        return Err(self.proto_err("AuthenticationMD5Password"));
                    };
                    let p = md5_password(&self.cfg.user, &self.cfg.password, salt);
                    self.send_password(&p)?;
                }
                10 => {
                    // SASL: the mechanisms offered.
                    let mut mechs = Vec::new();
                    let mut r = Rd(body);
                    let mut bad = false;
                    while r.0.first().is_some_and(|&b| b != 0) {
                        match r.cstr() {
                            Some(m) => mechs.push(String::from_utf8_lossy(m).into_owned()),
                            None => {
                                bad = true;
                                break;
                            }
                        }
                    }
                    if bad {
                        return Err(self.proto_err("AuthenticationSASL"));
                    }
                    sc = Some(self.start_scram(&mechs)?);
                }
                11 => {
                    // SASLContinue
                    let Some(s) = sc.as_mut() else {
                        return Err(self.unexpected(t, "authentication"));
                    };
                    let body = body.to_vec();
                    let fin = s.server_first(&body)?;
                    let i = self.begin(b'p');
                    self.wbuf.extend_from_slice(&fin);
                    self.end(i)?;
                    self.flush()?;
                }
                12 => {
                    // SASLFinal
                    let Some(s) = sc.as_mut() else {
                        return Err(self.unexpected(t, "authentication"));
                    };
                    s.server_final(body)?;
                    self.bound = s.plus;
                }
                _ => {
                    return Err(Error::Other(format!(
                        "authentication method {code} is not supported"
                    )));
                }
            }
        }
    }

    fn send_password(&mut self, p: &str) -> Result<(), Error> {
        let i = self.begin(b'p');
        self.wbuf.extend_from_slice(p.as_bytes());
        self.wbuf.push(0);
        self.end(i)?;
        self.flush()
    }

    /// Picks SCRAM-SHA-256 or its -PLUS form and sends the client's first message.
    fn start_scram(&mut self, mechs: &[String]) -> Result<Scram, Error> {
        let plain = mechs.iter().any(|m| m == "SCRAM-SHA-256");
        let plus = mechs.iter().any(|m| m == "SCRAM-SHA-256-PLUS");
        let mode = self.cfg.channel_binding;
        let leaf = self
            .tls
            .as_ref()
            .map(|t| t.peer_certificates.first().cloned().unwrap_or_default());
        let mut sc = Scram::new(&self.cfg.password);
        let none = || Error::Other(format!("no SASL mechanism supported among {mechs:?}"));
        match &leaf {
            Some(leaf) if mode != ChannelBinding::Disable && plus => {
                match tls_server_end_point(leaf) {
                    Ok(cb) => {
                        sc.plus = true;
                        "p=tls-server-end-point,,".clone_into(&mut sc.gs2);
                        sc.cb_data = cb;
                    }
                    Err(e) if mode == ChannelBinding::Require => return Err(e),
                    Err(_) => "n,,".clone_into(&mut sc.gs2),
                }
            }
            _ if mode == ChannelBinding::Require => return Err(Error::ChannelBinding),
            // The client could bind and believes the server cannot: a server that did offer
            // -PLUS (stripped by a man in the middle) refuses.
            Some(_) if plain && mode != ChannelBinding::Disable => "y,,".clone_into(&mut sc.gs2),
            _ if plain => "n,,".clone_into(&mut sc.gs2),
            _ => return Err(none()),
        }
        if !plain && !sc.plus {
            return Err(none());
        }
        let mut nonce = [0u8; 18];
        akio_crypto::rand::fill_random(&mut nonce)
            .map_err(|e| Error::Other(format!("SCRAM's nonce: {e}")))?;
        let first = sc.client_first("", &STANDARD_NO_PAD.encode(nonce));
        let mech = if sc.plus {
            "SCRAM-SHA-256-PLUS"
        } else {
            "SCRAM-SHA-256"
        };
        let i = self.begin(b'p');
        self.wbuf.extend_from_slice(mech.as_bytes());
        self.wbuf.push(0);
        let n = u32::try_from(first.len()).unwrap_or(u32::MAX);
        self.wbuf.extend_from_slice(&n.to_be_bytes());
        self.wbuf.extend_from_slice(&first);
        self.end(i)?;
        self.flush()?;
        Ok(sc)
    }
}

/// The password an MD5 request is answered with: `md5` and the hex of
/// `md5(hex(md5(password + user)) + salt)`.
pub(super) fn md5_password(user: &str, password: &str, salt: &[u8]) -> String {
    let mut h = Md5::default();
    h.update(password.as_bytes());
    h.update(user.as_bytes());
    let inner = hex(h.finalize().as_ref());
    let mut h = Md5::default();
    h.update(inner.as_bytes());
    h.update(salt);
    format!("md5{}", hex(h.finalize().as_ref()))
}

/// Lower-case hex.
pub(super) fn hex(b: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len().saturating_mul(2));
    for &x in b {
        for d in [x >> 4, x & 15] {
            s.push(char::from(
                DIGITS.get(usize::from(d)).copied().unwrap_or(b'0'),
            ));
        }
    }
    s
}

/// RFC 5929's `tls-server-end-point` of the server's certificate (DER): its hash, with SHA-256
/// for MD5 and SHA-1 signatures.
fn tls_server_end_point(der: &[u8]) -> Result<Vec<u8>, Error> {
    let alg = akio_x509::Certificate::from_der(der.to_vec())
        .and_then(|c| c.signature_algorithm())
        .map_err(|e| {
            Error::Other(format!(
                "channel binding: no hash for the server's certificate: {e:?}"
            ))
        })?;
    end_point_hash(alg, der)
}

/// The channel binding's hash of `der`, signed with `alg`.
pub(super) fn end_point_hash(alg: SignatureAlgorithm, der: &[u8]) -> Result<Vec<u8>, Error> {
    use SignatureAlgorithm as A;
    match alg {
        A::RsaPkcs1Sha1
        | A::DsaSha1
        | A::RsaPkcs1Sha256
        | A::RsaPssSha256
        | A::EcdsaSha256
        | A::DsaSha256 => Ok(Sha256::digest(der).to_vec()),
        A::RsaPkcs1Sha384 | A::RsaPssSha384 | A::EcdsaSha384 => Ok(Sha384::digest(der).to_vec()),
        A::RsaPkcs1Sha512 | A::RsaPssSha512 | A::EcdsaSha512 => Ok(Sha512::digest(der).to_vec()),
        other => Err(Error::Other(format!(
            "channel binding: no hash for a certificate signed with {other:?}"
        ))),
    }
}

/// One SCRAM-SHA-256 exchange (RFC 5802, RFC 7677). The password is used as its bytes, without
/// SASLprep, as PostgreSQL itself does with a password SASLprep refuses; ASCII passwords are the
/// same either way.
#[derive(Debug, Default)]
pub(super) struct Scram {
    pub(super) password: String,
    pub(super) gs2: String,
    pub(super) cb_data: Vec<u8>,
    pub(super) plus: bool,
    nonce: String,
    first_bare: String,
    server_sig: Option<[u8; 32]>,
    pub(super) done: bool,
}

impl Scram {
    pub(super) fn new(password: &str) -> Scram {
        Scram {
            password: password.to_owned(),
            ..Scram::default()
        }
    }

    pub(super) fn client_first(&mut self, user: &str, nonce: &str) -> Vec<u8> {
        nonce.clone_into(&mut self.nonce);
        self.first_bare = format!("n={user},r={nonce}");
        format!("{}{}", self.gs2, self.first_bare).into_bytes()
    }

    /// Reads the server's first message and returns the client's final one.
    pub(super) fn server_first(&mut self, msg: &[u8]) -> Result<Vec<u8>, Error> {
        let msg = String::from_utf8_lossy(msg);
        let (mut nonce, mut salt, mut iter) = ("", "", 0i64);
        for attr in msg.split(',') {
            let (k, v) = attr.split_once('=').unwrap_or((attr, ""));
            match k {
                "r" => nonce = v,
                "s" => salt = v,
                "i" => iter = v.parse().unwrap_or(0),
                "e" => return Err(Error::Other(format!("SCRAM: {v}"))),
                _ => {}
            }
        }
        if !nonce.starts_with(&self.nonce) || nonce.len() == self.nonce.len() {
            return Err(Error::Other(
                "SCRAM: the server's nonce does not extend the client's".into(),
            ));
        }
        let iter = match u32::try_from(iter) {
            Ok(i) if (1..=MAX_SCRAM_ITERATIONS).contains(&i) => i,
            _ => {
                return Err(Error::Other(format!(
                    "SCRAM: {iter} iterations, outside 1..{MAX_SCRAM_ITERATIONS}"
                )));
            }
        };
        let salt = match STANDARD.decode(salt) {
            Ok(s) if !s.is_empty() => s,
            _ => return Err(Error::Other("SCRAM: a bad salt".into())),
        };
        let mut salted = [0u8; 32];
        akio_crypto::kdf::pbkdf2_hmac::<Sha256>(self.password.as_bytes(), &salt, iter, &mut salted);
        let client_key = Hmac::<Sha256>::mac(&salted, b"Client Key");
        let stored_key = Sha256::digest(&client_key);
        let mut cb = self.gs2.as_bytes().to_vec();
        cb.extend_from_slice(&self.cb_data);
        let final_no_proof = format!("c={},r={nonce}", STANDARD.encode(&cb));
        let auth_msg = format!("{},{msg},{final_no_proof}", self.first_bare);
        let sig = Hmac::<Sha256>::mac(&stored_key, auth_msg.as_bytes());
        let mut proof = client_key;
        for (p, s) in proof.iter_mut().zip(sig.iter()) {
            *p ^= s;
        }
        let server_key = Hmac::<Sha256>::mac(&salted, b"Server Key");
        self.server_sig = Some(Hmac::<Sha256>::mac(&server_key, auth_msg.as_bytes()));
        Ok(format!("{final_no_proof},p={}", STANDARD.encode(proof)).into_bytes())
    }

    /// Checks the server's signature.
    pub(super) fn server_final(&mut self, msg: &[u8]) -> Result<(), Error> {
        let m = String::from_utf8_lossy(msg);
        if let Some(e) = m.strip_prefix("e=") {
            return Err(Error::Other(format!("SCRAM: {e}")));
        }
        let Some(v) = m.strip_prefix("v=") else {
            return Err(Error::Other("SCRAM: a bad final message".into()));
        };
        let v = v.split_once(',').map_or(v, |(v, _)| v);
        let ok = match (STANDARD.decode(v), &self.server_sig) {
            (Ok(sig), Some(want)) => ct_eq(&sig, want),
            _ => false,
        };
        if !ok {
            return Err(Error::Other(
                "SCRAM: the server's signature is wrong".into(),
            ));
        }
        self.done = true;
        Ok(())
    }
}

/// `a == b` in time that does not depend on where they differ.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
