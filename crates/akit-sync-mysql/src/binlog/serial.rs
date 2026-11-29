//! MySQL's serialization (`libs/mysql/serialization`), which MySQL 8.3's tagged GTID event and
//! 8.0.26's heartbeat v2 are written in (fit's `serial.go`): the format's version, then a
//! message: its size (from the version on) and the ID of its last field a reader must know, then
//! fields, each its ID and its value; a field left out is not written. Integers are
//! variable-length: the count of the first byte's trailing one bits, plus one, is the integer's
//! length in bytes, little-endian, the value after those bits; nine bytes are a 0xff and eight
//! bytes of value. A signed integer has its sign in the lowest bit of the value (zigzag). A
//! string is its length and its bytes; a fixed array of bytes is each byte as an integer.

use super::rd::{le_uint, size};
use super::{Error, malformed, unsupported};

/// An unsigned variable-length integer from `b`, and how many bytes it took; 0 when `b` is too
/// short.
pub(crate) fn read_varlen(b: &[u8]) -> (u64, usize) {
    let Some(&first) = b.first() else {
        return (0, 0);
    };
    let n = usize::try_from(first.trailing_ones())
        .unwrap_or(9)
        .saturating_add(1)
        .min(9);
    let Some(v) = b.get(..n) else {
        return (0, 0);
    };
    if n == 9 {
        return (le_uint(v.get(1..).unwrap_or_default()), 9);
    }
    // n is 1 to 8: the shift stays below 64.
    (
        le_uint(v)
            .checked_shr(u32::try_from(n).unwrap_or(u32::MAX))
            .unwrap_or(0),
        n,
    )
}

/// Reads the fields of a message.
#[derive(Debug)]
pub(crate) struct Message<'a> {
    b: &'a [u8],
    /// The ID of the field read last.
    pub(crate) id: u64,
    /// The first error met; no field is read after it.
    pub(crate) err: Option<Error>,
    last: u64,
}

impl<'a> Message<'a> {
    pub(crate) fn read(b: &'a [u8]) -> Result<Message<'a>, Error> {
        let (_, v) = read_varlen(b);
        let (sz, n) = read_varlen(b.get(v..).unwrap_or_default());
        let start = v.saturating_add(n);
        if v == 0 || n == 0 || sz < start as u64 || sz > b.len() as u64 {
            return Err(malformed("message size"));
        }
        let b = b.get(start..size(sz)).unwrap_or_default();
        let (last, k) = read_varlen(b);
        if k == 0 {
            return Err(malformed("message header"));
        }
        Ok(Message {
            b: b.get(k..).unwrap_or_default(),
            id: 0,
            err: None,
            last,
        })
    }

    /// Reads the next field's ID; false at the end or after an error.
    pub(crate) fn next(&mut self) -> bool {
        if self.err.is_some() || self.b.is_empty() {
            return false;
        }
        self.id = self.varlen();
        self.err.is_none()
    }

    fn varlen(&mut self) -> u64 {
        let (v, n) = read_varlen(self.b);
        if n == 0 {
            self.fail();
            return 0;
        }
        self.b = self.b.get(n..).unwrap_or_default();
        v
    }

    fn fail(&mut self) {
        if self.err.is_none() {
            self.err = Some(malformed(format!("message field {}", self.id)));
        }
        self.b = &[];
    }

    pub(crate) fn uint(&mut self) -> u64 {
        self.varlen()
    }

    pub(crate) fn int(&mut self) -> i64 {
        let v = self.varlen();
        let mag = i64::try_from(v >> 1).unwrap_or(i64::MAX);
        if v & 1 == 0 { mag } else { !mag }
    }

    /// Reads a fixed array of bytes, each an integer, into `b`.
    pub(crate) fn bytes(&mut self, b: &mut [u8]) {
        for c in b {
            let [x, ..] = self.varlen().to_le_bytes();
            *c = x;
        }
    }

    pub(crate) fn fixed(&mut self, n: usize) -> Option<&'a [u8]> {
        match self.b.split_at_checked(n) {
            Some((v, rest)) => {
                self.b = rest;
                Some(v)
            }
            None => {
                self.fail();
                None
            }
        }
    }

    pub(crate) fn str(&mut self) -> &'a [u8] {
        let n = self.varlen();
        self.fixed(size(n)).unwrap_or_default()
    }

    /// A field this module does not know, which a reader may skip only past the last one it must
    /// know; its size is not written, so the rest of the message is skipped.
    pub(crate) fn skip(&mut self) {
        if self.id <= self.last {
            self.err = Some(unsupported(format!(
                "unknown field {} of a message",
                self.id
            )));
        }
        self.b = &[];
    }
}

#[cfg(test)]
impl<'a> Message<'a> {
    pub(crate) fn of(b: &'a [u8]) -> Message<'a> {
        Message {
            b,
            id: 0,
            err: None,
            last: 0,
        }
    }
}
