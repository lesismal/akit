//! BSON's decimal128 (fit's `decimal128.go`): IEEE 754-2008's 128-bit decimal in its binary
//! integer form, read and written exactly, never rounded.

use std::fmt;

use super::errors::{Error, other};

/// A BSON decimal128, as its high and low 64 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Decimal128 {
    /// The high 64 bits: sign, combination and exponent, the coefficient's high bits.
    pub h: u64,
    /// The low 64 bits of the coefficient.
    pub l: u64,
}

const EXP_BIAS: i64 = 6176;
const EXP_MAX: i64 = 6111;
const EXP_MIN: i64 = -6176;
const DIGITS: usize = 34;
/// The most digits read before the number is refused.
const MAX_READ_DIGITS: usize = 7000;
/// 10^34 - 1, the largest coefficient.
const MAX_COEFFICIENT: u128 = 9_999_999_999_999_999_999_999_999_999_999_999;

impl Decimal128 {
    /// The decimal128 of a value's 16 bytes, little-endian.
    #[must_use]
    pub fn from_bytes(b: [u8; 16]) -> Decimal128 {
        let v = u128::from_le_bytes(b);
        Decimal128 {
            h: u64::try_from(v >> 64).unwrap_or(0),
            l: u64::try_from(v & u128::from(u64::MAX)).unwrap_or(0),
        }
    }

    /// The value's 16 bytes, little-endian.
    #[must_use]
    pub fn to_bytes(self) -> [u8; 16] {
        ((u128::from(self.h) << 64) | u128::from(self.l)).to_le_bytes()
    }

    /// Whether the value is a NaN.
    #[must_use]
    pub fn is_nan(self) -> bool {
        (self.h >> 58) & 0x1F == 0x1F
    }

    /// Whether the value is an infinity.
    #[must_use]
    pub fn is_inf(self) -> bool {
        (self.h >> 58) & 0x1F == 0x1E
    }

    /// The sign, the coefficient and the exponent; a coefficient past 34 digits, which no
    /// canonical value has, is 0.
    fn parts(self) -> (bool, u128, i64) {
        let neg = self.h >> 63 == 1;
        if (self.h >> 61) & 3 == 3 {
            // The coefficient's implied leading bits make it larger than 34 digits can be:
            // non-canonical, read as 0.
            return (neg, 0, exp_of(self.h >> 47));
        }
        let c = (u128::from(self.h & ((1 << 49) - 1)) << 64) | u128::from(self.l);
        let c = if c > MAX_COEFFICIENT { 0 } else { c };
        (neg, c, exp_of(self.h >> 49))
    }

    /// Reads a decimal number, as `-12.3400`, `1E+3`, `NaN` or `-Infinity`.
    ///
    /// # Errors
    ///
    /// Text that is not a number, or a number decimal128 cannot hold exactly: more than 34
    /// significant digits, or an exponent out of its range. It is not rounded.
    pub fn parse(s: &str) -> Result<Decimal128, Error> {
        let bad = |why: &str| other(format!("decimal {s:?}: {why}"));
        let (neg, t) = match s.as_bytes().first() {
            Some(b'-') => (true, s.get(1..).unwrap_or_default()),
            Some(b'+') => (false, s.get(1..).unwrap_or_default()),
            _ => (false, s),
        };
        let sign: u64 = if neg { 1 << 63 } else { 0 };
        if t.eq_ignore_ascii_case("nan") {
            return Ok(Decimal128 {
                h: 0x7C00_0000_0000_0000,
                l: 0,
            });
        }
        if t.eq_ignore_ascii_case("inf") || t.eq_ignore_ascii_case("infinity") {
            return Ok(Decimal128 {
                h: sign | 0x7800_0000_0000_0000,
                l: 0,
            });
        }
        let tb = t.as_bytes();
        let mut digits: Vec<u8> = Vec::new();
        let mut exp: i64 = 0;
        let (mut saw_digit, mut saw_dot) = (false, false);
        let mut i = 0;
        while let Some(&c) = tb.get(i) {
            if c == b'.' {
                if saw_dot {
                    return Err(bad("two points"));
                }
                saw_dot = true;
                i = i.saturating_add(1);
                continue;
            }
            if !c.is_ascii_digit() {
                break;
            }
            saw_digit = true;
            if saw_dot {
                exp = exp.saturating_sub(1);
            }
            i = i.saturating_add(1);
            if digits.is_empty() && c == b'0' {
                continue; // a leading zero
            }
            digits.push(c.wrapping_sub(b'0'));
            if digits.len() > MAX_READ_DIGITS {
                return Err(bad("too many digits"));
            }
        }
        if !saw_digit {
            return Err(bad("no digits"));
        }
        if let Some(&c) = tb.get(i) {
            if c != b'e' && c != b'E' {
                return Err(bad("not a number"));
            }
            let e = t
                .get(i.saturating_add(1)..)
                .and_then(|x| x.parse::<i64>().ok())
                .filter(|e| (-1_000_000..=1_000_000).contains(e))
                .ok_or_else(|| bad("an exponent"))?;
            exp = exp.saturating_add(e);
        }
        // Drop trailing zeros while there are too many digits or the exponent is too small; add
        // them while it is too large.
        while digits.last() == Some(&0) && (digits.len() > DIGITS || exp < EXP_MIN) {
            digits.pop();
            exp = exp.saturating_add(1);
        }
        if digits.is_empty() {
            exp = exp.clamp(EXP_MIN, EXP_MAX);
        }
        while exp > EXP_MAX && !digits.is_empty() && digits.len() < DIGITS {
            digits.push(0);
            exp = exp.saturating_sub(1);
        }
        if digits.len() > DIGITS {
            return Err(bad("more than 34 significant digits"));
        }
        if exp > EXP_MAX {
            return Err(bad("too large"));
        }
        if exp < EXP_MIN {
            return Err(bad("too small"));
        }
        // At most 34 digits: below 10^34, which fits 113 bits.
        let c = digits.iter().fold(0u128, |c, &d| {
            c.saturating_mul(10).saturating_add(u128::from(d))
        });
        let biased = u64::try_from(exp.saturating_add(EXP_BIAS)).unwrap_or(0);
        Ok(Decimal128 {
            h: sign | (biased << 49) | u64::try_from(c >> 64).unwrap_or(0),
            l: u64::try_from(c & u128::from(u64::MAX)).unwrap_or(0),
        })
    }
}

/// The exponent of the 14 bits at the bottom of `bits`.
fn exp_of(bits: u64) -> i64 {
    i64::try_from(bits & 0x3FFF)
        .unwrap_or(0)
        .saturating_sub(EXP_BIAS)
}

impl fmt::Display for Decimal128 {
    /// The value as the BSON decimal128 specification writes it: plain for an exponent from
    /// -6-(digits-1) to 0, as `-12.3400`; scientific otherwise, as `1.0E+3`; `NaN`, `Infinity`
    /// and `-Infinity`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_nan() {
            return f.write_str("NaN");
        }
        let (neg, c, exp) = self.parts();
        if self.is_inf() {
            return f.write_str(if neg { "-Infinity" } else { "Infinity" });
        }
        let digits = c.to_string();
        let n_digits = i64::try_from(digits.len()).unwrap_or(0);
        if neg {
            f.write_str("-")?;
        }
        let adjusted = exp.saturating_add(n_digits).saturating_sub(1);
        if exp == 0 {
            return f.write_str(&digits);
        }
        if exp < 0 && adjusted >= -6 {
            let n = n_digits.saturating_add(exp);
            if let Ok(at) = usize::try_from(n)
                && at > 0
            {
                let (a, b) = digits.split_at(at.min(digits.len()));
                return write!(f, "{a}.{b}");
            }
            let zeros = usize::try_from(n.saturating_neg()).unwrap_or(0);
            return write!(f, "0.{}{digits}", "0".repeat(zeros));
        }
        let (first, rest) = digits.split_at(1.min(digits.len()));
        f.write_str(first)?;
        if !rest.is_empty() {
            write!(f, ".{rest}")?;
        }
        if adjusted >= 0 {
            write!(f, "E+{adjusted}")
        } else {
            write!(f, "E{adjusted}")
        }
    }
}
