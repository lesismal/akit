//! Change-event codecs (I192b, fit's I185: `sync/kafka`'s `canal.go`, `debezium.go`, `simple.go`
//! and `codecs.go`): `canal_json` ([`CanalJsonCodec`]), `debezium` ([`DebeziumCodec`]) and
//! `ticdc_simple` ([`TicdcSimpleCodec`]), modules of `sync.codecs` that every connector taking a
//! codec has through [`Registry::codec_of`](crate::Registry::codec_of): Kafka's change formats,
//! as Canal, Debezium and TiCDC write them, which a file, an HTTP body or an S3 object may hold
//! too. They read and write fit's bytes: a message fit's codec reads is read to the same records,
//! and a record is written as fit writes it.
//!
//! The messages are read as Go's `encoding/json` reads them into fit's structs (a member's name
//! matched in any case, the last of a name given twice, a member of the wrong type refused, bytes
//! that are not UTF-8 read as U+FFFD), with akit-sync's strict JSON reader; their rows are read as
//! fit's `ParsePlain` reads them ([`parse_plain`](crate::parse_plain)). The helpers here are also
//! the `tidb` source's (`akit-sync-tidb`), which types a snapshot's rows as these codecs type a
//! change's.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use akit_observe::Zone;

use crate::json::{Kind, Node};
use crate::value::{Date, Field, Time, Value};

mod canal;
mod debezium;
mod simple;

pub use canal::CanalJsonCodec;
pub use debezium::{DEBEZIUM_CONNECTOR, DebeziumCodec, MAX_DECIMAL_BYTES, MAX_DECIMAL_SCALE};
pub use simple::{MAX_SIMPLE_TABLES, SimpleColumn, SimpleTable, TicdcSimpleCodec};

#[cfg(test)]
mod tests;

// ---- MySQL's types and text, as Canal, TiCDC and information_schema write them.

/// A column's type as change formats write it (fit's `MySQLType`): `int`, `bigint unsigned`,
/// `decimal(10,2)`, `varbinary`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MysqlType {
    /// The type's name, lower case, without its length or attributes.
    pub base: String,
    /// It is unsigned.
    pub unsigned: bool,
}

impl MysqlType {
    /// Reads a type as Canal, TiCDC and `information_schema`'s `column_type` write it (fit's
    /// `ParseMySQLType`).
    #[must_use]
    pub fn parse(s: &str) -> MysqlType {
        let s = s.trim().to_lowercase();
        let unsigned = s.contains("unsigned");
        let base = match s.find(['(', ' ']) {
            Some(i) => s.get(..i).unwrap_or_default().to_owned(),
            None => s,
        };
        MysqlType { base, unsigned }
    }

    /// Whether the type holds bytes rather than text.
    #[must_use]
    pub fn is_binary(&self) -> bool {
        matches!(
            self.base.as_str(),
            "binary" | "varbinary" | "blob" | "tinyblob" | "mediumblob" | "longblob" | "geometry"
        )
    }
}

/// Makes a column's value of its text, as MySQL's text protocol, Canal and TiCDC write it, by its
/// type (fit's `MySQLText`): integers as ints (uints when unsigned, and `BIT`), `YEAR` as an int,
/// `FLOAT` and `DOUBLE` as floats, `DECIMAL` as a decimal, `DATE` as a date, `DATETIME` and
/// `TIMESTAMP` as times in `zone`, `JSON` as JSON, binary types as `raw`'s bytes, and the rest
/// (strings, `TIME`, `ENUM` and `SET` as given) as strings. Text a type does not parse stays a
/// string.
#[must_use]
pub fn mysql_text(t: &MysqlType, s: &str, raw: &[u8], zone: &Zone) -> Value {
    match t.base.as_str() {
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" => {
            if t.unsigned {
                if let Some(u) = go_parse_uint(s) {
                    return Value::Uint(u);
                }
            } else if let Some(i) = go_parse_int(s) {
                return Value::Int(i);
            }
        }
        "year" => {
            if let Some(i) = go_parse_int(s) {
                return Value::Int(i);
            }
        }
        "bit" => {
            if let Some(u) = go_parse_uint(s) {
                return Value::Uint(u);
            }
        }
        "float" | "double" | "real" => {
            if let Some(f) = go_parse_float(s) {
                return Value::Float(f);
            }
        }
        "decimal" | "numeric" => {
            if go_parse_float(s).is_some() {
                return Value::Decimal(s.to_owned());
            }
        }
        "date" => {
            if let Ok(d) = crate::json::parse_date(s) {
                return Value::Date(d);
            }
        }
        "datetime" | "timestamp" => {
            if let Some(tm) = parse_datetime(s, zone) {
                return Value::Time(tm);
            }
        }
        "json" => return Value::Json(s.to_owned()),
        _ => {}
    }
    if t.is_binary() {
        return Value::Bytes(raw.to_vec());
    }
    Value::String(s.to_owned())
}

/// Go's `strconv.ParseInt(s, 10, 64)`: an optional sign and decimal digits.
#[must_use]
pub fn go_parse_int(s: &str) -> Option<i64> {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Go's `strconv.ParseUint(s, 10, 64)`: decimal digits, no sign.
#[must_use]
pub fn go_parse_uint(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Go's `strconv.ParseFloat(s, 64)` where it succeeds: a decimal float, `inf`, `infinity` or
/// `nan` in any case; a finite number past a float's range fails, as Go's `ErrRange`. Go's hex
/// floats and underscores are not read (no MySQL text has them).
#[must_use]
pub fn go_parse_float(s: &str) -> Option<f64> {
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    let lower = body.to_ascii_lowercase();
    let special = matches!(lower.as_str(), "inf" | "infinity" | "nan");
    if !special
        && !body
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return None;
    }
    if lower == "nan" && body.len() != s.len() {
        // Go reads no sign before NaN.
        return None;
    }
    let f: f64 = s.parse().ok()?;
    if f.is_infinite() && !special {
        return None;
    }
    Some(f)
}

/// Reads `s` as Go's `time.ParseInLocation("2006-01-02 15:04:05.999999999", s, zone)`: a
/// four-digit year, two-digit month, day, minute and second, an hour of one or two digits, and an
/// optional fraction after a period or a comma (digits past nine dropped).
#[must_use]
#[allow(clippy::arithmetic_side_effects)] // the parts are checked to their ranges before the sum
pub fn parse_datetime(s: &str, zone: &Zone) -> Option<Time> {
    let b = s.as_bytes();
    let num = |from: usize, n: usize| -> Option<u32> {
        let d = b.get(from..from.checked_add(n)?)?;
        if !d.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(d).ok()?.parse().ok()
    };
    let year = num(0, 4)?;
    if b.get(4) != Some(&b'-') {
        return None;
    }
    let month = num(5, 2)?;
    if b.get(7) != Some(&b'-') {
        return None;
    }
    let day = num(8, 2)?;
    if b.get(10) != Some(&b' ') {
        return None;
    }
    let hour_len = if b.get(12).is_some_and(u8::is_ascii_digit) {
        2
    } else {
        1
    };
    let hour = num(11, hour_len)?;
    let mut i = 11usize.checked_add(hour_len)?;
    if b.get(i) != Some(&b':') {
        return None;
    }
    let minute = num(i.checked_add(1)?, 2)?;
    i = i.checked_add(3)?;
    if b.get(i) != Some(&b':') {
        return None;
    }
    let second = num(i.checked_add(1)?, 2)?;
    i = i.checked_add(3)?;
    let mut nanos = 0u32;
    if matches!(b.get(i), Some(b'.' | b','))
        && b.get(i.checked_add(1)?).is_some_and(u8::is_ascii_digit)
    {
        let start = i.checked_add(1)?;
        let n = b
            .get(start..)?
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        let take = n.min(9);
        let mut v = num(start, take)?;
        for _ in take..9 {
            v = v.checked_mul(10)?;
        }
        nanos = v;
        i = start.checked_add(n)?;
    }
    if i != b.len() {
        return None;
    }
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in(i64::from(year), month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let days = akit_observe::time::days_from_civil(i64::from(year), month, day);
    let local = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour * 3600 + minute * 60 + second))?;
    Some(at_local(local, nanos, zone))
}

/// The instant of the wall clock `local` (seconds as if UTC) in `zone`, as Go's `time.Date`
/// finds it: the offset at `local` taken as UTC, then the offset at the instant that gives.
#[must_use]
pub fn at_local(local: i64, nanos: u32, zone: &Zone) -> Time {
    let local = akit_observe::time::clamp(local);
    let first = local.saturating_sub(i64::from(zone.offset(local)));
    let secs = local.saturating_sub(i64::from(zone.offset(first)));
    Time {
        secs,
        nanos,
        offset: zone.offset(secs),
    }
}

fn days_in(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
                29
            } else {
                28
            }
        }
    }
}

/// The wall clock of `t` in `zone` as `2006-01-02 15:04:05.000000`, the fraction left out when
/// it is zero (fit's Canal rows), to the microsecond, rounded down.
#[must_use]
pub fn format_datetime(t: &Time, zone: &Zone) -> String {
    let secs = akit_observe::time::clamp(t.secs);
    let local = secs.saturating_add(i64::from(zone.offset(secs)));
    let (y, m, d) = akit_observe::time::civil(local.div_euclid(86_400));
    let s = local.rem_euclid(86_400);
    let mut out = String::with_capacity(26);
    let _ = write!(
        out,
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    );
    let us = t.nanos / 1000;
    if us != 0 {
        let _ = write!(out, ".{us:06}");
    }
    out
}

/// A time of day, or a MySQL `TIME`, of `us` microseconds, as `[-]HH:MM:SS[.ffffff]` (fit's
/// `clock`).
#[must_use]
pub fn clock(us: i64) -> String {
    clock_nanos(i128::from(us).saturating_mul(1000))
}

/// [`clock`] of `ns` nanoseconds, to the microsecond, rounded toward zero.
#[allow(clippy::arithmetic_side_effects)] // divisions by constants of an unsigned value
pub(crate) fn clock_nanos(ns: i128) -> String {
    let sign = if ns < 0 { "-" } else { "" };
    let us = ns.unsigned_abs() / 1000;
    let mut s = format!(
        "{sign}{:02}:{:02}:{:02}",
        us / 3_600_000_000,
        us / 60_000_000 % 60,
        us / 1_000_000 % 60
    );
    let f = us % 1_000_000;
    if f != 0 {
        let _ = write!(s, ".{f:06}");
    }
    s
}

/// The physical part of a TiDB timestamp (TSO) as a time, in UTC (fit's `tsoTime`).
#[must_use]
pub fn tso_time(ts: u64) -> Time {
    time_millis(i64::try_from(ts >> 18).unwrap_or(i64::MAX))
}

/// `ms` milliseconds since the epoch, in UTC (Go's `time.UnixMilli(ms).UTC()`).
#[must_use]
pub fn time_millis(ms: i64) -> Time {
    Time::utc(
        ms.div_euclid(1000),
        u32::try_from(ms.rem_euclid(1000).saturating_mul(1_000_000)).unwrap_or(0),
    )
}

/// The milliseconds since the epoch of `t` (Go's `UnixMilli`).
#[must_use]
pub fn unix_milli(t: &Time) -> i64 {
    t.secs
        .saturating_mul(1000)
        .saturating_add(i64::from(t.nanos / 1_000_000))
}

/// Text whose characters are bytes, as Canal's JSON writes binary columns (ISO-8859-1), back
/// into the bytes: each character's low byte, as fit's `latin1`.
#[must_use]
pub fn latin1(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| u8::try_from(u32::from(c) & 0xff).unwrap_or(0))
        .collect()
}

/// Bytes as text whose characters are the bytes (fit's `toLatin1`).
#[must_use]
pub fn to_latin1(b: &[u8]) -> String {
    b.iter().map(|&c| char::from(c)).collect()
}

/// Decodes standard base64 as Go's `base64.StdEncoding.DecodeString` does: padding required,
/// line breaks skipped, the unused bits of the last symbol ignored.
#[must_use]
#[allow(clippy::arithmetic_side_effects)] // symbols are below 64, a quantum's padding below 3
pub fn go_base64(s: &str) -> Option<Vec<u8>> {
    let mut syms = Vec::with_capacity(s.len());
    for c in s.bytes() {
        match c {
            b'\r' | b'\n' => {}
            _ => syms.push(c),
        }
    }
    if syms.len() % 4 != 0 {
        return None;
    }
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(syms.len() / 4 * 3);
    let n = syms.len() / 4;
    for (q, chunk) in syms.chunks(4).enumerate() {
        let last = q + 1 == n;
        let pads = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pads > 2 || (pads > 0 && !last) {
            return None;
        }
        let mut acc = 0u32;
        for (j, &c) in chunk.iter().enumerate() {
            let v = if j >= 4 - pads { 0 } else { val(c)? };
            acc = acc << 6 | v;
        }
        let bytes = acc.to_be_bytes();
        out.extend_from_slice(bytes.get(1..4 - pads).unwrap_or_default());
    }
    Some(out)
}

/// Decodes standard base64, or returns the text's bytes (fit's `unbase64`).
#[must_use]
pub fn unbase64(s: &str) -> Vec<u8> {
    go_base64(s).unwrap_or_else(|| s.as_bytes().to_vec())
}

/// A key of `row`'s columns named in `cols` (fit's `keyOf`): null when `cols` is empty or the
/// row lacks one.
#[must_use]
pub fn key_of(row: &Value, cols: &[String]) -> Value {
    if cols.is_empty() {
        return Value::Null;
    }
    let mut fs = Vec::with_capacity(cols.len());
    for c in cols {
        match row.get(c) {
            Some(v) => fs.push(Field::new(c.clone(), v.clone())),
            None => return Value::Null,
        }
    }
    Value::Map(fs)
}

/// Splits `db.table` at its first dot; a name without one is a table of no database.
#[must_use]
pub fn split_namespace(ns: &str) -> (&str, &str) {
    ns.split_once('.').unwrap_or(("", ns))
}

/// The zone a codec's `time_zone` names: UTC when empty, else as [`Zone::load`] reads it.
///
/// # Errors
///
/// A name that is not a zone.
pub fn load_zone(name: &str) -> Result<Zone, String> {
    if name.is_empty() {
        return Ok(Zone::utc());
    }
    Zone::load(name).map_err(|e| e.to_string())
}

/// The zone a message names, as Go's `time.LoadLocation` takes the name: `""` and `UTC` are UTC,
/// `Local` the local zone, any other an IANA name; `None` when it is none.
#[must_use]
pub fn go_location(name: &str) -> Option<Zone> {
    match name {
        "" | "UTC" => return Some(Zone::utc()),
        "Local" => return Some(Zone::local()),
        _ => {}
    }
    if name.trim() != name || name.eq_ignore_ascii_case("utc") || name.eq_ignore_ascii_case("local")
    {
        return None;
    }
    Zone::load(name).ok()
}

/// A civil date from days since 1970-01-01, kept within the range dates are written in.
pub(crate) fn date_of_days(days: i64) -> Date {
    let days = days.clamp(-(1 << 34), 1 << 34);
    let (year, month, day) = akit_observe::time::civil(days);
    Date { year, month, day }
}

// ---- Reading a message as Go's encoding/json reads it into a struct.

/// Bytes as text, each byte of a sequence that is not UTF-8 a U+FFFD, as Go's `encoding/json`
/// reads a string's bytes.
pub(crate) fn go_lossy(b: &[u8]) -> Cow<'_, str> {
    match std::str::from_utf8(b) {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => {
            let mut out = String::with_capacity(b.len().saturating_add(8));
            let mut rest = b;
            loop {
                match std::str::from_utf8(rest) {
                    Ok(s) => {
                        out.push_str(s);
                        break;
                    }
                    Err(e) => {
                        let good = e.valid_up_to();
                        out.push_str(
                            std::str::from_utf8(rest.get(..good).unwrap_or_default())
                                .unwrap_or_default(),
                        );
                        let bad = e.error_len().unwrap_or(rest.len().saturating_sub(good));
                        for _ in 0..bad.max(1) {
                            out.push('\u{fffd}');
                        }
                        rest = rest
                            .get(good.saturating_add(bad.max(1))..)
                            .unwrap_or_default();
                    }
                }
            }
            Cow::Owned(out)
        }
    }
}

/// A member's name folded as Go's `encoding/json` folds it to match a field: ASCII letters in
/// upper case, the Kelvin sign as K and the long s as S.
fn fold(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().map(|c| match c {
        '\u{212a}' => 'K',
        '\u{17f}' => 'S',
        c => c.to_ascii_uppercase(),
    })
}

/// An object's members, read as a Go struct's fields.
#[derive(Clone, Copy)]
pub(crate) struct GoObj<'n>(pub(crate) &'n [(String, Node)]);

/// The error of a member of the wrong type.
fn wrong(name: &str, want: &str) -> String {
    format!("json: cannot unmarshal the member {name:?} into a Go value of type {want}")
}

impl<'n> GoObj<'n> {
    /// `n` as a struct: its members, none for null.
    pub(crate) fn of(n: &'n Node, what: &str) -> Result<GoObj<'n>, String> {
        match &n.kind {
            Kind::Obj(m) => Ok(GoObj(m)),
            Kind::Null => Ok(GoObj(&[])),
            _ => Err(wrong(what, "struct")),
        }
    }

    /// The member that sets the field `name`: the last whose name folds to it.
    pub(crate) fn get(&self, name: &str) -> Option<&'n Node> {
        self.0
            .iter()
            .rev()
            .find(|(k, _)| fold(k).eq(fold(name)))
            .map(|(_, v)| v)
    }

    /// A string field: empty when missing or null.
    pub(crate) fn string(&self, name: &str) -> Result<String, String> {
        match self.get(name).map(|n| &n.kind) {
            None | Some(Kind::Null) => Ok(String::new()),
            Some(Kind::Str(s)) => Ok(s.clone()),
            Some(_) => Err(wrong(name, "string")),
        }
    }

    /// A bool field: false when missing or null.
    pub(crate) fn boolean(&self, name: &str) -> Result<bool, String> {
        match self.get(name).map(|n| &n.kind) {
            None | Some(Kind::Null) => Ok(false),
            Some(Kind::Bool(b)) => Ok(*b),
            Some(_) => Err(wrong(name, "bool")),
        }
    }

    /// An int64 field: 0 when missing or null; a number with a fraction or out of range refused.
    pub(crate) fn int(&self, name: &str, src: &str) -> Result<i64, String> {
        match self.get(name) {
            None => Ok(0),
            Some(n) => match &n.kind {
                Kind::Null => Ok(0),
                Kind::Num => go_parse_int(n.raw(src)).ok_or_else(|| wrong(name, "int64")),
                _ => Err(wrong(name, "int64")),
            },
        }
    }

    /// A uint64 field, as [`int`](GoObj::int).
    pub(crate) fn uint(&self, name: &str, src: &str) -> Result<u64, String> {
        match self.get(name) {
            None => Ok(0),
            Some(n) => match &n.kind {
                Kind::Null => Ok(0),
                Kind::Num => go_parse_uint(n.raw(src)).ok_or_else(|| wrong(name, "uint64")),
                _ => Err(wrong(name, "uint64")),
            },
        }
    }

    /// A `[]string` field: `None` (nil) when missing or null, a null element "".
    pub(crate) fn strings(&self, name: &str) -> Result<Option<Vec<String>>, String> {
        match self.get(name).map(|n| &n.kind) {
            None | Some(Kind::Null) => Ok(None),
            Some(Kind::Arr(items)) => items
                .iter()
                .map(|i| match &i.kind {
                    Kind::Str(s) => Ok(s.clone()),
                    Kind::Null => Ok(String::new()),
                    _ => Err(wrong(name, "[]string")),
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(_) => Err(wrong(name, "[]string")),
        }
    }

    /// A `map[string]string` field: empty when missing or null, a null value "", the last of a
    /// key given twice.
    pub(crate) fn string_map(&self, name: &str) -> Result<BTreeMap<String, String>, String> {
        let mut out = BTreeMap::new();
        match self.get(name).map(|n| &n.kind) {
            None | Some(Kind::Null) => {}
            Some(Kind::Obj(m)) => {
                for (k, v) in m {
                    let v = match &v.kind {
                        Kind::Str(s) => s.clone(),
                        Kind::Null => String::new(),
                        _ => return Err(wrong(name, "map[string]string")),
                    };
                    out.insert(k.clone(), v);
                }
            }
            Some(_) => return Err(wrong(name, "map[string]string")),
        }
        Ok(out)
    }

    /// A struct pointer's field: `None` when missing or null.
    pub(crate) fn object(&self, name: &str) -> Result<Option<GoObj<'n>>, String> {
        match self.get(name) {
            None => Ok(None),
            Some(n) => match &n.kind {
                Kind::Null => Ok(None),
                Kind::Obj(m) => Ok(Some(GoObj(m))),
                _ => Err(wrong(name, "struct")),
            },
        }
    }

    /// A slice of structs: none when missing or null, a null element an empty struct.
    pub(crate) fn objects(&self, name: &str) -> Result<Vec<GoObj<'n>>, String> {
        match self.get(name).map(|n| &n.kind) {
            None | Some(Kind::Null) => Ok(Vec::new()),
            Some(Kind::Arr(items)) => items.iter().map(|i| GoObj::of(i, name)).collect(),
            Some(_) => Err(wrong(name, "[]struct")),
        }
    }

    /// A `json.RawMessage` field: `None` when missing or null, as fit takes `null` for none.
    pub(crate) fn raw(&self, name: &str) -> Option<&'n Node> {
        self.get(name).filter(|n| !matches!(n.kind, Kind::Null))
    }
}
