//! The record templates the log sinks make labels and attributes with (fit's `tmpl.Record`,
//! parsed by akit-config's [`parse_record_template`](akit_config::sync::parse_record_template)),
//! and the time a field holds (fit's `tmpl.TimeOf`).

use akit_config::sync::RecordPart;
use akit_observe::time::days_from_civil;
use akit_sync::{Record, Time, Value, row_of, text_of};

/// A record template made with `r` (fit's `Record.Render`): a field is its value as text,
/// empty when the row has none.
#[must_use]
pub fn render(t: &[RecordPart], r: &Record) -> String {
    let mut b = String::new();
    for p in t {
        match p {
            RecordPart::Text(s) => b.push_str(s),
            RecordPart::Namespace => b.push_str(&r.namespace),
            RecordPart::Op => b.push_str(r.op.map_or("", |o| o.name())),
            RecordPart::Source => b.push_str(&r.source),
            RecordPart::Key => b.push_str(&String::from_utf8_lossy(&text_of(&r.key))),
            RecordPart::CommitTime => {
                if let Some(t) = r.commit_time {
                    b.push_str(&String::from_utf8_lossy(&text_of(&Value::Time(t))));
                }
            }
            RecordPart::Field(name) => {
                if let Some(v) = row_of(r).get(name) {
                    b.push_str(&String::from_utf8_lossy(&text_of(v)));
                }
            }
        }
    }
    b
}

/// The instant `n` is, as Unix seconds, milliseconds, microseconds or nanoseconds, whichever puts
/// it after 1973 and before 5138 (fit's `unix`).
fn unix(n: i64) -> Time {
    let (per_sec, nanos_per): (i64, i64) = if n < 100_000_000_000 {
        (1, 1_000_000_000)
    } else if n < 100_000_000_000_000 {
        (1_000, 1_000_000)
    } else if n < 100_000_000_000_000_000 {
        (1_000_000, 1_000)
    } else {
        (1_000_000_000, 1)
    };
    let secs = n.div_euclid(per_sec);
    let frac = n.rem_euclid(per_sec).saturating_mul(nanos_per);
    Time::utc(secs, u32::try_from(frac).unwrap_or(0))
}

/// The time a field's value holds (fit's `TimeOf`): a time or a date (midnight UTC); an
/// integer, as Unix seconds, milliseconds, microseconds or nanoseconds by its size; text in
/// RFC 3339, or a number as an integer is, or seconds with a fraction. `None` when it holds none.
#[must_use]
pub fn time_of(v: &Value) -> Option<Time> {
    const MAX: u64 = 1 << 62;
    match v {
        Value::Time(t) => Some(*t),
        Value::Date(d) => Some(Time::utc(
            days_from_civil(d.year, d.month, d.day).saturating_mul(86_400),
            0,
        )),
        Value::Int(n) => (*n > 0).then(|| unix(*n)),
        Value::Uint(u) => (*u > 0).then(|| unix(i64::try_from((*u).min(MAX)).unwrap_or(0))),
        Value::Float(f) => {
            // Go's int64(f) truncates toward zero.
            #[allow(clippy::cast_possible_truncation)]
            let n = f.trunc() as i64;
            (*f > 0.0 && *f < 4.611_686_018_427_388e18).then(|| unix(n))
        }
        Value::String(s) | Value::Decimal(s) => {
            let s = s.trim();
            if let Some(t) = parse_rfc3339(s) {
                return Some(t);
            }
            if let Ok(n) = s.parse::<i64>() {
                return (n > 0).then(|| unix(n));
            }
            // Seconds with a fraction, before 2255.
            let f: f64 = s.parse().ok()?;
            if !(f > 0.0 && f < 9e9) {
                return None;
            }
            #[allow(clippy::cast_possible_truncation)]
            let ns = (f * 1e9) as i64;
            Some(Time::utc(
                ns.div_euclid(1_000_000_000),
                u32::try_from(ns.rem_euclid(1_000_000_000)).unwrap_or(0),
            ))
        }
        _ => None,
    }
}

fn num(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn secs_of(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Option<i64> {
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    let days = days_from_civil(y, u32::try_from(mo).ok()?, u32::try_from(d).ok()?);
    days.checked_mul(86_400)?
        .checked_add(h.checked_mul(3600)?)?
        .checked_add(mi.checked_mul(60)?)?
        .checked_add(s)
}

/// Reads an RFC 3339 time (`2026-11-08T12:00:00.5Z`, or with an offset), as Go's
/// `time.Parse(time.RFC3339Nano, ...)` reads it; `None` when it does not read.
#[must_use]
pub fn parse_rfc3339(s: &str) -> Option<Time> {
    let b = s.as_bytes();
    if b.len() < 20 || b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    if !matches!(b.get(10), Some(b'T' | b't'))
        || b.get(13) != Some(&b':')
        || b.get(16) != Some(&b':')
    {
        return None;
    }
    let f = |a: usize, z: usize| s.get(a..z).and_then(num);
    let secs = secs_of(
        f(0, 4)?,
        f(5, 7)?,
        f(8, 10)?,
        f(11, 13)?,
        f(14, 16)?,
        f(17, 19)?,
    )?;
    let mut rest = s.get(19..)?;
    let mut nanos: u32 = 0;
    if let Some(r) = rest.strip_prefix('.') {
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        let digits = r.get(..n)?;
        for (i, c) in digits.bytes().enumerate() {
            if i < 9 {
                nanos = nanos
                    .saturating_mul(10)
                    .saturating_add(u32::from(c.saturating_sub(b'0')));
            }
        }
        for _ in n..9 {
            nanos = nanos.saturating_mul(10);
        }
        rest = r.get(n..)?;
    }
    let off = match rest {
        "Z" | "z" => 0,
        _ => {
            let sign: i64 = match rest.as_bytes().first() {
                Some(b'+') => 1,
                Some(b'-') => -1,
                _ => return None,
            };
            if rest.len() != 6 || rest.as_bytes().get(3) != Some(&b':') {
                return None;
            }
            let h = rest.get(1..3).and_then(num)?;
            let m = rest.get(4..6).and_then(num)?;
            sign.checked_mul(h.checked_mul(3600)?.checked_add(m.checked_mul(60)?)?)?
        }
    };
    Some(Time::utc(secs.checked_sub(off)?, nanos))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use akit_config::sync::parse_record_template;
    use akit_sync::{Date, Field, Op};

    #[test]
    fn renders() {
        let r = rec! {
            source: "file".into(),
            namespace: "/a.log".into(),
            op: Some(Op::Delete),
            key: Value::Int(9),
            before: Value::map(vec![Field::new("level", Value::String("warn".into()))]),
            commit_time: Some(Time::utc(1_700_000_000, 5)),
        };
        let t = parse_record_template(
            "{$source}|{$namespace}|{$op}|{$key}|{level}|{none}|{$commit_time}|{{",
        )
        .unwrap();
        assert_eq!(
            render(&t, &r),
            "file|/a.log|delete|9|warn||2023-11-14T22:13:20.000000005Z|{"
        );
        assert_eq!(render(&[], &r), "");
    }

    #[test]
    fn times() {
        let secs = |v: Value| time_of(&v).map(|t| (t.secs, t.nanos));
        assert_eq!(secs(Value::Int(1_700_000_000)), Some((1_700_000_000, 0)));
        assert_eq!(
            secs(Value::Int(1_700_000_000_123)),
            Some((1_700_000_000, 123_000_000))
        );
        assert_eq!(
            secs(Value::Int(1_700_000_000_123_456)),
            Some((1_700_000_000, 123_456_000))
        );
        assert_eq!(
            secs(Value::Uint(1_700_000_000_123_456_789)),
            Some((1_700_000_000, 123_456_789))
        );
        assert_eq!(secs(Value::Uint(u64::MAX)).map(|t| t.0 > 0), Some(true));
        assert_eq!(secs(Value::Int(0)), None);
        assert_eq!(secs(Value::Int(-5)), None);
        assert_eq!(secs(Value::Float(1.7e9)), Some((1_700_000_000, 0)));
        assert_eq!(secs(Value::Float(f64::NAN)), None);
        assert_eq!(secs(Value::Float(f64::INFINITY)), None);
        assert_eq!(
            secs(Value::String(" 2023-11-14T22:13:20.5+01:00 ".into())),
            Some((1_699_996_400, 500_000_000))
        );
        assert_eq!(
            secs(Value::String("1700000000".into())),
            Some((1_700_000_000, 0))
        );
        assert_eq!(
            // Go's int64(f*1e9), a float64's 256 ns steps at this size, as fit's.
            secs(Value::Decimal("1700000000.25".into())),
            Some((1_700_000_000, 249_999_872))
        );
        assert_eq!(secs(Value::String("no".into())), None);
        assert_eq!(secs(Value::String("9e12".into())), None);
        assert_eq!(secs(Value::Bool(true)), None);
        assert_eq!(
            secs(Value::Date(Date::new(2023, 11, 14))),
            Some((1_699_920_000, 0))
        );
        assert!(parse_rfc3339("2023-13-14T22:13:20Z").is_none());
        assert!(parse_rfc3339("2023-11-14T22:13:20.Z").is_none());
        assert!(parse_rfc3339("2023-11-14T22:13:20+0100").is_none());
    }
}
