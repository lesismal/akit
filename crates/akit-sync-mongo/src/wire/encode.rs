//! BSON written from commands (fit's `encode.go`): a [`D`] of elements in order, each a key and
//! a [`Bson`] value.

use akit_sync::{Time, Value};

use super::bson::{
    Binary, ObjectId, Raw, Regex, TYPE_ARRAY, TYPE_BINARY, TYPE_BOOL, TYPE_DATETIME,
    TYPE_DECIMAL128, TYPE_DOCUMENT, TYPE_DOUBLE, TYPE_INT32, TYPE_INT64, TYPE_MAX_KEY,
    TYPE_MIN_KEY, TYPE_NULL, TYPE_OBJECT_ID, TYPE_REGEX, TYPE_STRING, TYPE_TIMESTAMP,
    TYPE_UNDEFINED, Timestamp,
};
use super::decimal128::Decimal128;
use super::errors::{Error, other};
use super::value::append_value;

/// A BSON document written in order, as a command is.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct D(pub Vec<E>);

impl D {
    /// An empty document.
    #[must_use]
    pub fn new() -> D {
        D(Vec::new())
    }

    /// Appends the element `key` of `value`.
    pub fn push(&mut self, key: impl Into<String>, value: impl Into<Bson>) {
        self.0.push(E::new(key, value));
    }
}

/// One element of a [`D`].
#[derive(Debug, Clone, PartialEq)]
pub struct E {
    /// The element's key.
    pub key: String,
    /// Its value.
    pub value: Bson,
}

impl E {
    /// The element `key` of `value`.
    #[must_use]
    pub fn new(key: impl Into<String>, value: impl Into<Bson>) -> E {
        E {
            key: key.into(),
            value: value.into(),
        }
    }
}

/// A BSON array.
pub type A = Vec<Bson>;

/// A value [`marshal`] writes.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Bson {
    /// null.
    #[default]
    Null,
    /// A bool.
    Bool(bool),
    /// An int32.
    Int32(i32),
    /// An int64.
    Int64(i64),
    /// A double.
    Double(f64),
    /// A string.
    String(String),
    /// Binary data; the old subtype 2 is written with its inner length.
    Binary(Binary),
    /// An `ObjectId`.
    ObjectId(ObjectId),
    /// A timestamp.
    Timestamp(Timestamp),
    /// A datetime, milliseconds since the epoch.
    DateTime(i64),
    /// A regular expression.
    Regex(Regex),
    /// A decimal128.
    Decimal128(Decimal128),
    /// The value below every other.
    MinKey,
    /// The value above every other.
    MaxKey,
    /// The deprecated undefined.
    Undefined,
    /// A document.
    Document(D),
    /// An array.
    Array(A),
    /// A document written as it is, checked first.
    Raw(Vec<u8>),
    /// A value of a type and its bytes, written as they are.
    RawValue(u8, Vec<u8>),
    /// A record value, written as [`marshal_value`](super::marshal_value) writes it.
    Value(Value),
}

impl From<()> for Bson {
    fn from((): ()) -> Bson {
        Bson::Null
    }
}

impl From<bool> for Bson {
    fn from(b: bool) -> Bson {
        Bson::Bool(b)
    }
}

impl From<i32> for Bson {
    fn from(i: i32) -> Bson {
        Bson::Int32(i)
    }
}

impl From<i64> for Bson {
    fn from(i: i64) -> Bson {
        Bson::Int64(i)
    }
}

impl From<f64> for Bson {
    fn from(f: f64) -> Bson {
        Bson::Double(f)
    }
}

impl From<&str> for Bson {
    fn from(s: &str) -> Bson {
        Bson::String(s.to_owned())
    }
}

impl From<String> for Bson {
    fn from(s: String) -> Bson {
        Bson::String(s)
    }
}

impl From<Vec<u8>> for Bson {
    /// Binary data of subtype 0.
    fn from(data: Vec<u8>) -> Bson {
        Bson::Binary(Binary { subtype: 0, data })
    }
}

impl From<&[u8]> for Bson {
    /// Binary data of subtype 0.
    fn from(data: &[u8]) -> Bson {
        Bson::from(data.to_vec())
    }
}

impl From<Binary> for Bson {
    fn from(b: Binary) -> Bson {
        Bson::Binary(b)
    }
}

impl From<ObjectId> for Bson {
    fn from(id: ObjectId) -> Bson {
        Bson::ObjectId(id)
    }
}

impl From<Timestamp> for Bson {
    fn from(ts: Timestamp) -> Bson {
        Bson::Timestamp(ts)
    }
}

impl From<Time> for Bson {
    /// A datetime, rounded down to the millisecond.
    fn from(t: Time) -> Bson {
        Bson::DateTime(unix_milli(&t))
    }
}

impl From<Regex> for Bson {
    fn from(r: Regex) -> Bson {
        Bson::Regex(r)
    }
}

impl From<Decimal128> for Bson {
    fn from(d: Decimal128) -> Bson {
        Bson::Decimal128(d)
    }
}

impl From<D> for Bson {
    fn from(d: D) -> Bson {
        Bson::Document(d)
    }
}

impl From<A> for Bson {
    fn from(a: A) -> Bson {
        Bson::Array(a)
    }
}

impl From<Vec<D>> for Bson {
    /// An array of documents.
    fn from(ds: Vec<D>) -> Bson {
        Bson::Array(ds.into_iter().map(Bson::Document).collect())
    }
}

impl From<Raw<'_>> for Bson {
    fn from(r: Raw<'_>) -> Bson {
        Bson::Raw(r.0.to_vec())
    }
}

impl From<Value> for Bson {
    fn from(v: Value) -> Bson {
        Bson::Value(v)
    }
}

/// `t`'s milliseconds since the epoch, rounded down; saturated past `i64`'s range.
pub(crate) fn unix_milli(t: &Time) -> i64 {
    t.secs
        .saturating_mul(1000)
        .saturating_add(i64::from(t.nanos / 1_000_000))
}

/// Writes `d` as BSON.
///
/// # Errors
///
/// A key with a 0 byte, a value that cannot be written, a document past `i32`'s length.
pub fn marshal(d: &D) -> Result<Vec<u8>, Error> {
    let mut b = Vec::new();
    append_document(&mut b, d)?;
    Ok(b)
}

/// Appends `d` as BSON to `dst`; on an error, `dst` is as it was.
///
/// # Errors
///
/// As [`marshal`].
pub fn append_document(dst: &mut Vec<u8>, d: &D) -> Result<(), Error> {
    let start = dst.len();
    let r = (|| {
        dst.extend_from_slice(&[0; 4]);
        for e in &d.0 {
            append_elem(dst, &e.key, &e.value)?;
        }
        end_document(dst, start)
    })();
    if r.is_err() {
        dst.truncate(start);
    }
    r
}

/// Ends the document begun at `start`: its 0 and its length.
pub(crate) fn end_document(dst: &mut Vec<u8>, start: usize) -> Result<(), Error> {
    dst.push(0);
    let n = len_i32(dst.len().saturating_sub(start))?;
    if let Some(at) = dst.get_mut(start..start.saturating_add(4)) {
        at.copy_from_slice(&n);
    }
    Ok(())
}

/// `n` as a BSON length.
pub(crate) fn len_i32(n: usize) -> Result<[u8; 4], Error> {
    i32::try_from(n)
        .map(i32::to_le_bytes)
        .map_err(|_| other(format!("a value of {n} bytes is too large")))
}

/// Appends a key of type `t`.
pub(crate) fn append_key(dst: &mut Vec<u8>, t: u8, key: &str) -> Result<(), Error> {
    if key.contains('\0') {
        return Err(other(format!("a key {key:?} with a 0 byte")));
    }
    dst.push(t);
    dst.extend_from_slice(key.as_bytes());
    dst.push(0);
    Ok(())
}

/// Appends a BSON string: its length, its bytes and a 0.
pub(crate) fn append_string(dst: &mut Vec<u8>, s: &[u8]) -> Result<(), Error> {
    dst.extend_from_slice(&len_i32(s.len().saturating_add(1))?);
    dst.extend_from_slice(s);
    dst.push(0);
    Ok(())
}

fn append_cstring(dst: &mut Vec<u8>, s: &str) -> Result<(), Error> {
    if s.contains('\0') {
        return Err(other(format!("a regular expression {s:?} with a 0 byte")));
    }
    dst.extend_from_slice(s.as_bytes());
    dst.push(0);
    Ok(())
}

/// The key of an array's element `i`.
pub(crate) fn itoa(i: usize) -> String {
    i.to_string()
}

/// Appends binary data of `subtype`.
pub(crate) fn append_binary(
    dst: &mut Vec<u8>,
    key: &str,
    subtype: u8,
    data: &[u8],
) -> Result<(), Error> {
    append_key(dst, TYPE_BINARY, key)?;
    if subtype == 2 {
        dst.extend_from_slice(&len_i32(data.len().saturating_add(4))?);
        dst.push(2);
        dst.extend_from_slice(&len_i32(data.len())?);
    } else {
        dst.extend_from_slice(&len_i32(data.len())?);
        dst.push(subtype);
    }
    dst.extend_from_slice(data);
    Ok(())
}

/// Appends the element `key` of `v`.
pub(crate) fn append_elem(dst: &mut Vec<u8>, key: &str, v: &Bson) -> Result<(), Error> {
    match v {
        Bson::Value(x) => append_value(dst, key, x, 0),
        Bson::Null => append_key(dst, TYPE_NULL, key),
        Bson::Bool(b) => {
            append_key(dst, TYPE_BOOL, key)?;
            dst.push(u8::from(*b));
            Ok(())
        }
        Bson::Int32(i) => {
            append_key(dst, TYPE_INT32, key)?;
            dst.extend_from_slice(&i.to_le_bytes());
            Ok(())
        }
        Bson::Int64(i) => {
            append_key(dst, TYPE_INT64, key)?;
            dst.extend_from_slice(&i.to_le_bytes());
            Ok(())
        }
        Bson::Double(f) => {
            append_key(dst, TYPE_DOUBLE, key)?;
            dst.extend_from_slice(&f.to_bits().to_le_bytes());
            Ok(())
        }
        Bson::String(s) => {
            append_key(dst, TYPE_STRING, key)?;
            append_string(dst, s.as_bytes())
        }
        Bson::Binary(b) => append_binary(dst, key, b.subtype, &b.data),
        Bson::ObjectId(id) => {
            append_key(dst, TYPE_OBJECT_ID, key)?;
            dst.extend_from_slice(&id.0);
            Ok(())
        }
        Bson::Timestamp(ts) => {
            append_key(dst, TYPE_TIMESTAMP, key)?;
            dst.extend_from_slice(&ts.i.to_le_bytes());
            dst.extend_from_slice(&ts.t.to_le_bytes());
            Ok(())
        }
        Bson::DateTime(ms) => {
            append_key(dst, TYPE_DATETIME, key)?;
            dst.extend_from_slice(&ms.to_le_bytes());
            Ok(())
        }
        Bson::Regex(r) => {
            append_key(dst, TYPE_REGEX, key)?;
            append_cstring(dst, &r.pattern)?;
            append_cstring(dst, &r.options)
        }
        Bson::Decimal128(d) => {
            append_key(dst, TYPE_DECIMAL128, key)?;
            dst.extend_from_slice(&d.to_bytes());
            Ok(())
        }
        Bson::MinKey => append_key(dst, TYPE_MIN_KEY, key),
        Bson::MaxKey => append_key(dst, TYPE_MAX_KEY, key),
        Bson::Undefined => append_key(dst, TYPE_UNDEFINED, key),
        Bson::Document(d) => {
            append_key(dst, TYPE_DOCUMENT, key)?;
            append_document(dst, d)
        }
        Bson::Array(a) => {
            append_key(dst, TYPE_ARRAY, key)?;
            let start = dst.len();
            dst.extend_from_slice(&[0; 4]);
            for (i, e) in a.iter().enumerate() {
                append_elem(dst, &itoa(i), e)?;
            }
            end_document(dst, start)
        }
        Bson::Raw(r) => {
            Raw(r).validate()?;
            append_key(dst, TYPE_DOCUMENT, key)?;
            dst.extend_from_slice(r);
            Ok(())
        }
        Bson::RawValue(t, data) => {
            append_key(dst, *t, key)?;
            dst.extend_from_slice(data);
            Ok(())
        }
    }
}
