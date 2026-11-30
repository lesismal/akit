//! ClickHouse's values (fit's `values.go`): its JSON output read by the column's type, and a
//! query parameter's value escaped.

use akit_config::value::Value as Json;
use akit_sync::{Date, Time, Value};

use crate::conn::clip;

/// The settings a query is read with: numbers bare, so that they keep their precision, and
/// times in ISO 8601 in UTC, so that they need no zone (fit's `readSettings`).
pub(crate) const READ_SETTINGS: [(&str, &str); 4] = [
    ("output_format_json_quote_64bit_integers", "0"),
    ("output_format_json_quote_64bit_floats", "0"),
    ("output_format_json_quote_decimals", "0"),
    ("date_time_output_format", "iso"),
];

/// A type without `Nullable` and `LowCardinality` around it.
#[must_use]
pub fn unwrap(mut t: &str) -> &str {
    loop {
        if let Some(inner) = t
            .strip_prefix("Nullable(")
            .and_then(|r| r.strip_suffix(')'))
        {
            t = inner;
        } else if let Some(inner) = t
            .strip_prefix("LowCardinality(")
            .and_then(|r| r.strip_suffix(')'))
        {
            t = inner;
        } else {
            return t;
        }
    }
}

/// A type's name without its arguments: `DateTime64` of `DateTime64(3, 'UTC')`.
fn base(t: &str) -> &str {
    t.find('(').map_or(t, |i| t.get(..i).unwrap_or(t))
}

/// A JSON value as compact text, for an error.
fn text(raw: &Json) -> String {
    akit_sync::json::compact(&raw.to_json()).unwrap_or_default()
}

/// Turns a value of ClickHouse's JSON output, of the type `t`, into a [`Value`] (fit's
/// `ToValue`): integers to int or uint (past 64 bits to decimal), floats to float, decimals to
/// decimal, `Bool` to bool, `Date` and `Date32` to date, `DateTime` and `DateTime64` to time,
/// `String`, `FixedString`, `UUID`, `Enum` and IP addresses to string, `Array` to array,
/// `Nullable`'s null to null, and anything else (`Map`, `Tuple`, `JSON`) to JSON.
///
/// # Errors
///
/// A value that is not of its type.
pub fn to_value(t: &str, raw: &Json) -> Result<Value, String> {
    if matches!(raw, Json::Null) {
        return Ok(Value::Null);
    }
    let t = unwrap(t);
    let fail = |e: &str| format!("a {t} of {}: {e}", clip(text(raw).as_bytes()));
    let str_ = || match raw {
        Json::String(s) => Ok(s.as_str()),
        _ => Err(fail("not a string")),
    };
    // A number's text, written bare or quoted.
    let num = || match raw {
        Json::Number(n) | Json::String(n) => n.as_str(),
        _ => "",
    };
    let b = base(t);
    match b {
        "Int8" | "Int16" | "Int32" | "Int64" => num()
            .parse::<i64>()
            .map(Value::Int)
            .map_err(|e| fail(&e.to_string())),
        "UInt8" | "UInt16" | "UInt32" | "UInt64" => num()
            .parse::<u64>()
            .map(Value::Uint)
            .map_err(|e| fail(&e.to_string())),
        "Int128" | "Int256" | "UInt128" | "UInt256" | "Decimal" | "Decimal32" | "Decimal64"
        | "Decimal128" | "Decimal256" => Ok(Value::Decimal(num().to_owned())),
        "Float32" | "Float64" | "BFloat16" => parse_float(num())
            .map(Value::Float)
            .ok_or_else(|| fail("invalid syntax")),
        "Bool" => match raw {
            Json::Bool(v) => Ok(Value::Bool(*v)),
            _ => Err(fail("not a bool")),
        },
        "Date" | "Date32" => {
            let s = str_()?;
            parse_date(s)
                .map(|(y, m, d)| Value::Date(Date::new(y, m, d)))
                .ok_or_else(|| fail("not a date"))
        }
        "DateTime" | "DateTime64" => {
            let s = str_()?;
            parse_time(s)
                .map(Value::Time)
                .ok_or_else(|| fail("not a time"))
        }
        "String" | "FixedString" | "UUID" | "Enum8" | "Enum16" | "IPv4" | "IPv6" => {
            let s = str_()?;
            Ok(Value::String(if b == "FixedString" {
                s.trim_end_matches('\0').to_owned()
            } else {
                s.to_owned()
            }))
        }
        "Array" => {
            let Json::Array(elems) = raw else {
                return Err(fail("not an array"));
            };
            let et = t
                .strip_prefix("Array(")
                .and_then(|r| r.strip_suffix(')'))
                .unwrap_or_default();
            elems
                .iter()
                .map(|e| to_value(et, e))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array)
        }
        _ => Ok(Value::Json(text(raw))),
    }
}

/// A float as Go's `strconv.ParseFloat` reads it: a number, `inf`, `infinity` or `nan` in any
/// case, signed.
fn parse_float(s: &str) -> Option<f64> {
    if s.is_empty() || s.contains('_') {
        return None;
    }
    s.parse::<f64>().ok()
}

/// `2006-01-02`: four digits, two and two (Go's `time.DateOnly`).
fn parse_date(s: &str) -> Option<(i64, u32, u32)> {
    let b = s.as_bytes();
    if b.len() != 10 || b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    let y: i64 = digits(s.get(0..4)?)?;
    let m: u32 = digits(s.get(5..7)?)?;
    let d: u32 = digits(s.get(8..10)?)?;
    if !(1..=12).contains(&m) || d < 1 || d > days_in(y, m) {
        return None;
    }
    Some((y, m, d))
}

fn digits<T: std::str::FromStr>(s: &str) -> Option<T> {
    if s.bytes().all(|c| c.is_ascii_digit()) && !s.is_empty() {
        s.parse().ok()
    } else {
        None
    }
}

fn days_in(y: i64, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// RFC 3339 with an optional fraction (Go's `time.RFC3339Nano` read): `2006-01-02T15:04:05`, a
/// fraction of up to nine digits, and `Z` or `±hh:mm`.
fn parse_time(s: &str) -> Option<Time> {
    let (y, mo, d) = parse_date(s.get(..10)?)?;
    let rest = s.get(10..)?;
    let rest = rest.strip_prefix('T').or_else(|| rest.strip_prefix('t'))?;
    let b = rest.as_bytes();
    if b.len() < 8 || b.get(2) != Some(&b':') || b.get(5) != Some(&b':') {
        return None;
    }
    let h: i64 = digits(rest.get(0..2)?)?;
    let mi: i64 = digits(rest.get(3..5)?)?;
    let se: i64 = digits(rest.get(6..8)?)?;
    if h > 23 || mi > 59 || se > 59 {
        return None;
    }
    let mut rest = rest.get(8..)?;
    let mut nanos = 0u32;
    if let Some(frac) = rest.strip_prefix('.') {
        let n = frac.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 || n > 9 {
            return None;
        }
        let f: u32 = digits(frac.get(..n)?)?;
        nanos = f.checked_mul(10u32.checked_pow(9u32.checked_sub(u32::try_from(n).ok()?)?)?)?;
        rest = frac.get(n..)?;
    }
    let offset: i64 = if rest == "Z" || rest == "z" {
        0
    } else {
        let sign = match rest.as_bytes().first() {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => return None,
        };
        if rest.len() != 6 || rest.as_bytes().get(3) != Some(&b':') {
            return None;
        }
        let oh: i64 = digits(rest.get(1..3)?)?;
        let om: i64 = digits(rest.get(4..6)?)?;
        if oh > 23 || om > 59 {
            return None;
        }
        let n = oh.checked_mul(3600)?.checked_add(om.checked_mul(60)?)?;
        if sign < 0 { n.checked_neg()? } else { n }
    };
    let days = akit_observe::time::days_from_civil(y, mo, d);
    let secs = days
        .checked_mul(86_400)?
        .checked_add(
            h.checked_mul(3600)?
                .checked_add(mi.checked_mul(60)?)?
                .checked_add(se)?,
        )?
        .checked_sub(offset)?;
    Some(Time {
        secs,
        nanos,
        offset: i32::try_from(offset).ok()?,
    })
}

/// Writes `s` in the escaped form a query parameter's value is parsed from (fit's
/// `escapeParam`).
#[must_use]
pub fn escape_param(s: &str) -> String {
    if !s.contains(['\\', '\t', '\n', '\r', '\0']) {
        return s.to_owned();
    }
    let mut b = String::with_capacity(s.len().saturating_add(8));
    for c in s.chars() {
        match c {
            '\\' => b.push_str("\\\\"),
            '\t' => b.push_str("\\t"),
            '\n' => b.push_str("\\n"),
            '\r' => b.push_str("\\r"),
            '\0' => b.push_str("\\0"),
            c => b.push(c),
        }
    }
    b
}
