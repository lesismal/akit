//! NKeys (fit's `nkeys.go`): Ed25519 keys written in base32 with a prefix byte saying what the key
//! is, and a CRC-16 (XMODEM) after it, little-endian.

use akio_crypto::base64::URL_SAFE_NO_PAD;
use akio_crypto::ed25519::SigningKey;

/// A seed's prefix byte, `S`.
const PREFIX_SEED: u8 = 18 << 3;
/// A user's prefix byte, `U`.
const PREFIX_USER: u8 = 20 << 3;

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Base32 (RFC 4648), without padding.
fn b32_encode(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().saturating_mul(8).div_ceil(5));
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &x in b {
        acc = (acc << 8) | u32::from(x);
        bits = bits.saturating_add(8);
        while bits >= 5 {
            bits = bits.saturating_sub(5);
            let i = usize::try_from((acc >> bits) & 31).unwrap_or(0);
            out.push(char::from(*B32.get(i).unwrap_or(&b'A')));
        }
    }
    if bits > 0 {
        let i = usize::try_from((acc << (5u32.saturating_sub(bits))) & 31).unwrap_or(0);
        out.push(char::from(*B32.get(i).unwrap_or(&b'A')));
    }
    out
}

/// Base32 without padding, or `None` for a character outside the alphabet or bits left over.
fn b32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len().saturating_mul(5) / 8);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for c in s.bytes() {
        let v = u32::try_from(B32.iter().position(|&x| x == c)?).ok()?;
        acc = ((acc << 5) | v) & 0xffff;
        bits = bits.saturating_add(5);
        if bits >= 8 {
            bits = bits.saturating_sub(8);
            out.push(u8::try_from((acc >> bits) & 0xff).ok()?);
        }
    }
    (bits < 5 && acc.trailing_zeros() >= bits).then_some(out)
}

/// CRC-16/XMODEM, as NKeys check themselves.
fn crc16(b: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &c in b {
        crc ^= u16::from(c) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// An NKey: the private key of a seed, and its public key as the server knows it.
#[derive(Clone)]
pub struct KeyPair {
    key: SigningKey,
    public: String,
}

impl std::fmt::Debug for KeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyPair")
            .field("public", &self.public)
            .finish_non_exhaustive()
    }
}

fn encode_key(kind: u8, key: &[u8]) -> String {
    let mut raw = Vec::with_capacity(key.len().saturating_add(3));
    raw.push(kind);
    raw.extend_from_slice(key);
    let crc = crc16(&raw);
    raw.extend_from_slice(&crc.to_le_bytes());
    b32_encode(&raw)
}

impl KeyPair {
    /// Reads an NKey seed, as nsc writes it (`SU...` for a user): base32 of two prefix bytes,
    /// the 32-byte Ed25519 seed and the CRC.
    ///
    /// # Errors
    ///
    /// Not base32 of 36 bytes, a wrong checksum, or not a seed.
    pub fn parse_seed(seed: &str) -> Result<KeyPair, String> {
        let raw = b32_decode(seed.trim())
            .filter(|r| r.len() == 36)
            .ok_or_else(|| "nats: the nkey seed is not base32 of 36 bytes".to_owned())?;
        let (body, sum) = raw.split_at(34);
        if crc16(body).to_le_bytes() != sum {
            return Err("nats: the nkey seed's checksum is wrong".to_owned());
        }
        let (Some(&b0), Some(&b1)) = (raw.first(), raw.get(1)) else {
            return Err("nats: the nkey seed is not base32 of 36 bytes".to_owned());
        };
        if b0 & 0xf8 != PREFIX_SEED {
            return Err("nats: the nkey is not a seed".to_owned());
        }
        let kind = ((b0 & 7) << 5) | ((b1 & 0xf8) >> 3);
        let mut s = [0u8; 32];
        s.copy_from_slice(body.get(2..34).unwrap_or(&[0; 32]));
        let key = SigningKey::from_seed(&s);
        let public = encode_key(kind, key.verifying_key().as_bytes());
        Ok(KeyPair { key, public })
    }

    /// The key's public key, `U...` for a user.
    #[must_use]
    pub fn public(&self) -> &str {
        &self.public
    }

    /// Signs the server's nonce: base64url without padding, as CONNECT's `sig` is written.
    #[must_use]
    pub fn sign(&self, nonce: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(self.key.sign(nonce))
    }
}

/// An Ed25519 seed written as a user's NKey seed, the inverse of [`KeyPair::parse_seed`]: for
/// tests and tools.
#[must_use]
pub fn seed_of(seed: &[u8; 32]) -> String {
    let mut raw = vec![PREFIX_SEED | (PREFIX_USER >> 5), (PREFIX_USER & 31) << 3];
    raw.extend_from_slice(seed);
    let crc = crc16(&raw);
    raw.extend_from_slice(&crc.to_le_bytes());
    b32_encode(&raw)
}

/// A creds file, as nsc writes it: the user's JWT and NKey seed, each between a BEGIN and an
/// END line.
///
/// # Errors
///
/// The file holds no JWT or no seed.
pub fn parse_creds(data: &str) -> Result<(String, String), String> {
    Ok((creds_block(data, "JWT")?, creds_block(data, "SEED")?))
}

/// The first line after the BEGIN line naming `what`.
fn creds_block(data: &str, what: &str) -> Result<String, String> {
    let lines: Vec<&str> = data.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        let l = l.trim();
        if !l.starts_with("-----BEGIN") || !l.contains(what) {
            continue;
        }
        for v in lines.iter().skip(i.saturating_add(1)) {
            let v = v.trim();
            if v.is_empty() {
                continue;
            }
            if v.starts_with("--") {
                break;
            }
            return Ok(v.to_owned());
        }
    }
    Err(format!(
        "nats: the creds hold no {}",
        what.to_ascii_lowercase()
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn seeds_and_signatures() {
        let seed = seed_of(&[7; 32]);
        assert!(seed.starts_with("SU"), "{seed}");
        let k = KeyPair::parse_seed(&format!(" {seed}\n")).unwrap();
        assert!(
            k.public().starts_with('U') && k.public().len() == 56,
            "{}",
            k.public()
        );
        let sig = k.sign(b"nonce");
        let raw = URL_SAFE_NO_PAD.decode(&sig).unwrap();
        SigningKey::from_seed(&[7; 32])
            .verifying_key()
            .verify(b"nonce", &raw)
            .unwrap();
        // A wrong checksum, not base32, not a seed (a public key).
        let mut bad = seed.clone().into_bytes();
        let last = bad.len() - 1;
        bad[last] = if bad[last] == b'A' { b'B' } else { b'A' };
        assert!(KeyPair::parse_seed(&String::from_utf8(bad).unwrap()).is_err());
        assert!(KeyPair::parse_seed("not!base32").is_err());
        assert!(KeyPair::parse_seed(k.public()).is_err());
        // Base32 both ways.
        for b in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            assert_eq!(b32_decode(&b32_encode(b)).unwrap(), b);
        }
        assert_eq!(b32_encode(b"foobar"), "MZXW6YTBOI");
        assert_eq!(crc16(b"123456789"), 0x31c3);
    }

    #[test]
    fn creds() {
        let f = "-----BEGIN NATS USER JWT-----\neyJ0.a.b\n------END NATS USER JWT------\n\n************************* IMPORTANT *************************\n\n-----BEGIN USER NKEY SEED-----\nSUAAA\n------END USER NKEY SEED------\n";
        assert_eq!(
            parse_creds(f).unwrap(),
            ("eyJ0.a.b".to_owned(), "SUAAA".to_owned())
        );
        assert!(parse_creds("-----BEGIN NATS USER JWT-----\nj\n").is_err());
        assert!(parse_creds("-----BEGIN USER NKEY SEED-----\n------END\n").is_err());
    }
}
