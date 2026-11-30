//! Values: TYPE_INFO and every type's value read and written (fit's `types.go`, its second
//! half).

use akit_sync::Time;

use super::clock;
use super::types::*;
use super::{
    Error, Reader, append_b_varchar, append_ucs2, append_us_varchar, malformed, refused,
    ucs2_string,
};

/// A value of a column or a parameter, as fit's client has it (fit's I215 decision 4).
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Value {
    /// NULL.
    #[default]
    Null,
    /// `bit`.
    Bool(bool),
    /// Every integer type.
    Int(i64),
    /// An unsigned integer to send; the server's are [`Value::Int`].
    Uint(u64),
    /// `real`.
    F32(f32),
    /// `float`.
    F64(f64),
    /// `decimal`, `numeric`, `money` and `smallmoney`: the exact text, digits, a point and the
    /// scale's digits, a leading minus.
    Decimal(String),
    /// char, nchar, text, ntext and xml (xml's byte order mark dropped).
    String(String),
    /// binary, image, rowversion and CLR types, and char data of a code page the client does
    /// not decode.
    Bytes(Vec<u8>),
    /// `date`, `datetime`, `smalldatetime` and `datetime2` in UTC (their clock, no zone);
    /// `datetimeoffset` the instant at its offset. Sent, its own clock is the one written but
    /// to a `datetimeoffset`, which takes the instant.
    DateTime(Time),
    /// `time`: nanoseconds since midnight.
    Duration(i64),
    /// `uniqueidentifier`.
    Uuid(Uuid),
}

impl Value {
    /// What the value holds, for messages: `int`, `string`.
    #[must_use]
    pub fn type_desc(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Uint(_) => "uint",
            Value::F32(_) => "f32",
            Value::F64(_) => "f64",
            Value::Decimal(_) => "decimal",
            Value::String(_) => "string",
            Value::Bytes(_) => "bytes",
            Value::DateTime(_) => "time",
            Value::Duration(_) => "duration",
            Value::Uuid(_) => "uuid",
        }
    }
}

fn arr<const N: usize>(b: &[u8]) -> Option<[u8; N]> {
    b.try_into().ok()
}

fn len_of(size: i64) -> usize {
    usize::try_from(size).unwrap_or(0)
}

/// A TYPE_INFO; `meta` says it is a COLMETADATA's, where text, ntext and image are followed by
/// their table's name.
pub(crate) fn read_type_info(r: &mut Reader<'_>, meta: bool) -> Result<Column, Error> {
    let t = r.u8()?;
    let mut c = Column::new(t, 0);
    if let Some(n) = fixed_size(t) {
        c.size = size_of(n);
        return Ok(c);
    }
    match t {
        TYPE_GUID | TYPE_INTN | TYPE_BITN | TYPE_FLOATN | TYPE_MONEYN | TYPE_DATETIMEN
        | TYPE_CHAR | TYPE_VARCHAR | TYPE_BINARY | TYPE_VARBINARY => {
            c.size = i64::from(r.u8()?);
        }
        TYPE_DECIMAL | TYPE_NUMERIC | TYPE_DECIMALN | TYPE_NUMERICN => {
            let [size, p, s] = r.array()?;
            c.size = i64::from(size);
            c.precision = p;
            c.scale = s;
        }
        TYPE_DATEN => c.size = 3,
        TYPE_TIMEN | TYPE_DATETIME2N | TYPE_DATETIMEOFFSET => {
            let s = r.u8()?;
            if s > 7 {
                return Err(malformed(format!("a time scale of {s}")));
            }
            c.scale = s;
            let extra = match t {
                TYPE_TIMEN => 0,
                TYPE_DATETIME2N => 3,
                _ => 5,
            };
            c.size = size_of(time_len(s).saturating_add(extra));
        }
        TYPE_BIGVARBINARY | TYPE_BIGBINARY | TYPE_BIGVARCHAR | TYPE_BIGCHAR | TYPE_NVARCHAR
        | TYPE_NCHAR => {
            let n = r.u16()?;
            c.size = if n == 0xffff { -1 } else { i64::from(n) };
            if t != TYPE_BIGVARBINARY && t != TYPE_BIGBINARY {
                c.collation = Collation(r.array()?);
            }
        }
        TYPE_XML => {
            c.size = -1;
            if r.u8()? != 0 {
                r.b_varchar()?;
                r.b_varchar()?;
                r.us_varchar()?;
            }
        }
        TYPE_UDT => {
            r.u16()?;
            c.size = -1;
            for _ in 0..3 {
                c.udt_name = r.b_varchar()?;
            }
            r.us_varchar()?;
        }
        TYPE_TEXT | TYPE_NTEXT | TYPE_IMAGE => {
            c.size = i64::from(r.u32()?);
            if t != TYPE_IMAGE {
                c.collation = Collation(r.array()?);
            }
            if meta {
                for _ in 0..r.u8()? {
                    r.us_varchar()?;
                }
            }
        }
        TYPE_VARIANT => c.size = i64::from(r.u32()?),
        _ => {
            return Err(malformed(format!(
                "the server sent a type 0x{t:02x} the client does not know"
            )));
        }
    }
    Ok(c)
}

/// The bound a value's `size` passes, as an error.
fn past(size: u64, limit: usize) -> Error {
    Error::TooLarge(format!(
        "a value of {size} bytes, past the bound of {limit}"
    ))
}

fn over(size: u64, limit: usize) -> bool {
    usize::try_from(size).map_or(true, |n| n > limit)
}

/// A value of column `c`, its length first as `c`'s type has it; a PLP stream, a text or a
/// `sql_variant` of more than `limit` bytes is refused.
pub(crate) fn read_value(r: &mut Reader<'_>, c: &Column, limit: usize) -> Result<Value, Error> {
    let data = match c.kind() {
        Kind::Fixed => r.take(len_of(c.size))?,
        Kind::Byte => {
            let n = r.u8()?;
            if n == 0 {
                return Ok(Value::Null);
            }
            r.take(usize::from(n))?
        }
        Kind::UShort => {
            let n = r.u16()?;
            if n == 0xffff {
                return Ok(Value::Null);
            }
            r.take(usize::from(n))?
        }
        Kind::Plp => return read_plp(r, c, limit),
        Kind::Text => {
            let n = r.u8()?;
            if n == 0 {
                return Ok(Value::Null);
            }
            // The text pointer, then its timestamp.
            r.skip(usize::from(n).saturating_add(8))?;
            let size = r.u32()?;
            if over(u64::from(size), limit) {
                return Err(past(u64::from(size), limit));
            }
            r.take(usize::try_from(size).unwrap_or(usize::MAX))?
        }
        Kind::Variant => {
            let size = r.u32()?;
            if size == 0 {
                return Ok(Value::Null);
            }
            if over(u64::from(size), limit) {
                return Err(past(u64::from(size), limit));
            }
            return variant(r.take(usize::try_from(size).unwrap_or(usize::MAX))?);
        }
    };
    convert(c, data)
}

const PLP_NULL: u64 = u64::MAX;
const PLP_UNKNOWN: u64 = u64::MAX - 1;

/// A PLP stream read whole: its chunks found first, copied once they are all there.
fn read_plp(r: &mut Reader<'_>, c: &Column, limit: usize) -> Result<Value, Error> {
    let total = r.u64()?;
    if total == PLP_NULL {
        return Ok(Value::Null);
    }
    if total != PLP_UNKNOWN && over(total, limit) {
        return Err(past(total, limit));
    }
    let mut chunks = Vec::new();
    let mut len: usize = 0;
    loop {
        let n = usize::try_from(r.u32()?).unwrap_or(usize::MAX);
        if n == 0 {
            break;
        }
        len = len.saturating_add(n);
        if len > limit {
            return Err(Error::TooLarge(format!(
                "a value past the bound of {limit} bytes"
            )));
        }
        chunks.push(r.take(n)?);
    }
    let mut out = Vec::with_capacity(len);
    for ch in chunks {
        out.extend_from_slice(ch);
    }
    convert(c, &out)
}

/// A `sql_variant`: its base type, its properties' length and properties, and its value.
pub(crate) fn variant(data: &[u8]) -> Result<Value, Error> {
    let bad = || malformed("a malformed sql_variant");
    let (&base, rest) = data.split_first().ok_or_else(bad)?;
    let (&plen, rest) = rest.split_first().ok_or_else(bad)?;
    let props = rest.get(..usize::from(plen)).ok_or_else(bad)?;
    let val = rest.get(usize::from(plen)..).ok_or_else(bad)?;
    let mut c = Column::new(base, 0);
    match base {
        TYPE_DECIMALN | TYPE_NUMERICN => {
            let [p, s] = props.get(..2).and_then(arr).ok_or_else(bad)?;
            c.precision = p;
            c.scale = s;
        }
        TYPE_TIMEN | TYPE_DATETIME2N | TYPE_DATETIMEOFFSET => {
            let s = props.first().copied().ok_or_else(bad)?;
            // fit indexes its powers of ten by this scale unchecked; past 7 it is refused.
            if s > 7 {
                return Err(bad());
            }
            c.scale = s;
        }
        TYPE_BIGVARCHAR | TYPE_BIGCHAR | TYPE_NVARCHAR | TYPE_NCHAR => {
            c.collation = Collation(props.get(2..7).and_then(arr).ok_or_else(bad)?);
        }
        _ => {}
    }
    if let Some(n) = fixed_size(base) {
        if val.len() != n {
            return Err(bad());
        }
    }
    convert(&c, val)
}

/// The value of `c`'s type of its bytes.
pub(crate) fn convert(c: &Column, b: &[u8]) -> Result<Value, Error> {
    let bad = || malformed(format!("a {} value of {} bytes", c.type_name(), b.len()));
    let v = match c.ty {
        TYPE_INT1 | TYPE_INT2 | TYPE_INT4 | TYPE_INT8 | TYPE_INTN => Value::Int(match b.len() {
            1 => i64::from(b.first().copied().unwrap_or(0)),
            2 => i64::from(i16::from_le_bytes(arr(b).ok_or_else(bad)?)),
            4 => i64::from(i32::from_le_bytes(arr(b).ok_or_else(bad)?)),
            8 => i64::from_le_bytes(arr(b).ok_or_else(bad)?),
            _ => return Err(bad()),
        }),
        TYPE_BIT | TYPE_BITN => match b {
            [x] => Value::Bool(*x != 0),
            _ => return Err(bad()),
        },
        TYPE_FLOAT4 | TYPE_FLOAT8 | TYPE_FLOATN => match b.len() {
            4 => Value::F32(f32::from_le_bytes(arr(b).ok_or_else(bad)?)),
            8 => Value::F64(f64::from_le_bytes(arr(b).ok_or_else(bad)?)),
            _ => return Err(bad()),
        },
        TYPE_MONEY | TYPE_MONEY4 | TYPE_MONEYN => {
            let v = match b.len() {
                4 => i64::from(i32::from_le_bytes(arr(b).ok_or_else(bad)?)),
                8 => {
                    let hi = i32::from_le_bytes(b.get(..4).and_then(arr).ok_or_else(bad)?);
                    let lo = u32::from_le_bytes(b.get(4..).and_then(arr).ok_or_else(bad)?);
                    (i64::from(hi) << 32) | i64::from(lo)
                }
                _ => return Err(bad()),
            };
            Value::Decimal(scaled(v < 0, u128::from(v.unsigned_abs()), 4))
        }
        TYPE_DECIMAL | TYPE_NUMERIC | TYPE_DECIMALN | TYPE_NUMERICN => {
            let (&sign, mag) = b.split_first().ok_or_else(bad)?;
            if mag.len() > 16 {
                return Err(bad());
            }
            let mut m = [0u8; 16];
            m.get_mut(..mag.len()).ok_or_else(bad)?.copy_from_slice(mag);
            let mag = u128::from_le_bytes(m);
            Value::Decimal(scaled(sign == 0, mag, usize::from(c.scale)))
        }
        TYPE_DATETIME | TYPE_DATETIME4 | TYPE_DATETIMEN => match b.len() {
            4 => {
                let days = u16::from_le_bytes(b.get(..2).and_then(arr).ok_or_else(bad)?);
                let mins = u16::from_le_bytes(b.get(2..).and_then(arr).ok_or_else(bad)?);
                Value::DateTime(clock::datetime4(days, mins))
            }
            8 => {
                let days = i32::from_le_bytes(b.get(..4).and_then(arr).ok_or_else(bad)?);
                let ticks = u32::from_le_bytes(b.get(4..).and_then(arr).ok_or_else(bad)?);
                Value::DateTime(clock::datetime8(days, ticks))
            }
            _ => return Err(bad()),
        },
        TYPE_DATEN => {
            let d = arr(b).ok_or_else(bad)?;
            Value::DateTime(clock::instant(clock::date_days(d), 0, 0))
        }
        TYPE_TIMEN => {
            if b.len() != time_len(c.scale) {
                return Err(bad());
            }
            Value::Duration(clock::time_nanos(b, c.scale))
        }
        TYPE_DATETIME2N | TYPE_DATETIMEOFFSET => {
            let n = time_len(c.scale);
            let extra = if c.ty == TYPE_DATETIME2N { 3 } else { 5 };
            if b.len() != n.saturating_add(extra) {
                return Err(bad());
            }
            let (t, rest) = b.split_at_checked(n).ok_or_else(bad)?;
            let days = clock::date_days(rest.get(..3).and_then(arr).ok_or_else(bad)?);
            let tod = i128::from(clock::time_nanos(t, c.scale));
            let offset = match rest.get(3..5).and_then(arr) {
                Some(o) if c.ty == TYPE_DATETIMEOFFSET => {
                    i32::from(i16::from_le_bytes(o)).saturating_mul(60)
                }
                _ => 0,
            };
            Value::DateTime(clock::instant(days, tod, offset))
        }
        TYPE_GUID => Value::Uuid(Uuid(arr(b).ok_or_else(bad)?).swapped()),
        TYPE_BIGVARCHAR | TYPE_BIGCHAR | TYPE_CHAR | TYPE_VARCHAR | TYPE_TEXT => {
            decode_chars(c.collation, b)
        }
        TYPE_NVARCHAR | TYPE_NCHAR | TYPE_NTEXT | TYPE_XML => {
            if b.len() % 2 != 0 {
                return Err(bad());
            }
            let s = ucs2_string(b);
            Value::String(match s.strip_prefix('\u{feff}') {
                Some(t) => t.to_owned(),
                None => s,
            })
        }
        TYPE_BIGVARBINARY | TYPE_BIGBINARY | TYPE_BINARY | TYPE_VARBINARY | TYPE_IMAGE
        | TYPE_UDT => Value::Bytes(b.to_vec()),
        TYPE_NULL => Value::Null,
        _ => return Err(bad()),
    };
    Ok(v)
}

/// `mag` divided by 10 to the `scale`, as text, a minus first when `neg` and it is not 0.
fn scaled(neg: bool, mag: u128, scale: usize) -> String {
    let mut s = mag.to_string();
    if scale > 0 {
        if s.len() <= scale {
            s = "0".repeat(scale.saturating_sub(s.len()).saturating_add(1)) + &s;
        }
        s.insert(s.len().saturating_sub(scale), '.');
    }
    if neg && mag != 0 {
        s.insert(0, '-');
    }
    s
}

/// `c`'s TYPE_INFO appended; `meta` says for a COLMETADATA, where text, ntext and image name
/// their table (none here).
pub(crate) fn append_type_info(b: &mut Vec<u8>, c: &Column, meta: bool) {
    b.push(c.ty);
    match c.ty {
        TYPE_GUID | TYPE_INTN | TYPE_BITN | TYPE_FLOATN | TYPE_MONEYN | TYPE_DATETIMEN
        | TYPE_CHAR | TYPE_VARCHAR | TYPE_BINARY | TYPE_VARBINARY => {
            b.push(u8::try_from(c.size).unwrap_or(u8::MAX));
        }
        TYPE_DECIMAL | TYPE_NUMERIC | TYPE_DECIMALN | TYPE_NUMERICN => {
            let len = u8::try_from(decimal_len(c.precision)).unwrap_or(17);
            b.extend_from_slice(&[len, c.precision, c.scale]);
        }
        TYPE_TIMEN | TYPE_DATETIME2N | TYPE_DATETIMEOFFSET => b.push(c.scale),
        TYPE_BIGVARBINARY | TYPE_BIGBINARY | TYPE_BIGVARCHAR | TYPE_BIGCHAR | TYPE_NVARCHAR
        | TYPE_NCHAR => {
            let size = if c.size < 0 {
                0xffff
            } else {
                u16::try_from(c.size).unwrap_or(0xffff)
            };
            b.extend_from_slice(&size.to_le_bytes());
            if c.ty != TYPE_BIGVARBINARY && c.ty != TYPE_BIGBINARY {
                b.extend_from_slice(&c.collation.0);
            }
        }
        TYPE_XML => b.push(0),
        TYPE_UDT => {
            b.extend_from_slice(&0xffffu16.to_le_bytes());
            append_b_varchar(b, "");
            append_b_varchar(b, "sys");
            append_b_varchar(b, &c.udt_name);
            append_us_varchar(b, "");
        }
        TYPE_TEXT | TYPE_NTEXT | TYPE_IMAGE => {
            b.extend_from_slice(&u32::try_from(c.size).unwrap_or(u32::MAX).to_le_bytes());
            if c.ty != TYPE_IMAGE {
                b.extend_from_slice(&c.collation.0);
            }
            if meta {
                b.push(0);
            }
        }
        TYPE_VARIANT => {
            b.extend_from_slice(&u32::try_from(c.size).unwrap_or(u32::MAX).to_le_bytes());
        }
        _ => {}
    }
}

/// `v` appended as a value of column `c`, its length first as `c`'s type has it. On an error
/// nothing is appended.
pub(crate) fn append_value(b: &mut Vec<u8>, c: &Column, v: &Value) -> Result<(), Error> {
    if *v == Value::Null {
        match c.kind() {
            Kind::Byte | Kind::Text => b.push(0),
            Kind::UShort => b.extend_from_slice(&0xffffu16.to_le_bytes()),
            Kind::Plp => b.extend_from_slice(&PLP_NULL.to_le_bytes()),
            Kind::Fixed | Kind::Variant => {
                return Err(refused(format!(
                    "NULL as a {}, which cannot hold it",
                    c.type_name()
                )));
            }
        }
        return Ok(());
    }
    let data = encode(c, v)?;
    let too_long = || {
        refused(format!(
            "a value of {} bytes for a {}",
            data.len(),
            c.type_name()
        ))
    };
    match c.kind() {
        Kind::Fixed => {}
        Kind::Byte => b.push(u8::try_from(data.len()).map_err(|_| too_long())?),
        Kind::UShort => {
            if data.len() > len_of(c.size) {
                return Err(too_long());
            }
            b.extend_from_slice(
                &u16::try_from(data.len())
                    .map_err(|_| too_long())?
                    .to_le_bytes(),
            );
        }
        Kind::Plp => {
            // An unknown length, in one chunk (fit's I215 decision 7).
            let n = u32::try_from(data.len()).map_err(|_| too_long())?;
            b.extend_from_slice(&PLP_UNKNOWN.to_le_bytes());
            if n > 0 {
                b.extend_from_slice(&n.to_le_bytes());
            }
            b.extend_from_slice(&data);
            b.extend_from_slice(&0u32.to_le_bytes());
            return Ok(());
        }
        Kind::Text => {
            let n = u32::try_from(data.len()).map_err(|_| too_long())?;
            b.push(16);
            b.extend_from_slice(&[0; 24]);
            b.extend_from_slice(&n.to_le_bytes());
        }
        Kind::Variant => {
            return Err(refused(format!(
                "the client does not send {} values",
                c.type_name()
            )));
        }
    }
    b.extend_from_slice(&data);
    Ok(())
}

/// The bytes of `v` as a value of `c`'s type.
fn encode(c: &Column, v: &Value) -> Result<Vec<u8>, Error> {
    let bad = || refused(format!("a {} is not a {}", v.type_desc(), c.type_name()));
    let range = |what: String| refused(format!("{what} is out of a {}'s range", c.type_name()));
    match c.ty {
        TYPE_INT1 | TYPE_INT2 | TYPE_INT4 | TYPE_INT8 | TYPE_INTN => {
            let n = to_int(v).ok_or_else(bad)?;
            let (lo, hi, size) = match c.size {
                1 => (0, 255, 1),
                2 => (i64::from(i16::MIN), i64::from(i16::MAX), 2),
                4 => (i64::from(i32::MIN), i64::from(i32::MAX), 4),
                8 => (i64::MIN, i64::MAX, 8),
                _ => return Err(range(n.to_string())),
            };
            if n < lo || n > hi {
                return Err(range(n.to_string()));
            }
            let bytes = n.to_le_bytes();
            Ok(bytes.get(..size).unwrap_or(&bytes).to_vec())
        }
        TYPE_BIT | TYPE_BITN => match (v, to_int(v)) {
            (Value::Bool(x), _) => Ok(vec![u8::from(*x)]),
            (_, Some(0)) => Ok(vec![0]),
            (_, Some(1)) => Ok(vec![1]),
            _ => Err(bad()),
        },
        TYPE_FLOAT4 | TYPE_FLOAT8 | TYPE_FLOATN => {
            let f = to_float(v).ok_or_else(bad)?;
            if c.size == 4 {
                // Rounded to the nearest f32, as fit's float32(f) is.
                #[allow(clippy::cast_possible_truncation)]
                let g = f as f32;
                return Ok(g.to_le_bytes().to_vec());
            }
            Ok(f.to_le_bytes().to_vec())
        }
        TYPE_MONEY | TYPE_MONEY4 | TYPE_MONEYN => {
            let n = to_scaled(v, 4, 19)
                .map_err(|e| refused(format!("{} as a {}: {e}", show(v), c.type_name())))?;
            if c.size == 4 {
                let x = i32::try_from(n)
                    .map_err(|_| refused(format!("{} is out of a smallmoney's range", show(v))))?;
                return Ok(x.to_le_bytes().to_vec());
            }
            let x = i64::try_from(n)
                .map_err(|_| refused(format!("{} is out of a money's range", show(v))))?;
            let le = x.to_le_bytes();
            let mut out = le.get(4..).unwrap_or_default().to_vec();
            out.extend_from_slice(le.get(..4).unwrap_or_default());
            Ok(out)
        }
        TYPE_DECIMAL | TYPE_NUMERIC | TYPE_DECIMALN | TYPE_NUMERICN => {
            let n = to_scaled(v, usize::from(c.scale), usize::from(c.precision))
                .map_err(|e| refused(format!("{} as a {}: {e}", show(v), c.type_name())))?;
            let size = decimal_len(c.precision);
            let mut b = vec![0u8; size];
            if let Some(s) = b.first_mut() {
                *s = u8::from(n >= 0);
            }
            let mag = n.unsigned_abs().to_le_bytes();
            let room = size.saturating_sub(1);
            if let (Some(dst), Some(src)) = (b.get_mut(1..), mag.get(..room.min(16))) {
                if let Some(d) = dst.get_mut(..src.len()) {
                    d.copy_from_slice(src);
                }
            }
            Ok(b)
        }
        TYPE_DATETIME | TYPE_DATETIME4 | TYPE_DATETIMEN => {
            let Value::DateTime(t) = v else {
                return Err(bad());
            };
            clock::datetime_bytes(t, c.size == 4).map_err(|e| refused(format!("{t:?} is {e}")))
        }
        TYPE_DATEN => {
            let Value::DateTime(t) = v else {
                return Err(bad());
            };
            let mut b = Vec::with_capacity(3);
            clock::append_date(&mut b, clock::split(t, true).0)
                .map_err(|e| refused(format!("{t:?} is {e}")))?;
            Ok(b)
        }
        TYPE_TIMEN => {
            let d = match v {
                Value::Duration(d) => *d,
                Value::DateTime(t) => clock::split(t, true).1,
                _ => return Err(bad()),
            };
            if !(0..clock::DAY_NANOS).contains(&d) {
                return Err(refused(format!("{d}ns is not a time of day")));
            }
            let mut b = Vec::with_capacity(5);
            clock::append_time(&mut b, d, c.scale);
            Ok(b)
        }
        TYPE_DATETIME2N | TYPE_DATETIMEOFFSET => {
            let Value::DateTime(t) = v else {
                return Err(bad());
            };
            let dto = c.ty == TYPE_DATETIMEOFFSET;
            let (days, tod) = clock::split(t, !dto);
            let mut b = Vec::with_capacity(10);
            clock::append_time(&mut b, tod, c.scale);
            clock::append_date(&mut b, days).map_err(|e| refused(format!("{t:?} is {e}")))?;
            if dto {
                let off = i16::try_from(t.offset / 60)
                    .map_err(|_| refused(format!("{t:?} has an offset out of range")))?;
                b.extend_from_slice(&off.to_le_bytes());
            }
            Ok(b)
        }
        TYPE_GUID => {
            let u = match v {
                Value::Uuid(u) => *u,
                Value::String(s) => Uuid::parse(s)?,
                _ => return Err(bad()),
            };
            Ok(u.swapped().0.to_vec())
        }
        TYPE_BIGVARCHAR | TYPE_BIGCHAR | TYPE_CHAR | TYPE_VARCHAR | TYPE_TEXT => match v {
            Value::String(s) => encode_chars(c.collation, s),
            Value::Decimal(s) => Ok(s.as_bytes().to_vec()),
            Value::Bytes(b) => Ok(b.clone()),
            _ => Err(bad()),
        },
        TYPE_NVARCHAR | TYPE_NCHAR | TYPE_NTEXT | TYPE_XML => {
            let s = match v {
                Value::String(s) | Value::Decimal(s) => s.as_str(),
                Value::Bytes(b) => std::str::from_utf8(b).map_err(|_| {
                    refused(format!("bytes that are not UTF-8 as a {}", c.type_name()))
                })?,
                _ => return Err(bad()),
            };
            let mut b = Vec::with_capacity(s.len().saturating_mul(2).saturating_add(2));
            if c.ty == TYPE_XML {
                // Without its byte order mark, the server reads xml as UTF-8.
                b.extend_from_slice(&[0xff, 0xfe]);
            }
            append_ucs2(&mut b, s);
            Ok(b)
        }
        TYPE_BIGVARBINARY | TYPE_BIGBINARY | TYPE_BINARY | TYPE_VARBINARY | TYPE_IMAGE
        | TYPE_UDT => match v {
            Value::Bytes(b) => Ok(b.clone()),
            Value::String(s) => Ok(s.as_bytes().to_vec()),
            _ => Err(bad()),
        },
        _ => Err(bad()),
    }
}

/// A value as a message shows it.
fn show(v: &Value) -> String {
    match v {
        Value::Decimal(s) | Value::String(s) => s.clone(),
        Value::Int(n) => n.to_string(),
        Value::Uint(n) => n.to_string(),
        Value::F32(f) => f.to_string(),
        Value::F64(f) => f.to_string(),
        other => format!("{other:?}"),
    }
}

/// `v` as an integer: an int, a uint within `i64`, a bool's 0 or 1.
pub(crate) fn to_int(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) => Some(*n),
        Value::Uint(n) => i64::try_from(*n).ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// `v` as a float: a float or an integer.
#[allow(clippy::cast_precision_loss)]
fn to_float(v: &Value) -> Option<f64> {
    match v {
        Value::F64(f) => Some(*f),
        Value::F32(f) => Some(f64::from(*f)),
        _ => to_int(v).map(|n| n as f64),
    }
}

/// `v` as an integer of `scale` decimals, rounded half away from zero, of at most `precision`
/// digits.
pub(crate) fn to_scaled(v: &Value, scale: usize, precision: usize) -> Result<i128, String> {
    let s = match v {
        Value::Decimal(s) | Value::String(s) => s.clone(),
        Value::F64(f) => f.to_string(),
        Value::F32(f) => f.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Uint(n) => n.to_string(),
        Value::Bool(b) => u8::from(*b).to_string(),
        _ => return Err(format!("a {} is not a number", v.type_desc())),
    };
    let t = s.trim();
    let neg = t.starts_with('-');
    let t = t.strip_prefix('-').unwrap_or(t);
    let t = t.strip_prefix('+').unwrap_or(t);
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if whole.is_empty() && frac.is_empty()
        || !whole
            .bytes()
            .chain(frac.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(format!("{s:?} is not a number"));
    }
    let mut frac = frac.to_owned();
    let mut up = false;
    if frac.len() > scale {
        up = frac.as_bytes().get(scale).is_some_and(|&d| d >= b'5');
        frac.truncate(scale);
    }
    while frac.len() < scale {
        frac.push('0');
    }
    let digits = format!("{whole}{frac}");
    let digits = digits.trim_start_matches('0');
    let too_many = || format!("{s} has more than {precision} digits");
    if digits.len() > precision.min(38) && !digits.is_empty() {
        return Err(too_many());
    }
    let mut n: u128 = if digits.is_empty() {
        0
    } else {
        digits.parse().map_err(|_| too_many())?
    };
    if up {
        n = n.checked_add(1).ok_or_else(too_many)?;
    }
    if n.to_string().len() > precision {
        return Err(too_many());
    }
    let n = i128::try_from(n).map_err(|_| too_many())?;
    Ok(if neg { n.saturating_neg() } else { n })
}
