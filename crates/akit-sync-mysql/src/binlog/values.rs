//! A column's value (fit's `values.go`): integers, floats, decimals, the temporal types with
//! their fractions, strings, BIT, ENUM, SET, GEOMETRY, VECTOR and JSON.

use akit_observe::Zone;
use akit_sync::{Date, Time, Value};

use super::events::signed;
use super::rd::{self, Rd, be_uint};
use super::rows::RowDecoder;
use super::tablemap::{
    CHARSET_BINARY, Column, TYPE_BIT, TYPE_BLOB, TYPE_DATE, TYPE_DATETIME, TYPE_DATETIME2,
    TYPE_DOUBLE, TYPE_ENUM, TYPE_FLOAT, TYPE_GEOMETRY, TYPE_INT24, TYPE_JSON, TYPE_LONG,
    TYPE_LONG_BLOB, TYPE_LONGLONG, TYPE_MEDIUM_BLOB, TYPE_NEWDATE, TYPE_NEWDECIMAL, TYPE_NULL,
    TYPE_SET, TYPE_SHORT, TYPE_STRING, TYPE_TIME, TYPE_TIME2, TYPE_TIMESTAMP, TYPE_TIMESTAMP2,
    TYPE_TINY, TYPE_TINY_BLOB, TYPE_VAR_STRING, TYPE_VARCHAR, TYPE_VECTOR, TYPE_YEAR,
};
use super::{Error, malformed, unsupported};

impl RowDecoder<'_> {
    /// The value of column `c`.
    pub(crate) fn value(&mut self, r: &mut Rd<'_>, c: &Column) -> Result<Value, Error> {
        let v = match c.col_type {
            TYPE_TINY | TYPE_SHORT | TYPE_INT24 | TYPE_LONG | TYPE_LONGLONG => {
                let n: u32 = match c.col_type {
                    TYPE_TINY => 1,
                    TYPE_SHORT => 2,
                    TYPE_INT24 => 3,
                    TYPE_LONG => 4,
                    _ => 8,
                };
                let u = r.un(n as usize);
                if r.bad {
                    None
                } else if c.unsigned {
                    Some(Value::Uint(u))
                } else {
                    // Sign-extended from n bytes: the shift is 0 to 56.
                    let shift = 64u32.saturating_sub(n.saturating_mul(8));
                    let x = signed(u.checked_shl(shift).unwrap_or(0));
                    Some(Value::Int(x.checked_shr(shift).unwrap_or(0)))
                }
            }
            TYPE_FLOAT => {
                let f = f32::from_bits(r.u32());
                // Its shortest decimal, as a float64.
                (!r.bad).then(|| Value::Float(f.to_string().parse().unwrap_or(f64::from(f))))
            }
            TYPE_DOUBLE => {
                let f = f64::from_bits(r.u64());
                (!r.bad).then_some(Value::Float(f))
            }
            TYPE_NEWDECIMAL => {
                let [p, s] = c.meta.to_be_bytes();
                return Ok(Value::Decimal(decode_decimal(r, p, s)?));
            }
            TYPE_YEAR => {
                let y = i64::from(r.u8());
                return Ok(Value::Int(if y == 0 { 0 } else { y.saturating_add(1900) }));
            }
            TYPE_DATE | TYPE_NEWDATE => {
                let v = r.un(3);
                return Ok(date_value(v >> 9, (v >> 5) & 15, v & 31));
            }
            TYPE_TIME => {
                // 24 bits, sign-extended.
                let v = signed(r.un(3) << 40) >> 40;
                let neg = v < 0;
                let v = v.unsigned_abs();
                return Ok(Value::String(format_time(
                    neg,
                    v / 10000,
                    v / 100 % 100,
                    v % 100,
                    0,
                    0,
                )));
            }
            TYPE_TIME2 => return time2(r, c.meta),
            TYPE_DATETIME => {
                let v = r.u64();
                let (d, t) = (v / 1_000_000, v % 1_000_000);
                return Ok(self.date_time(
                    [
                        d / 10000,
                        d / 100 % 100,
                        d % 100,
                        t / 10000,
                        t / 100 % 100,
                        t % 100,
                    ],
                    0,
                    0,
                ));
            }
            TYPE_DATETIME2 => return self.date_time2(r, c.meta),
            TYPE_TIMESTAMP => return Ok(timestamp_value(u64::from(r.u32()), 0, 0)),
            TYPE_TIMESTAMP2 => {
                let b = r.take(4);
                let frac = read_frac(r, c.meta);
                (!r.bad).then(|| timestamp_value(be_uint(b), frac, c.meta))
            }
            TYPE_BIT => {
                let [hi, lo] = c.meta.to_be_bytes();
                let n = usize::from(hi).saturating_add(usize::from(lo).saturating_add(7) / 8);
                let mut u = 0u64;
                for &b in r.take(n) {
                    u = u.checked_shl(8).unwrap_or(0) | u64::from(b);
                }
                return Ok(Value::Uint(u));
            }
            TYPE_ENUM => {
                let u = r.un(usize::from(c.meta & 0xff));
                if r.bad {
                    None
                } else {
                    Some(match &c.enum_values {
                        // The error value.
                        Some(_) if u == 0 => Value::String(String::new()),
                        Some(names) => {
                            match u.checked_sub(1).and_then(|i| names.get(rd::size(i))) {
                                Some(s) => Value::String(s.clone()),
                                None => Value::Uint(u),
                            }
                        }
                        None => Value::Uint(u),
                    })
                }
            }
            TYPE_SET => {
                let n = usize::from(c.meta & 0xff);
                if n > 8 {
                    return Err(malformed(format!("a SET of {n} bytes")));
                }
                let u = r.un(n);
                if r.bad {
                    None
                } else {
                    Some(match &c.set_values {
                        Some(names) => {
                            let names: Vec<&str> = names
                                .iter()
                                .take(64)
                                .enumerate()
                                .filter(|(i, _)| u & (1u64 << i) != 0)
                                .map(|(_, s)| s.as_str())
                                .collect();
                            Value::String(names.join(","))
                        }
                        None => Value::Uint(u),
                    })
                }
            }
            TYPE_STRING | TYPE_VARCHAR | TYPE_VAR_STRING => {
                let ln = if c.meta > 255 { 2 } else { 1 };
                let n = r.un(ln);
                let b = r.take(rd::size(n));
                return Ok(string_value(c, b, true));
            }
            TYPE_BLOB | TYPE_TINY_BLOB | TYPE_MEDIUM_BLOB | TYPE_LONG_BLOB => {
                return Ok(string_value(c, blob(r, c)?, false));
            }
            TYPE_GEOMETRY | TYPE_VECTOR => return Ok(Value::Bytes(blob(r, c)?.to_vec())),
            TYPE_JSON => return self.json(r, c).map(|(v, _)| v),
            TYPE_NULL => return Ok(Value::Null),
            t => return Err(unsupported(format!("column type {t}"))),
        };
        v.ok_or_else(|| malformed(format!("a value of type {}", c.col_type)))
    }

    /// A DATETIME2: 5 bytes big-endian, a sign bit (set), year*13+month in 17 bits, then day,
    /// hour, minute and second in 5, 5, 6 and 6, then the fraction.
    fn date_time2(&self, r: &mut Rd<'_>, fsp: u16) -> Result<Value, Error> {
        let b = r.take(5);
        let frac = read_frac(r, fsp);
        if r.bad {
            return Err(malformed("a DATETIME value"));
        }
        let Some(v) = be_uint(b).checked_sub(0x80_0000_0000) else {
            return Err(malformed("a negative DATETIME"));
        };
        let (ymd, hms) = (v >> 17, v & ((1 << 17) - 1));
        let ym = ymd >> 5;
        Ok(self.date_time(
            [
                ym / 13,
                ym % 13,
                ymd & 31,
                hms >> 12,
                (hms >> 6) & 63,
                hms & 63,
            ],
            frac,
            fsp,
        ))
    }

    /// A DATETIME as a `Time` in the decoder's location, or a `String` when it has zero parts.
    fn date_time(&self, [y, mo, d, h, mi, s]: [u64; 6], us: u64, fsp: u16) -> Value {
        if y == 0 || mo == 0 || d == 0 {
            return Value::String(format!(
                "{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}{}",
                fraction(us, fsp)
            ));
        }
        let local = local_seconds(y, mo, d, h, mi, s);
        // The fraction's microseconds carry into the seconds, as Go's time.Date normalizes them.
        let local = local.saturating_add(i64::try_from(us / 1_000_000).unwrap_or(0));
        let nanos = u32::try_from((us % 1_000_000).saturating_mul(1000)).unwrap_or(0);
        Value::Time(in_zone(self.location, local, nanos))
    }
}

/// The seconds since the epoch of a wall time, every part past its range carried into the
/// next, as Go's `time.Date` normalizes them. The parts come from at most 64 bits, which keeps
/// the year far within the date arithmetic's range.
pub(crate) fn local_seconds(y: u64, mo: u64, d: u64, h: u64, mi: u64, s: u64) -> i64 {
    let i = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    // The month 1 to 12, its excess carried into the year.
    let m0 = mo.saturating_sub(1);
    let year = akit_observe::time::clamp(i(y).saturating_add(i(m0 / 12)));
    let month = u32::try_from(m0 % 12).unwrap_or(0).saturating_add(1);
    let days = akit_observe::time::days_from_civil(year, month, 1)
        .saturating_add(i(d))
        .saturating_sub(1);
    days.saturating_mul(86_400)
        .saturating_add(i(h).saturating_mul(3600))
        .saturating_add(i(mi).saturating_mul(60))
        .saturating_add(i(s))
}

/// The instant of wall time `local` in `zone` (UTC when none), with its offset there.
fn in_zone(zone: Option<&Zone>, local: i64, nanos: u32) -> Time {
    let Some(z) = zone else {
        return Time::utc(local, nanos);
    };
    // As Go's time.Date: the offset at the wall time taken as UTC, then again at the instant
    // that gives, for a wall time near a transition.
    let off = z.offset(local);
    let mut utc = local.saturating_sub(i64::from(off));
    let off2 = z.offset(utc);
    if off2 != off {
        utc = local.saturating_sub(i64::from(off2));
    }
    let mut t = Time::utc(utc, nanos);
    t.offset = z.offset(t.secs);
    t
}

/// A value with its length before it, in `meta` bytes (1 to 4).
pub(crate) fn blob<'a>(r: &mut Rd<'a>, c: &Column) -> Result<&'a [u8], Error> {
    if !(1..=4).contains(&c.meta) {
        return Err(malformed(format!("a length of {} bytes", c.meta)));
    }
    let n = r.un(usize::from(c.meta));
    let b = r.take(rd::size(n));
    if r.bad {
        return Err(malformed(format!("a value of {n} bytes")));
    }
    Ok(b)
}

/// `b` as a `String`, or `Bytes` for a binary string or one of an unknown charset that is not a
/// CHAR or VARCHAR. A character string whose bytes are not UTF-8 (a latin1 column's, say), which
/// a Rust string cannot hold, is `Bytes` too: its bytes kept, not replaced.
fn string_value(c: &Column, b: &[u8], char: bool) -> Value {
    if c.charset == CHARSET_BINARY || c.charset == 0 && !char {
        return Value::Bytes(b.to_vec());
    }
    match std::str::from_utf8(b) {
        Ok(s) => Value::String(s.to_owned()),
        Err(_) => Value::Bytes(b.to_vec()),
    }
}

fn date_value(y: u64, m: u64, d: u64) -> Value {
    if y == 0 || m == 0 || d == 0 {
        return Value::String(format!("{y:04}-{m:02}-{d:02}"));
    }
    // Month 13 to 15 carried into the next year, as Go's time.Date does (Date::new clamps it).
    let m0 = m.saturating_sub(1);
    let year = i64::try_from(y.saturating_add(m0 / 12)).unwrap_or(i64::MAX);
    let month = u32::try_from(m0 % 12).unwrap_or(0).saturating_add(1);
    Value::Date(Date::new(year, month, u32::try_from(d).unwrap_or(1)))
}

/// The fraction of a TIME2, DATETIME2 or TIMESTAMP2 of `fsp` digits, in microseconds:
/// big-endian, in a byte for two digits.
pub(crate) fn read_frac(r: &mut Rd<'_>, fsp: u16) -> u64 {
    match fsp {
        1 | 2 => u64::from(r.u8()).saturating_mul(10000),
        3 | 4 => r.take_opt(2).map_or(0, |b| be_uint(b).saturating_mul(100)),
        5 | 6 => r.take_opt(3).map_or(0, be_uint),
        _ => 0,
    }
}

/// The fraction's first `fsp` digits of six, after a point; "" for none.
pub(crate) fn fraction(us: u64, fsp: u16) -> String {
    if fsp == 0 || fsp > 6 {
        return String::new();
    }
    let s = format!("{us:06}");
    format!(".{}", s.get(..usize::from(fsp)).unwrap_or(&s))
}

pub(crate) fn format_time(neg: bool, h: u64, m: u64, s: u64, us: u64, fsp: u16) -> String {
    let sign = if neg { "-" } else { "" };
    format!("{sign}{h:02}:{m:02}:{s:02}{}", fraction(us, fsp))
}

/// A TIME2: 3 bytes of sign, hours, minutes and seconds, big-endian with 0x800000 for zero,
/// then the fraction.
fn time2(r: &mut Rd<'_>, fsp: u16) -> Result<Value, Error> {
    let Some(b) = r.take_opt(3) else {
        return Err(malformed("a TIME value"));
    };
    // Within ±2^23, and the fraction below 2^24: none of the arithmetic below overflows.
    let mut ip = signed(be_uint(b)).wrapping_sub(0x80_0000);
    let mut frac = 0i64;
    let (bytes, unit, scale) = match fsp {
        1 | 2 => (1, 0x100, 10000),
        3 | 4 => (2, 0x1_0000, 100),
        5 | 6 => (3, 0x100_0000, 1),
        _ => (0, 0, 0),
    };
    if bytes > 0 {
        if let Some(fb) = r.take_opt(bytes) {
            frac = signed(be_uint(fb));
        }
        if ip < 0 && frac != 0 {
            ip = ip.wrapping_add(1);
            frac = frac.wrapping_sub(unit);
        }
        frac = frac.wrapping_mul(scale);
    }
    if r.bad {
        return Err(malformed("a TIME value"));
    }
    let packed = ip.wrapping_shl(24).wrapping_add(frac);
    let neg = packed < 0;
    let packed = packed.unsigned_abs();
    let hms = packed >> 24;
    let us = packed % (1 << 24);
    Ok(Value::String(format_time(
        neg,
        (hms >> 12) % (1 << 10),
        (hms >> 6) % 64,
        hms % 64,
        us,
        fsp,
    )))
}

/// A TIMESTAMP, seconds since the epoch, as a `Time` in UTC; 0 is the zero timestamp, a
/// `String`.
fn timestamp_value(sec: u64, us: u64, fsp: u16) -> Value {
    if sec == 0 && us == 0 {
        return Value::String(format!("0000-00-00 00:00:00{}", fraction(0, fsp)));
    }
    let secs = i64::try_from(sec.saturating_add(us / 1_000_000)).unwrap_or(i64::MAX);
    let nanos = u32::try_from((us % 1_000_000).saturating_mul(1000)).unwrap_or(0);
    Value::Time(Time::utc(secs, nanos))
}

/// The bytes of a DECIMAL group of `d` digits.
const DIG2BYTES: [usize; 10] = [0, 1, 1, 2, 2, 3, 3, 4, 4, 4];

fn dig2bytes(d: usize) -> usize {
    DIG2BYTES.get(d).copied().unwrap_or(4)
}

/// A DECIMAL(`precision`, `scale`) in MySQL's binary form: groups of nine digits in four bytes,
/// big-endian, the leading and trailing groups shorter, the first bit inverted for the sign and
/// every byte inverted for a negative number.
pub(crate) fn decode_decimal(r: &mut Rd<'_>, precision: u8, scale: u8) -> Result<String, Error> {
    let Some(intg) = precision
        .checked_sub(scale)
        .filter(|_| (1..=65).contains(&precision) && scale <= 30)
    else {
        return Err(malformed(format!("DECIMAL({precision},{scale})")));
    };
    let intg = usize::from(intg);
    let (ig, ix) = (intg / 9, intg % 9);
    let scale = usize::from(scale);
    let (fg, fx) = (scale / 9, scale % 9);
    // At most 30 bytes.
    let size = ig
        .saturating_mul(4)
        .saturating_add(dig2bytes(ix))
        .saturating_add(fg.saturating_mul(4))
        .saturating_add(dig2bytes(fx));
    let Some(src) = r.take_opt(size) else {
        return Err(malformed("a DECIMAL value"));
    };
    let mut b = src.to_vec();
    let neg = b.first().is_some_and(|c| c & 0x80 == 0);
    if let Some(c) = b.first_mut() {
        *c ^= 0x80;
    }
    if neg {
        for c in &mut b {
            *c = !*c;
        }
    }
    let mut rest = &b[..];
    let mut group = |n: usize| -> u64 {
        let (g, r) = rest.split_at_checked(n).unwrap_or((rest, &[]));
        rest = r;
        be_uint(g)
    };
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    let start = s.len();
    let digits = |s: &mut String, v: u64, width: usize| {
        let t = v.to_string();
        let t = t.get(t.len().saturating_sub(width)..).unwrap_or(&t);
        if s.len() == start {
            if v != 0 {
                s.push_str(t);
            }
            return;
        }
        s.push_str(&"0".repeat(width.saturating_sub(t.len())));
        s.push_str(t);
    };
    if ix > 0 {
        digits(&mut s, group(dig2bytes(ix)), ix);
    }
    for _ in 0..ig {
        digits(&mut s, group(4), 9);
    }
    if s.len() == start {
        s.push('0');
    }
    if scale > 0 {
        s.push('.');
        for _ in 0..fg {
            let t = group(4).to_string();
            s.push_str(&"0".repeat(9usize.saturating_sub(t.len())));
            s.push_str(&t);
        }
        if fx > 0 {
            let t = group(dig2bytes(fx)).to_string();
            s.push_str(&"0".repeat(fx.saturating_sub(t.len())));
            s.push_str(&t);
        }
    }
    Ok(s)
}
