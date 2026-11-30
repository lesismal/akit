//! Kerberos's encryption (fit's `crypto.go`): AES in CTS mode with HMAC-SHA1-96 (RFC 3961,
//! RFC 3962), what MIT's and Active Directory's KDCs use by default, on akio-crypto's AES,
//! HMAC-SHA1 and PBKDF2. RC4 and DES, broken, are not spoken.

use std::fmt;

use akio_crypto::aes::Aes;
use akio_crypto::hash::Sha1;
use akio_crypto::kdf::pbkdf2_hmac;
use akio_crypto::mac::Hmac;

use super::Error;

/// aes128-cts-hmac-sha1-96.
pub const ETYPE_AES128: i32 = 17;
/// aes256-cts-hmac-sha1-96.
pub const ETYPE_AES256: i32 = 18;

/// The checksum types of the encryption types: hmac-sha1-96-aes128 and -aes256.
const CKSUM_AES128: i32 = 15;
const CKSUM_AES256: i32 = 16;

/// PBKDF2's count when the KDC's s2kparams give none.
pub(super) const DEFAULT_ITERATIONS: u32 = 4096;
/// The most string-to-key iterations a KDC (or what poses as one) may ask for, which would
/// otherwise hold the client for as long as it likes.
pub(super) const MAX_ITERATIONS: u32 = 1 << 20;

/// AES's block.
const BS: usize = 16;
/// The length of HMAC-SHA1-96.
const MAC_LEN: usize = 12;

/// The error of a key or message of an encryption type the client does not speak.
pub(super) const ERR_ETYPE: &str =
    "krb5: an encryption type other than aes128-cts-hmac-sha1-96 and aes256-cts-hmac-sha1-96";

/// An encryption key of an encryption type.
#[derive(Clone, PartialEq, Eq)]
pub struct Key {
    /// Its encryption type.
    pub etype: i32,
    /// Its bytes.
    pub value: Vec<u8>,
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Key")
            .field("etype", &self.etype)
            .finish_non_exhaustive()
    }
}

/// An encryption type's key length, 0 for one not spoken.
pub(super) fn key_size(etype: i32) -> usize {
    match etype {
        ETYPE_AES128 => 16,
        ETYPE_AES256 => 32,
        _ => 0,
    }
}

/// The checksum type of an encryption type.
pub(super) fn checksum_type(etype: i32) -> i32 {
    if etype == ETYPE_AES128 {
        CKSUM_AES128
    } else {
        CKSUM_AES256
    }
}

/// A key from a password and its salt (RFC 3962): PBKDF2-HMAC-SHA1 of `iterations` (4096 when
/// 0), then DK with "kerberos".
///
/// # Errors
///
/// An encryption type not spoken, or more iterations than 2^20.
pub fn string_to_key(
    etype: i32,
    password: &str,
    salt: &str,
    iterations: u32,
) -> Result<Key, Error> {
    let n = key_size(etype);
    if n == 0 {
        return Err(Error::msg(ERR_ETYPE));
    }
    let iterations = if iterations == 0 {
        DEFAULT_ITERATIONS
    } else {
        iterations
    };
    if iterations > MAX_ITERATIONS {
        return Err(Error::msg(format!(
            "krb5: the KDC asks for {iterations} string-to-key iterations, more than {MAX_ITERATIONS}"
        )));
    }
    let mut tkey = vec![0; n];
    pbkdf2_hmac::<Sha1>(password.as_bytes(), salt.as_bytes(), iterations, &mut tkey);
    Ok(Key {
        etype,
        value: derive(&tkey, b"kerberos")?,
    })
}

/// `input` folded to `n` bytes (RFC 3961's n-fold): copies of it, each rotated 13 bits right of
/// the one before, to the least common multiple of the lengths, added in ones' complement in
/// `n`-byte pieces. The inputs are the client's constants, never a peer's.
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub(super) fn nfold(input: &[u8], n: usize) -> Vec<u8> {
    let k = input.len();
    if k == 0 || n == 0 {
        return vec![0; n];
    }
    let lcm = n / gcd(n, k) * k;
    let mut big = vec![0u8; lcm];
    for (i, chunk) in big.chunks_exact_mut(k).enumerate() {
        rotate_right(chunk, input, 13 * i);
    }
    // The pieces' bytes summed column by column, then the carries moved up from the last
    // byte, the one out of the first wrapping round to the last.
    let mut sum = vec![0usize; n];
    for piece in big.chunks_exact(n) {
        for (s, &b) in sum.iter_mut().zip(piece) {
            *s += usize::from(b);
        }
    }
    loop {
        let mut carry = 0;
        for s in sum.iter_mut().rev() {
            *s += carry;
            carry = *s >> 8;
            *s &= 0xff;
        }
        if carry == 0 {
            break;
        }
        sum[n - 1] += carry;
    }
    sum.iter().map(|&s| s.to_le_bytes()[0]).collect()
}

#[allow(clippy::arithmetic_side_effects)]
fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// `input`, as a bit string rotated `r` bits right, written to `out` (of its length).
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
fn rotate_right(out: &mut [u8], input: &[u8], r: usize) {
    let bits = input.len() * 8;
    let r = r % bits;
    out.fill(0);
    for i in 0..bits {
        let src = (i + bits - r) % bits;
        if input[src / 8] & (0x80 >> (src % 8)) != 0 {
            out[i / 8] |= 0x80 >> (i % 8);
        }
    }
}

fn aes(key: &[u8]) -> Result<Aes, Error> {
    Aes::new(key).map_err(|e| Error::msg(format!("krb5: an AES key of {} bytes: {e}", key.len())))
}

/// DK(key, constant) of RFC 3961 for AES: the n-fold of the constant to a block, encrypted
/// again and again to the key's length; random-to-key is the identity.
pub(super) fn derive(key: &[u8], constant: &[u8]) -> Result<Vec<u8>, Error> {
    let b = aes(key)?;
    let mut block = [0u8; BS];
    block.copy_from_slice(&nfold(constant, BS));
    let mut out = Vec::with_capacity(key.len().saturating_add(BS));
    while out.len() < key.len() {
        b.encrypt_block(&mut block);
        out.extend_from_slice(&block);
    }
    out.truncate(key.len());
    Ok(out)
}

/// A key usage's key: `kind` 0x99 checksums, 0xaa encryption, 0x55 integrity.
fn usage_key(k: &Key, usage: u32, kind: u8) -> Result<Vec<u8>, Error> {
    let mut c = usage.to_be_bytes().to_vec();
    c.push(kind);
    derive(&k.value, &c)
}

/// AES in CBC mode with ciphertext stealing, IV zero, as Kerberos uses it: the last two blocks
/// swapped, the last one cut short.
pub(super) fn cts_encrypt(key: &[u8], plain: &[u8]) -> Result<Vec<u8>, Error> {
    let b = aes(key)?;
    if plain.len() < BS {
        return Err(Error::msg("krb5: less than a block to encrypt"));
    }
    let mut out = plain.to_vec();
    let rem = plain.len() % BS;
    if rem != 0 {
        out.resize(plain.len().saturating_add(BS.saturating_sub(rem)), 0);
    }
    b.encrypt_cbc(&mut [0; BS], &mut out)
        .map_err(|e| Error::msg(format!("krb5: {e}")))?;
    if plain.len() == BS {
        return Ok(out);
    }
    // Swap the last two blocks; the last is cut to the plaintext's tail.
    let n = out.len();
    let (head, tail) = out.split_at(n.saturating_sub(2 * BS));
    let (cn1, cn) = tail.split_at(BS);
    let last = plain.len().saturating_sub(n.saturating_sub(BS));
    let mut res = Vec::with_capacity(plain.len());
    res.extend_from_slice(head);
    res.extend_from_slice(cn);
    res.extend_from_slice(cn1.get(..last).unwrap_or(cn1));
    Ok(res)
}

/// Undoes [`cts_encrypt`].
pub(super) fn cts_decrypt(key: &[u8], ct: &[u8]) -> Result<Vec<u8>, Error> {
    let b = aes(key)?;
    if ct.len() < BS {
        return Err(Error::msg("krb5: a ciphertext shorter than a block"));
    }
    if ct.len() == BS {
        let mut out = ct.to_vec();
        b.decrypt_cbc(&mut [0; BS], &mut out)
            .map_err(|e| Error::msg(format!("krb5: {e}")))?;
        return Ok(out);
    }
    // The blocks: those before the last two, cn1 the second to last as sent (the CBC
    // ciphertext's last), cn the last, cut short to `last` bytes (1 to 16).
    let nb = ct.len().div_ceil(BS);
    let split = nb.saturating_sub(2).saturating_mul(BS);
    let (head, tail) = ct.split_at(split);
    let (cn1, cn) = tail.split_at(BS);
    let last = cn.len();
    // Decrypting cn1 gives the last plaintext block XOR the CBC ciphertext's second to last
    // block, whose tail is cn's missing part.
    let mut d = [0u8; BS];
    d.copy_from_slice(cn1);
    b.decrypt_block(&mut d);
    let mut cbc = Vec::with_capacity(split.saturating_add(2 * BS));
    cbc.extend_from_slice(head);
    cbc.extend_from_slice(cn);
    cbc.extend_from_slice(d.get(last..).unwrap_or_default());
    cbc.extend_from_slice(cn1);
    b.decrypt_cbc(&mut [0; BS], &mut cbc)
        .map_err(|e| Error::msg(format!("krb5: {e}")))?;
    cbc.truncate(ct.len());
    Ok(cbc)
}

/// HMAC-SHA1 of `data` with `key`, cut to 96 bits.
fn mac96(key: &[u8], data: &[u8]) -> [u8; MAC_LEN] {
    let full = Hmac::<Sha1>::mac(key, data);
    let mut out = [0u8; MAC_LEN];
    out.copy_from_slice(full.get(..MAC_LEN).unwrap_or(&[0; MAC_LEN]));
    out
}

/// `a == b` in time independent of where they differ.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `plain` encrypted with a key usage: a random confounder before it, AES-CTS with the usage's
/// encryption key, and HMAC-SHA1-96 with its integrity key after.
pub(super) fn encrypt(k: &Key, usage: u32, plain: &[u8]) -> Result<Vec<u8>, Error> {
    if key_size(k.etype) == 0 {
        return Err(Error::msg(ERR_ETYPE));
    }
    let ke = usage_key(k, usage, 0xaa)?;
    let ki = usage_key(k, usage, 0x55)?;
    let mut data = vec![0u8; BS];
    akio_crypto::rand::fill_random(&mut data)
        .map_err(|e| Error::msg(format!("krb5: no random bytes: {e}")))?;
    data.extend_from_slice(plain);
    let mut ct = cts_encrypt(&ke, &data)?;
    ct.extend_from_slice(&mac96(&ki, &data));
    Ok(ct)
}

/// Undoes [`encrypt`], checking the HMAC.
pub(super) fn decrypt(k: &Key, usage: u32, ct: &[u8]) -> Result<Vec<u8>, Error> {
    if key_size(k.etype) == 0 {
        return Err(Error::msg(ERR_ETYPE));
    }
    if ct.len() < BS.saturating_add(MAC_LEN) {
        return Err(Error::msg("krb5: a ciphertext too short"));
    }
    let ke = usage_key(k, usage, 0xaa)?;
    let ki = usage_key(k, usage, 0x55)?;
    let (body, mac) = ct.split_at(ct.len().saturating_sub(MAC_LEN));
    let data = cts_decrypt(&ke, body)?;
    if !ct_eq(&mac96(&ki, &data), mac) {
        return Err(Error::msg(format!(
            "krb5: the integrity check of a message of key usage {usage} failed (a wrong key or password?)"
        )));
    }
    Ok(data.get(BS..).unwrap_or_default().to_vec())
}

/// The hmac-sha1-96 checksum of `data` with a key usage.
pub(super) fn checksum(k: &Key, usage: u32, data: &[u8]) -> Result<Vec<u8>, Error> {
    if key_size(k.etype) == 0 {
        return Err(Error::msg(ERR_ETYPE));
    }
    let kc = usage_key(k, usage, 0x99)?;
    Ok(mac96(&kc, data).to_vec())
}
