//! PRELOGIN (fit's `conn.go`, its pre-login): the options the client sends, the server's
//! answer, and what the answer allows of the encryption asked for.

use super::{Error, malformed};

/// The pre-login's encryption: off (login only, never offered by the client).
pub const ENCRYPT_OFF: u8 = 0;
/// The pre-login's encryption: on.
pub const ENCRYPT_ON: u8 = 1;
/// The pre-login's encryption: not supported.
pub const ENCRYPT_NOT_SUP: u8 = 2;
/// The pre-login's encryption: required.
pub const ENCRYPT_REQ: u8 = 3;
/// The pre-login's encryption: strict (TDS 8).
pub const ENCRYPT_STRICT: u8 = 4;

const OPT_VERSION: u8 = 0;
const OPT_ENCRYPTION: u8 = 1;
const OPT_INSTOPT: u8 = 2;
const OPT_THREADID: u8 = 3;
const OPT_MARS: u8 = 4;
const OPT_FEDAUTHREQUIRED: u8 = 6;
const OPT_NONCEOPT: u8 = 7;
const OPT_TERMINATOR: u8 = 0xff;

/// The encryption a connection asks for (fit's I215 decision 2). Login-only encryption, which
/// reads as encrypted and is not, is not offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encrypt {
    /// TLS for the whole connection, negotiated in the pre-login and its handshake carried in
    /// TDS packets (TDS 7.x); a server that cannot is refused. The default.
    #[default]
    On,
    /// TDS 8: TLS first, with the ALPN protocol `tds/8.0`, and TDS inside it.
    Strict,
    /// No TLS: the password and every row go in clear. A server that requires encryption is
    /// refused rather than followed.
    Off,
}

impl Encrypt {
    /// The mode of its name: `on`, `strict`, `off`; empty is `on`.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for another name.
    pub fn parse(s: &str) -> Result<Encrypt, Error> {
        match s {
            "" | "on" => Ok(Encrypt::On),
            "strict" => Ok(Encrypt::Strict),
            "off" => Ok(Encrypt::Off),
            _ => Err(super::refused(format!(
                "encrypt {s:?} is not on, strict or off"
            ))),
        }
    }

    /// The pre-login's encryption byte the mode sends.
    #[must_use]
    pub fn byte(self) -> u8 {
        match self {
            Encrypt::On => ENCRYPT_ON,
            Encrypt::Strict => ENCRYPT_STRICT,
            Encrypt::Off => ENCRYPT_NOT_SUP,
        }
    }

    /// Whether the server's answer `server` (its encryption byte, `None` when it sent none)
    /// lets the connection go on, and whether TLS's handshake then runs inside the pre-login's
    /// packets (`on`'s).
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a server that does not offer encryption to `on`, one that
    /// requires it of `off`, or an answer without encryption but to `strict`.
    pub fn negotiate(self, server: Option<u8>) -> Result<bool, Error> {
        let Some(enc) = server else {
            if self == Encrypt::Strict {
                return Ok(false);
            }
            return Err(super::refused("the pre-login answer has no encryption"));
        };
        match self {
            Encrypt::On if enc == ENCRYPT_ON || enc == ENCRYPT_REQ => Ok(true),
            Encrypt::On => Err(super::refused(
                "the server does not offer encryption, and encrypt is on (set it off to connect in clear)",
            )),
            Encrypt::Off if enc == ENCRYPT_REQ => Err(super::refused(
                "the server requires encryption, and encrypt is off",
            )),
            Encrypt::Off | Encrypt::Strict => Ok(false),
        }
    }
}

/// The client's PRELOGIN: VERSION, ENCRYPTION, INSTOPT, THREADID (`thread_id`, the process's),
/// MARS off, and FEDAUTHREQUIRED when it logs in with an access token.
#[must_use]
pub fn request(encrypt: Encrypt, thread_id: u32, fed_auth: bool) -> Vec<u8> {
    let mut opts: Vec<(u8, Vec<u8>)> = vec![
        (OPT_VERSION, vec![0x11, 0, 0, 0, 0, 0]),
        (OPT_ENCRYPTION, vec![encrypt.byte()]),
        (OPT_INSTOPT, vec![0]),
        (OPT_THREADID, thread_id.to_be_bytes().to_vec()),
        (OPT_MARS, vec![0]),
    ];
    if fed_auth {
        opts.push((OPT_FEDAUTHREQUIRED, vec![1]));
    }
    options(&opts)
}

/// Pre-login options laid out: each token, its data's offset and length, the terminator, then
/// the data.
pub(crate) fn options(opts: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut off = opts.len().saturating_mul(5).saturating_add(1);
    let mut head = Vec::new();
    let mut data = Vec::new();
    for (token, d) in opts {
        head.push(*token);
        head.extend_from_slice(&u16::try_from(off).unwrap_or(u16::MAX).to_be_bytes());
        head.extend_from_slice(&u16::try_from(d.len()).unwrap_or(u16::MAX).to_be_bytes());
        off = off.saturating_add(d.len());
        data.extend_from_slice(d);
    }
    head.push(OPT_TERMINATOR);
    head.extend_from_slice(&data);
    head
}

/// The server's pre-login answer, as the client reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Prelogin {
    /// The server's version: major, minor and build, as [`version_text`] writes it.
    pub version: u32,
    /// Its encryption byte, the first given; `None` when it sent none.
    pub encryption: Option<u8>,
    /// FEDAUTHREQUIRED, which LOGIN7's FEDAUTH echoes.
    pub fed_auth_required: bool,
    /// NONCEOPT, which LOGIN7's FEDAUTH carries back.
    pub nonce: Option<[u8; 32]>,
}

/// The server's pre-login answer, the whole message's payload.
///
/// # Errors
///
/// [`Error::Malformed`] for an option whose data passes the message's end.
pub fn parse(b: &[u8]) -> Result<Prelogin, Error> {
    let mut p = Prelogin::default();
    let mut i: usize = 0;
    while let Some(head) = b.get(i..).and_then(|r| r.get(..5)) {
        let (&token, rest) = head.split_first().unwrap_or((&OPT_TERMINATOR, &[]));
        if token == OPT_TERMINATOR {
            break;
        }
        let at = |k: usize| rest.get(k).copied().unwrap_or(0);
        let o = usize::from(u16::from_be_bytes([at(0), at(1)]));
        let n = usize::from(u16::from_be_bytes([at(2), at(3)]));
        let data = b
            .get(o..)
            .and_then(|d| d.get(..n))
            .ok_or_else(|| malformed("a malformed pre-login answer"))?;
        match token {
            OPT_VERSION => {
                if let Some(v) = data.get(..4).and_then(|v| <[u8; 4]>::try_from(v).ok()) {
                    p.version = u32::from_be_bytes(v);
                }
            }
            OPT_ENCRYPTION => {
                if p.encryption.is_none() {
                    p.encryption = data.first().copied();
                }
            }
            OPT_FEDAUTHREQUIRED => p.fed_auth_required = data.first() == Some(&1),
            OPT_NONCEOPT => {
                if let Ok(nonce) = <[u8; 32]>::try_from(data) {
                    p.nonce = Some(nonce);
                }
            }
            _ => {}
        }
        i = i.saturating_add(5);
    }
    Ok(p)
}

/// A server version as major.minor.build: `16.0.4141`.
#[must_use]
pub fn version_text(v: u32) -> String {
    let [major, minor, b0, b1] = v.to_be_bytes();
    format!("{major}.{minor}.{}", u16::from_be_bytes([b0, b1]))
}
