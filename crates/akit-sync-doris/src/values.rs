//! Values as the sink writes them (fit's `values.go`): JSON and CSV columns, times as
//! `DATETIME` text; SQL literals and names as the source writes them; the values of a MySQL
//! protocol's result as the source reads them (fit's `syncmysql.WireValue`).

use std::fmt::Write as _;

use akit_observe::Zone;
use akit_sync::{Date, Time, Value};
use akit_sync_mysql::wire::{
    BINARY_COLLATION, Column, DateTime, TYPE_BIT, TYPE_DATE, TYPE_DECIMAL, TYPE_GEOMETRY,
    TYPE_JSON, TYPE_NEWDECIMAL, TYPE_YEAR,
};

/// Appends `t` as a `DATETIME`'s text in `zone` (fit's `dateTimeLayout`, `2006-01-02
/// 15:04:05.999999`): a space between the date and the time, the microseconds when there are
/// any, without trailing zeros.
pub(crate) fn append_date_time(b: &mut String, t: &Time, zone: &Zone) {
    let local = t.secs.saturating_add(i64::from(zone.offset(t.secs)));
    let (y, m, d) = akit_observe::time::civil(local.div_euclid(86_400));
    let s = local.rem_euclid(86_400);
    let _ = write!(
        b,
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    );
    let us = t.nanos / 1000;
    if us > 0 {
        let frac = format!("{us:06}");
        b.push('.');
        b.push_str(frac.trim_end_matches('0'));
    }
}

/// Appends `d` as a `DATE`'s text.
pub(crate) fn append_date(b: &mut String, d: &Date) {
    let _ = write!(b, "{:04}-{:02}-{:02}", d.year, d.month, d.day);
}

/// Appends a column's value to a JSON row (fit's `appendJSON`): a time as a `DATETIME` in
/// `zone`, a date as a `DATE`, anything else as its plain JSON.
///
/// # Errors
///
/// A float that is NaN or infinite, in it or in an array or map of it; a JSON value that is not
/// JSON.
pub fn append_json(b: &mut String, v: &Value, zone: &Zone) -> Result<(), String> {
    match v {
        Value::Time(t) => {
            let mut s = String::new();
            append_date_time(&mut s, t, zone);
            akit_sync::json::append_string(b, &s);
        }
        Value::Date(d) => {
            let mut s = String::new();
            append_date(&mut s, d);
            akit_sync::json::append_string(b, &s);
        }
        other => akit_sync::append_plain(b, other)?,
    }
    Ok(())
}

/// `f` as Go's `strconv.FormatFloat(f, 'g', -1, 64)` writes it: the shortest digits that read
/// back, in exponent form (`1e+06`, `1.5e-07`) when the exponent is below -4 or at least 6.
#[must_use]
pub fn go_float_g(f: f64) -> String {
    if f == 0.0 {
        return if f.is_sign_negative() { "-0" } else { "0" }.into();
    }
    // Rust's `{:e}` writes the shortest digits that read back: `-1.2345e8`.
    let e = format!("{f:e}");
    let (mant, exp) = e.split_once('e').unwrap_or((e.as_str(), "0"));
    let exp: i64 = exp.parse().unwrap_or(0);
    let (neg, mant) = match mant.strip_prefix('-') {
        Some(m) => (true, m),
        None => (false, mant),
    };
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if !(-4..6).contains(&exp) {
        let mut it = digits.chars();
        if let Some(c) = it.next() {
            out.push(c);
        }
        let rest: String = it.collect();
        if !rest.is_empty() {
            out.push('.');
            out.push_str(&rest);
        }
        out.push('e');
        out.push(if exp < 0 { '-' } else { '+' });
        let _ = write!(out, "{:02}", exp.unsigned_abs());
        return out;
    }
    let dp = exp.saturating_add(1);
    if dp <= 0 {
        out.push_str("0.");
        for _ in 0..dp.unsigned_abs() {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        let dp = usize::try_from(dp).unwrap_or(0);
        if digits.len() <= dp {
            out.push_str(&digits);
            for _ in digits.len()..dp {
                out.push('0');
            }
        } else {
            out.push_str(digits.get(..dp).unwrap_or_default());
            out.push('.');
            out.push_str(digits.get(dp..).unwrap_or_default());
        }
    }
    out
}

/// Appends a column's value to a CSV row, as the load's `enclose` (`"`) and `escape` (`\`)
/// read it (fit's `appendCSV`): null as `null` says (Doris reads `\N` as null, StarRocks,
/// which unescapes first, `\\N`), numbers and booleans bare, every other value in quotes, a
/// quote or a backslash in it escaped.
///
/// # Errors
///
/// A float that is NaN or infinite, in it or in an array or map of it.
pub fn append_csv(b: &mut String, v: &Value, zone: &Zone, null: &str) -> Result<(), String> {
    let s = match v {
        Value::Null => {
            b.push_str(null);
            return Ok(());
        }
        Value::Bool(_) | Value::Int(_) | Value::Uint(_) | Value::Decimal(_) => {
            b.push_str(&String::from_utf8_lossy(&akit_sync::text_of(v)));
            return Ok(());
        }
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(format!(
                    "{} is no number to load",
                    String::from_utf8_lossy(&akit_sync::text_of(v))
                ));
            }
            b.push_str(&go_float_g(*f));
            return Ok(());
        }
        Value::Time(t) => {
            let mut s = String::new();
            append_date_time(&mut s, t, zone);
            s
        }
        Value::Date(d) => {
            let mut s = String::new();
            append_date(&mut s, d);
            s
        }
        Value::String(s) => s.clone(),
        Value::Bytes(_) => {
            let mut p = String::new();
            akit_sync::append_plain(&mut p, v)?;
            // base64, without its JSON quotes
            p.trim_matches('"').to_owned()
        }
        other => {
            let mut p = String::new();
            akit_sync::append_plain(&mut p, other)?;
            p
        }
    };
    b.push('"');
    for c in s.chars() {
        if c == '"' || c == '\\' {
            b.push('\\');
        }
        b.push(c);
    }
    b.push('"');
    Ok(())
}

/// `v` as a SQL literal Doris and StarRocks compare a column with (fit's `literal`): numbers and
/// booleans bare, anything else a quoted string, a time as a `DATETIME`'s text in UTC, as the
/// source reads them.
///
/// # Errors
///
/// A null, a float that is NaN or infinite, an array, a map or a JSON value: none orders rows.
pub fn literal(v: &Value) -> Result<String, String> {
    match v {
        Value::Null => Err("a null cannot order rows".into()),
        Value::Bool(true) => Ok("TRUE".into()),
        Value::Bool(false) => Ok("FALSE".into()),
        Value::Int(_) | Value::Uint(_) | Value::Decimal(_) => {
            Ok(String::from_utf8_lossy(&akit_sync::text_of(v)).into_owned())
        }
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(format!(
                    "{} cannot order rows",
                    String::from_utf8_lossy(&akit_sync::text_of(v))
                ));
            }
            Ok(go_float_g(*f))
        }
        Value::Time(t) => {
            let mut s = String::new();
            append_date_time(&mut s, t, &Zone::utc());
            Ok(quote(&s))
        }
        Value::Date(d) => {
            let mut s = String::new();
            append_date(&mut s, d);
            Ok(quote(&s))
        }
        Value::String(s) => Ok(quote(s)),
        Value::Bytes(b) => Ok(quote(&String::from_utf8_lossy(b))),
        other => Err(format!("a {} cannot order rows", other.kind())),
    }
}

/// Quotes `s` as a string literal, a quote and a backslash escaped by a backslash, as MySQL's
/// protocol reads them on Doris and StarRocks (fit's `quote`).
#[must_use]
pub fn quote(s: &str) -> String {
    let mut b = String::with_capacity(s.len().saturating_add(2));
    b.push('\'');
    for c in s.chars() {
        match c {
            '\\' | '\'' => {
                b.push('\\');
                b.push(c);
            }
            '\0' => b.push_str("\\0"),
            '\n' => b.push_str("\\n"),
            '\r' => b.push_str("\\r"),
            _ => b.push(c),
        }
    }
    b.push('\'');
    b
}

/// Whether `s` is a literal [`literal`] makes: a number, a boolean, or a quoted string whose
/// quotes are escaped, so that a position read back from a checkpoint cannot carry SQL of its
/// own (fit's `checkLiteral`).
#[must_use]
pub fn check_literal(s: &str) -> bool {
    if s == "TRUE" || s == "FALSE" {
        return true;
    }
    let b = s.as_bytes();
    if b.len() >= 2 && b.first() == Some(&b'\'') && b.last() == Some(&b'\'') {
        let inner = b.get(1..b.len().saturating_sub(1)).unwrap_or_default();
        let mut i = 0;
        while let Some(&c) = inner.get(i) {
            match c {
                b'\\' => {
                    if i.saturating_add(1) == inner.len() {
                        return false;
                    }
                    i = i.saturating_add(1);
                }
                b'\'' => return false,
                _ => {}
            }
            i = i.saturating_add(1);
        }
        return true;
    }
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.' | b'e' | b'E'))
}

/// `s` in backquotes, a backquote in it doubled (fit's `quoteIdent`).
#[must_use]
pub fn quote_ident(s: &str) -> String {
    format!("`{}`", s.replace('`', "``"))
}

/// Quotes `db.table` as `` `db`.`table` `` (fit's `QuoteName`).
#[must_use]
pub fn quote_name(name: &str) -> String {
    match name.split_once('.') {
        Some((db, table)) => format!("{}.{}", quote_ident(db), quote_ident(table)),
        None => quote_ident(name),
    }
}

/// A value of a result's row, owned: what the source reads of a MySQL protocol's
/// [`akit_sync_mysql::wire::Value`].
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// NULL.
    Null,
    /// A signed integer.
    Int(i64),
    /// An unsigned integer.
    Uint(u64),
    /// A `FLOAT`.
    Float(f32),
    /// A `DOUBLE`.
    Double(f64),
    /// A `DATE`, `DATETIME` or `TIMESTAMP`.
    DateTime(DateTime),
    /// A `TIME`, in microseconds.
    Time(i64),
    /// Anything else, as its bytes.
    Bytes(Vec<u8>),
}

impl Cell {
    /// The owned copy of a row's value.
    #[must_use]
    pub fn of(v: akit_sync_mysql::wire::Value<'_>) -> Cell {
        use akit_sync_mysql::wire::Value as W;
        match v {
            W::Null => Cell::Null,
            W::Int(i) => Cell::Int(i),
            W::Uint(u) => Cell::Uint(u),
            W::Float(f) => Cell::Float(f),
            W::Double(f) => Cell::Double(f),
            W::DateTime(d) => Cell::DateTime(d),
            W::Time(t) => Cell::Time(t),
            W::Bytes(b) => Cell::Bytes(b.to_vec()),
        }
    }
}

/// A fraction of `fsp` digits of `us` microseconds, as MySQL writes it (fit's `fraction`).
fn fraction(us: u32, fsp: u8) -> String {
    if fsp == 0 || fsp > 6 {
        return String::new();
    }
    let s = format!("{us:06}");
    format!(".{}", s.get(..usize::from(fsp)).unwrap_or_default())
}

/// A value of a result as the mysql source reads it, typed by its column (fit's
/// `syncmysql.WireValue`), so that a row read here is the record fit makes of it.
#[must_use]
pub fn wire_value(col: &Column, v: &Cell) -> Value {
    match v {
        Cell::Null => Value::Null,
        Cell::Int(i) => Value::Int(*i),
        Cell::Uint(u) if col.typ == TYPE_YEAR => Value::Int(i64::try_from(*u).unwrap_or(i64::MAX)),
        Cell::Uint(u) => Value::Uint(*u),
        // The float's shortest digits, read as a double: 1.1, not 1.100000023841858.
        Cell::Float(f) => Value::Float(format!("{f}").parse().unwrap_or(f64::from(*f))),
        Cell::Double(f) => Value::Float(*f),
        Cell::Time(us) => {
            let neg = *us < 0;
            let a = us.unsigned_abs();
            let sec = a / 1_000_000;
            let frac = u32::try_from(a % 1_000_000).unwrap_or(0);
            Value::String(format!(
                "{}{:02}:{:02}:{:02}{}",
                if neg { "-" } else { "" },
                sec / 3600,
                sec / 60 % 60,
                sec % 60,
                fraction(frac, col.decimals)
            ))
        }
        Cell::DateTime(d) => {
            let zero = d.year == 0 || d.month == 0 || d.day == 0;
            if col.typ == TYPE_DATE {
                if zero {
                    return Value::String(format!("{:04}-{:02}-{:02}", d.year, d.month, d.day));
                }
                return Value::Date(Date::new(
                    i64::from(d.year),
                    u32::from(d.month),
                    u32::from(d.day),
                ));
            }
            if zero {
                return Value::String(format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}{}",
                    d.year,
                    d.month,
                    d.day,
                    d.hour,
                    d.minute,
                    d.second,
                    fraction(d.microsecond, col.decimals)
                ));
            }
            let (secs, us) = d.to_unix(&Zone::utc());
            Value::Time(Time::utc(secs, us.saturating_mul(1000)))
        }
        Cell::Bytes(b) => match col.typ {
            TYPE_NEWDECIMAL | TYPE_DECIMAL => {
                Value::Decimal(String::from_utf8_lossy(b).into_owned())
            }
            TYPE_JSON => Value::Json(String::from_utf8_lossy(b).into_owned()),
            TYPE_BIT => Value::Uint(
                b.iter()
                    .fold(0u64, |u, &c| u.wrapping_shl(8) | u64::from(c)),
            ),
            TYPE_GEOMETRY => Value::Bytes(b.clone()),
            _ if col.collation == BINARY_COLLATION => Value::Bytes(b.clone()),
            _ => Value::String(String::from_utf8_lossy(b).into_owned()),
        },
    }
}

/// Whether a deleted column's value makes the row a delete (fit's `truthy`): true, a number
/// not 0, or `true` in any case.
#[must_use]
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Uint(u) => *u != 0,
        Value::String(s) | Value::Decimal(s) => {
            s.parse::<f64>().is_ok_and(|f| f != 0.0) || s.eq_ignore_ascii_case("true")
        }
        _ => false,
    }
}
