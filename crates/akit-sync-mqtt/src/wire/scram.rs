//! MQTT 5's enhanced authentication (fit's `scram.go`): an [`Authenticator`] names its method in
//! CONNECT with its first data, the server and the client trade AUTH packets, and the server's
//! success (CONNACK, or AUTH when re-authenticating) carries its last; [`scram`] is SCRAM-SHA-1,
//! SCRAM-SHA-256 and SCRAM-SHA-512 (RFC 5802, 7677) without channel binding.

use std::fmt;

use akio_crypto::base64::{STANDARD, STANDARD_NO_PAD};
use akio_crypto::hash::{Hash, Sha1, Sha256, Sha512};
use akio_crypto::kdf::pbkdf2_hmac;
use akio_crypto::mac::Hmac;

use super::Error;

/// An exchange begun: its state, and the data the client's packet carries.
pub type Started = (Box<dyn AuthExchange>, Option<Vec<u8>>);

/// A method of MQTT 5's enhanced authentication.
pub trait Authenticator: Send + Sync + fmt::Debug {
    /// The method's name, as `SCRAM-SHA-256`.
    fn method(&self) -> &str;

    /// Begins an exchange: its state, and the data CONNECT, or the AUTH that re-authenticates,
    /// carries (none when `None`).
    ///
    /// # Errors
    ///
    /// Why it cannot begin.
    fn start(&self) -> Result<Started, Error>;
}

/// One exchange of an [`Authenticator`].
pub trait AuthExchange: Send + fmt::Debug {
    /// Answers the data of the server's AUTH, continue authentication, with the client's.
    ///
    /// # Errors
    ///
    /// What the server sent that the method refuses.
    fn next(&mut self, data: &[u8]) -> Result<Vec<u8>, Error>;

    /// Takes the data of the server's success, and checks it.
    ///
    /// # Errors
    ///
    /// The server's success that the method refuses.
    fn done(&mut self, data: &[u8]) -> Result<(), Error>;
}

/// `SCRAM-SHA-1`.
pub const SCRAM_SHA1: &str = "SCRAM-SHA-1";
/// `SCRAM-SHA-256`.
pub const SCRAM_SHA256: &str = "SCRAM-SHA-256";
/// `SCRAM-SHA-512`.
pub const SCRAM_SHA512: &str = "SCRAM-SHA-512";

/// The most iterations a server may ask for, so that a hostile one cannot hold the client long.
const MAX_SCRAM_ITERATIONS: u32 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Algo {
    Sha1,
    Sha256,
    Sha512,
}

/// The SCRAM method of a user and password.
#[derive(Clone)]
pub struct Scram {
    method: &'static str,
    algo: Algo,
    user: String,
    password: String,
    /// The nonce, set by the tests; random when empty.
    nonce: String,
}

impl fmt::Debug for Scram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scram")
            .field("method", &self.method)
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

/// The SCRAM method `method` ([`SCRAM_SHA1`], [`SCRAM_SHA256`] or [`SCRAM_SHA512`]) for `user`
/// and `password` (fit's `NewSCRAM`). The password is used as it is, not normalized by
/// SASLprep: a password of ASCII is the same either way.
///
/// # Errors
///
/// A method not one of the three, or no user name.
pub fn scram(method: &str, user: &str, password: &str) -> Result<Scram, Error> {
    let (method, algo) = match method {
        SCRAM_SHA1 => (SCRAM_SHA1, Algo::Sha1),
        SCRAM_SHA256 => (SCRAM_SHA256, Algo::Sha256),
        SCRAM_SHA512 => (SCRAM_SHA512, Algo::Sha512),
        _ => {
            return Err(Error::other(format!(
                "mqtt: {method:?} is not a SCRAM method: SCRAM-SHA-1, SCRAM-SHA-256 or SCRAM-SHA-512"
            )));
        }
    };
    if user.is_empty() {
        return Err(Error::other("mqtt: SCRAM needs a user name"));
    }
    Ok(Scram {
        method,
        algo,
        user: user.to_owned(),
        password: password.to_owned(),
        nonce: String::new(),
    })
}

impl Scram {
    #[cfg(test)]
    pub(crate) fn with_nonce(mut self, nonce: &str) -> Scram {
        nonce.clone_into(&mut self.nonce);
        self
    }
}

fn nonce() -> Result<String, Error> {
    let mut b = [0u8; 18];
    akio_crypto::rand::fill_random(&mut b).map_err(|e| scram_err(e.to_string()))?;
    Ok(STANDARD_NO_PAD.encode(b))
}

impl Authenticator for Scram {
    fn method(&self) -> &str {
        self.method
    }

    fn start(&self) -> Result<Started, Error> {
        let name = self.user.replace('=', "=3D").replace(',', "=2C");
        let nonce = if self.nonce.is_empty() {
            nonce()?
        } else {
            self.nonce.clone()
        };
        let first = format!("n={name},r={nonce}");
        let data = format!("n,,{first}").into_bytes();
        Ok((
            Box::new(Exchange {
                algo: self.algo,
                password: self.password.clone(),
                nonce,
                first,
                server_sig: None,
            }),
            Some(data),
        ))
    }
}

struct Exchange {
    algo: Algo,
    password: String,
    nonce: String,
    first: String,
    /// The server's signature to expect, once the client's final message is sent.
    server_sig: Option<Vec<u8>>,
}

impl fmt::Debug for Exchange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Exchange")
            .field("algo", &self.algo)
            .finish_non_exhaustive()
    }
}

fn mac<H: Hash>(key: &[u8], msg: &[u8]) -> Vec<u8> {
    Hmac::<H>::new(key).chain(msg).finalize().as_ref().to_vec()
}

/// The keys of a password: the salted password's client key, stored key and server key.
fn keys<H: Hash>(password: &str, salt: &[u8], iter: u32) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut salted = vec![0u8; H::OUTPUT_LEN];
    pbkdf2_hmac::<H>(password.as_bytes(), salt, iter, &mut salted);
    let client = mac::<H>(&salted, b"Client Key");
    let stored = H::digest(&client).as_ref().to_vec();
    let server = mac::<H>(&salted, b"Server Key");
    (client, stored, server)
}

impl Exchange {
    fn keys(&self, salt: &[u8], iter: u32) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        match self.algo {
            Algo::Sha1 => keys::<Sha1>(&self.password, salt, iter),
            Algo::Sha256 => keys::<Sha256>(&self.password, salt, iter),
            Algo::Sha512 => keys::<Sha512>(&self.password, salt, iter),
        }
    }

    fn hmac(&self, key: &[u8], msg: &str) -> Vec<u8> {
        match self.algo {
            Algo::Sha1 => mac::<Sha1>(key, msg.as_bytes()),
            Algo::Sha256 => mac::<Sha256>(key, msg.as_bytes()),
            Algo::Sha512 => mac::<Sha512>(key, msg.as_bytes()),
        }
    }
}

fn scram_err(s: impl AsRef<str>) -> Error {
    Error::Scram(format!("mqtt: SCRAM: {}", s.as_ref()))
}

impl AuthExchange for Exchange {
    /// Answers the server's first message with the client's final one.
    fn next(&mut self, data: &[u8]) -> Result<Vec<u8>, Error> {
        if self.server_sig.is_some() {
            return Err(scram_err(
                "the server continued after the client's final message",
            ));
        }
        let msg = String::from_utf8_lossy(data).into_owned();
        let mut attrs: Vec<(u8, &str)> = Vec::new();
        for a in msg.split(',') {
            let b = a.as_bytes();
            if b.len() < 2 || b.get(1) != Some(&b'=') {
                return Err(scram_err("a malformed server-first-message"));
            }
            let k = b.first().copied().unwrap_or(0);
            if !attrs.iter().any(|(c, _)| *c == k) {
                attrs.push((k, a.get(2..).unwrap_or_default()));
            }
        }
        let get = |k: u8| attrs.iter().find(|(c, _)| *c == k).map(|(_, v)| *v);
        if let Some(e) = get(b'e') {
            return Err(scram_err(format!("the server refused: {e}")));
        }
        if get(b'm').is_some() {
            return Err(scram_err("the server asks for an extension"));
        }
        let nonce = get(b'r').unwrap_or_default();
        let salt = STANDARD.decode(get(b's').unwrap_or_default());
        let iter = get(b'i').unwrap_or_default();
        if !nonce.starts_with(&self.nonce) || nonce.len() == self.nonce.len() {
            return Err(scram_err("the server's nonce does not extend the client's"));
        }
        let salt = match salt {
            Ok(s) if !s.is_empty() => s,
            _ => return Err(scram_err("no salt, or not base64")),
        };
        let n = match iter.parse::<u32>() {
            Ok(n) if (1..=MAX_SCRAM_ITERATIONS).contains(&n) => n,
            _ => return Err(scram_err(format!("an iteration count of {iter:?}"))),
        };
        let (client_key, stored, server_key) = self.keys(&salt, n);
        let fin = format!("c=biws,r={nonce}");
        let auth = format!("{},{msg},{fin}", self.first);
        let mut proof = self.hmac(&stored, &auth);
        for (p, k) in proof.iter_mut().zip(&client_key) {
            *p ^= k;
        }
        self.server_sig = Some(self.hmac(&server_key, &auth));
        Ok(format!("{fin},p={}", STANDARD.encode(&proof)).into_bytes())
    }

    /// Checks the server's final message, its signature.
    fn done(&mut self, data: &[u8]) -> Result<(), Error> {
        let msg = String::from_utf8_lossy(data).into_owned();
        let Some(want) = &self.server_sig else {
            return Err(scram_err(
                "the server ended the exchange before the client's proof",
            ));
        };
        if let Some(e) = msg.strip_prefix("e=") {
            return Err(scram_err(format!("the server refused: {e}")));
        }
        let Some(v) = msg.strip_prefix("v=") else {
            return Err(scram_err("no server signature"));
        };
        let v = v.split(',').next().unwrap_or_default();
        match STANDARD.decode(v) {
            Ok(sig) if akio_crypto::ct_eq(&sig, want) => Ok(()),
            _ => Err(scram_err(
                "the server's signature is wrong: it does not know the password",
            )),
        }
    }
}
