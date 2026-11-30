//! LOGIN7 (fit's `conn.go`, its `login7` and `appendFedAuth`).

use super::{Error, append_ucs2, refused, ucs2};

/// TDS 7.4, SQL Server 2012 and later.
pub const TDS_VERSION: u32 = 0x7400_0004;

/// The client library's name LOGIN7 gives.
pub const LIBRARY: &str = "akit";

/// LOGIN7's fixed part, up to its variable data.
const FIXED: usize = 94;

/// What LOGIN7 says: SQL authentication with `user` and `password`, FEDAUTH's security token
/// with `access_token`, or SSPI's first token with `sspi`.
#[derive(Debug, Clone, Default)]
pub struct Login7<'a> {
    /// The client's host name.
    pub hostname: &'a str,
    /// SQL authentication's login; empty with a token or SSPI.
    pub user: &'a str,
    /// SQL authentication's password, sent scrambled (in clear but for TLS).
    pub password: &'a str,
    /// The program name the server shows.
    pub app_name: &'a str,
    /// The server's name, as the client reached it.
    pub server_name: &'a str,
    /// The session's initial database; the login's default when empty.
    pub database: &'a str,
    /// The packet size asked for.
    pub packet_size: u32,
    /// The client's process id.
    pub client_pid: u32,
    /// SSPI's first token, for integrated authentication.
    pub sspi: Option<&'a [u8]>,
    /// An access token (Microsoft Entra ID), sent in the FEDAUTH feature extension.
    pub access_token: Option<&'a str>,
    /// The echo of the server's FEDAUTHREQUIRED.
    pub fed_auth_echo: bool,
    /// The server's NONCEOPT, carried back.
    pub nonce: Option<&'a [u8]>,
}

/// SQL authentication's scrambling of a password's UTF-16LE: each byte's nibbles swapped, then
/// XOR 0xA5.
#[must_use]
pub fn scramble(password: &str) -> Vec<u8> {
    let mut u = ucs2(password);
    for x in &mut u {
        *x = x.rotate_left(4) ^ 0xa5;
    }
    u
}

/// `v` written over `b` at `at`, when it fits.
fn put(b: &mut [u8], at: usize, v: &[u8]) {
    if let Some(d) = b.get_mut(at..).and_then(|d| d.get_mut(..v.len())) {
        d.copy_from_slice(v);
    }
}

/// The LOGIN7 message.
///
/// # Errors
///
/// [`Error::Refused`] when its strings or tokens pass the 16-bit offsets LOGIN7 has.
pub fn login7(l: &Login7<'_>) -> Result<Vec<u8>, Error> {
    let too_long = || refused("the login's names or tokens are too long for LOGIN7");
    let u16_of = |n: usize| u16::try_from(n).map_err(|_| too_long());
    let token = l.access_token.filter(|t| !t.is_empty());
    let strs = [
        l.hostname,
        l.user,
        "",
        l.app_name,
        l.server_name,
        "",
        LIBRARY,
        "",
        l.database,
    ];
    let sspi = l.sspi.unwrap_or_default();
    let mut b = vec![0u8; FIXED];
    put(&mut b, 4, &TDS_VERSION.to_le_bytes());
    put(&mut b, 8, &l.packet_size.to_le_bytes());
    put(&mut b, 12, &7u32.to_le_bytes());
    put(&mut b, 16, &l.client_pid.to_le_bytes());
    // USE_DB_ON, INIT_DB_FATAL, SET_LANG_ON; INIT_LANG_FATAL, ODBC_ON; fIntSecurity with SSPI;
    // fExtension with a token.
    let flags2 = if l.sspi.is_some() { 0x83 } else { 0x03 };
    put(
        &mut b,
        24,
        &[0xe0, flags2, 0, if token.is_some() { 0x10 } else { 0 }],
    );
    put(&mut b, 32, &0x0409u32.to_le_bytes());
    let mut at = 36;
    let mut ext = None;
    for (i, s) in strs.iter().enumerate() {
        let mut u = if i == 2 {
            scramble(l.password)
        } else {
            ucs2(s)
        };
        let mut chars = u16_of(u.len() / 2)?;
        if i == 5 && token.is_some() {
            // ibExtension: the offset of a DWORD, cbExtension its 4 bytes; the DWORD is the
            // feature extensions' offset.
            chars = 4;
            ext = Some(b.len());
            u = vec![0; 4];
        }
        let off = u16_of(b.len())?;
        put(&mut b, at, &off.to_le_bytes());
        put(&mut b, at.saturating_add(2), &chars.to_le_bytes());
        b.extend_from_slice(&u);
        at = at.saturating_add(4);
    }
    // ClientID (6 bytes, zeros), then SSPI, AtchDBFile and ChangePassword at the end of the
    // data, and cbSSPILong.
    let off = u16_of(b.len())?;
    put(&mut b, 78, &off.to_le_bytes());
    match u16::try_from(sspi.len()) {
        Ok(n) if n < u16::MAX => put(&mut b, 80, &n.to_le_bytes()),
        _ => {
            put(&mut b, 80, &u16::MAX.to_le_bytes());
            let n = u32::try_from(sspi.len()).map_err(|_| too_long())?;
            put(&mut b, 90, &n.to_le_bytes());
        }
    }
    b.extend_from_slice(sspi);
    // AtchDBFile's and ChangePassword's offsets, their lengths 0: past an SSPI token of 64 KiB
    // they wrap, as fit's do.
    let end = u16::try_from(b.len() % 0x1_0000).unwrap_or(0);
    put(&mut b, 82, &end.to_le_bytes());
    put(&mut b, 86, &end.to_le_bytes());
    if let (Some(t), Some(ext)) = (token, ext) {
        let off = u32::try_from(b.len()).map_err(|_| too_long())?;
        put(&mut b, ext, &off.to_le_bytes());
        append_fed_auth(&mut b, t, l.fed_auth_echo, l.nonce.unwrap_or_default())?;
        b.push(0xff);
    }
    let total = u32::try_from(b.len()).map_err(|_| too_long())?;
    put(&mut b, 0, &total.to_le_bytes());
    Ok(b)
}

/// The FEDAUTH feature extension of a security token appended: its options (the library,
/// security token, and the echo of the server's FEDAUTHREQUIRED), the token in UTF-16LE, and the
/// server's nonce.
fn append_fed_auth(b: &mut Vec<u8>, token: &str, echo: bool, nonce: &[u8]) -> Result<(), Error> {
    const FEATURE_FEDAUTH: u8 = 0x02;
    const LIBRARY_SECURITY_TOKEN: u8 = 0x01;
    let too_long = || refused("the access token is too long");
    let mut t = Vec::new();
    append_ucs2(&mut t, token);
    let mut data = vec![(LIBRARY_SECURITY_TOKEN << 1) | u8::from(echo)];
    data.extend_from_slice(
        &u32::try_from(t.len())
            .map_err(|_| too_long())?
            .to_le_bytes(),
    );
    data.extend_from_slice(&t);
    data.extend_from_slice(nonce);
    b.push(FEATURE_FEDAUTH);
    b.extend_from_slice(
        &u32::try_from(data.len())
            .map_err(|_| too_long())?
            .to_le_bytes(),
    );
    b.extend_from_slice(&data);
    Ok(())
}
