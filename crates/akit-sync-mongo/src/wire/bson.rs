//! BSON read in place (fit's `bson.go`): a document's bytes checked, walked and looked up, and
//! each value's accessors.

use std::borrow::Cow;
use std::fmt;

use akit_sync::Time;

use super::errors::{Error, malformed, other};

/// A double.
pub const TYPE_DOUBLE: u8 = 0x01;
/// A UTF-8 string.
pub const TYPE_STRING: u8 = 0x02;
/// An embedded document.
pub const TYPE_DOCUMENT: u8 = 0x03;
/// An array.
pub const TYPE_ARRAY: u8 = 0x04;
/// Binary data of a subtype.
pub const TYPE_BINARY: u8 = 0x05;
/// The deprecated undefined.
pub const TYPE_UNDEFINED: u8 = 0x06;
/// An `ObjectId`.
pub const TYPE_OBJECT_ID: u8 = 0x07;
/// A bool.
pub const TYPE_BOOL: u8 = 0x08;
/// A UTC datetime, milliseconds since the epoch.
pub const TYPE_DATETIME: u8 = 0x09;
/// null.
pub const TYPE_NULL: u8 = 0x0A;
/// A regular expression.
pub const TYPE_REGEX: u8 = 0x0B;
/// The deprecated `DBPointer`.
pub const TYPE_DB_POINTER: u8 = 0x0C;
/// JavaScript code.
pub const TYPE_JAVASCRIPT: u8 = 0x0D;
/// The deprecated symbol.
pub const TYPE_SYMBOL: u8 = 0x0E;
/// JavaScript code with a scope.
pub const TYPE_CODE_WITH_SCOPE: u8 = 0x0F;
/// A 32-bit integer.
pub const TYPE_INT32: u8 = 0x10;
/// A timestamp.
pub const TYPE_TIMESTAMP: u8 = 0x11;
/// A 64-bit integer.
pub const TYPE_INT64: u8 = 0x12;
/// A decimal128.
pub const TYPE_DECIMAL128: u8 = 0x13;
/// The value below every other.
pub const TYPE_MIN_KEY: u8 = 0xFF;
/// The value above every other.
pub const TYPE_MAX_KEY: u8 = 0x7F;

/// The deepest nesting of documents and arrays read or written.
pub const MAX_DEPTH: usize = 200;

/// The little-endian `u32` at the start of `b`.
pub(crate) fn le_u32(b: &[u8]) -> Option<u32> {
    let a: [u8; 4] = b.get(..4)?.try_into().ok()?;
    Some(u32::from_le_bytes(a))
}

/// The little-endian `i32` at the start of `b`.
pub(crate) fn le_i32(b: &[u8]) -> Option<i32> {
    let a: [u8; 4] = b.get(..4)?.try_into().ok()?;
    Some(i32::from_le_bytes(a))
}

/// The little-endian `u64` at the start of `b`.
pub(crate) fn le_u64(b: &[u8]) -> Option<u64> {
    let a: [u8; 8] = b.get(..8)?.try_into().ok()?;
    Some(u64::from_le_bytes(a))
}

/// `b` past its first `n` bytes; empty when it is shorter.
pub(crate) fn skip(b: &[u8], n: usize) -> &[u8] {
    b.get(n..).unwrap_or_default()
}

/// Where the first 0 of `b` is.
pub(crate) fn cstring_end(b: &[u8]) -> Option<usize> {
    b.iter().position(|&c| c == 0)
}

/// A length read from the wire as a `usize`, when it is not negative.
fn len_of(n: i32) -> Option<usize> {
    usize::try_from(n).ok()
}

/// Checks the document at the start of `b` and returns its length.
pub(crate) fn doc_size(b: &[u8], depth: usize) -> Result<usize, Error> {
    if depth > MAX_DEPTH {
        return Err(malformed(format!("nested deeper than {MAX_DEPTH}")));
    }
    if b.len() < 5 {
        return Err(malformed(format!("a document of {} bytes", b.len())));
    }
    let n = le_i32(b).unwrap_or(0);
    let size = len_of(n)
        .filter(|&s| s >= 5 && s <= b.len())
        .ok_or_else(|| malformed(format!("a document's length {n} of {} bytes", b.len())))?;
    let Some((&last, elems)) = b.get(4..size).and_then(<[u8]>::split_last) else {
        return Err(malformed("a document cut"));
    };
    if last != 0 {
        return Err(malformed("a document not ended by 0"));
    }
    let mut rest = elems;
    while let Some((&t, r)) = rest.split_first() {
        let k = cstring_end(r).ok_or_else(|| malformed("a key not ended by 0"))?;
        let r = skip(r, k.saturating_add(1));
        let sz = value_size(t, r, depth)?;
        rest = skip(r, sz);
    }
    Ok(size)
}

/// Checks the BSON string at the start of `b` and returns its length.
pub(crate) fn str_size(b: &[u8]) -> Result<usize, Error> {
    let n = le_i32(b).ok_or_else(|| malformed("a string's length cut"))?;
    let size = len_of(n)
        .filter(|&s| s >= 1 && s <= b.len().saturating_sub(4))
        .ok_or_else(|| malformed(format!("a string's length {n}")))?;
    if b.get(size.saturating_add(3)) != Some(&0) {
        return Err(malformed("a string not ended by 0"));
    }
    Ok(size.saturating_add(4))
}

/// Checks the value of type `t` at the start of `b` and returns its length.
pub(crate) fn value_size(t: u8, b: &[u8], depth: usize) -> Result<usize, Error> {
    let fixed = match t {
        TYPE_DOUBLE | TYPE_DATETIME | TYPE_INT64 | TYPE_TIMESTAMP => 8,
        TYPE_DECIMAL128 => 16,
        TYPE_OBJECT_ID => 12,
        TYPE_INT32 => 4,
        TYPE_BOOL => {
            return match b.first() {
                Some(0 | 1) => Ok(1),
                _ => Err(malformed("a bool")),
            };
        }
        TYPE_NULL | TYPE_UNDEFINED | TYPE_MIN_KEY | TYPE_MAX_KEY => return Ok(0),
        TYPE_STRING | TYPE_JAVASCRIPT | TYPE_SYMBOL => return str_size(b),
        TYPE_DOCUMENT | TYPE_ARRAY => return doc_size(b, depth.saturating_add(1)),
        TYPE_BINARY => return binary_size(b),
        TYPE_REGEX => {
            let i = cstring_end(b).ok_or_else(|| malformed("a regex's pattern not ended by 0"))?;
            let j = cstring_end(skip(b, i.saturating_add(1)))
                .ok_or_else(|| malformed("a regex's options not ended by 0"))?;
            return Ok(i.saturating_add(j).saturating_add(2));
        }
        TYPE_DB_POINTER => {
            let n = str_size(b)?;
            if b.len() < n.saturating_add(12) {
                return Err(malformed("a DBPointer cut"));
            }
            return Ok(n.saturating_add(12));
        }
        TYPE_CODE_WITH_SCOPE => return code_with_scope_size(b, depth),
        _ => return Err(malformed(format!("type 0x{t:02x}"))),
    };
    if b.len() < fixed {
        return Err(malformed(format!("a value of type 0x{t:02x} cut")));
    }
    Ok(fixed)
}

fn binary_size(b: &[u8]) -> Result<usize, Error> {
    if b.len() < 5 {
        return Err(malformed("a binary's length cut"));
    }
    let n = le_i32(b).unwrap_or(-1);
    let size = len_of(n)
        .filter(|&s| s <= b.len().saturating_sub(5))
        .ok_or_else(|| malformed(format!("a binary's length {n}")))?;
    if b.get(4) == Some(&2) {
        let inner = le_i32(skip(b, 5)).and_then(len_of);
        if size < 4 || inner != Some(size.saturating_sub(4)) {
            return Err(malformed("an old binary's inner length"));
        }
    }
    Ok(size.saturating_add(5))
}

fn code_with_scope_size(b: &[u8], depth: usize) -> Result<usize, Error> {
    let n = le_i32(b).ok_or_else(|| malformed("a code with scope cut"))?;
    let size = len_of(n)
        .filter(|&s| s >= 4 + 5 + 5 && s <= b.len())
        .ok_or_else(|| malformed(format!("a code with scope's length {n}")))?;
    let whole = b.get(4..size).unwrap_or_default();
    let s = str_size(whole)?;
    let d = doc_size(skip(whole, s), depth.saturating_add(1))?;
    if s.saturating_add(d).saturating_add(4) != size {
        return Err(malformed("a code with scope's parts"));
    }
    Ok(size)
}

/// One BSON document as it is on the wire, borrowed. The documents a reply holds share its
/// buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Raw<'a>(pub &'a [u8]);

/// One BSON value: its type and its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RawValue<'a> {
    /// The value's type, one of the `TYPE_` constants.
    pub typ: u8,
    /// Its bytes.
    pub data: &'a [u8],
}

/// The elements of a [`Raw`] in order, each its key and its value, or the error that ends the
/// walk.
#[derive(Debug, Clone)]
pub struct Elems<'a> {
    rest: &'a [u8],
    err: Option<String>,
}

impl<'a> Iterator for Elems<'a> {
    type Item = Result<(Cow<'a, str>, RawValue<'a>), Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(e) = self.err.take() {
            self.rest = &[];
            return Some(Err(malformed(e)));
        }
        let (&t, r) = self.rest.split_first()?;
        let Some(k) = cstring_end(r) else {
            self.rest = &[];
            return Some(Err(malformed("a key not ended by 0")));
        };
        let key = String::from_utf8_lossy(r.get(..k).unwrap_or_default());
        let r = skip(r, k.saturating_add(1));
        match value_size(t, r, 0) {
            Ok(sz) => {
                self.rest = skip(r, sz);
                Some(Ok((
                    key,
                    RawValue {
                        typ: t,
                        data: r.get(..sz).unwrap_or_default(),
                    },
                )))
            }
            Err(e) => {
                self.rest = &[];
                Some(Err(e))
            }
        }
    }
}

impl<'a> Raw<'a> {
    /// Checks that the document is one whole, well-formed document, nested no deeper than
    /// [`MAX_DEPTH`] levels.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] saying what is wrong.
    pub fn validate(self) -> Result<(), Error> {
        let n = doc_size(self.0, 0)?;
        if n != self.0.len() {
            return Err(malformed(format!(
                "{} bytes after the document",
                self.0.len().saturating_sub(n)
            )));
        }
        Ok(())
    }

    /// The document's elements in order; a malformed document ends the walk with an error.
    #[must_use]
    pub fn iter(self) -> Elems<'a> {
        let b = self.0;
        let n = le_i32(b).and_then(len_of).unwrap_or(0);
        match b.get(4..n).and_then(<[u8]>::split_last) {
            Some((0, elems)) if n >= 5 => Elems {
                rest: elems,
                err: None,
            },
            _ => Elems {
                rest: &[],
                err: Some(if b.len() < 5 {
                    format!("a document of {} bytes", b.len())
                } else {
                    format!("a document's length {n} of {} bytes", b.len())
                }),
            },
        }
    }

    /// Calls `f` with each element in order, until `f` returns an error, which it returns.
    ///
    /// # Errors
    ///
    /// `f`'s error, or [`Error::Malformed`] for a malformed document.
    pub fn each(
        self,
        mut f: impl FnMut(&str, RawValue<'a>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        for e in self.iter() {
            let (k, v) = e?;
            f(&k, v)?;
        }
        Ok(())
    }

    /// The value of the first element named `key`.
    #[must_use]
    pub fn lookup(self, key: &str) -> Option<RawValue<'a>> {
        for e in self.iter() {
            match e {
                Ok((k, v)) if k == key => return Some(v),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    }

    /// The keys in order; `None` for a malformed document.
    #[must_use]
    pub fn keys(self) -> Option<Vec<String>> {
        self.iter()
            .map(|e| e.map(|(k, _)| k.into_owned()))
            .collect::<Result<Vec<_>, _>>()
            .ok()
    }
}

impl fmt::Display for Raw<'_> {
    /// The document as plain JSON, for messages and logs; `<error>` when it cannot be.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = match self.value() {
            Ok(v) => v,
            Err(e) => return write!(f, "<{e}>"),
        };
        let mut s = String::new();
        match akit_sync::append_plain(&mut s, &v) {
            Ok(()) => f.write_str(&s),
            Err(e) => write!(f, "<{e}>"),
        }
    }
}

impl<'a> RawValue<'a> {
    /// A document's or an array's bytes; `None` for another type.
    #[must_use]
    pub fn document(self) -> Option<Raw<'a>> {
        matches!(self.typ, TYPE_DOCUMENT | TYPE_ARRAY).then_some(Raw(self.data))
    }

    /// An array's elements in order, up to a malformed one; `None` for another type.
    #[must_use]
    pub fn array(self) -> Option<Vec<RawValue<'a>>> {
        if self.typ != TYPE_ARRAY {
            return None;
        }
        Some(
            Raw(self.data)
                .iter()
                .map_while(Result::ok)
                .map(|(_, v)| v)
                .collect(),
        )
    }

    /// A string's, a symbol's or JavaScript's text.
    #[must_use]
    pub fn string_value(self) -> Option<Cow<'a, str>> {
        match self.typ {
            TYPE_STRING | TYPE_SYMBOL | TYPE_JAVASCRIPT if self.data.len() >= 5 => {
                let end = self.data.len().saturating_sub(1);
                Some(String::from_utf8_lossy(self.data.get(4..end)?))
            }
            _ => None,
        }
    }

    /// An int32's or int64's value, or a double's that is a whole number.
    #[must_use]
    pub fn int(self) -> Option<i64> {
        match (self.typ, self.data.len()) {
            (TYPE_INT32, 4) => le_i32(self.data).map(i64::from),
            (TYPE_INT64, 8) => le_u64(self.data).map(|u| i64::from_le_bytes(u.to_le_bytes())),
            (TYPE_DOUBLE, 8) => {
                let f = f64::from_bits(le_u64(self.data)?);
                // -2^63 <= f < 2^63 and whole: the cast is exact.
                let min = i64::MIN as f64;
                #[allow(clippy::cast_possible_truncation)]
                (f == f.trunc() && f >= min && f < -min).then_some(f as i64)
            }
            _ => None,
        }
    }

    /// A double's value, or an integer's as a float.
    #[must_use]
    pub fn float(self) -> Option<f64> {
        if self.typ == TYPE_DOUBLE && self.data.len() == 8 {
            return le_u64(self.data).map(f64::from_bits);
        }
        #[allow(clippy::cast_precision_loss)]
        self.int().map(|i| i as f64)
    }

    /// A bool's value.
    #[must_use]
    pub fn bool(self) -> Option<bool> {
        match (self.typ, self.data) {
            (TYPE_BOOL, [b]) => Some(*b == 1),
            _ => None,
        }
    }

    /// Whether the value is true, a non-zero number, or another type that is not null: what
    /// MongoDB reads as true in a flag such as `ok`.
    #[must_use]
    pub fn truthy(self) -> bool {
        match self.typ {
            TYPE_BOOL => self.bool().unwrap_or(false),
            TYPE_INT32 | TYPE_INT64 | TYPE_DOUBLE => self.float().is_some_and(|f| f != 0.0),
            TYPE_NULL | TYPE_UNDEFINED | 0 => false,
            _ => true,
        }
    }

    /// An `ObjectId`'s value.
    #[must_use]
    pub fn object_id(self) -> Option<ObjectId> {
        if self.typ != TYPE_OBJECT_ID {
            return None;
        }
        self.data.try_into().ok().map(ObjectId)
    }

    /// A datetime's milliseconds since the epoch.
    #[must_use]
    pub fn datetime(self) -> Option<i64> {
        if self.typ != TYPE_DATETIME || self.data.len() != 8 {
            return None;
        }
        le_u64(self.data).map(|u| i64::from_le_bytes(u.to_le_bytes()))
    }

    /// A datetime's value, in UTC.
    #[must_use]
    pub fn time(self) -> Option<Time> {
        self.datetime().map(time_of_millis)
    }

    /// A timestamp's value.
    #[must_use]
    pub fn timestamp(self) -> Option<Timestamp> {
        if self.typ != TYPE_TIMESTAMP || self.data.len() != 8 {
            return None;
        }
        Some(Timestamp {
            i: le_u32(self.data)?,
            t: le_u32(skip(self.data, 4))?,
        })
    }

    /// A binary's subtype and data; the data of the old subtype 2 is without its inner length.
    #[must_use]
    pub fn binary(self) -> Option<(u8, &'a [u8])> {
        if self.typ != TYPE_BINARY || self.data.len() < 5 {
            return None;
        }
        let subtype = *self.data.get(4)?;
        let mut data = skip(self.data, 5);
        if subtype == 2 && data.len() >= 4 {
            data = skip(data, 4);
        }
        Some((subtype, data))
    }
}

/// The instant `ms` milliseconds after the epoch, in UTC.
pub(crate) fn time_of_millis(ms: i64) -> Time {
    let secs = ms.div_euclid(1000);
    let nanos = u32::try_from(ms.rem_euclid(1000))
        .unwrap_or(0)
        .saturating_mul(1_000_000);
    Time::utc(secs, nanos)
}

/// A BSON `ObjectId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ObjectId(pub [u8; 12]);

impl fmt::Display for ObjectId {
    /// The id as 24 hexadecimal digits.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

/// The value of one hexadecimal digit.
fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c.wrapping_sub(b'0')),
        b'a'..=b'f' => Some(c.wrapping_sub(b'a').wrapping_add(10)),
        b'A'..=b'F' => Some(c.wrapping_sub(b'A').wrapping_add(10)),
        _ => None,
    }
}

/// The value of one or two hexadecimal digits.
pub(crate) fn hex_byte(s: &[u8]) -> Option<u8> {
    match s {
        [a] => hex_digit(*a),
        [a, b] => Some(hex_digit(*a)?.wrapping_shl(4) | hex_digit(*b)?),
        _ => None,
    }
}

impl ObjectId {
    /// Reads 24 hexadecimal digits.
    ///
    /// # Errors
    ///
    /// A string that is not 24 hexadecimal digits.
    pub fn parse(s: &str) -> Result<ObjectId, Error> {
        if s.len() != 24 {
            return Err(other(format!(
                "an ObjectId of {} characters",
                s.chars().count()
            )));
        }
        let mut id = [0u8; 12];
        for (o, pair) in id.iter_mut().zip(s.as_bytes().chunks(2)) {
            *o = hex_byte(pair).ok_or_else(|| other(format!("an ObjectId {s:?}")))?;
        }
        Ok(ObjectId(id))
    }
}

/// A BSON timestamp: seconds and an ordinal within them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Timestamp {
    /// The seconds since the epoch.
    pub t: u32,
    /// The ordinal within them.
    pub i: u32,
}

/// BSON binary data of a subtype.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Binary {
    /// The subtype: 0 generic, 4 a UUID.
    pub subtype: u8,
    /// The data.
    pub data: Vec<u8>,
}

/// A BSON regular expression.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Regex {
    /// The pattern.
    pub pattern: String,
    /// The options, as `im`.
    pub options: String,
}
