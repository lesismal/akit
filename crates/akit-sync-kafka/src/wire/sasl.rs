//! SASL (fit's `sasl.go`): PLAIN, and SCRAM-SHA-256 and SCRAM-SHA-512 (RFC 5802) without channel
//! binding, the server's signature checked.

use akio_crypto::base64::STANDARD;
use akio_crypto::hash::{Hash, Sha256, Sha512};
use akio_crypto::kdf::pbkdf2_hmac;
use akio_crypto::mac::Hmac;

use super::errors::Error;

/// PLAIN.
pub const SASL_PLAIN: &str = "PLAIN";
/// SCRAM-SHA-256.
pub const SASL_SCRAM_SHA256: &str = "SCRAM-SHA-256";
/// SCRAM-SHA-512.
pub const SASL_SCRAM_SHA512: &str = "SCRAM-SHA-512";

/// A SASL exchange: the client's message in, the server's answer out.
pub(crate) type Exchange<'a> = dyn FnMut(&[u8]) -> Result<Vec<u8>, Error> + 'a;

/// The most iterations a server may ask of the client.
const MAX_SCRAM_ITERATIONS: u32 = 1 << 20;

/// The client's authentication: a mechanism and its credentials. Over a connection without TLS,
/// PLAIN sends the password in the clear.
#[derive(Clone, PartialEq, Eq)]
pub struct Sasl {
    /// [`SASL_PLAIN`], [`SASL_SCRAM_SHA256`] or [`SASL_SCRAM_SHA512`].
    pub mechanism: String,
    /// The user.
    pub username: String,
    /// The password.
    pub password: String,
}

impl std::fmt::Debug for Sasl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sasl")
            .field("mechanism", &self.mechanism)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

/// Runs the mechanism's messages through `exchange`.
pub(crate) fn authenticate(s: &Sasl, exchange: &mut Exchange<'_>) -> Result<(), Error> {
    match s.mechanism.as_str() {
        SASL_PLAIN => {
            let mut m = vec![0u8];
            m.extend_from_slice(s.username.as_bytes());
            m.push(0);
            m.extend_from_slice(s.password.as_bytes());
            exchange(&m).map(|_| ())
        }
        SASL_SCRAM_SHA256 => scram::<Sha256>(&s.username, &s.password, "", exchange),
        SASL_SCRAM_SHA512 => scram::<Sha512>(&s.username, &s.password, "", exchange),
        m => Err(Error::Other(format!(
            "kafka: SASL mechanism {m:?} (PLAIN, SCRAM-SHA-256, SCRAM-SHA-512)"
        ))),
    }
}

fn mac<H: Hash>(key: &[u8], msg: &[u8]) -> Vec<u8> {
    Hmac::<H>::new(key).chain(msg).finalize().as_ref().to_vec()
}

/// The attributes of a SCRAM message: `k=v` pairs by their one-letter keys.
fn attrs(msg: &str) -> Vec<(char, &str)> {
    msg.split(',')
        .filter_map(|kv| {
            let mut cs = kv.chars();
            let k = cs.next()?;
            (cs.next() == Some('=')).then(|| (k, kv.get(2..).unwrap_or_default()))
        })
        .collect()
}

fn attr<'a>(a: &[(char, &'a str)], k: char) -> Option<&'a str> {
    a.iter().rev().find(|(c, _)| *c == k).map(|(_, v)| *v)
}

/// SCRAM: the client's first message, the proof from the server's salt and iterations, and the
/// server's signature checked. `nonce` is random when empty (the tests set it).
pub(crate) fn scram<H: Hash>(
    user: &str,
    password: &str,
    nonce: &str,
    exchange: &mut Exchange<'_>,
) -> Result<(), Error> {
    let nonce = if nonce.is_empty() {
        let mut b = [0u8; 24];
        akio_crypto::rand::fill_random(&mut b)
            .map_err(|e| Error::Other(format!("kafka: SCRAM: {e}")))?;
        akio_crypto::base64::STANDARD_NO_PAD.encode(b)
    } else {
        nonce.to_owned()
    };
    let first = format!(
        "n={},r={nonce}",
        user.replace('=', "=3D").replace(',', "=2C")
    );
    let sf = exchange(format!("n,,{first}").as_bytes())?;
    let server_first = String::from_utf8_lossy(&sf).into_owned();
    let a = attrs(&server_first);
    if let Some(m) = attr(&a, 'e') {
        return Err(Error::Other(format!("kafka: SCRAM: server: {m}")));
    }
    let malformed = || Error::Other("kafka: SCRAM: malformed server-first message".to_owned());
    let r = attr(&a, 'r').unwrap_or_default();
    let iter: u32 = attr(&a, 'i')
        .and_then(|i| i.parse().ok())
        .filter(|i| (1..=MAX_SCRAM_ITERATIONS).contains(i))
        .ok_or_else(malformed)?;
    if !r.starts_with(&nonce) || r.len() == nonce.len() {
        return Err(malformed());
    }
    let salt = STANDARD
        .decode(attr(&a, 's').unwrap_or_default())
        .map_err(|_| Error::Other("kafka: SCRAM: malformed salt".to_owned()))?;
    let mut salted = vec![0u8; H::OUTPUT_LEN];
    pbkdf2_hmac::<H>(password.as_bytes(), &salt, iter, &mut salted);
    let client_key = mac::<H>(&salted, b"Client Key");
    let stored_key = H::digest(&client_key);
    let fin = format!("c=biws,r={r}");
    let auth_message = format!("{first},{server_first},{fin}");
    let mut proof = mac::<H>(stored_key.as_ref(), auth_message.as_bytes());
    for (p, k) in proof.iter_mut().zip(&client_key) {
        *p ^= k;
    }
    let sfin = exchange(format!("{fin},p={}", STANDARD.encode(&proof)).as_bytes())?;
    let sfin = String::from_utf8_lossy(&sfin).into_owned();
    let fa = attrs(&sfin);
    if let Some(m) = attr(&fa, 'e') {
        return Err(Error::Other(format!("kafka: SCRAM: server: {m}")));
    }
    let v = STANDARD.decode(attr(&fa, 'v').unwrap_or_default());
    let want = mac::<H>(&mac::<H>(&salted, b"Server Key"), auth_message.as_bytes());
    match v {
        Ok(v) if akio_crypto::ct_eq(&v, &want) => Ok(()),
        _ => Err(Error::Other(
            "kafka: SCRAM: the server's signature does not match".to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// RFC 7677's SCRAM-SHA-256 exchange, as fit's test runs it.
    #[test]
    fn rfc7677() {
        let mut step = 0;
        let mut exchange = |msg: &[u8]| -> Result<Vec<u8>, Error> {
            step += 1;
            let msg = String::from_utf8_lossy(msg).into_owned();
            if step == 1 {
                assert_eq!(msg, "n,,n=user,r=rOprNGfwEbeRWgbNEkqO");
                return Ok(b"r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096".to_vec());
            }
            assert_eq!(
                msg,
                "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ="
            );
            Ok(b"v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=".to_vec())
        };
        scram::<Sha256>("user", "pencil", "rOprNGfwEbeRWgbNEkqO", &mut exchange).unwrap();
        // A bad signature, an error, a nonce the server did not extend.
        for (first, last, want) in [
            (
                "r=rOprNGfwEbeRWgbNEkqOx,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096",
                "v=AAAA",
                "signature",
            ),
            ("e=unknown-user", "", "server: unknown-user"),
            ("r=other,s=AA==,i=1", "", "malformed"),
            ("r=rOprNGfwEbeRWgbNEkqOx,s=AA==,i=0", "", "malformed"),
        ] {
            let mut n = 0;
            let mut ex = |_: &[u8]| -> Result<Vec<u8>, Error> {
                n += 1;
                Ok(if n == 1 { first } else { last }.as_bytes().to_vec())
            };
            let e = scram::<Sha256>("user", "pencil", "rOprNGfwEbeRWgbNEkqO", &mut ex).unwrap_err();
            assert!(e.to_string().contains(want), "{e}");
        }
    }
}
