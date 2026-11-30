//! Times as S3 writes them: a listing's `LastModified` (RFC 3339), an answer's `Last-Modified`
//! (HTTP's IMF-fixdate), and the sink's key's date placeholders, in UTC.

use akit_observe::time::{civil, days_from_civil};
use akit_sync::Time;

/// A time's date and time of day in UTC: year, month, day, hour, minute, second.
#[must_use]
pub(crate) fn utc_parts(t: &Time) -> (i64, u32, u32, i64, i64, i64) {
    let days = t.secs.div_euclid(86_400);
    let rem = t.secs.rem_euclid(86_400);
    let (y, m, d) = civil(days);
    (y, m, d, rem / 3600, rem / 60 % 60, rem % 60)
}

fn num(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn secs_of(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Option<i64> {
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let days = days_from_civil(y, u32::try_from(mo).ok()?, u32::try_from(d).ok()?);
    days.checked_mul(86_400)?
        .checked_add(h.checked_mul(3600)?)?
        .checked_add(mi.checked_mul(60)?)?
        .checked_add(s)
}

/// Reads an RFC 3339 time (`2026-11-08T12:00:00.000Z`, or with an offset), as Go's `time.Time`
/// reads a listing's `LastModified`; `None` when it does not read.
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

/// Reads HTTP's date (`Sun, 08 Nov 2026 12:00:00 GMT`, RFC 7231's IMF-fixdate); `None` when it
/// does not read, or is empty.
#[must_use]
pub fn parse_http_date(s: &str) -> Option<Time> {
    let rest = s.trim().split_once(", ")?.1;
    let mut it = rest.split(' ');
    let d = num(it.next()?)?;
    let mo = match it.next()? {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let y = num(it.next()?)?;
    let mut hms = it.next()?.split(':');
    let (h, mi, sec) = (num(hms.next()?)?, num(hms.next()?)?, num(hms.next()?)?);
    if hms.next().is_some() || it.next()? != "GMT" || it.next().is_some() {
        return None;
    }
    Some(Time::utc(secs_of(y, mo, d, h, mi, sec)?, 0))
}

/// `t` in UTC as HTTP's date, for the tests' stand-in.
#[must_use]
pub fn http_date(t: &Time) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (y, m, d, h, mi, s) = utc_parts(t);
    let wd = usize::try_from(t.secs.div_euclid(86_400).rem_euclid(7)).unwrap_or(0);
    let mon = usize::try_from(m)
        .ok()
        .and_then(|m| m.checked_sub(1))
        .unwrap_or(0);
    format!(
        "{}, {d:02} {} {y:04} {h:02}:{mi:02}:{s:02} GMT",
        DAYS.get(wd).unwrap_or(&"Thu"),
        MONTHS.get(mon).unwrap_or(&"Jan")
    )
}
