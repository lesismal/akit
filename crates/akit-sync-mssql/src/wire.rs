//! A SQL Server client (fit's `sync/mssql/wire`, I206): TDS 7.4 over TCP, its pre-login and
//! TLS as SQL Server negotiates it inside TDS packets (or TDS 8's TLS first, `strict`), SQL
//! authentication, Azure's routing followed once, SQL batches and RPC calls (`sp_executesql`
//! with typed parameters), result sets with every column type, bulk load, transactions, and
//! cancellation by attention.
//!
//! [`Conn`] is the connection: blocking, used by one thread of its own (a pipeline's, never an
//! I/O thread), one request at a time, on [`akit_sync_net`]'s streams. Everything else here
//! touches no network: it takes bytes and returns bytes or values, and the connection only
//! moves them.
//!
//! - [`Conn`], [`Config`], [`Rows`], [`Bulk`]: dialling, logging in, and the calls.
//! - [`packet`]: the packet header, [`MessageWriter`] cutting a message into packets of the
//!   connection's size, [`next_packet`] reading one back.
//! - [`prelogin`]: the PRELOGIN message and the server's answer, and [`Encrypt`]'s rule for
//!   what that answer allows.
//! - [`login7`]: the LOGIN7 message, SQL authentication's scrambled password, SSPI's first token
//!   and the FEDAUTH feature extension of an access token.
//! - [`Decoder`]: the server's tokens (COLMETADATA, ROW and NBCROW, DONE, ENVCHANGE, ERROR and
//!   INFO, LOGINACK, RETURNSTATUS, RETURNVALUE, ORDER, FEATUREEXTACK, SSPI), one at a time out of
//!   a message's payload, reporting [`Error::NeedMore`] when the bytes end inside one.
//! - [`Column`], [`Value`] and every type's decoding and encoding, as fit has them (fit's I215
//!   decision 4): integers `i64`, `real` `f32`, `float` `f64`, decimals and money their exact
//!   text, dates and times instants ([`Time`], UTC's clock but for `datetimeoffset`), `time` a
//!   [`Value::Duration`] since midnight, `uniqueidentifier` a [`Uuid`], char data of code pages
//!   1252 and 65001 decoded and of others kept as bytes (decision 5).
//! - [`query`]: SQL batches and RPC requests (`sp_executesql` with typed parameters, a stored
//!   procedure by name), ALL_HEADERS with the transaction descriptor, the types of parameters
//!   from their values (decision 6).
//! - [`bulk`]: `INSERT BULK`'s statement and BULK LOAD's COLMETADATA, rows and DONE (decision 8).
//! - [`Ntlm`]: NTLMv2's NEGOTIATE and AUTHENTICATE messages (MS-NLMP).
//!
//! Every length a peer sends is checked against the bytes there are and against the bound the
//! caller gives ([`Decoder::new`]'s `max_value_bytes`); nothing here panics on any input.

pub mod bulk;
mod client;
mod clock;
mod conn;
pub mod entra;
pub mod krb5;
pub mod login;
mod ntlm;
pub mod packet;
pub mod prelogin;
pub mod query;
pub mod tokens;
mod types;
mod value;

#[cfg(test)]
mod tests;

use std::fmt;

pub use akit_sync::Time;
pub use bulk::BulkOptions;
pub use client::{Bulk, Rows};
pub use conn::{
    AccessToken, Config, Conn, DEFAULT_ATTENTION_TIMEOUT, DEFAULT_MAX_VALUE_BYTES, DEFAULT_PORT,
    DEFAULT_TIMEOUT, OnInfo, Sspi, SspiFactory,
};
pub use login::{Login7, login7};
pub use ntlm::{Ntlm, filetime, parse_ntlm_user};
pub use packet::{Header, MessageWriter, Packet, next_packet};
pub use prelogin::{Encrypt, Prelogin};
pub use query::Param;
pub use tokens::{Decoder, Done, DoneKind, EnvChange, LoginAck, ServerError, Token};
pub use types::*;
pub use value::Value;

/// What reading or writing TDS can fail with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The bytes end inside an item: it needs at least `need` bytes from where it begins. Read
    /// more and try again from the same place; at the end of a message, the message is cut short.
    NeedMore {
        /// The bytes the item needs at least, counted from its start.
        need: usize,
    },
    /// The server's bytes are not TDS as the client reads it.
    Malformed(String),
    /// A value past the bound the caller set.
    TooLarge(String),
    /// What the client was asked to send and does not: a value its column cannot hold, a type
    /// it does not send, a name too long for its field.
    Refused(String),
    /// The server's errors (ERROR tokens) of an answer: the first, and those after it. They
    /// leave the connection usable unless their class is 20 or above.
    Server {
        /// The first.
        error: ServerError,
        /// The others, in their order.
        more: Vec<ServerError>,
        /// They refused the login.
        login: bool,
    },
    /// The connection is broken (closed, its I/O failed or timed out, the server's bytes out of
    /// the protocol), or could not be made: why. A broken connection takes no more calls.
    Broken(String),
    /// A call on a connection closed by [`Conn::close`].
    Closed,
    /// The call's context ended: the request was cancelled by an attention, or never sent.
    /// The connection goes on unless what follows the message says otherwise.
    Cancelled(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NeedMore { .. } => {
                f.write_str("mssql: the server's message ends inside a token")
            }
            Error::Malformed(s) | Error::TooLarge(s) | Error::Refused(s) => write!(f, "mssql: {s}"),
            Error::Server { error, login, .. } => {
                if *login {
                    let e = error.to_string();
                    let e = e.strip_prefix("mssql: ").unwrap_or(&e);
                    write!(f, "mssql: the server refused the login: {e}")
                } else {
                    error.fmt(f)
                }
            }
            Error::Broken(s) | Error::Cancelled(s) => f.write_str(s),
            Error::Closed => f.write_str("mssql: the connection is closed"),
        }
    }
}

impl std::error::Error for Error {}

/// A malformed input, its message formatted.
pub(crate) fn malformed(s: impl Into<String>) -> Error {
    Error::Malformed(s.into())
}

/// A refusal to send, its message formatted.
pub(crate) fn refused(s: impl Into<String>) -> Error {
    Error::Refused(s.into())
}

/// A cursor over bytes that may end early: every read past the end is [`Error::NeedMore`],
/// counted from the start of the bytes.
#[derive(Debug, Clone)]
pub(crate) struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(buf: &'a [u8]) -> Reader<'a> {
        Reader { buf, pos: 0 }
    }

    /// How many bytes were read.
    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    /// Whether every byte was read.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.pos >= self.buf.len()
    }

    /// The next `n` bytes.
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or(Error::NeedMore { need: usize::MAX })?;
        let b = self
            .buf
            .get(self.pos..end)
            .ok_or(Error::NeedMore { need: end })?;
        self.pos = end;
        Ok(b)
    }

    /// The next `N` bytes, as an array.
    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut a = [0; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }

    pub(crate) fn skip(&mut self, n: usize) -> Result<(), Error> {
        self.take(n).map(|_| ())
    }

    pub(crate) fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.array::<1>()?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub(crate) fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// A B_VARCHAR: a byte's count of UTF-16 code units.
    pub(crate) fn b_varchar(&mut self) -> Result<String, Error> {
        let n = usize::from(self.u8()?);
        Ok(ucs2_string(self.take(n.saturating_mul(2))?))
    }

    /// A US_VARCHAR: a `u16`'s count of UTF-16 code units.
    pub(crate) fn us_varchar(&mut self) -> Result<String, Error> {
        let n = usize::from(self.u16()?);
        Ok(ucs2_string(self.take(n.saturating_mul(2))?))
    }
}

/// UTF-16LE decoded, an unpaired surrogate (or an odd last byte) as U+FFFD.
pub(crate) fn ucs2_string(b: &[u8]) -> String {
    let units = b.chunks_exact(2).map(|c| {
        u16::from_le_bytes([
            c.first().copied().unwrap_or(0),
            c.get(1).copied().unwrap_or(0),
        ])
    });
    char::decode_utf16(units)
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// `s` appended as UTF-16LE.
pub(crate) fn append_ucs2(out: &mut Vec<u8>, s: &str) {
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
}

/// `s` as UTF-16LE.
pub(crate) fn ucs2(s: &str) -> Vec<u8> {
    let mut b = Vec::with_capacity(s.len().saturating_mul(2));
    append_ucs2(&mut b, s);
    b
}

/// How many UTF-16 code units `s` takes.
pub(crate) fn ucs2_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// A B_VARCHAR appended, `s` cut to 255 code units as fit cuts it.
pub(crate) fn append_b_varchar(out: &mut Vec<u8>, s: &str) {
    let mut u = ucs2(s);
    u.truncate(510);
    out.push(u8::try_from(u.len() / 2).unwrap_or(u8::MAX));
    out.extend_from_slice(&u);
}

/// A US_VARCHAR appended, `s` cut to 65535 code units.
pub(crate) fn append_us_varchar(out: &mut Vec<u8>, s: &str) {
    let mut u = ucs2(s);
    u.truncate(2 * usize::from(u16::MAX));
    out.extend_from_slice(&u16::try_from(u.len() / 2).unwrap_or(u16::MAX).to_le_bytes());
    out.extend_from_slice(&u);
}
