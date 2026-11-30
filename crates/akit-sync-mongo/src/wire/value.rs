//! BSON and the record's values (fit's `value.go`): a BSON value read as the record value of its
//! kind, a type with no match as a tagged value; a record value written as BSON, a tagged value
//! as its type again.

use akio_crypto::base64::STANDARD;
use akit_sync::{Date, Field, Value};

use super::bson::{
    MAX_DEPTH, ObjectId, Raw, RawValue, Regex, TYPE_ARRAY, TYPE_BINARY, TYPE_BOOL,
    TYPE_CODE_WITH_SCOPE, TYPE_DATETIME, TYPE_DB_POINTER, TYPE_DECIMAL128, TYPE_DOCUMENT,
    TYPE_DOUBLE, TYPE_INT32, TYPE_INT64, TYPE_JAVASCRIPT, TYPE_MAX_KEY, TYPE_MIN_KEY, TYPE_NULL,
    TYPE_OBJECT_ID, TYPE_REGEX, TYPE_STRING, TYPE_SYMBOL, TYPE_TIMESTAMP, TYPE_UNDEFINED,
    Timestamp, cstring_end, hex_byte, le_i32, le_u64, skip, str_size, value_size,
};
use super::decimal128::Decimal128;
use super::encode::{
    Bson, append_binary, append_elem, append_key, append_string, end_document, itoa, len_i32,
    unix_milli,
};
use super::errors::{Error, malformed, other};
use super::json::append_json;

/// A map of one field `name` of `v`: a tagged value.
fn tag(name: &str, v: Value) -> Value {
    Value::Map(vec![Field::new(name, v)])
}

impl Raw<'_> {
    /// The document as a map of its fields.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for a malformed document.
    pub fn value(self) -> Result<Value, Error> {
        RawValue {
            typ: TYPE_DOCUMENT,
            data: self.0,
        }
        .value()
    }
}

impl RawValue<'_> {
    /// The value as a record value.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for a malformed value, or one with bytes after it.
    pub fn value(self) -> Result<Value, Error> {
        let n = value_size(self.typ, self.data, 0)?;
        if n != self.data.len() {
            return Err(malformed(format!(
                "{} bytes after a value",
                self.data.len().saturating_sub(n)
            )));
        }
        decode_value(self.typ, self.data, 0)
    }
}

fn decode_doc(b: &[u8], array: bool, depth: usize) -> Result<Value, Error> {
    if depth > MAX_DEPTH {
        return Err(malformed(format!("nested deeper than {MAX_DEPTH}")));
    }
    let mut fields = Vec::new();
    let mut elems = Vec::new();
    for e in Raw(b).iter() {
        let (key, v) = e?;
        let x = decode_value(v.typ, v.data, depth.saturating_add(1))?;
        if array {
            elems.push(x);
        } else {
            fields.push(Field::new(key.into_owned(), x));
        }
    }
    Ok(if array {
        Value::Array(elems)
    } else {
        Value::Map(fields)
    })
}

/// The text of `b`, its invalid UTF-8 replaced.
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The text of the BSON string `b`, whose length has been checked.
fn bson_str(b: &[u8]) -> String {
    let end = b.len().saturating_sub(1);
    text(b.get(4..end).unwrap_or_default())
}

/// Reads a value of type `t` whose bytes `b` have been checked.
fn decode_value(t: u8, b: &[u8], depth: usize) -> Result<Value, Error> {
    let v = RawValue { typ: t, data: b };
    let cut = || malformed(format!("a value of type 0x{t:02x} cut"));
    Ok(match t {
        TYPE_DOUBLE => Value::Float(f64::from_bits(le_u64(b).ok_or_else(cut)?)),
        TYPE_STRING => Value::String(bson_str(b)),
        TYPE_DOCUMENT => decode_doc(b, false, depth)?,
        TYPE_ARRAY => decode_doc(b, true, depth)?,
        TYPE_BINARY => {
            let (subtype, data) = v.binary().ok_or_else(cut)?;
            if subtype == 0 {
                Value::Bytes(data.to_vec())
            } else {
                tag(
                    "$binary",
                    Value::Map(vec![
                        Field::new("base64", Value::String(STANDARD.encode(data))),
                        Field::new("subType", Value::String(format!("{subtype:02x}"))),
                    ]),
                )
            }
        }
        TYPE_UNDEFINED => tag("$undefined", Value::Bool(true)),
        TYPE_OBJECT_ID => tag(
            "$oid",
            Value::String(v.object_id().ok_or_else(cut)?.to_string()),
        ),
        TYPE_BOOL => Value::Bool(b.first() == Some(&1)),
        TYPE_DATETIME => Value::Time(v.time().ok_or_else(cut)?),
        TYPE_NULL => Value::Null,
        TYPE_REGEX => {
            let i = cstring_end(b).ok_or_else(cut)?;
            let rest = skip(b, i.saturating_add(1));
            let j = cstring_end(rest).ok_or_else(cut)?;
            tag(
                "$regularExpression",
                Value::Map(vec![
                    Field::new(
                        "pattern",
                        Value::String(text(b.get(..i).unwrap_or_default())),
                    ),
                    Field::new(
                        "options",
                        Value::String(text(rest.get(..j).unwrap_or_default())),
                    ),
                ]),
            )
        }
        TYPE_DB_POINTER => {
            let n = str_size(b)?;
            let id: [u8; 12] = skip(b, n)
                .get(..12)
                .and_then(|x| x.try_into().ok())
                .ok_or_else(cut)?;
            tag(
                "$dbPointer",
                Value::Map(vec![
                    Field::new(
                        "$ref",
                        Value::String(bson_str(b.get(..n).unwrap_or_default())),
                    ),
                    Field::new("$id", tag("$oid", Value::String(ObjectId(id).to_string()))),
                ]),
            )
        }
        TYPE_JAVASCRIPT => tag("$code", Value::String(bson_str(b))),
        TYPE_SYMBOL => tag("$symbol", Value::String(bson_str(b))),
        TYPE_CODE_WITH_SCOPE => {
            let whole = skip(b, 4);
            let n = str_size(whole)?;
            let scope = decode_doc(skip(whole, n), false, depth)?;
            Value::Map(vec![
                Field::new(
                    "$code",
                    Value::String(bson_str(whole.get(..n).unwrap_or_default())),
                ),
                Field::new("$scope", scope),
            ])
        }
        TYPE_INT32 => Value::Int(i64::from(le_i32(b).ok_or_else(cut)?)),
        TYPE_TIMESTAMP => {
            let ts = v.timestamp().ok_or_else(cut)?;
            tag(
                "$timestamp",
                Value::Map(vec![
                    Field::new("t", Value::Int(i64::from(ts.t))),
                    Field::new("i", Value::Int(i64::from(ts.i))),
                ]),
            )
        }
        TYPE_INT64 => Value::Int(v.int().ok_or_else(cut)?),
        TYPE_DECIMAL128 => {
            let bytes: [u8; 16] = b.try_into().map_err(|_| cut())?;
            let d = Decimal128::from_bytes(bytes);
            if d.is_nan() || d.is_inf() {
                tag("$numberDecimal", Value::String(d.to_string()))
            } else {
                Value::Decimal(d.to_string())
            }
        }
        TYPE_MIN_KEY => tag("$minKey", Value::Int(1)),
        TYPE_MAX_KEY => tag("$maxKey", Value::Int(1)),
        _ => return Err(malformed(format!("type 0x{t:02x}"))),
    })
}

/// Writes a map as a BSON document.
///
/// # Errors
///
/// A value that is not a map, or is a tagged value; a key with a 0 byte; a decimal decimal128
/// cannot hold exactly; a JSON value that is not JSON; a value nested deeper than
/// [`MAX_DEPTH`].
pub fn marshal_value(v: &Value) -> Result<Vec<u8>, Error> {
    let Value::Map(fields) = v else {
        return Err(other(format!("a document from a {}", v.kind())));
    };
    if tagged(fields, 0).is_some() {
        return Err(other("a document from a tagged value"));
    }
    let mut b = Vec::new();
    append_fields(&mut b, fields, 0)?;
    Ok(b)
}

fn append_fields(dst: &mut Vec<u8>, fields: &[Field], depth: usize) -> Result<(), Error> {
    let start = dst.len();
    dst.extend_from_slice(&[0; 4]);
    for f in fields {
        append_value(dst, &f.name, &f.value, depth.saturating_add(1))?;
    }
    end_document(dst, start)
}

/// Days from 1970-01-01 to the civil date `d`, its year bounded so that nothing overflows.
#[allow(clippy::arithmetic_side_effects)]
fn days_from_civil(d: &Date) -> i64 {
    let y = d.year.clamp(-1_000_000_000, 1_000_000_000);
    let m = i64::from(d.month.clamp(1, 12));
    let day = i64::from(d.day.clamp(1, 31));
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Appends the element `key` of the record value `v`, at `depth`.
pub(crate) fn append_value(
    dst: &mut Vec<u8>,
    key: &str,
    v: &Value,
    depth: usize,
) -> Result<(), Error> {
    if depth > MAX_DEPTH {
        return Err(other(format!("a value nested deeper than {MAX_DEPTH}")));
    }
    match v {
        Value::Null => append_key(dst, TYPE_NULL, key),
        Value::Bool(b) => append_elem(dst, key, &Bson::Bool(*b)),
        Value::Int(i) => append_elem(dst, key, &Bson::Int64(*i)),
        Value::Uint(u) => match i64::try_from(*u) {
            Ok(i) => append_elem(dst, key, &Bson::Int64(i)),
            Err(_) => {
                let d = Decimal128::parse(&u.to_string())?;
                append_elem(dst, key, &Bson::Decimal128(d))
            }
        },
        Value::Float(f) => append_elem(dst, key, &Bson::Double(*f)),
        Value::Decimal(s) => {
            let d = Decimal128::parse(s)?;
            append_elem(dst, key, &Bson::Decimal128(d))
        }
        Value::String(s) => {
            append_key(dst, TYPE_STRING, key)?;
            append_string(dst, s.as_bytes())
        }
        Value::Bytes(b) => append_binary(dst, key, 0, b),
        Value::Time(t) => append_elem(dst, key, &Bson::DateTime(unix_milli(t))),
        Value::Date(d) => {
            let ms = days_from_civil(d).saturating_mul(86_400_000);
            append_elem(dst, key, &Bson::DateTime(ms))
        }
        Value::Json(doc) => append_json(dst, key, doc, depth),
        Value::Array(elems) => {
            append_key(dst, TYPE_ARRAY, key)?;
            let start = dst.len();
            dst.extend_from_slice(&[0; 4]);
            for (i, e) in elems.iter().enumerate() {
                append_value(dst, &itoa(i), e, depth.saturating_add(1))?;
            }
            end_document(dst, start)
        }
        Value::Map(fields) => {
            if let Some(x) = tagged(fields, depth) {
                return append_elem(dst, key, &x);
            }
            append_key(dst, TYPE_DOCUMENT, key)?;
            append_fields(dst, fields, depth)
        }
    }
}

/// A string's text.
fn str_of(v: &Value) -> Option<&str> {
    match v {
        Value::String(s) => Some(s),
        _ => None,
    }
}

/// The two string fields `a` and `b` of a map of exactly those two fields.
fn two_strings<'v>(v: &'v Value, a: &str, b: &str) -> Option<(&'v str, &'v str)> {
    if v.fields().len() != 2 {
        return None;
    }
    Some((str_of(v.get(a)?)?, str_of(v.get(b)?)?))
}

/// A BSON string's bytes: its length, `s` and a 0.
fn bson_string(s: &str) -> Option<Vec<u8>> {
    let mut b = Vec::new();
    append_string(&mut b, s.as_bytes()).ok()?;
    Some(b)
}

/// The BSON value a tagged map stands for, if it is one.
fn tagged(fs: &[Field], depth: usize) -> Option<Bson> {
    if let [code, scope] = fs
        && code.name == "$code"
        && scope.name == "$scope"
    {
        let code = str_of(&code.value)?;
        let Value::Map(scope) = &scope.value else {
            return None;
        };
        let mut b = vec![0; 4];
        b.extend_from_slice(&bson_string(code)?);
        append_fields(&mut b, scope, depth.saturating_add(1)).ok()?;
        let n = len_i32(b.len()).ok()?;
        b.get_mut(..4)?.copy_from_slice(&n);
        return Some(Bson::RawValue(TYPE_CODE_WITH_SCOPE, b));
    }
    let [f] = fs else {
        return None;
    };
    let v = &f.value;
    match f.name.as_str() {
        "$oid" => ObjectId::parse(str_of(v)?).ok().map(Bson::ObjectId),
        "$timestamp" => {
            let t = uint32_field(v, "t")?;
            let i = uint32_field(v, "i")?;
            (v.fields().len() == 2).then_some(Bson::Timestamp(Timestamp { t, i }))
        }
        "$binary" => {
            let (b64, st) = two_strings(v, "base64", "subType")?;
            let data = STANDARD.decode(b64).ok()?;
            let subtype = hex_byte(st.as_bytes())?;
            Some(Bson::Binary(super::bson::Binary { subtype, data }))
        }
        "$regularExpression" => {
            let (p, o) = two_strings(v, "pattern", "options")?;
            if p.contains('\0') || o.contains('\0') {
                return None;
            }
            Some(Bson::Regex(Regex {
                pattern: p.to_owned(),
                options: o.to_owned(),
            }))
        }
        "$numberDecimal" => Decimal128::parse(str_of(v)?).ok().map(Bson::Decimal128),
        "$minKey" => matches!(v, Value::Int(1)).then_some(Bson::MinKey),
        "$maxKey" => matches!(v, Value::Int(1)).then_some(Bson::MaxKey),
        "$undefined" => v.as_bool().then_some(Bson::Undefined),
        "$symbol" => Some(Bson::RawValue(TYPE_SYMBOL, bson_string(str_of(v)?)?)),
        "$code" => Some(Bson::RawValue(TYPE_JAVASCRIPT, bson_string(str_of(v)?)?)),
        "$dbPointer" => {
            if v.fields().len() != 2 {
                return None;
            }
            let r = str_of(v.get("$ref")?)?;
            let Value::Map(id) = v.get("$id")? else {
                return None;
            };
            let Some(Bson::ObjectId(id)) = tagged(id, depth) else {
                return None;
            };
            let mut b = bson_string(r)?;
            b.extend_from_slice(&id.0);
            Some(Bson::RawValue(TYPE_DB_POINTER, b))
        }
        _ => None,
    }
}

/// The field `name` of `v` when it is an int or a uint of 32 bits.
fn uint32_field(v: &Value, name: &str) -> Option<u32> {
    match v.get(name)? {
        Value::Int(n) => u32::try_from(*n).ok(),
        Value::Uint(n) => u32::try_from(*n).ok(),
        _ => None,
    }
}

/// `d`'s midnight in milliseconds, for tests.
#[cfg(test)]
pub(crate) fn date_ms(d: &Date) -> i64 {
    days_from_civil(d).saturating_mul(86_400_000)
}
