//! Values (fit's `types.go`): the binary forms of the types read in binary turned into
//! [`Value`]s, and parameters written as text.

use akit_sync::{Date, Time, Value};

use super::{Error, Rd, lossy};

/// `bool`.
pub const OID_BOOL: u32 = 16;
/// `bytea`.
pub const OID_BYTEA: u32 = 17;
/// `"char"`.
pub const OID_CHAR: u32 = 18;
/// `name`.
pub const OID_NAME: u32 = 19;
/// `int8`.
pub const OID_INT8: u32 = 20;
/// `int2`.
pub const OID_INT2: u32 = 21;
/// `int4`.
pub const OID_INT4: u32 = 23;
/// `text`.
pub const OID_TEXT: u32 = 25;
/// `oid`.
pub const OID_OID: u32 = 26;
/// `json`.
pub const OID_JSON: u32 = 114;
/// `xml`.
pub const OID_XML: u32 = 142;
/// `float4`.
pub const OID_FLOAT4: u32 = 700;
/// `float8`.
pub const OID_FLOAT8: u32 = 701;
/// `bpchar`.
pub const OID_BPCHAR: u32 = 1042;
/// `varchar`.
pub const OID_VARCHAR: u32 = 1043;
/// `date`.
pub const OID_DATE: u32 = 1082;
/// `time`.
pub const OID_TIME: u32 = 1083;
/// `timestamp`.
pub const OID_TIMESTAMP: u32 = 1114;
/// `timestamptz`.
pub const OID_TIMESTAMPTZ: u32 = 1184;
/// `interval`.
pub const OID_INTERVAL: u32 = 1186;
/// `timetz`.
pub const OID_TIMETZ: u32 = 1266;
/// `numeric`.
pub const OID_NUMERIC: u32 = 1700;
/// `uuid`.
pub const OID_UUID: u32 = 2950;
/// `jsonb`.
pub const OID_JSONB: u32 = 3802;

/// Infinite timestamps and dates are returned as this string, since [`Time`] and [`Date`] have
/// no infinity.
pub const INFINITY: &str = "infinity";
/// Negative infinity, as [`INFINITY`].
pub const NEG_INFINITY: &str = "-infinity";

/// 2000-01-01, PostgreSQL's epoch, in seconds since 1970's.
const PG_EPOCH_SECS: i64 = 946_684_800;
/// The same in days.
const PG_EPOCH_DAYS: i64 = 10_957;

/// The element type of the array types whose elements are read in binary.
pub(super) fn array_elem(oid: u32) -> Option<u32> {
    Some(match oid {
        1000 => OID_BOOL,
        1001 => OID_BYTEA,
        1002 => OID_CHAR,
        1003 => OID_NAME,
        1016 => OID_INT8,
        1005 => OID_INT2,
        1007 => OID_INT4,
        1009 => OID_TEXT,
        1028 => OID_OID,
        199 => OID_JSON,
        143 => OID_XML,
        1021 => OID_FLOAT4,
        1022 => OID_FLOAT8,
        1014 => OID_BPCHAR,
        1015 => OID_VARCHAR,
        1182 => OID_DATE,
        1115 => OID_TIMESTAMP,
        1185 => OID_TIMESTAMPTZ,
        1231 => OID_NUMERIC,
        2951 => OID_UUID,
        3807 => OID_JSONB,
        _ => return None,
    })
}

/// Whether values of the type are read in the binary format; the others come as text and are
/// returned as strings.
pub(super) fn binary_oid(oid: u32) -> bool {
    matches!(
        oid,
        OID_BOOL
            | OID_BYTEA
            | OID_CHAR
            | OID_NAME
            | OID_INT8
            | OID_INT2
            | OID_INT4
            | OID_TEXT
            | OID_OID
            | OID_JSON
            | OID_XML
            | OID_FLOAT4
            | OID_FLOAT8
            | OID_BPCHAR
            | OID_VARCHAR
            | OID_DATE
            | OID_TIMESTAMP
            | OID_TIMESTAMPTZ
            | OID_NUMERIC
            | OID_UUID
            | OID_JSONB
    ) || array_elem(oid).is_some()
}

fn err_len(oid: u32) -> Error {
    Error::Other(format!("a value of type {oid} of a bad length"))
}

/// `b`, exactly `N` bytes long.
fn exact<const N: usize>(oid: u32, b: &[u8]) -> Result<[u8; N], Error> {
    b.try_into().map_err(|_| err_len(oid))
}

/// A value in the binary format as a [`Value`]: null, bool, int (the integers and `oid`), float,
/// string (the text types, a UUID, an infinite date or timestamp), bytes (`bytea`), a date, a
/// time in UTC (`timestamp` as its wall clock, `timestamptz`), decimal (`numeric`'s exact text,
/// `NaN` and the infinities included), JSON, or an array (nested for more dimensions).
///
/// # Errors
///
/// A value malformed for its type, or a type not read in binary.
pub fn decode_binary(oid: u32, b: &[u8]) -> Result<Value, Error> {
    Ok(match oid {
        OID_BOOL => Value::Bool(exact::<1>(oid, b)? != [0]),
        OID_BYTEA => Value::Bytes(b.to_vec()),
        OID_CHAR | OID_NAME | OID_TEXT | OID_BPCHAR | OID_VARCHAR | OID_XML => {
            Value::String(lossy(b))
        }
        OID_INT2 => Value::Int(i64::from(i16::from_be_bytes(exact(oid, b)?))),
        OID_INT4 => Value::Int(i64::from(i32::from_be_bytes(exact(oid, b)?))),
        OID_OID => Value::Int(i64::from(u32::from_be_bytes(exact(oid, b)?))),
        OID_INT8 => Value::Int(i64::from_be_bytes(exact(oid, b)?)),
        OID_FLOAT4 => Value::Float(f64::from(f32::from_be_bytes(exact(oid, b)?))),
        OID_FLOAT8 => Value::Float(f64::from_be_bytes(exact(oid, b)?)),
        OID_JSON => Value::Json(lossy(b)),
        OID_JSONB => match b.split_first() {
            Some((1, rest)) => Value::Json(lossy(rest)),
            _ => return Err(Error::Other("a jsonb value of an unknown version".into())),
        },
        OID_UUID => Value::String(format_uuid(&exact::<16>(oid, b)?)),
        OID_DATE => match i32::from_be_bytes(exact(oid, b)?) {
            i32::MAX => Value::String(INFINITY.into()),
            i32::MIN => Value::String(NEG_INFINITY.into()),
            d => {
                let (year, month, day) =
                    akit_observe::time::civil(i64::from(d).saturating_add(PG_EPOCH_DAYS));
                Value::Date(Date { year, month, day })
            }
        },
        OID_TIMESTAMP | OID_TIMESTAMPTZ => match i64::from_be_bytes(exact(oid, b)?) {
            i64::MAX => Value::String(INFINITY.into()),
            i64::MIN => Value::String(NEG_INFINITY.into()),
            us => Value::Time(pg_time(us)),
        },
        OID_NUMERIC => Value::Decimal(decode_numeric(b)?),
        _ => match array_elem(oid) {
            Some(elem) => decode_array(elem, b)?,
            None => return Err(Error::Other(format!("no binary decoder for type {oid}"))),
        },
    })
}

/// Microseconds since PostgreSQL's epoch as a UTC time.
pub(super) fn pg_time(us: i64) -> Time {
    let secs = us.div_euclid(1_000_000).saturating_add(PG_EPOCH_SECS);
    let micros = us.rem_euclid(1_000_000);
    let nanos = u32::try_from(micros).unwrap_or(0).saturating_mul(1000);
    Time::utc(secs, nanos)
}

/// Now, in microseconds since PostgreSQL's epoch.
pub(super) fn pg_now() -> i64 {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(d.as_micros())
        .unwrap_or(i64::MAX)
        .saturating_sub(PG_EPOCH_SECS.saturating_mul(1_000_000))
}

fn format_uuid(b: &[u8; 16]) -> String {
    let h = super::auth::hex(b);
    let p = |r: std::ops::Range<usize>| h.get(r).unwrap_or_default();
    format!(
        "{}-{}-{}-{}-{}",
        p(0..8),
        p(8..12),
        p(12..16),
        p(16..20),
        p(20..32)
    )
}

/// `numeric`'s binary form (base-10000 digits) as its decimal text with the value's scale.
pub(super) fn decode_numeric(b: &[u8]) -> Result<String, Error> {
    let mut r = Rd(b);
    let (Some(nd), Some(weight), Some(sign), Some(dscale)) = (r.i16(), r.i16(), r.u16(), r.u16())
    else {
        return Err(err_len(OID_NUMERIC));
    };
    let digits = r.0;
    let nd = usize::try_from(nd).map_err(|_| err_len(OID_NUMERIC))?;
    if digits.len() != nd.saturating_mul(2) || dscale > 16383 {
        return Err(err_len(OID_NUMERIC));
    }
    match sign {
        0xC000 => return Ok("NaN".into()),
        0xD000 => return Ok("Infinity".into()),
        0xF000 => return Ok("-Infinity".into()),
        0 | 0x4000 => {}
        _ => return Err(Error::Other("a numeric of an unknown sign".into())),
    }
    let digit = |i: i64| -> u16 {
        usize::try_from(i)
            .ok()
            .and_then(|i| digits.get(i.saturating_mul(2)..i.saturating_mul(2).saturating_add(2)))
            .map_or(0, |d| {
                u16::from_be_bytes([
                    d.first().copied().unwrap_or(0),
                    d.get(1).copied().unwrap_or(0),
                ])
            })
    };
    let mut s = String::new();
    if sign == 0x4000 {
        s.push('-');
    }
    let weight = i64::from(weight);
    if weight < 0 {
        s.push('0');
    } else {
        for i in 0..=weight {
            if i == 0 {
                s.push_str(&digit(0).to_string());
            } else {
                push_digit4(&mut s, digit(i));
            }
        }
    }
    if dscale > 0 {
        s.push('.');
        let start = s.len();
        let want = usize::from(dscale);
        let mut i = weight.saturating_add(1);
        while s.len().saturating_sub(start) < want {
            push_digit4(&mut s, digit(i));
            i = i.saturating_add(1);
        }
        s.truncate(start.saturating_add(want));
    }
    Ok(s)
}

fn push_digit4(s: &mut String, d: u16) {
    for p in [1000, 100, 10, 1] {
        let x = d
            .checked_div(p)
            .and_then(|q| q.checked_rem(10))
            .unwrap_or(0);
        s.push(char::from(
            b'0'.saturating_add(u8::try_from(x).unwrap_or(0)),
        ));
    }
}

/// An array's binary form; more than one dimension gives nested arrays.
fn decode_array(elem: u32, b: &[u8]) -> Result<Value, Error> {
    let short = || Error::Other("a short array".into());
    let malformed = || Error::Other("a malformed array".into());
    let mut r = Rd(b);
    let (Some(ndim), Some(_flags), Some(_elem)) = (r.i32(), r.i32(), r.u32()) else {
        return Err(short());
    };
    if ndim == 0 {
        return Ok(Value::Array(Vec::new()));
    }
    let ndim = usize::try_from(ndim).map_err(|_| malformed())?;
    if ndim > 6 {
        return Err(malformed());
    }
    let mut dims = Vec::with_capacity(ndim);
    let mut total: usize = 1;
    for _ in 0..ndim {
        let (Some(d), Some(_lower)) = (r.i32(), r.i32()) else {
            return Err(malformed());
        };
        let d = usize::try_from(d).map_err(|_| malformed())?;
        if d > b.len() {
            return Err(malformed());
        }
        total = total.checked_mul(d).ok_or_else(malformed)?;
        if total > b.len() {
            return Err(malformed());
        }
        dims.push(d);
    }
    let mut flat = Vec::with_capacity(total);
    for _ in 0..total {
        let n = r.i32().ok_or_else(short)?;
        let Ok(n) = usize::try_from(n) else {
            flat.push(Value::Null);
            continue;
        };
        let v = r.take(n).ok_or_else(short)?;
        flat.push(decode_binary(elem, v)?);
    }
    Ok(Value::Array(nest(&dims, &flat)))
}

/// `vals` cut into the dimensions `dims`.
fn nest(dims: &[usize], vals: &[Value]) -> Vec<Value> {
    let Some((&d, rest)) = dims.split_first() else {
        return vals.to_vec();
    };
    if rest.is_empty() {
        return vals.to_vec();
    }
    let step = vals.len().checked_div(d.max(1)).unwrap_or(0);
    (0..d)
        .map(|i| {
            let from = i.saturating_mul(step);
            let to = from.saturating_add(step).min(vals.len());
            Value::Array(nest(rest, vals.get(from..to).unwrap_or_default()))
        })
        .collect()
}

/// Appends a parameter's text form for a parameter of type `oid` (0 when the server infers
/// it), and returns whether it is not NULL: null is NULL, strings and bytes as they are (bytes
/// for a `bytea` parameter go in binary), numbers, bools, decimals and JSON as their text,
/// times by the parameter's type (the wall clock at their offset for `timestamp`, `date` and
/// `time`, with the offset otherwise), dates, and arrays as array literals.
///
/// # Errors
///
/// A map, which has no form as a parameter.
pub fn append_param(dst: &mut Vec<u8>, oid: u32, v: &Value) -> Result<bool, Error> {
    match v {
        Value::Null => return Ok(false),
        Value::String(s) | Value::Decimal(s) | Value::Json(s) => {
            dst.extend_from_slice(s.as_bytes());
        }
        Value::Bytes(b) => dst.extend_from_slice(b),
        Value::Bool(b) => dst.push(if *b { b't' } else { b'f' }),
        Value::Int(i) => dst.extend_from_slice(i.to_string().as_bytes()),
        Value::Uint(u) => dst.extend_from_slice(u.to_string().as_bytes()),
        Value::Float(f) => append_float(dst, *f),
        Value::Time(t) => append_time(dst, oid, t),
        Value::Date(d) => append_date(dst, d.year, d.month, d.day),
        Value::Array(a) => append_array_literal(dst, a)?,
        Value::Map(_) => return Err(Error::Other("a parameter of type map".into())),
    }
    Ok(true)
}

fn append_float(dst: &mut Vec<u8>, f: f64) {
    if f.is_nan() {
        dst.extend_from_slice(b"NaN");
    } else if f.is_infinite() {
        dst.extend_from_slice(if f > 0.0 { b"Infinity" } else { b"-Infinity" });
    } else {
        dst.extend_from_slice(f.to_string().as_bytes());
    }
}

fn append_date(dst: &mut Vec<u8>, year: i64, month: u32, day: u32) {
    dst.extend_from_slice(format!("{year:04}-{month:02}-{day:02}").as_bytes());
}

/// `t` for a `date`, a `timestamp` or a `time` (its wall clock at its offset) or, by default,
/// a `timestamptz` (with its offset, `Z` for UTC).
fn append_time(dst: &mut Vec<u8>, oid: u32, t: &Time) {
    let local = akit_observe::time::clamp(t.secs).saturating_add(i64::from(t.offset));
    let days = local.div_euclid(86_400);
    let sod = local.rem_euclid(86_400);
    let (year, month, day) = akit_observe::time::civil(days);
    let clock = format!("{:02}:{:02}:{:02}", sod / 3600, (sod / 60) % 60, sod % 60);
    // Microseconds, their trailing zeros trimmed, none when zero (Go's .999999).
    let mut frac = format!(".{:06}", (t.nanos / 1000) % 1_000_000);
    while frac.ends_with('0') {
        frac.pop();
    }
    if frac == "." {
        frac.clear();
    }
    match oid {
        OID_DATE => append_date(dst, year, month, day),
        OID_TIME => dst.extend_from_slice(format!("{clock}{frac}").as_bytes()),
        _ => {
            append_date(dst, year, month, day);
            dst.extend_from_slice(format!(" {clock}{frac}").as_bytes());
            if oid != OID_TIMESTAMP {
                if t.offset == 0 {
                    dst.push(b'Z');
                } else {
                    let sign = if t.offset < 0 { '-' } else { '+' };
                    let o = t.offset.unsigned_abs();
                    dst.extend_from_slice(
                        format!("{sign}{:02}:{:02}", o / 3600, (o / 60) % 60).as_bytes(),
                    );
                }
            }
        }
    }
}

/// An array as an array literal: `{"a","b",NULL}`, nested arrays as nested braces, bytes as
/// `bytea`'s hex.
fn append_array_literal(dst: &mut Vec<u8>, a: &[Value]) -> Result<(), Error> {
    dst.push(b'{');
    let mut text = Vec::new();
    for (i, e) in a.iter().enumerate() {
        if i > 0 {
            dst.push(b',');
        }
        match e {
            Value::Null => {
                dst.extend_from_slice(b"NULL");
                continue;
            }
            Value::Array(inner) => {
                append_array_literal(dst, inner)?;
                continue;
            }
            Value::Bytes(b) => {
                text.clear();
                text.extend_from_slice(b"\\x");
                text.extend_from_slice(super::auth::hex(b).as_bytes());
            }
            _ => {
                text.clear();
                append_param(&mut text, 0, e)?;
            }
        }
        dst.push(b'"');
        for &c in &text {
            if c == b'"' || c == b'\\' {
                dst.push(b'\\');
            }
            dst.push(c);
        }
        dst.push(b'"');
    }
    dst.push(b'}');
    Ok(())
}
