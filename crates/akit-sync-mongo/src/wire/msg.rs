//! `OP_MSG` (fit's `msg.go`): a 16-byte header (length, request ID, response to, op code), a
//! `u32` of flags, then sections: kind 0 is the command's body, one document; kind 1 is a
//! sequence of documents with an identifier, as an insert's `documents`. A CRC-32C of the
//! message ends it when the checksum flag is set: read and checked when a reply has one, never
//! sent.

use akio_crypto::crc::crc32c;

use super::bson::{Raw, cstring_end, doc_size, le_i32, le_u32, skip};
use super::encode::len_i32;
use super::errors::{Error, malformed, other};

/// `OP_MSG`'s op code.
pub const OP_MSG: u32 = 2013;
/// The size of a message's header.
pub const HEADER_SIZE: usize = 16;
/// The flag of a message that ends with a CRC-32C.
pub const FLAG_CHECKSUM: u32 = 1 << 0;
/// The flag of a message that another follows without a request.
pub const FLAG_MORE_TO_COME: u32 = 1 << 1;
/// The flags a reader must know are bits 0 to 15.
const FLAGS_REQUIRED: u32 = 0xFFFF;
/// The largest message sent or read by default, below the servers' own
/// `maxMessageSizeBytes`.
pub const MAX_MESSAGE_BYTES: usize = 48_000_000;

/// A kind 1 section: documents sent beside the body, under the name of the body's field they
/// stand for, as `documents` for an insert, `updates` for an update and `deletes` for a delete.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sequence<'a> {
    /// The field's name.
    pub id: &'a str,
    /// The documents.
    pub docs: Vec<Raw<'a>>,
}

/// A message read by [`parse_msg`]; its documents share the message's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Msg<'a> {
    /// The flags.
    pub flags: u32,
    /// The body.
    pub body: Raw<'a>,
    /// The sequences, in order.
    pub seqs: Vec<Sequence<'a>>,
}

/// Appends an `OP_MSG` of `body` and `seqs` with the request ID `id` to `dst`.
///
/// # Errors
///
/// A sequence's name with a 0 byte; a message or a sequence past `i32`'s length. `dst` is then
/// as it was.
pub fn append_msg(
    dst: &mut Vec<u8>,
    id: i32,
    body: Raw<'_>,
    seqs: &[Sequence<'_>],
) -> Result<(), Error> {
    let start = dst.len();
    let r = write_msg(dst, start, id, body, seqs);
    if r.is_err() {
        dst.truncate(start);
    }
    r
}

fn write_msg(
    dst: &mut Vec<u8>,
    start: usize,
    id: i32,
    body: Raw<'_>,
    seqs: &[Sequence<'_>],
) -> Result<(), Error> {
    dst.extend_from_slice(&[0; 4]);
    dst.extend_from_slice(&id.to_le_bytes());
    dst.extend_from_slice(&0i32.to_le_bytes());
    dst.extend_from_slice(&OP_MSG.to_le_bytes());
    dst.extend_from_slice(&0u32.to_le_bytes());
    dst.push(0);
    dst.extend_from_slice(body.0);
    for s in seqs {
        if s.id.contains('\0') {
            return Err(other(format!("a sequence {:?} with a 0 byte", s.id)));
        }
        dst.push(1);
        let at = dst.len();
        dst.extend_from_slice(&[0; 4]);
        dst.extend_from_slice(s.id.as_bytes());
        dst.push(0);
        for d in &s.docs {
            dst.extend_from_slice(d.0);
        }
        put_len(dst, at)?;
    }
    put_len(dst, start)
}

/// Writes the length of what `dst` holds from `at` at `at`.
fn put_len(dst: &mut [u8], at: usize) -> Result<(), Error> {
    let n = len_i32(dst.len().saturating_sub(at))?;
    if let Some(b) = dst.get_mut(at..at.saturating_add(4)) {
        b.copy_from_slice(&n);
    }
    Ok(())
}

/// The size of the message [`append_msg`] would write.
#[must_use]
pub fn msg_size(body: Raw<'_>, seqs: &[Sequence<'_>]) -> usize {
    let mut n = (HEADER_SIZE + 4 + 1).saturating_add(body.0.len());
    for s in seqs {
        n = n.saturating_add(1 + 4 + 1).saturating_add(s.id.len());
        for d in &s.docs {
            n = n.saturating_add(d.0.len());
        }
    }
    n
}

/// Checks that a message of `n` bytes is not larger than `max`.
///
/// # Errors
///
/// A message larger than `max`.
pub fn check_size(n: usize, max: usize) -> Result<(), Error> {
    if n > max {
        return Err(other(format!(
            "a message of {n} bytes is larger than the server's {max}"
        )));
    }
    Ok(())
}

/// Checks an answer's header, read before the rest: its length from `HEADER_SIZE + 5` to `max`,
/// an answer to the request `id`, of op code `OP_MSG`. Returns the whole message's length,
/// the header included, so that no more is read than that.
///
/// # Errors
///
/// [`Error::Malformed`] saying which of them is wrong.
pub fn read_header(hdr: &[u8; HEADER_SIZE], id: i32, max: usize) -> Result<usize, Error> {
    let n = le_i32(hdr).unwrap_or(0);
    let size = usize::try_from(n)
        .ok()
        .filter(|&s| s >= HEADER_SIZE + 5 && s <= max)
        .ok_or_else(|| malformed(format!("an answer of {n} bytes, the most is {max}")))?;
    let to = le_i32(skip(hdr, 8)).unwrap_or(0);
    if to != id {
        return Err(malformed(format!("an answer to request {to}, not {id}")));
    }
    let op = le_u32(skip(hdr, 12)).unwrap_or(0);
    if op != OP_MSG {
        return Err(malformed(format!("an answer of op code {op}, not OP_MSG")));
    }
    Ok(size)
}

/// Reads an `OP_MSG`: `msg` is the whole message, its header included. Its checksum, when it
/// has one, is checked. The documents it returns share `msg`.
///
/// # Errors
///
/// A message cut or malformed, with unknown required flags, a checksum that does not match, two
/// bodies or none.
pub fn parse_msg(msg: &[u8]) -> Result<Msg<'_>, Error> {
    if msg.len() < HEADER_SIZE + 4 + 1 {
        return Err(malformed(format!("an OP_MSG of {} bytes", msg.len())));
    }
    let flags = le_u32(skip(msg, HEADER_SIZE)).unwrap_or(0);
    if flags & FLAGS_REQUIRED & !(FLAG_CHECKSUM | FLAG_MORE_TO_COME) != 0 {
        return Err(other(format!(
            "an OP_MSG with unknown required flags {flags:#x}"
        )));
    }
    let mut b = skip(msg, HEADER_SIZE + 4);
    if flags & FLAG_CHECKSUM != 0 {
        if b.len() < 4 {
            return Err(malformed("an OP_MSG's checksum cut"));
        }
        let end = msg.len().saturating_sub(4);
        let (covered, sum) = msg.split_at(end);
        if Some(crc32c(covered)) != le_u32(sum) {
            return Err(other("an OP_MSG's checksum does not match"));
        }
        b = b.get(..b.len().saturating_sub(4)).unwrap_or_default();
    }
    let mut body = None;
    let mut seqs = Vec::new();
    while let Some((&kind, rest)) = b.split_first() {
        b = rest;
        match kind {
            0 => {
                if body.is_some() {
                    return Err(malformed("an OP_MSG with two bodies"));
                }
                let n = doc_size(b, 0)?;
                body = Some(Raw(b.get(..n).unwrap_or_default()));
                b = skip(b, n);
            }
            1 => {
                let n = le_i32(b).ok_or_else(|| malformed("a sequence's length cut"))?;
                let size = usize::try_from(n)
                    .ok()
                    .filter(|&s| s >= 5 && s <= b.len())
                    .ok_or_else(|| malformed(format!("a sequence's length {n}")))?;
                let sec = b.get(4..size).unwrap_or_default();
                b = skip(b, size);
                let i = cstring_end(sec)
                    .ok_or_else(|| malformed("a sequence's name not ended by 0"))?;
                let id = std::str::from_utf8(sec.get(..i).unwrap_or_default())
                    .map_err(|_| malformed("a sequence's name not UTF-8"))?;
                let mut s = Sequence {
                    id,
                    docs: Vec::new(),
                };
                let mut sec = skip(sec, i.saturating_add(1));
                while !sec.is_empty() {
                    let dn = doc_size(sec, 0)?;
                    s.docs.push(Raw(sec.get(..dn).unwrap_or_default()));
                    sec = skip(sec, dn);
                }
                seqs.push(s);
            }
            _ => return Err(malformed(format!("an OP_MSG section of kind {kind}"))),
        }
    }
    let body = body.ok_or_else(|| malformed("an OP_MSG without a body"))?;
    Ok(Msg { flags, body, seqs })
}
