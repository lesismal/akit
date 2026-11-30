//! A column's text, as pgoutput sends it, read by its type OID into a typed value (fit's
//! `source_values.go`), as the wire's binary values are read: the source's session sets
//! `DateStyle ISO`, `TimeZone UTC`, `extra_float_digits 3`, `bytea_output hex` and
//! `IntervalStyle postgres`, so the forms below are the ones it gets. A type not listed, or a
//! value the reading refuses (a BC date, a year past 9999, an infinity), is the server's text.

use akit_sync::{Date, Time, Value};

use crate::wire::{
    OID_BOOL, OID_BPCHAR, OID_BYTEA, OID_CHAR, OID_DATE, OID_FLOAT4, OID_FLOAT8, OID_INT2,
    OID_INT4, OID_INT8, OID_JSON, OID_JSONB, OID_NAME, OID_NUMERIC, OID_OID, OID_TEXT,
    OID_TIMESTAMP, OID_TIMESTAMPTZ, OID_UUID, OID_VARCHAR,
};

/// The most dimensions an array's text is read with: PostgreSQL's own bound (`MAXDIM`).
const MAX_DIMS: usize = 6;

/// An array type's element type, for the arrays read element by element.
fn array_elem(oid: u32) -> Option<u32> {
    Some(match oid {
        1000 => OID_BOOL,
        1001 => OID_BYTEA,
        1002 => OID_CHAR,
        1003 => OID_NAME,
        1005 => OID_INT2,
        1007 => OID_INT4,
        1016 => OID_INT8,
        1028 => OID_OID,
        1009 => OID_TEXT,
        1014 => OID_BPCHAR,
        1015 => OID_VARCHAR,
        1021 => OID_FLOAT4,
        1022 => OID_FLOAT8,
        1231 => OID_NUMERIC,
        2951 => OID_UUID,
        199 => OID_JSON,
        3807 => OID_JSONB,
        1182 => OID_DATE,
        1115 => OID_TIMESTAMP,
        1185 => OID_TIMESTAMPTZ,
        _ => return None,
    })
}

/// A column's text read by its type (fit's `decodeText`).
pub(crate) fn decode_text(oid: u32, s: &str) -> Value {
    decode_at(oid, s, 0)
}

fn decode_at(oid: u32, s: &str, depth: usize) -> Value {
    let v = match oid {
        OID_BOOL => match s {
            "t" => Some(Value::Bool(true)),
            "f" => Some(Value::Bool(false)),
            _ => None,
        },
        OID_INT2 | OID_INT4 | OID_INT8 => s.parse::<i64>().ok().map(Value::Int),
        OID_OID => s
            .bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse::<u32>().ok())
            .flatten()
            .map(|u| Value::Int(i64::from(u))),
        OID_FLOAT4 | OID_FLOAT8 => match s {
            "NaN" => Some(Value::Float(f64::NAN)),
            "Infinity" => Some(Value::Float(f64::INFINITY)),
            "-Infinity" => Some(Value::Float(f64::NEG_INFINITY)),
            _ => s.parse::<f64>().ok().map(Value::Float),
        },
        OID_NUMERIC => Some(Value::Decimal(s.to_owned())),
        OID_BYTEA => s.strip_prefix("\\x").and_then(unhex).map(Value::Bytes),
        OID_JSON | OID_JSONB => Some(Value::Json(s.to_owned())),
        OID_DATE => parse_date(s).map(Value::Date),
        OID_TIMESTAMP => {
            parse_timestamp(s).map(|(secs, nanos)| Value::Time(Time::utc(secs, nanos)))
        }
        OID_TIMESTAMPTZ => parse_timestamptz(s).map(Value::Time),
        _ => array_elem(oid).and_then(|elem| decode_array(elem, s, depth)),
    };
    v.unwrap_or_else(|| Value::String(s.to_owned()))
}

/// Hex digits two by two, as Go's `hex.DecodeString`.
fn unhex(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if b.len() % 2 != 0 {
        return None;
    }
    b.chunks_exact(2)
        .map(|p| {
            let hi = char::from(*p.first()?).to_digit(16)?;
            let lo = char::from(*p.get(1)?).to_digit(16)?;
            u8::try_from(hi.checked_mul(16)?.checked_add(lo)?).ok()
        })
        .collect()
}

/// `n` digits at the start of `s`, as a number.
fn digits(s: &[u8], n: usize) -> Option<u32> {
    let d = s.get(..n)?;
    if !d.iter().all(u8::is_ascii_digit) {
        return None;
    }
    d.iter().try_fold(0u32, |a, c| {
        a.checked_mul(10)?
            .checked_add(u32::from(c.wrapping_sub(b'0')))
    })
}

fn days_in(year: i64, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `2006-01-02`, as Go's `time.Parse` takes it: four digits of the year, two of the month and
/// two of the day, the day within its month.
fn ymd(b: &[u8]) -> Option<(i64, u32, u32)> {
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    let y = i64::from(digits(b, 4)?);
    let m = digits(b.get(5..)?, 2)?;
    let d = digits(b.get(8..)?, 2)?;
    ((1..=12).contains(&m) && d >= 1 && d <= days_in(y, m)).then_some((y, m, d))
}

fn parse_date(s: &str) -> Option<Date> {
    let b = s.as_bytes();
    if b.len() != 10 {
        return None;
    }
    let (y, m, d) = ymd(b)?;
    Some(Date::new(y, m, d))
}

/// `2006-01-02 15:04:05.999999999`, the fraction optional, as seconds since 1970 (as if in UTC)
/// and nanoseconds.
fn parse_timestamp(s: &str) -> Option<(i64, u32)> {
    let b = s.as_bytes();
    if b.len() < 19
        || b.get(10) != Some(&b' ')
        || b.get(13) != Some(&b':')
        || b.get(16) != Some(&b':')
    {
        return None;
    }
    let (y, mo, d) = ymd(b)?;
    let h = digits(b.get(11..)?, 2)?;
    let mi = digits(b.get(14..)?, 2)?;
    let sec = digits(b.get(17..)?, 2)?;
    if h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    let mut nanos = 0u32;
    let frac = b.get(19..)?;
    if !frac.is_empty() {
        let ds = frac.strip_prefix(b".")?;
        if ds.is_empty() || !ds.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let mut scale = 100_000_000u32;
        for c in ds.iter().take(9) {
            nanos = nanos.saturating_add(u32::from(c.wrapping_sub(b'0')).saturating_mul(scale));
            scale /= 10;
        }
    }
    let days = akit_observe::time::days_from_civil(y, mo, d);
    let secs = days.checked_mul(86_400)?.checked_add(i64::from(
        h.saturating_mul(3600)
            .saturating_add(mi.saturating_mul(60))
            .saturating_add(sec),
    ))?;
    Some((secs, nanos))
}

/// `2026-11-08 10:00:00.5+00`, the offset in hours, or hours and minutes, or hours, minutes and
/// seconds, each of two digits (fit's `parseTextTimestamptz`).
fn parse_timestamptz(s: &str) -> Option<Time> {
    let i = s.rfind(['+', '-'])?;
    if i < 19 {
        return None;
    }
    let (secs, nanos) = parse_timestamp(s.get(..i)?)?;
    let parts: Vec<&str> = s.get(i.checked_add(1)?..)?.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut off: i32 = 0;
    for (p, mul) in parts.iter().zip([3600, 60, 1]) {
        if p.len() != 2 {
            return None;
        }
        let n = i32::try_from(digits(p.as_bytes(), 2)?).ok()?;
        off = off.checked_add(n.checked_mul(mul)?)?;
    }
    if s.as_bytes().get(i) == Some(&b'-') {
        off = off.checked_neg()?;
    }
    Some(Time {
        secs: secs.checked_sub(i64::from(off))?,
        nanos,
        offset: off,
    })
}

/// An array's text, `{1,2,NULL}`, `{{a,b},{c,d}}`, or with its bounds, `[0:1]={1,2}`; nested
/// arrays for more dimensions, at most [`MAX_DIMS`].
fn decode_array(elem: u32, s: &str, depth: usize) -> Option<Value> {
    let s = if s.starts_with('[') {
        s.get(s.find('=')?.checked_add(1)?..)?
    } else {
        s
    };
    let mut p = ArrayParser {
        s: s.as_bytes(),
        i: 0,
        elem,
        depth,
    };
    let v = p.array(0)?;
    (p.i == p.s.len()).then_some(v)
}

struct ArrayParser<'a> {
    s: &'a [u8],
    i: usize,
    elem: u32,
    /// How deep the value being read is in arrays of arrays already (an element's own text).
    depth: usize,
}

impl ArrayParser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn bump(&mut self) {
        self.i = self.i.saturating_add(1);
    }

    fn text(&self, from: usize, to: usize) -> Option<&str> {
        std::str::from_utf8(self.s.get(from..to)?).ok()
    }

    fn array(&mut self, dims: usize) -> Option<Value> {
        if self.peek()? != b'{' || dims >= MAX_DIMS || self.depth > MAX_DIMS {
            return None;
        }
        self.bump();
        let mut elems = Vec::new();
        if self.peek() == Some(b'}') {
            self.bump();
            return Some(Value::Array(elems));
        }
        loop {
            let v = match self.peek()? {
                b'{' => self.array(dims.saturating_add(1))?,
                b'"' => {
                    let q = self.quoted()?;
                    decode_at(self.elem, &q, self.depth.saturating_add(1))
                }
                _ => {
                    let j = self.i;
                    while self.peek().is_some_and(|c| c != b',' && c != b'}') {
                        self.bump();
                    }
                    let t = self.text(j, self.i)?;
                    if t == "NULL" {
                        Value::Null
                    } else {
                        decode_at(self.elem, t, self.depth.saturating_add(1))
                    }
                }
            };
            elems.push(v);
            match self.peek()? {
                b',' => self.bump(),
                b'}' => {
                    self.bump();
                    return Some(Value::Array(elems));
                }
                _ => return None,
            }
        }
    }

    /// A double-quoted element, its backslashes escaping the next byte.
    fn quoted(&mut self) -> Option<String> {
        self.bump();
        let mut b = Vec::new();
        loop {
            let c = self.peek()?;
            self.bump();
            match c {
                b'\\' => {
                    b.push(self.peek()?);
                    self.bump();
                }
                b'"' => return Some(String::from_utf8_lossy(&b).into_owned()),
                c => b.push(c),
            }
        }
    }
}
