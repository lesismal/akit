//! Columns, the values of rows (text and binary) and the parameters of statements.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use akit_observe::Zone;
use akit_observe::time::{civil, days_from_civil};

use super::packet::{Rd, append_len_enc_bytes};

/// Column type `DECIMAL`.
pub const TYPE_DECIMAL: u8 = 0x00;
/// Column type `TINYINT`.
pub const TYPE_TINY: u8 = 0x01;
/// Column type `SMALLINT`.
pub const TYPE_SHORT: u8 = 0x02;
/// Column type `INT`.
pub const TYPE_LONG: u8 = 0x03;
/// Column type `FLOAT`.
pub const TYPE_FLOAT: u8 = 0x04;
/// Column type `DOUBLE`.
pub const TYPE_DOUBLE: u8 = 0x05;
/// Column type `NULL`.
pub const TYPE_NULL: u8 = 0x06;
/// Column type `TIMESTAMP`.
pub const TYPE_TIMESTAMP: u8 = 0x07;
/// Column type `BIGINT`.
pub const TYPE_LONGLONG: u8 = 0x08;
/// Column type `MEDIUMINT`.
pub const TYPE_INT24: u8 = 0x09;
/// Column type `DATE`.
pub const TYPE_DATE: u8 = 0x0a;
/// Column type `TIME`.
pub const TYPE_TIME: u8 = 0x0b;
/// Column type `DATETIME`.
pub const TYPE_DATETIME: u8 = 0x0c;
/// Column type `YEAR`.
pub const TYPE_YEAR: u8 = 0x0d;
/// Column type `VARCHAR`.
pub const TYPE_VARCHAR: u8 = 0x0f;
/// Column type `BIT`.
pub const TYPE_BIT: u8 = 0x10;
/// Column type `JSON`.
pub const TYPE_JSON: u8 = 0xf5;
/// Column type `DECIMAL` (new).
pub const TYPE_NEWDECIMAL: u8 = 0xf6;
/// Column type `ENUM`.
pub const TYPE_ENUM: u8 = 0xf7;
/// Column type `SET`.
pub const TYPE_SET: u8 = 0xf8;
/// Column type `TINYBLOB`.
pub const TYPE_TINY_BLOB: u8 = 0xf9;
/// Column type `MEDIUMBLOB`.
pub const TYPE_MEDIUM_BLOB: u8 = 0xfa;
/// Column type `LONGBLOB`.
pub const TYPE_LONG_BLOB: u8 = 0xfb;
/// Column type `BLOB`.
pub const TYPE_BLOB: u8 = 0xfc;
/// Column type `VARBINARY` / `VARCHAR`.
pub const TYPE_VAR_STRING: u8 = 0xfd;
/// Column type `CHAR` / `BINARY`.
pub const TYPE_STRING: u8 = 0xfe;
/// Column type `GEOMETRY`.
pub const TYPE_GEOMETRY: u8 = 0xff;

/// Column flag: `NOT NULL`.
pub const FLAG_NOT_NULL: u16 = 0x0001;
/// Column flag: part of the primary key.
pub const FLAG_PRI_KEY: u16 = 0x0002;
/// Column flag: `UNSIGNED`.
pub const FLAG_UNSIGNED: u16 = 0x0020;
/// Column flag: `BINARY`.
pub const FLAG_BINARY: u16 = 0x0080;

/// The ID of the binary character set, which binary strings and blobs have.
pub const BINARY_COLLATION: u16 = 63;

/// A column of a result set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Column {
    /// The database.
    pub schema: String,
    /// The table, as the query names it.
    pub table: String,
    /// The table's own name.
    pub org_table: String,
    /// The column, as the query names it.
    pub name: String,
    /// The column's own name.
    pub org_name: String,
    /// The character set and collation, by ID.
    pub collation: u16,
    /// The column's length.
    pub length: u32,
    /// Its type (`TYPE_*`).
    pub typ: u8,
    /// Its flags (`FLAG_*`).
    pub flags: u16,
    /// Its decimals.
    pub decimals: u8,
}

impl Column {
    /// Whether the column is of an unsigned integer type.
    #[must_use]
    pub fn unsigned(&self) -> bool {
        self.flags & FLAG_UNSIGNED != 0
    }

    /// Whether a string column holds bytes, not characters.
    #[must_use]
    pub fn is_binary(&self) -> bool {
        self.collation == BINARY_COLLATION
    }
}

fn lossy(b: Option<&[u8]>) -> String {
    String::from_utf8_lossy(b.unwrap_or(&[])).into_owned()
}

/// A column definition; `None` when it does not parse.
pub(crate) fn parse_column(p: &[u8]) -> Option<Column> {
    let mut r = Rd::new(p);
    r.len_enc_bytes(); // catalog
    let mut c = Column {
        schema: lossy(r.len_enc_bytes()),
        table: lossy(r.len_enc_bytes()),
        org_table: lossy(r.len_enc_bytes()),
        name: lossy(r.len_enc_bytes()),
        org_name: lossy(r.len_enc_bytes()),
        ..Column::default()
    };
    r.len_enc();
    c.collation = r.u16();
    c.length = r.u32();
    c.typ = r.u8();
    c.flags = r.u16();
    c.decimals = r.u8();
    (!r.bad).then_some(c)
}

/// A `DATE`, `DATETIME` or `TIMESTAMP` as the server has it: no zone, and the zero date and
/// dates with zero parts allowed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DateTime {
    /// The year.
    pub year: u16,
    /// The month, 1 to 12 (0 in a zero date).
    pub month: u8,
    /// The day, 1 to 31 (0 in a zero date).
    pub day: u8,
    /// The hour.
    pub hour: u8,
    /// The minute.
    pub minute: u8,
    /// The second.
    pub second: u8,
    /// The microseconds.
    pub microsecond: u32,
}

impl DateTime {
    /// Whether it is `0000-00-00 00:00:00`.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        *self == DateTime::default()
    }

    /// Its seconds and microseconds since the epoch in `zone`; a zero date or zero parts are
    /// normalized as Go's `time.Date` does (month 0 the December before).
    #[must_use]
    pub fn to_unix(&self, zone: &Zone) -> (i64, u32) {
        let m0 = i64::from(self.month).saturating_sub(1);
        let y = i64::from(self.year).saturating_add(m0.div_euclid(12));
        let m = u32::try_from(m0.rem_euclid(12).saturating_add(1)).unwrap_or(1);
        let days = days_from_civil(y, m, 1)
            .saturating_add(i64::from(self.day))
            .saturating_sub(1);
        let local = days
            .saturating_mul(86_400)
            .saturating_add(i64::from(self.hour).saturating_mul(3600))
            .saturating_add(i64::from(self.minute).saturating_mul(60))
            .saturating_add(i64::from(self.second));
        let secs = local.saturating_sub(i64::from(zone.offset(local)));
        let secs = local.saturating_sub(i64::from(zone.offset(secs)));
        let us = i64::from(self.microsecond);
        (
            secs.saturating_add(us.div_euclid(1_000_000)),
            u32::try_from(us.rem_euclid(1_000_000)).unwrap_or(0),
        )
    }

    /// The wall clock in `zone` at `secs` and `micros` since the epoch.
    #[must_use]
    pub fn from_unix(secs: i64, micros: u32, zone: &Zone) -> DateTime {
        let secs = akit_observe::time::clamp(secs);
        let local = secs.saturating_add(i64::from(zone.offset(secs)));
        let (y, m, d) = civil(local.div_euclid(86_400));
        let s = local.rem_euclid(86_400);
        let n = |v: i64| u8::try_from(v).unwrap_or(0);
        DateTime {
            year: u16::try_from(y).unwrap_or(0),
            month: u8::try_from(m).unwrap_or(0),
            day: u8::try_from(d).unwrap_or(0),
            hour: n(s / 3600),
            minute: n(s / 60 % 60),
            second: n(s % 60),
            microsecond: micros.min(999_999),
        }
    }

    /// The wall clock of `t` in `zone`, to the microsecond (rounded down).
    #[must_use]
    pub fn from_system_time(t: SystemTime, zone: &Zone) -> DateTime {
        let (secs, nanos) = match t.duration_since(UNIX_EPOCH) {
            Ok(d) => (
                i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
                d.subsec_nanos(),
            ),
            Err(e) => {
                let d = e.duration();
                let s = i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
                match d.subsec_nanos() {
                    0 => (s.saturating_neg(), 0),
                    n => (
                        s.saturating_neg().saturating_sub(1),
                        1_000_000_000u32.saturating_sub(n),
                    ),
                }
            }
        };
        DateTime::from_unix(secs, nanos / 1000, zone)
    }
}

impl fmt::Display for DateTime {
    /// As the server writes a `DATETIME`, with six digits of fraction when it has one.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )?;
        if self.microsecond != 0 {
            write!(f, ".{:06}", self.microsecond)?;
        }
        Ok(())
    }
}

/// A value of a row, typed by its column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value<'a> {
    /// NULL.
    Null,
    /// A signed integer or `YEAR`.
    Int(i64),
    /// An unsigned integer.
    Uint(u64),
    /// A `FLOAT`.
    Float(f32),
    /// A `DOUBLE`.
    Double(f64),
    /// A `DATE`, `DATETIME` or `TIMESTAMP`.
    DateTime(DateTime),
    /// A `TIME`, in microseconds, negative for a negative one.
    Time(i64),
    /// Everything else: strings, `DECIMAL`'s text, `BIT`, `ENUM`, `SET`, `JSON`, `GEOMETRY`;
    /// borrowed from the connection's buffer until the next row.
    Bytes(&'a [u8]),
}

/// A value decoded from a packet, its bytes by their place in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Cell {
    Null,
    Int(i64),
    Uint(u64),
    Float(f32),
    Double(f64),
    DateTime(DateTime),
    Time(i64),
    Bytes(usize, usize),
}

impl Cell {
    pub(crate) fn value(self, p: &[u8]) -> Value<'_> {
        match self {
            Cell::Null => Value::Null,
            Cell::Int(v) => Value::Int(v),
            Cell::Uint(v) => Value::Uint(v),
            Cell::Float(v) => Value::Float(v),
            Cell::Double(v) => Value::Double(v),
            Cell::DateTime(v) => Value::DateTime(v),
            Cell::Time(v) => Value::Time(v),
            Cell::Bytes(s, e) => Value::Bytes(p.get(s..e).unwrap_or(&[])),
        }
    }
}

/// Reads `YYYY-MM-DD[ HH:MM:SS[.ffffff]]`.
pub(crate) fn parse_date_time(b: &[u8]) -> Option<DateTime> {
    if b.len() < 10 || b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    let num = |s: usize, e: usize| b.get(s..e).and_then(digits);
    let mut d = DateTime {
        year: u16::try_from(num(0, 4)?).ok()?,
        month: u8::try_from(num(5, 7)?).ok()?,
        day: u8::try_from(num(8, 10)?).ok()?,
        ..DateTime::default()
    };
    if b.len() == 10 {
        return Some(d);
    }
    if b.len() < 19
        || b.get(10) != Some(&b' ')
        || b.get(13) != Some(&b':')
        || b.get(16) != Some(&b':')
    {
        return None;
    }
    d.hour = u8::try_from(num(11, 13)?).ok()?;
    d.minute = u8::try_from(num(14, 16)?).ok()?;
    d.second = u8::try_from(num(17, 19)?).ok()?;
    d.microsecond = fraction(b.get(19..)?)?;
    Some(d)
}

/// Reads a `TIME`, `[-]H+:MM:SS[.ffffff]`, as microseconds.
pub(crate) fn parse_time(mut b: &[u8]) -> Option<i64> {
    let neg = b.first() == Some(&b'-');
    if neg {
        b = b.get(1..)?;
    }
    let i = b.iter().position(|&c| c == b':').unwrap_or(b.len());
    if i == 0 || b.len() < i.checked_add(6)? || b.get(i.checked_add(3)?) != Some(&b':') {
        return None;
    }
    let at = |k: usize| i.saturating_add(k);
    let h = digits(b.get(..i)?)?;
    let m = digits(b.get(at(1)..at(3))?)?;
    let s = digits(b.get(at(4)..at(6))?)?;
    let us = fraction(b.get(at(6)..)?)?;
    let d = i64::from(h)
        .checked_mul(3600)?
        .checked_add(i64::from(m).checked_mul(60)?)?
        .checked_add(i64::from(s))?
        .checked_mul(1_000_000)?
        .checked_add(i64::from(us))?;
    Some(if neg { d.wrapping_neg() } else { d })
}

/// Up to 9 decimal digits.
fn digits(b: &[u8]) -> Option<u32> {
    if b.is_empty() || b.len() > 9 {
        return None;
    }
    b.iter().try_fold(0u32, |n, &c| {
        c.is_ascii_digit().then(|| {
            n.wrapping_mul(10)
                .wrapping_add(u32::from(c.wrapping_sub(b'0')))
        })
    })
}

/// `""` or `.f{1,6}`, as microseconds.
fn fraction(b: &[u8]) -> Option<u32> {
    if b.is_empty() {
        return Some(0);
    }
    if b.first() != Some(&b'.') || b.len() < 2 || b.len() > 7 {
        return None;
    }
    let mut n = digits(b.get(1..)?)?;
    for _ in b.len()..7 {
        n = n.saturating_mul(10);
    }
    Some(n)
}

/// A column of a text row: `span` the place of its bytes, `None` for NULL.
pub(crate) fn text_value(
    col: &Column,
    p: &[u8],
    span: Option<(usize, usize)>,
) -> Result<Cell, String> {
    let Some((s, e)) = span else {
        return Ok(Cell::Null);
    };
    let b = p.get(s..e).unwrap_or(&[]);
    let text = || std::str::from_utf8(b).map_err(|e| e.to_string());
    let bad = || format!("{:?}", String::from_utf8_lossy(b));
    match col.typ {
        TYPE_TINY | TYPE_SHORT | TYPE_INT24 | TYPE_LONG | TYPE_LONGLONG => {
            if col.unsigned() {
                text()?
                    .parse()
                    .map(Cell::Uint)
                    .map_err(|e| format!("{}: {e}", bad()))
            } else {
                text()?
                    .parse()
                    .map(Cell::Int)
                    .map_err(|e| format!("{}: {e}", bad()))
            }
        }
        TYPE_YEAR => text()?
            .parse()
            .map(Cell::Int)
            .map_err(|e| format!("{}: {e}", bad())),
        TYPE_FLOAT => text()?
            .parse()
            .map(Cell::Float)
            .map_err(|e| format!("{}: {e}", bad())),
        TYPE_DOUBLE => text()?
            .parse()
            .map(Cell::Double)
            .map_err(|e| format!("{}: {e}", bad())),
        TYPE_DATE | TYPE_DATETIME | TYPE_TIMESTAMP => parse_date_time(b)
            .map(Cell::DateTime)
            .ok_or_else(|| format!("{} {}", col.name, bad())),
        TYPE_TIME => parse_time(b)
            .map(Cell::Time)
            .ok_or_else(|| format!("{} {}", col.name, bad())),
        _ => Ok(Cell::Bytes(s, e)),
    }
}

/// A column of a binary row, read from `r`.
pub(crate) fn binary_value(col: &Column, r: &mut Rd<'_>) -> Cell {
    let u = col.unsigned();
    match col.typ {
        TYPE_TINY => {
            let v = r.u8();
            if u {
                Cell::Uint(u64::from(v))
            } else {
                Cell::Int(i64::from(i8::from_le_bytes([v])))
            }
        }
        TYPE_SHORT => {
            let v = r.u16();
            if u {
                Cell::Uint(u64::from(v))
            } else {
                Cell::Int(i64::from(i16::from_le_bytes(v.to_le_bytes())))
            }
        }
        TYPE_YEAR => Cell::Int(i64::from(r.u16())),
        TYPE_INT24 | TYPE_LONG => {
            let v = r.u32();
            if u {
                Cell::Uint(u64::from(v))
            } else {
                Cell::Int(i64::from(i32::from_le_bytes(v.to_le_bytes())))
            }
        }
        TYPE_LONGLONG => {
            let v = r.u64();
            if u {
                Cell::Uint(v)
            } else {
                Cell::Int(i64::from_le_bytes(v.to_le_bytes()))
            }
        }
        TYPE_FLOAT => Cell::Float(f32::from_bits(r.u32())),
        TYPE_DOUBLE => Cell::Double(f64::from_bits(r.u64())),
        TYPE_DATE | TYPE_DATETIME | TYPE_TIMESTAMP => {
            let mut d = DateTime::default();
            let n = r.u8();
            if n >= 4 {
                d.year = r.u16();
                d.month = r.u8();
                d.day = r.u8();
            }
            if n >= 7 {
                d.hour = r.u8();
                d.minute = r.u8();
                d.second = r.u8();
            }
            if n >= 11 {
                d.microsecond = r.u32();
            }
            if !matches!(n, 0 | 4 | 7 | 11) {
                r.bad = true;
            }
            Cell::DateTime(d)
        }
        TYPE_TIME => {
            let n = r.u8();
            if n == 0 {
                return Cell::Time(0);
            }
            if n != 8 && n != 12 {
                r.bad = true;
                return Cell::Null;
            }
            let neg = r.u8() == 1;
            let (days, h, m, s) = (r.u32(), r.u8(), r.u8(), r.u8());
            let us = if n == 12 { r.u32() } else { 0 };
            let d = i64::from(days)
                .checked_mul(24)
                .and_then(|x| x.checked_add(i64::from(h)))
                .and_then(|x| x.checked_mul(3600))
                .and_then(|x| x.checked_add(i64::from(m).wrapping_mul(60)))
                .and_then(|x| x.checked_add(i64::from(s)))
                .and_then(|x| x.checked_mul(1_000_000))
                .and_then(|x| x.checked_add(i64::from(us)));
            match d {
                Some(d) if neg => Cell::Time(d.wrapping_neg()),
                Some(d) => Cell::Time(d),
                None => {
                    r.bad = true;
                    Cell::Null
                }
            }
        }
        _ => match r.len_enc_span() {
            Some((s, e)) => Cell::Bytes(s, e),
            None => Cell::Null,
        },
    }
}

/// A statement's parameter, or a value of a text insert.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Param<'a> {
    /// NULL.
    Null,
    /// A boolean, sent as `TINYINT` 0 or 1.
    Bool(bool),
    /// A signed integer, sent as `BIGINT`.
    Int(i64),
    /// An unsigned integer, sent as `BIGINT UNSIGNED`.
    Uint(u64),
    /// A `FLOAT`.
    Float(f32),
    /// A `DOUBLE`.
    Double(f64),
    /// A string, sent as `MYSQL_TYPE_STRING`.
    Str(&'a str),
    /// Bytes (a JSON document's among them), sent as `MYSQL_TYPE_STRING`, so a JSON column
    /// takes them on every server.
    Bytes(&'a [u8]),
    /// An instant, sent as the `DATETIME` of its wall clock in [`Config::location`](super::Config::location).
    SystemTime(SystemTime),
    /// A `DATETIME`.
    DateTime(DateTime),
    /// A `TIME`, in microseconds.
    Time(i64),
}

macro_rules! param_from {
    ($($t:ty => $v:ident),* $(,)?) => {$(
        impl From<$t> for Param<'_> {
            fn from(v: $t) -> Self {
                Param::$v(v.into())
            }
        }
    )*};
}

param_from!(
    bool => Bool, i8 => Int, i16 => Int, i32 => Int, i64 => Int, u8 => Uint, u16 => Uint,
    u32 => Uint, u64 => Uint, f32 => Float, f64 => Double, DateTime => DateTime,
    SystemTime => SystemTime,
);

impl From<isize> for Param<'_> {
    fn from(v: isize) -> Self {
        Param::Int(i64::try_from(v).unwrap_or(i64::MAX))
    }
}

impl From<usize> for Param<'_> {
    fn from(v: usize) -> Self {
        Param::Uint(u64::try_from(v).unwrap_or(u64::MAX))
    }
}

impl<'a> From<&'a str> for Param<'a> {
    fn from(v: &'a str) -> Self {
        Param::Str(v)
    }
}

impl<'a> From<&'a String> for Param<'a> {
    fn from(v: &'a String) -> Self {
        Param::Str(v)
    }
}

impl<'a> From<&'a [u8]> for Param<'a> {
    fn from(v: &'a [u8]) -> Self {
        Param::Bytes(v)
    }
}

impl<'a> From<&'a Vec<u8>> for Param<'a> {
    fn from(v: &'a Vec<u8>) -> Self {
        Param::Bytes(v)
    }
}

impl<'a, T: Into<Param<'a>>> From<Option<T>> for Param<'a> {
    fn from(v: Option<T>) -> Self {
        v.map_or(Param::Null, Into::into)
    }
}

/// Appends a parameter's type to `types` and its value to `vals`; true when it is NULL, to be
/// set in the bitmap.
pub(crate) fn append_param(
    types: &mut Vec<u8>,
    vals: &mut Vec<u8>,
    p: Param<'_>,
    zone: &Zone,
) -> bool {
    match p {
        Param::Null => {
            types.extend_from_slice(&[TYPE_NULL, 0]);
            return true;
        }
        Param::Bool(v) => {
            types.extend_from_slice(&[TYPE_TINY, 0]);
            vals.push(u8::from(v));
        }
        Param::Int(v) => {
            types.extend_from_slice(&[TYPE_LONGLONG, 0]);
            vals.extend_from_slice(&v.to_le_bytes());
        }
        Param::Uint(v) => {
            types.extend_from_slice(&[TYPE_LONGLONG, 0x80]);
            vals.extend_from_slice(&v.to_le_bytes());
        }
        Param::Float(v) => {
            types.extend_from_slice(&[TYPE_FLOAT, 0]);
            vals.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        Param::Double(v) => {
            types.extend_from_slice(&[TYPE_DOUBLE, 0]);
            vals.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        Param::Str(v) => {
            types.extend_from_slice(&[TYPE_STRING, 0]);
            append_len_enc_bytes(vals, v.as_bytes());
        }
        Param::Bytes(v) => {
            types.extend_from_slice(&[TYPE_STRING, 0]);
            append_len_enc_bytes(vals, v);
        }
        Param::SystemTime(t) => {
            types.extend_from_slice(&[TYPE_DATETIME, 0]);
            append_date_time(vals, DateTime::from_system_time(t, zone));
        }
        Param::DateTime(d) => {
            types.extend_from_slice(&[TYPE_DATETIME, 0]);
            append_date_time(vals, d);
        }
        Param::Time(d) => {
            types.extend_from_slice(&[TYPE_TIME, 0]);
            append_time(vals, d);
        }
    }
    false
}

/// A `DATETIME` in the binary protocol: as few parts as it needs.
pub(crate) fn append_date_time(b: &mut Vec<u8>, d: DateTime) {
    let n: u8 = if d.microsecond != 0 {
        11
    } else if d.hour != 0 || d.minute != 0 || d.second != 0 {
        7
    } else if !d.is_zero() {
        4
    } else {
        0
    };
    b.push(n);
    if n >= 4 {
        b.extend_from_slice(&d.year.to_le_bytes());
        b.extend_from_slice(&[d.month, d.day]);
    }
    if n >= 7 {
        b.extend_from_slice(&[d.hour, d.minute, d.second]);
    }
    if n == 11 {
        b.extend_from_slice(&d.microsecond.to_le_bytes());
    }
}

/// A `TIME` of `d` microseconds in the binary protocol.
pub(crate) fn append_time(b: &mut Vec<u8>, d: i64) {
    if d == 0 {
        b.push(0);
        return;
    }
    let neg = u8::from(d < 0);
    let d = d.unsigned_abs();
    let us = u32::try_from(d % 1_000_000).unwrap_or(0);
    let s = d / 1_000_000;
    let days = u32::try_from(s / 86_400).unwrap_or(u32::MAX);
    let s = s % 86_400;
    let n = if us != 0 { 12 } else { 8 };
    b.extend_from_slice(&[n, neg]);
    b.extend_from_slice(&days.to_le_bytes());
    let part = |v: u64| u8::try_from(v).unwrap_or(0);
    b.extend_from_slice(&[part(s / 3600), part(s / 60 % 60), part(s % 60)]);
    if us != 0 {
        b.extend_from_slice(&us.to_le_bytes());
    }
}
