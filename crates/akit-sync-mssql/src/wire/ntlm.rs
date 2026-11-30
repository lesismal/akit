//! NTLMv2 (MS-NLMP), fit's `ntlm.go`: the NEGOTIATE and AUTHENTICATE messages of SSPI's
//! exchange, for a Windows account's name and password. Weaker than Kerberos: the server is not
//! authenticated, and a captured exchange can be attacked offline. NTLMv1 and LM are not
//! offered, nor message integrity (no MIC) or signing: the exchange authenticates the client
//! and nothing more (fit's I215 decision 18).

use akio_crypto::hash::Md5;
use akio_crypto::mac::Hmac;
use akit_sync::Time;

use akio_crypto::hash::Md4;

use super::conn::Sspi;
use super::{Error, malformed, ucs2};

/// The negotiate flags the client asks for: Unicode, the target's name and information, NTLM
/// with extended session security, always sign, 128 and 56 bit.
const NTLM_FLAGS: u32 = 0x0000_0001
    | 0x0000_0004
    | 0x0000_0200
    | 0x0000_8000
    | 0x0008_0000
    | 0x0080_0000
    | 0x2000_0000
    | 0x8000_0000;

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";

/// An account for NTLM: SSPI's tokens of its exchange.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ntlm {
    /// The account's domain, or the server's name for a local account.
    pub domain: String,
    /// The account's name.
    pub user: String,
    /// Its password.
    pub password: String,
    /// The client's name.
    pub workstation: String,
}

/// `DOMAIN\user` (or `user@domain`) split into its domain and user.
#[must_use]
pub fn parse_ntlm_user(s: &str) -> (&str, &str) {
    if let Some((d, u)) = s.split_once('\\') {
        return (d, u);
    }
    if let Some((u, d)) = s.split_once('@') {
        return (d, u);
    }
    ("", s)
}

/// `t` as Windows' FILETIME: 100 ns since 1601.
#[must_use]
pub fn filetime(t: &Time) -> u64 {
    let ticks = i128::from(t.secs)
        .saturating_mul(10_000_000)
        .saturating_add(i128::from(t.nanos / 100))
        .saturating_add(116_444_736_000_000_000);
    u64::try_from(ticks.max(0)).unwrap_or(u64::MAX)
}

fn put_u16(b: &mut Vec<u8>, v: u16) {
    b.extend_from_slice(&v.to_le_bytes());
}

fn put_u32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}

impl Ntlm {
    /// The NEGOTIATE message, LOGIN7's SSPI token.
    #[must_use]
    pub fn negotiate(&self) -> Vec<u8> {
        let mut b = SIGNATURE.to_vec();
        put_u32(&mut b, 1);
        put_u32(&mut b, NTLM_FLAGS);
        // No domain or workstation given here: their fields empty, at the end of the message.
        for _ in 0..2 {
            put_u16(&mut b, 0);
            put_u16(&mut b, 0);
            put_u32(&mut b, 32);
        }
        b
    }

    /// The AUTHENTICATE message answering the server's CHALLENGE, at `now` (Windows' FILETIME,
    /// [`filetime`]), unless the challenge gives the server's time, with the client's challenge
    /// `client` (8 random bytes).
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for a token that is not a CHALLENGE, or whose target information
    /// passes its end.
    pub fn authenticate(
        &self,
        challenge: &[u8],
        now: u64,
        client: [u8; 8],
    ) -> Result<Vec<u8>, Error> {
        let le32 = |at: usize| {
            challenge
                .get(at..)
                .and_then(|b| b.get(..4))
                .and_then(|b| <[u8; 4]>::try_from(b).ok())
                .map_or(0, u32::from_le_bytes)
        };
        if challenge.len() < 48 || challenge.get(..8) != Some(SIGNATURE) || le32(8) != 2 {
            return Err(malformed("ntlm: the server's token is not a CHALLENGE"));
        }
        let flags = le32(20);
        let server = challenge.get(24..32).unwrap_or_default();
        let tl = usize::from(u16::try_from(le32(40) & 0xffff).unwrap_or(0));
        let to = usize::try_from(le32(44)).unwrap_or(usize::MAX);
        let info = challenge
            .get(to..)
            .and_then(|b| b.get(..tl))
            .ok_or_else(|| malformed("ntlm: a malformed CHALLENGE"))?;
        let stamp = av_timestamp(info);
        let key = ntowfv2(&self.user, &self.password, &self.domain);
        let (nt, mut lm) = ntlmv2_response(&key, server, &client, stamp.unwrap_or(now), info);
        if stamp.is_some() {
            // With the server's time in its information, the LM response is zeros (MS-NLMP
            // 3.1.5.1.2).
            lm = vec![0; 24];
        }
        let payload = [
            lm,
            nt,
            ucs2(&self.domain),
            ucs2(&self.user),
            ucs2(&self.workstation),
            Vec::new(),
        ];
        let too_long = || Error::Refused("ntlm: the names are too long".to_owned());
        let mut b = SIGNATURE.to_vec();
        put_u32(&mut b, 3);
        let mut off: usize = 64;
        for p in &payload {
            let n = u16::try_from(p.len()).map_err(|_| too_long())?;
            put_u16(&mut b, n);
            put_u16(&mut b, n);
            put_u32(&mut b, u32::try_from(off).map_err(|_| too_long())?);
            off = off.saturating_add(p.len());
        }
        put_u32(&mut b, flags & NTLM_FLAGS);
        for p in &payload {
            b.extend_from_slice(p);
        }
        Ok(b)
    }
}

impl Ntlm {
    /// [`Ntlm::authenticate`] at the system's time, with a client challenge from the system's
    /// random source.
    ///
    /// # Errors
    ///
    /// As [`Ntlm::authenticate`], and [`Error::Refused`] when the random source fails.
    pub fn authenticate_now(&self, challenge: &[u8]) -> Result<Vec<u8>, Error> {
        let mut client = [0u8; 8];
        akio_crypto::rand::fill_random(&mut client)
            .map_err(|e| Error::Refused(format!("ntlm: no random bytes: {e}")))?;
        self.authenticate(challenge, filetime(&Time::now()), client)
    }
}

/// The host's name, as LOGIN7 sends it: `HOSTNAME`, or `COMPUTERNAME`, or none.
pub(crate) fn hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_default()
}

/// NTLM as SSPI's exchange (fit's `NTLM.Start` and `Next`): NEGOTIATE in LOGIN7, AUTHENTICATE
/// answering the server's CHALLENGE, the workstation the host's name when none is given. The
/// same account answers every login of a connector: it keeps nothing between them.
impl Sspi for Ntlm {
    fn start(&mut self, _: &akit_sync::Ctx, _spn: &str) -> Result<Vec<u8>, String> {
        Ok(self.negotiate())
    }

    fn next(&mut self, _: &akit_sync::Ctx, input: &[u8]) -> Result<Option<Vec<u8>>, String> {
        if self.workstation.is_empty() {
            self.workstation = hostname();
        }
        self.authenticate_now(input).map(Some).map_err(|e| match e {
            Error::Malformed(s) | Error::Refused(s) => s,
            e => e.to_string(),
        })
    }
}

/// NTOWFv2: HMAC-MD5, keyed by the MD4 of the password in UTF-16LE, of the user in upper case
/// and the domain.
pub(crate) fn ntowfv2(user: &str, password: &str, domain: &str) -> [u8; 16] {
    let mut h = Md4::new();
    h.update(&ucs2(password));
    let key = h.finalize();
    // Upper case a character at a time, as fit's strings.ToUpper: one without a single upper
    // case (ß) stays.
    let mut who: String = user
        .chars()
        .map(|c| {
            let mut up = c.to_uppercase();
            match (up.next(), up.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
        .collect();
    who.push_str(domain);
    Hmac::<Md5>::mac(&key, &ucs2(&who))
}

/// The NTLMv2 and LMv2 responses.
pub(crate) fn ntlmv2_response(
    key: &[u8],
    server: &[u8],
    client: &[u8],
    stamp: u64,
    info: &[u8],
) -> (Vec<u8>, Vec<u8>) {
    let mut temp = vec![1, 1, 0, 0, 0, 0, 0, 0];
    temp.extend_from_slice(&stamp.to_le_bytes());
    temp.extend_from_slice(client);
    temp.extend_from_slice(&[0; 4]);
    temp.extend_from_slice(info);
    temp.extend_from_slice(&[0; 4]);
    let mut nt = Hmac::<Md5>::new(key)
        .chain(server)
        .chain(&temp)
        .finalize()
        .to_vec();
    nt.extend_from_slice(&temp);
    let mut lm = Hmac::<Md5>::new(key)
        .chain(server)
        .chain(client)
        .finalize()
        .to_vec();
    lm.extend_from_slice(client);
    (nt, lm)
}

/// MsvAvTimestamp in a target information's AV pairs.
pub(crate) fn av_timestamp(mut info: &[u8]) -> Option<u64> {
    while let Some(&[i0, i1, n0, n1]) = info.get(..4) {
        let id = u16::from_le_bytes([i0, i1]);
        let n = usize::from(u16::from_le_bytes([n0, n1]));
        if id == 0 {
            break;
        }
        let value = info.get(4..)?.get(..n)?;
        if id == 7 && n == 8 {
            return <[u8; 8]>::try_from(value).ok().map(u64::from_le_bytes);
        }
        info = info.get(n.saturating_add(4)..)?;
    }
    None
}
