//! SCRAM-SHA-256 (RFC 5802, RFC 7677) as MongoDB runs it over `saslStart` and `saslContinue`
//! (fit's `scram.go`), as a state machine: [`Scram`] makes the client's messages and checks the
//! server's; the round trips are the connection's. The password is used as given: SASLprep is
//! not applied, which changes nothing for printable ASCII.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use akio_crypto::base64::STANDARD;
use akio_crypto::hash::Sha256;
use akio_crypto::kdf::pbkdf2_hmac;
use akio_crypto::mac::Hmac;

use super::bson::{Raw, RawValue};
use super::encode::{Bson, D};
use super::errors::{Error, other};

/// The mechanism's name.
pub const MECHANISM: &str = "SCRAM-SHA-256";
/// The fewest iterations a server may ask for.
pub const MIN_ITERATIONS: u32 = 4096;
/// The most iterations a server may ask for, so that one cannot keep a client busy.
pub const MAX_ITERATIONS: u32 = 10_000_000;
/// The most salted passwords a [`SaltCache`] keeps.
const CACHE_SIZE: usize = 8;

/// The HMAC-SHA-256 of `msg` keyed by `key`.
fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    Hmac::<Sha256>::new(key).chain(msg).finalize()
}

/// Salted passwords, so that a pool's connections do not each run PBKDF2's thousands of
/// rounds; it holds at most eight, keyed by a hash of the password, the salt and the
/// iterations. One is kept per client.
#[derive(Default)]
pub struct SaltCache {
    m: Mutex<HashMap<[u8; 32], [u8; 32]>>,
}

impl fmt::Debug for SaltCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SaltCache")
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}

impl SaltCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> SaltCache {
        SaltCache::default()
    }

    /// How many salted passwords the cache holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.m.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Whether the cache holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The salted password of `password`, `salt` and `iter` iterations, from the cache or
    /// computed and kept; a full cache is emptied first.
    #[must_use]
    pub fn salted(&self, password: &str, salt: &[u8], iter: u32) -> [u8; 32] {
        let mut h = Sha256::default();
        h.update(format!("{iter}\0{}\0", salt.len()).as_bytes());
        h.update(salt);
        h.update(b"\0");
        h.update(password.as_bytes());
        let k = h.finalize();
        if let Some(v) = self
            .m
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&k)
        {
            return *v;
        }
        let v = salt_password(password, salt, iter);
        let mut m = self.m.lock().unwrap_or_else(PoisonError::into_inner);
        if m.len() >= CACHE_SIZE {
            m.clear();
        }
        m.insert(k, v);
        v
    }
}

/// PBKDF2-HMAC-SHA-256 of `password`.
fn salt_password(password: &str, salt: &[u8], iter: u32) -> [u8; 32] {
    let mut out = [0u8; 32];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, iter, &mut out);
    out
}

/// One SCRAM-SHA-256 conversation: [`Scram::client_first`], then [`Scram::client_final`] of the
/// server's first message, then [`Scram::verify`] of its final one.
pub struct Scram {
    user: String,
    password: String,
    nonce: String,
    client_first_bare: String,
    server_signature: Option<[u8; 32]>,
}

impl fmt::Debug for Scram {
    /// The conversation, its secrets left out.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scram")
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

/// The attributes of a SCRAM message, `k=v` separated by commas; a later one wins.
fn attrs(msg: &str) -> HashMap<u8, &str> {
    let mut m = HashMap::new();
    for p in msg.split(',') {
        if let [k, b'=', ..] = p.as_bytes()
            && let Some(v) = p.get(2..)
        {
            m.insert(*k, v);
        }
    }
    m
}

impl Scram {
    /// A conversation for `user` with `password`, its nonce 24 random bytes.
    ///
    /// # Errors
    ///
    /// The system's random generator failing.
    pub fn new(user: &str, password: &str) -> Result<Scram, Error> {
        let mut b = [0u8; 24];
        akio_crypto::rand::fill_random(&mut b)
            .map_err(|e| other(format!("SCRAM: a nonce: {e}")))?;
        Ok(Scram::with_nonce(user, password, &STANDARD.encode(b)))
    }

    /// A conversation with the nonce `nonce`, as a test vector has it.
    #[must_use]
    pub fn with_nonce(user: &str, password: &str, nonce: &str) -> Scram {
        Scram {
            user: user.to_owned(),
            password: password.to_owned(),
            nonce: nonce.to_owned(),
            client_first_bare: String::new(),
            server_signature: None,
        }
    }

    /// The client's first message.
    pub fn client_first(&mut self) -> String {
        let u = self.user.replace('=', "=3D").replace(',', "=2C");
        self.client_first_bare = format!("n={u},r={}", self.nonce);
        format!("n,,{}", self.client_first_bare)
    }

    /// Reads the server's first message and returns the client's final one. The salted
    /// password is taken from `cache` when it has it.
    ///
    /// # Errors
    ///
    /// The server's error; a nonce that does not extend the client's; a bad salt; iterations
    /// out of [`MIN_ITERATIONS`]..=[`MAX_ITERATIONS`].
    pub fn client_final(
        &mut self,
        server_first: &str,
        cache: Option<&SaltCache>,
    ) -> Result<String, Error> {
        let a = attrs(server_first);
        if let Some(e) = a.get(&b'e') {
            return Err(other(format!("SCRAM: the server says {e}")));
        }
        let nonce = a.get(&b'r').copied().unwrap_or_default();
        if !nonce.starts_with(&self.nonce) || nonce.len() == self.nonce.len() {
            return Err(other("SCRAM: the server's nonce does not extend ours"));
        }
        let salt = a
            .get(&b's')
            .and_then(|s| STANDARD.decode(s).ok())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| other("SCRAM: a bad salt"))?;
        let iter64 = a.get(&b'i').copied().unwrap_or_default();
        let iter = iter64
            .parse::<u32>()
            .ok()
            .filter(|i| (MIN_ITERATIONS..=MAX_ITERATIONS).contains(i))
            .ok_or_else(|| other(format!("SCRAM: {iter64:?} iterations")))?;
        let salted = match cache {
            Some(c) => c.salted(&self.password, &salt, iter),
            None => salt_password(&self.password, &salt, iter),
        };
        let client_key = hmac(&salted, b"Client Key");
        let stored_key = Sha256::digest(&client_key);
        let without_proof = format!("c=biws,r={nonce}");
        let auth_message = format!("{},{server_first},{without_proof}", self.client_first_bare);
        let mut proof = hmac(&stored_key, auth_message.as_bytes());
        for (p, k) in proof.iter_mut().zip(client_key) {
            *p ^= k;
        }
        self.server_signature = Some(hmac(&hmac(&salted, b"Server Key"), auth_message.as_bytes()));
        Ok(format!("{without_proof},p={}", STANDARD.encode(proof)))
    }

    /// Checks the server's final message.
    ///
    /// # Errors
    ///
    /// The server's error, or a signature that does not match: the server does not know the
    /// password.
    pub fn verify(&self, server_final: &str) -> Result<(), Error> {
        let a = attrs(server_final);
        if let Some(e) = a.get(&b'e') {
            return Err(other(format!("SCRAM: the server says {e}")));
        }
        let v = STANDARD
            .decode(a.get(&b'v').copied().unwrap_or_default())
            .unwrap_or_default();
        match &self.server_signature {
            Some(sig) if akio_crypto::ct_eq(&v, sig) => Ok(()),
            _ => Err(other(
                "SCRAM: the server's signature does not match: it does not know the password",
            )),
        }
    }
}

/// The `saslStart` command of the client's first message.
#[must_use]
pub fn sasl_start(payload: &str) -> D {
    let mut options = D::new();
    options.push("skipEmptyExchange", true);
    let mut d = D::new();
    d.push("saslStart", 1);
    d.push("mechanism", MECHANISM);
    d.push("payload", payload.as_bytes());
    d.push("autoAuthorize", 1);
    d.push("options", options);
    d
}

/// A `saslContinue` command of the conversation `conversation` (the `conversationId` of the
/// server's answer, null when it gave none) with `payload`.
#[must_use]
pub fn sasl_continue(conversation: Option<RawValue<'_>>, payload: &[u8]) -> D {
    let conv = conversation.map_or(Bson::Null, |v| Bson::RawValue(v.typ, v.data.to_vec()));
    let mut d = D::new();
    d.push("saslContinue", 1);
    d.push("conversationId", conv);
    d.push("payload", payload);
    d
}

/// The payload of a server's SASL answer, as text; empty when it has none.
#[must_use]
pub fn sasl_payload(reply: Raw<'_>) -> String {
    reply
        .lookup("payload")
        .and_then(RawValue::binary)
        .map(|(_, data)| String::from_utf8_lossy(data).into_owned())
        .unwrap_or_default()
}
