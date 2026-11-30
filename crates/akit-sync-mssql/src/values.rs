//! Values between the client and records (fit's `values.go`): a column's [`wire::Value`] made a
//! record's [`Value`] (fit's I216 decision 11), a record's value made a query's [`Param`], names
//! quoted, and CDC's log sequence numbers.

use akit_sync::{Date, Field, Time, Value};

use crate::wire::{self, Column, Param, TYPE_DATEN};

/// A column's value as a record's: integers, booleans, floats and decimals as they are;
/// `date` a date and the other dates and times instants (UTC's clock, or `datetimeoffset`'s
/// offset); `time` its text to the column's scale; `uniqueidentifier` its text; strings and
/// bytes as they are.
#[must_use]
pub fn value(col: &Column, v: wire::Value) -> Value {
    match v {
        wire::Value::Null => Value::Null,
        wire::Value::Bool(b) => Value::Bool(b),
        wire::Value::Int(i) => Value::Int(i),
        wire::Value::Uint(u) => Value::Uint(u),
        wire::Value::F32(f) => Value::Float(f64::from(f)),
        wire::Value::F64(f) => Value::Float(f),
        wire::Value::Decimal(d) => Value::Decimal(d),
        wire::Value::String(s) => Value::String(s),
        wire::Value::Bytes(b) => Value::Bytes(b),
        wire::Value::DateTime(t) if col.ty == TYPE_DATEN => Value::Date(date_of(&t)),
        wire::Value::DateTime(t) => Value::Time(t),
        wire::Value::Duration(ns) => Value::String(clock(ns, col.scale)),
        wire::Value::Uuid(u) => Value::String(u.to_string()),
    }
}

/// The date of `t`'s own clock.
fn date_of(t: &Time) -> Date {
    let secs = t.secs.saturating_add(i64::from(t.offset));
    // Days since 0001-01-01, which Date::new carries from its first day.
    let days = secs.div_euclid(86_400).saturating_add(719_162);
    Date::new(1, 1, u32::try_from(days.saturating_add(1)).unwrap_or(1))
}

/// A time of day, `nanos` since midnight, as SQL Server writes it: `hh:mm:ss` and `scale`
/// digits of fraction (at most 9).
#[must_use]
#[allow(clippy::arithmetic_side_effects)] // ns is at least 0; divisions by constants.
pub fn clock(nanos: i64, scale: u8) -> String {
    let ns = nanos.max(0);
    let secs = ns / 1_000_000_000;
    let mut s = format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
    if scale > 0 {
        let frac = format!("{:09}", ns % 1_000_000_000);
        s.push('.');
        s.push_str(frac.get(..usize::from(scale.min(9))).unwrap_or_default());
    }
    s
}

/// A record's value as a query parameter (fit's `paramOf`), its type from the value: a date
/// is sent as `date`; a string, and what has no type of its own (JSON, arrays, maps, as their
/// text), as a string.
#[must_use]
pub fn param_of(v: &Value) -> Param {
    let p = |w: wire::Value| Param::value(w);
    match v {
        Value::Null => p(wire::Value::Null),
        Value::Int(i) => p(wire::Value::Int(*i)),
        Value::Uint(u) => p(wire::Value::Uint(*u)),
        Value::Bool(b) => p(wire::Value::Bool(*b)),
        Value::Float(f) => p(wire::Value::F64(*f)),
        Value::Decimal(d) => p(wire::Value::Decimal(d.clone())),
        Value::Bytes(b) => p(wire::Value::Bytes(b.clone())),
        Value::Time(t) => p(wire::Value::DateTime(*t)),
        Value::Date(d) => Param {
            value: wire::Value::DateTime(midnight(d)),
            ty: "date".to_owned(),
            ..Param::default()
        },
        Value::String(s) | Value::Json(s) => p(wire::Value::String(s.clone())),
        Value::Array(_) | Value::Map(_) => p(wire::Value::String(v.to_json().unwrap_or_default())),
    }
}

/// The start of `d`, in UTC. The year is clamped first, so the sums cannot overflow.
#[allow(clippy::arithmetic_side_effects)]
fn midnight(d: &Date) -> Time {
    // Days since 1970-01-01 of the proleptic Gregorian calendar (Howard Hinnant's).
    let y = d.year.clamp(-(1 << 40), 1 << 40);
    let m = i64::from(d.month.clamp(1, 12));
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(d.day.clamp(1, 31)) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Time::utc(days.saturating_mul(86_400), 0)
}

/// `s` quoted in brackets, a `]` in it doubled: `[my table]`.
#[must_use]
pub fn quote_name(s: &str) -> String {
    wire::bulk::quote_name(s)
}

/// A result's row as a record's fields: each column's name and value.
#[must_use]
pub fn row(cols: &[Column], vals: Vec<wire::Value>) -> Vec<Field> {
    cols.iter()
        .zip(vals)
        .map(|(c, v)| Field::new(c.name.clone(), value(c, v)))
        .collect()
}

/// A log sequence number, its 10 bytes as lowercase hex, which orders as the LSNs do; empty for
/// none.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub(crate) struct Lsn(pub(crate) String);

/// The LSN before every other.
pub(crate) const ZERO_LSN: &str = "00000000000000000000";

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(b.len().saturating_mul(2));
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

pub(crate) fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    s.as_bytes()
        .chunks_exact(2)
        .map(|p| {
            let d = |c: u8| char::from(c).to_digit(16);
            let hi = d(*p.first()?)?;
            let lo = d(*p.get(1)?)?;
            u8::try_from(hi.checked_mul(16)?.checked_add(lo)?).ok()
        })
        .collect()
}

impl Lsn {
    pub(crate) fn zero() -> Lsn {
        Lsn(ZERO_LSN.to_owned())
    }

    /// The LSN of a `binary(10)` column's value; empty for anything else.
    pub(crate) fn of(v: &wire::Value) -> Lsn {
        match v {
            wire::Value::Bytes(b) => Lsn(hex(b)),
            _ => Lsn::default(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        unhex(&self.0).unwrap_or_default()
    }

    /// The LSN as a `binary(10)` parameter.
    pub(crate) fn param(&self) -> Param {
        Param {
            value: wire::Value::Bytes(self.bytes()),
            ty: "binary(10)".to_owned(),
            ..Param::default()
        }
    }

    /// The LSN after it, as `sys.fn_cdc_increment_lsn` makes it.
    pub(crate) fn next(&self) -> Lsn {
        let mut b = self.bytes();
        for x in b.iter_mut().rev() {
            *x = x.wrapping_add(1);
            if *x != 0 {
                break;
            }
        }
        Lsn(hex(&b))
    }

    /// The LSN before it.
    pub(crate) fn prev(&self) -> Lsn {
        let mut b = self.bytes();
        for x in b.iter_mut().rev() {
            *x = x.wrapping_sub(1);
            if *x != 0xff {
                break;
            }
        }
        Lsn(hex(&b))
    }

    /// Whether `s` is an LSN's hex: 20 lowercase hex digits.
    pub(crate) fn valid(s: &str) -> bool {
        s.len() == 20
            && s.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    }
}

impl std::fmt::Display for Lsn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
