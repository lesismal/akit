//! The handshake: the server's greeting, TLS, the handshake response, and the password
//! plugins' exchanges until the server's OK or ERR.

use akio::tls::BlockingTls;
use akio_crypto::hash::{Sha1, Sha256};
use akio_crypto::{pem, pkey, rsa};

use super::packet::{Rd, append_len_enc_bytes};
use super::{Conn, Error, Transport};

// Capability flags.
pub(crate) const CAP_LONG_PASSWORD: u32 = 1 << 0;
pub(crate) const CAP_LONG_FLAG: u32 = 1 << 2;
pub(crate) const CAP_CONNECT_WITH_DB: u32 = 1 << 3;
pub(crate) const CAP_PROTOCOL41: u32 = 1 << 9;
pub(crate) const CAP_SSL: u32 = 1 << 11;
pub(crate) const CAP_TRANSACTIONS: u32 = 1 << 13;
pub(crate) const CAP_SECURE_CONNECTION: u32 = 1 << 15;
pub(crate) const CAP_MULTI_RESULTS: u32 = 1 << 17;
pub(crate) const CAP_PS_MULTI_RESULTS: u32 = 1 << 18;
pub(crate) const CAP_PLUGIN_AUTH: u32 = 1 << 19;
pub(crate) const CAP_PLUGIN_AUTH_LEN_ENC: u32 = 1 << 21;
pub(crate) const CAP_SESSION_TRACK: u32 = 1 << 23;
pub(crate) const CAP_DEPRECATE_EOF: u32 = 1 << 24;

// The password plugins.
pub(crate) const PLUGIN_NATIVE: &str = "mysql_native_password";
pub(crate) const PLUGIN_CACHING_SHA2: &str = "caching_sha2_password";
pub(crate) const PLUGIN_SHA256: &str = "sha256_password";
pub(crate) const PLUGIN_CLEAR: &str = "mysql_clear_password";
pub(crate) const CACHING_FAST_OK: u8 = 3;
pub(crate) const CACHING_FULL_AUTH: u8 = 4;
pub(crate) const CACHING_REQUEST_KEY: u8 = 2;
pub(crate) const SHA256_REQUEST_KEY: u8 = 1;

/// `s` without the NULs at its end.
fn trim_nuls(mut s: &[u8]) -> &[u8] {
    while let [rest @ .., 0] = s {
        s = rest;
    }
    s
}

impl Conn {
    /// Reads the server's greeting, answers it (through TLS when configured) and
    /// authenticates.
    pub(crate) fn handshake(&mut self) -> Result<(), Error> {
        self.seq = 0;
        let loc = self.read_packet()?;
        let p = self.pkt(loc);
        if p.first() == Some(&0xff) {
            return Err(self.parse_err(loc));
        }
        let mut r = Rd::new(p);
        let v = r.u8();
        if v != 10 {
            return Err(Error::Malformed(format!("protocol version {v}, not 10")));
        }
        let version = String::from_utf8_lossy(r.nul()).into_owned();
        let conn_id = r.u32();
        let mut scramble = r.take(8).unwrap_or(&[]).to_vec();
        r.u8();
        let mut caps = u32::from(r.u16());
        r.u8(); // the server's collation
        let status = r.u16();
        caps |= u32::from(r.u16()) << 16;
        let auth_len = usize::from(r.u8());
        r.take(10);
        if caps & CAP_SECURE_CONNECTION != 0 {
            let n = auth_len.saturating_sub(8).max(13);
            let part = r.take(n.min(r.left().len())).unwrap_or(&[]);
            scramble.extend_from_slice(trim_nuls(part));
        }
        let mut plugin = String::new();
        if caps & CAP_PLUGIN_AUTH != 0 {
            plugin = String::from_utf8_lossy(r.nul()).into_owned();
        }
        if r.bad {
            return Err(Error::Malformed("handshake".to_owned()));
        }
        self.conn_id = conn_id;
        self.status = status;
        self.version = version;
        if self.version.contains("MariaDB") {
            self.mariadb = true;
            if let Some(v) = self.version.strip_prefix("5.5.5-") {
                self.version = v.to_owned();
            }
        }
        if caps & CAP_PROTOCOL41 == 0 || caps & CAP_SECURE_CONNECTION == 0 {
            return Err(Error::Other(format!(
                "server {} does not speak protocol 4.1",
                self.version
            )));
        }

        self.caps = CAP_LONG_PASSWORD
            | CAP_LONG_FLAG
            | CAP_PROTOCOL41
            | CAP_TRANSACTIONS
            | CAP_SECURE_CONNECTION
            | CAP_MULTI_RESULTS
            | CAP_PS_MULTI_RESULTS;
        self.caps |= caps & (CAP_PLUGIN_AUTH | CAP_PLUGIN_AUTH_LEN_ENC | CAP_DEPRECATE_EOF);
        if !self.cfg.database.is_empty() {
            self.caps |= CAP_CONNECT_WITH_DB;
        }
        if self.cfg.tls.is_some() {
            if caps & CAP_SSL == 0 {
                return Err(Error::Other(format!(
                    "server {} does not offer TLS",
                    self.version
                )));
            }
            self.caps |= CAP_SSL;
            self.start_tls()?;
        }

        if plugin.is_empty() {
            plugin = PLUGIN_NATIVE.to_owned();
        }
        let auth = match self.auth_data(&plugin, &scramble)? {
            Some(a) => a,
            None => {
                // The server switches to the user's plugin.
                plugin = PLUGIN_NATIVE.to_owned();
                self.auth_data(&plugin, &scramble)?.unwrap_or_default()
            }
        };
        let mut b = self.start_packet();
        self.append_client_head(&mut b);
        b.extend_from_slice(self.cfg.user.as_bytes());
        b.push(0);
        if self.caps & CAP_PLUGIN_AUTH_LEN_ENC != 0 {
            append_len_enc_bytes(&mut b, &auth);
        } else {
            b.push(u8::try_from(auth.len()).unwrap_or(u8::MAX));
            b.extend_from_slice(auth.get(..usize::from(u8::MAX)).unwrap_or(&auth));
        }
        if self.caps & CAP_CONNECT_WITH_DB != 0 {
            b.extend_from_slice(self.cfg.database.as_bytes());
            b.push(0);
        }
        if self.caps & CAP_PLUGIN_AUTH != 0 {
            b.extend_from_slice(plugin.as_bytes());
            b.push(0);
        }
        self.write_packet(b)?;
        self.authenticate(plugin, scramble)
    }

    /// Sends the SSL request and runs the TLS handshake over the connection.
    fn start_tls(&mut self) -> Result<(), Error> {
        let mut b = self.start_packet();
        self.append_client_head(&mut b);
        self.write_packet(b)?;
        if self.buffered() {
            // Bytes past the greeting would be lost under TLS.
            return Err(Error::Malformed("data after the greeting".to_owned()));
        }
        let Some(cfg) = self.cfg.tls.clone() else {
            return Ok(());
        };
        let name = if self.cfg.server_name.is_empty() {
            akit_sync_net::host_port(&self.cfg.address)
                .map(|(h, _)| h)
                .unwrap_or_else(|_| self.cfg.address.clone())
        } else {
            self.cfg.server_name.clone()
        };
        let Transport::Plain(io) = std::mem::replace(&mut self.t, Transport::Gone) else {
            return Err(Error::Other("TLS begun twice".to_owned()));
        };
        let mut t = BlockingTls::client(&cfg, &name, io).map_err(|e| Error::Tls(e.to_string()))?;
        t.handshake().map_err(|e| Error::Tls(e.to_string()))?;
        self.t = Transport::Tls(Box::new(t));
        self.secure = true;
        Ok(())
    }

    /// Appends what the SSL request and the handshake response start with.
    fn append_client_head(&self, b: &mut Vec<u8>) {
        b.extend_from_slice(&self.caps.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.push(self.cfg.collation);
        b.extend_from_slice(&[0; 23]);
    }

    /// The first answer to `plugin`'s scramble; `None` for a plugin the client does not have.
    fn auth_data(&self, plugin: &str, scramble: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let pw = self.cfg.password.as_bytes();
        match plugin {
            PLUGIN_NATIVE => Ok(Some(scramble_native(pw, scramble))),
            PLUGIN_CACHING_SHA2 => Ok(Some(scramble_sha256(pw, scramble))),
            PLUGIN_SHA256 => {
                if pw.is_empty() {
                    Ok(Some(vec![0]))
                } else if self.secure {
                    Ok(Some(with_nul(pw)))
                } else if let Some(k) = &self.cfg.server_public_key {
                    encrypt_password(pw, scramble, k).map(Some)
                } else if self.cfg.allow_public_key_retrieval {
                    Ok(Some(vec![SHA256_REQUEST_KEY]))
                } else {
                    Err(Error::Other(format!(
                        "{plugin} without TLS needs server_public_key or allow_public_key_retrieval"
                    )))
                }
            }
            PLUGIN_CLEAR => {
                if !self.secure && !self.cfg.allow_cleartext_password {
                    return Err(Error::Other(format!(
                        "{plugin} needs TLS or allow_cleartext_password"
                    )));
                }
                Ok(Some(with_nul(pw)))
            }
            _ => Ok(None),
        }
    }

    /// Follows the server's answers to the handshake response: switches of plugin,
    /// `caching_sha2_password`'s fast path or full authentication, the RSA key asked for,
    /// until OK or ERR.
    fn authenticate(&mut self, mut plugin: String, mut scramble: Vec<u8>) -> Result<(), Error> {
        let mut want_key = false;
        loop {
            let loc = self.read_packet()?;
            let p = self.pkt(loc);
            let Some(&first) = p.first() else {
                return Err(Error::Malformed(
                    "empty packet in authentication".to_owned(),
                ));
            };
            let answer = match first {
                0x00 => return self.parse_ok(loc).map(|_| ()),
                0xff => return Err(self.parse_err(loc)),
                0xfe => {
                    if p.len() == 1 {
                        return Err(Error::Other(
                            "the server asks for the old (pre-4.1) password hash, which is not supported"
                                .to_owned(),
                        ));
                    }
                    let mut r = Rd::new(p.get(1..).unwrap_or(&[]));
                    plugin = String::from_utf8_lossy(r.nul()).into_owned();
                    scramble = trim_nuls(r.rest()).to_vec();
                    let Some(auth) = self.auth_data(&plugin, &scramble)? else {
                        return Err(Error::Other(format!(
                            "unknown authentication plugin {plugin:?}"
                        )));
                    };
                    want_key = plugin == PLUGIN_SHA256 && auth == [SHA256_REQUEST_KEY];
                    auth
                }
                0x01 => {
                    let data = p.get(1..).unwrap_or(&[]);
                    if want_key || plugin == PLUGIN_SHA256 {
                        let key = parse_public_key(data)?;
                        encrypt_password(self.cfg.password.as_bytes(), &scramble, &key)?
                    } else if plugin == PLUGIN_CACHING_SHA2 && data == [CACHING_FAST_OK] {
                        continue;
                    } else if plugin == PLUGIN_CACHING_SHA2 && data == [CACHING_FULL_AUTH] {
                        if self.secure {
                            with_nul(self.cfg.password.as_bytes())
                        } else if let Some(k) = &self.cfg.server_public_key {
                            encrypt_password(self.cfg.password.as_bytes(), &scramble, k)?
                        } else if self.cfg.allow_public_key_retrieval {
                            want_key = true;
                            vec![CACHING_REQUEST_KEY]
                        } else {
                            return Err(Error::Other(
                                "caching_sha2_password's full authentication needs TLS, server_public_key or allow_public_key_retrieval"
                                    .to_owned(),
                            ));
                        }
                    } else {
                        return Err(Error::Malformed(format!(
                            "unexpected authentication data for {plugin}"
                        )));
                    }
                }
                f => {
                    return Err(Error::Malformed(format!(
                        "unexpected answer 0x{f:x} in authentication"
                    )));
                }
            };
            let mut b = self.start_packet();
            b.extend_from_slice(&answer);
            self.write_packet(b)?;
        }
    }
}

fn with_nul(pw: &[u8]) -> Vec<u8> {
    let mut v = pw.to_vec();
    v.push(0);
    v
}

/// `SHA1(password) XOR SHA1(scramble, SHA1(SHA1(password)))`; nothing for no password.
pub(crate) fn scramble_native(pw: &[u8], scramble: &[u8]) -> Vec<u8> {
    if pw.is_empty() {
        return Vec::new();
    }
    let s1 = Sha1::digest(pw);
    let s2 = Sha1::digest(&s1);
    let mut h = Sha1::new();
    h.update(scramble.get(..20).unwrap_or(scramble));
    h.update(&s2);
    let s3 = h.finalize();
    s3.iter().zip(s1.iter()).map(|(a, b)| a ^ b).collect()
}

/// `SHA256(password) XOR SHA256(SHA256(SHA256(password)), scramble)`; nothing for no password.
pub(crate) fn scramble_sha256(pw: &[u8], scramble: &[u8]) -> Vec<u8> {
    if pw.is_empty() {
        return Vec::new();
    }
    let s1 = Sha256::digest(pw);
    let s2 = Sha256::digest(&s1);
    let mut h = Sha256::new();
    h.update(&s2);
    h.update(scramble.get(..20).unwrap_or(scramble));
    let s3 = h.finalize();
    s3.iter().zip(s1.iter()).map(|(a, b)| a ^ b).collect()
}

/// The password and a NUL, XORed with the scramble, encrypted with RSA-OAEP (SHA-1, MGF1
/// SHA-1, no label) under the server's key.
pub(crate) fn encrypt_password(
    pw: &[u8],
    scramble: &[u8],
    key: &rsa::PublicKey,
) -> Result<Vec<u8>, Error> {
    if scramble.is_empty() {
        return Err(Error::Malformed("no scramble".to_owned()));
    }
    let mut plain = with_nul(pw);
    for (c, s) in plain.iter_mut().zip(scramble.iter().cycle()) {
        *c ^= s;
    }
    key.encrypt_oaep(rsa::HashAlg::Sha1, &plain, b"")
        .map_err(|e| match e {
            akio_crypto::Error::InvalidLength => Error::Other(format!(
                "encrypting the password: the message is too long for the RSA key ({} bytes, at most {})",
                plain.len(),
                key.max_oaep_len(rsa::HashAlg::Sha1)
            )),
            e => Error::Other(format!("encrypting the password: {e}")),
        })
}

/// Reads an RSA public key in PEM (`PUBLIC KEY` or `RSA PUBLIC KEY`), as the server's status
/// variable `Caching_sha2_password_rsa_public_key` shows it.
///
/// # Errors
///
/// Not PEM, not RSA, or a key that does not parse.
pub fn parse_public_key(pem_text: &[u8]) -> Result<rsa::PublicKey, Error> {
    let blocks = pem::decode(pem_text).unwrap_or_default();
    let Some((_, der)) = blocks.first() else {
        return Err(Error::Other(
            "the server's public key is not PEM".to_owned(),
        ));
    };
    if let Ok(k) = pkey::PublicKey::from_spki_der(der) {
        return match k {
            pkey::PublicKey::Rsa(k) => Ok(k),
            _ => Err(Error::Other(
                "the server's public key is not RSA".to_owned(),
            )),
        };
    }
    rsa::PublicKey::from_pkcs1_der(der)
        .map_err(|e| Error::Other(format!("the server's public key: {e}")))
}
