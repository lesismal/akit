//! `cast` and `mask` (fit's `sync/transform_value.go`): the transforms that change fields'
//! values, in the rows before and after and in the key.

use std::collections::BTreeMap;
use std::sync::Arc;

use akio_crypto::hash::Sha256;
use akio_crypto::mac::Hmac;
use akit_config::sync::{Cast as CastConf, Mask as MaskConf, MaskWith};

use super::{append_plain, edit_record, kind_named, text_of, text_string};
use crate::connector::Transform;
use crate::json::{compact, parse_date, parse_time};
use crate::record::Record;
use crate::value::{Date, Kind, Time, Value};

/// `cast`: changes fields' types.
pub(crate) struct Cast {
    kinds: BTreeMap<String, Kind>,
}

impl Cast {
    pub(crate) fn new(c: &CastConf) -> Result<Cast, (String, String)> {
        let mut kinds = BTreeMap::new();
        for (name, to) in &c.fields {
            let Some(k) = kind_named(to) else {
                return Err((
                    format!("params.fields.{name}"),
                    format!("{to:?} is not a type cast takes"),
                ));
            };
            kinds.insert(name.clone(), k);
        }
        Ok(Cast { kinds })
    }
}

impl Transform for Cast {
    fn apply(&mut self, r: Arc<Record>, emit: &mut dyn FnMut(Arc<Record>)) -> Result<(), String> {
        edit_record(r, &self.kinds, true, &mut |k, v| convert(v, *k), emit)
    }
}

/// `s`, a decimal's text, without a fraction of zeros; `None` when the fraction is not all zeros.
fn integral(s: &str) -> Option<&str> {
    match s.split_once('.') {
        None => Some(s),
        Some((int, frac)) => frac.bytes().all(|c| c == b'0').then_some(int),
    }
}

/// Go's `strconv.ParseUint(s, 10, 64)`: digits only.
fn parse_u64(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Go's `strconv.ParseInt(s, 10, 64)` of a text starting with '-'.
fn parse_neg(s: &str) -> Option<i64> {
    let digits = s.strip_prefix('-')?;
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Go's `strconv.ParseFloat(s, 64)`, a value out of range refused.
fn parse_float(s: &str) -> Option<f64> {
    let f: f64 = s.parse().ok()?;
    let word = s.trim_start_matches(['+', '-']).to_ascii_lowercase();
    if f.is_infinite() && word != "inf" && word != "infinity" {
        return None;
    }
    Some(f)
}

/// Whether `s` is a decimal: `^[+-]?([0-9]+(\.[0-9]*)?|\.[0-9]+)$`.
fn is_decimal(s: &str) -> bool {
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s, None),
    };
    let digits = |t: &str| t.bytes().all(|c| c.is_ascii_digit());
    match frac {
        None => !int.is_empty() && digits(int),
        Some(f) => digits(int) && digits(f) && !(int.is_empty() && f.is_empty()),
    }
}

/// The two to the 63rd and 64th, as floats: an integer below them fits.
const TWO_63: f64 = 9_223_372_036_854_775_808.0;
const TWO_64: f64 = 18_446_744_073_709_551_616.0;

/// The integer `v` is, as a sign and a magnitude (`neg` with `i`, or `u`).
fn integer_of(v: &Value) -> Result<(bool, i64, u64), String> {
    Ok(match v {
        Value::Bool(b) => (false, 0, u64::from(*b)),
        Value::Int(i) => (*i < 0, *i, i.unsigned_abs()),
        Value::Uint(u) => (false, 0, *u),
        Value::Float(f) => {
            let f = *f;
            if f != f.trunc() || f < -TWO_63 || f >= TWO_64 {
                return Err(format!(
                    "{} is not an integer in range",
                    text_string(&Value::Float(f))
                ));
            }
            if f < 0.0 {
                #[allow(clippy::cast_possible_truncation)]
                let i = f as i64;
                (true, i, 0)
            } else {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let u = f as u64;
                (false, 0, u)
            }
        }
        Value::Decimal(s) | Value::String(s) => {
            let t = integral(s).ok_or_else(|| format!("{s:?} is not an integer"))?;
            if t.starts_with('-') {
                let i = parse_neg(t).ok_or_else(|| format!("{s:?} is not an integer in range"))?;
                (true, i, 0)
            } else {
                let u = parse_u64(t.strip_prefix('+').unwrap_or(t))
                    .ok_or_else(|| format!("{s:?} is not an integer in range"))?;
                (false, 0, u)
            }
        }
        _ => return Err(String::new()),
    })
}

/// Casts `v` to the kind `to` (fit's `convert`), as `cast`'s doc says.
pub(crate) fn convert(v: &Value, to: Kind) -> Result<Value, String> {
    if v.kind() == to || v.is_null() {
        return Ok(v.clone());
    }
    let bad = || format!("a {} cannot be cast to {to}", v.kind());
    match to {
        Kind::String => match v {
            Value::Array(_) | Value::Map(_) => Err(bad()),
            Value::Bytes(b) => match std::str::from_utf8(b) {
                Ok(s) => Ok(Value::String(s.to_owned())),
                Err(_) => Err("bytes that are not UTF-8 cannot be cast to string".to_owned()),
            },
            _ => Ok(Value::String(
                String::from_utf8_lossy(&text_of(v)).into_owned(),
            )),
        },
        Kind::Int | Kind::Uint => {
            let (neg, i, u) = integer_of(v).map_err(|e| if e.is_empty() { bad() } else { e })?;
            match (to, neg) {
                (Kind::Uint, true) => Err(format!("{i} is negative")),
                (Kind::Uint, false) => Ok(Value::Uint(u)),
                (_, true) => Ok(Value::Int(i)),
                (_, false) => i64::try_from(u)
                    .map(Value::Int)
                    .map_err(|_| format!("{u} is out of range for int")),
            }
        }
        Kind::Float => match v {
            Value::Bool(b) => Ok(Value::Float(if *b { 1.0 } else { 0.0 })),
            #[allow(clippy::cast_precision_loss)]
            Value::Uint(u) => Ok(Value::Float(*u as f64)),
            #[allow(clippy::cast_precision_loss)]
            Value::Int(i) => Ok(Value::Float(*i as f64)),
            Value::Decimal(s) | Value::String(s) => parse_float(s)
                .map(Value::Float)
                .ok_or_else(|| format!("{s:?} is not a number")),
            _ => Err(bad()),
        },
        Kind::Decimal => match v {
            Value::Int(_) | Value::Uint(_) => Ok(Value::Decimal(text_string(v))),
            Value::Float(f) => {
                if f.is_finite() {
                    Ok(Value::Decimal(format!("{f}")))
                } else {
                    Err(format!("{} is not a decimal", text_string(v)))
                }
            }
            Value::String(s) if is_decimal(s) => Ok(Value::Decimal(s.clone())),
            Value::String(s) => Err(format!("{s:?} is not a decimal")),
            _ => Err(bad()),
        },
        Kind::Bool => match v {
            Value::Int(0) | Value::Uint(0) => Ok(Value::Bool(false)),
            Value::Int(1) | Value::Uint(1) => Ok(Value::Bool(true)),
            Value::Int(_) | Value::Uint(_) => Err(format!("{} is not 0 or 1", text_string(v))),
            Value::String(s) if s == "true" => Ok(Value::Bool(true)),
            Value::String(s) if s == "false" => Ok(Value::Bool(false)),
            Value::String(s) => Err(format!("{s:?} is not true or false")),
            _ => Err(bad()),
        },
        Kind::Bytes => match v {
            Value::String(s) | Value::Decimal(s) | Value::Json(s) => {
                Ok(Value::Bytes(s.as_bytes().to_vec()))
            }
            _ => Err(bad()),
        },
        Kind::Time => match v {
            Value::Date(d) => Ok(Value::Time(Time::utc(
                akit_observe::time::days_from_civil(d.year, d.month, d.day).saturating_mul(86_400),
                0,
            ))),
            Value::Int(i) => Ok(Value::Time(Time::utc(akit_observe::time::clamp(*i), 0))),
            Value::Uint(u) => match i64::try_from(*u) {
                Ok(i) => Ok(Value::Time(Time::utc(akit_observe::time::clamp(i), 0))),
                Err(_) => Err(format!("{u} is out of range for a time")),
            },
            Value::String(s) => parse_time(s)
                .map(Value::Time)
                .map_err(|_| format!("{s:?} is not a time in RFC 3339")),
            _ => Err(bad()),
        },
        Kind::Date => match v {
            Value::Time(t) => {
                let local = t.secs.saturating_add(i64::from(t.offset));
                let (year, month, day) = akit_observe::time::civil(local.div_euclid(86_400));
                Ok(Value::Date(Date { year, month, day }))
            }
            Value::String(s) => parse_date(s)
                .map(Value::Date)
                .map_err(|_| format!("{s:?} is not a date as 2006-01-02")),
            _ => Err(bad()),
        },
        Kind::Json => match v {
            Value::String(s) => match compact(s) {
                Ok(_) => Ok(Value::Json(s.clone())),
                Err(_) => Err(format!("{s:?} is not a JSON document")),
            },
            Value::Bytes(b) => match std::str::from_utf8(b).ok().filter(|s| compact(s).is_ok()) {
                Some(s) => Ok(Value::Json(s.to_owned())),
                None => Err(format!(
                    "{:?} is not a JSON document",
                    String::from_utf8_lossy(b)
                )),
            },
            _ => {
                let mut b = String::new();
                append_plain(&mut b, v)?;
                Ok(Value::Json(b))
            }
        },
        Kind::Null | Kind::Array | Kind::Map => Err(bad()),
    }
}

/// How `mask` replaces a value.
enum Masker {
    Hmac(Box<Hmac<Sha256>>),
    Sha256,
    Null,
}

/// `mask`: replaces fields' values by a keyed HMAC-SHA256 or a SHA-256 of them, in hex, or by
/// null.
pub(crate) struct Mask {
    names: BTreeMap<String, ()>,
    with: Masker,
}

impl Mask {
    /// The transform, its HMAC key read from `key_env`'s variable now, as the pipeline loads.
    pub(crate) fn new(c: &MaskConf) -> Result<Mask, (String, String)> {
        let with = match c.with {
            MaskWith::HmacSha256 => {
                let key = std::env::var_os(&c.key_env).unwrap_or_default();
                if key.is_empty() {
                    return Err((
                        "params.key_env".to_owned(),
                        format!(
                            "the environment variable {} is not set, or empty",
                            c.key_env
                        ),
                    ));
                }
                Masker::Hmac(Box::new(Hmac::new(key.as_encoded_bytes())))
            }
            MaskWith::Sha256 => Masker::Sha256,
            MaskWith::Null => Masker::Null,
        };
        Ok(Mask {
            names: c.fields.iter().map(|n| (n.clone(), ())).collect(),
            with,
        })
    }

    fn mask(&self, v: &Value) -> Value {
        if v.is_null() {
            return Value::Null;
        }
        let text = text_of(v);
        let sum = match &self.with {
            Masker::Null => return Value::Null,
            Masker::Sha256 => Sha256::digest(&text),
            Masker::Hmac(h) => (**h).clone().chain(&text).finalize(),
        };
        Value::String(hex(sum.as_ref()))
    }
}

/// `b` in lowercase hex.
pub(crate) fn hex(b: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len().saturating_mul(2));
    for x in b {
        for n in [x >> 4, x & 0xf] {
            if let Some(c) = HEX.get(usize::from(n)) {
                s.push(char::from(*c));
            }
        }
    }
    s
}

impl Transform for Mask {
    fn apply(&mut self, r: Arc<Record>, emit: &mut dyn FnMut(Arc<Record>)) -> Result<(), String> {
        let key = !matches!(self.with, Masker::Null);
        let this = &*self;
        edit_record(r, &this.names, key, &mut |_, v| Ok(this.mask(v)), emit)
    }
}
