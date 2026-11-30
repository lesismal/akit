//! Instants as SQL Server counts them: days from a base date (0001-01-01 or 1900-01-01) and
//! the time into the day.
//!
//! Seconds are clamped to [`MAX_SECS`] either side of the epoch and days to [`MAX_DAYS`] before
//! any arithmetic, and the sums are done in `i128`, so nothing below can overflow whatever the
//! wire or a caller's [`Time`] holds.
#![allow(clippy::arithmetic_side_effects)]

use akit_sync::Time;

/// How far from the epoch, in seconds, a time is taken as it is; further ones are clamped.
const MAX_SECS: i64 = 1 << 50;
/// How far from the epoch, in days, a date is taken as it is.
const MAX_DAYS: i64 = 1 << 34;

pub(crate) const NANOS_PER_SEC: i64 = 1_000_000_000;
pub(crate) const DAY_SECS: i64 = 86_400;
pub(crate) const DAY_NANOS: i64 = DAY_SECS * NANOS_PER_SEC;
/// 0001-01-01, the base of `date`, `datetime2` and `datetimeoffset`, in days since 1970-01-01.
pub(crate) const DAY_ZERO: i64 = -719_162;
/// 1900-01-01, the base of `datetime` and `smalldatetime`.
pub(crate) const DAY_1900: i64 = -25_567;

/// The days since 1970-01-01 of a date of the proleptic Gregorian calendar (Howard Hinnant's
/// `days_from_civil`).
#[cfg(test)]
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y.clamp(-(1 << 40), 1 << 40);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m.min(12));
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(d.min(31)) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The year of `days` since 1970-01-01.
pub(crate) fn year_of(days: i64) -> i64 {
    let z = days.clamp(-MAX_DAYS, MAX_DAYS) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    yoe + era * 400 + i64::from(mp >= 10)
}

/// The instant `days` after 1970-01-01 and `nanos` into that day (any number of them, past the
/// day or before it), in UTC, then shown at `offset` seconds east of UTC.
pub(crate) fn instant(days: i64, nanos: i128, offset: i32) -> Time {
    let days = i128::from(days.clamp(-MAX_DAYS, MAX_DAYS));
    let nanos = nanos.clamp(-(1 << 100), 1 << 100);
    let total = days * i128::from(DAY_NANOS) + nanos;
    let secs = total.div_euclid(i128::from(NANOS_PER_SEC));
    let sub = total.rem_euclid(i128::from(NANOS_PER_SEC));
    Time {
        secs: i64::try_from(secs).unwrap_or(if secs < 0 { i64::MIN } else { i64::MAX }),
        nanos: u32::try_from(sub).unwrap_or(0),
        offset,
    }
}

/// `t`'s date in days since 1970-01-01 and its time of day in nanoseconds: of its own clock
/// when `local`, of UTC's otherwise.
pub(crate) fn split(t: &Time, local: bool) -> (i64, i64) {
    let mut secs = t.secs.clamp(-MAX_SECS, MAX_SECS);
    if local {
        secs += i64::from(t.offset);
    }
    let days = secs.div_euclid(DAY_SECS);
    let tod = secs.rem_euclid(DAY_SECS) * NANOS_PER_SEC + i64::from(t.nanos.min(999_999_999));
    (days, tod)
}

const POW10: [i64; 10] = [
    1,
    10,
    100,
    1000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
    1_000_000_000,
];

/// 10 to the `n`, `n` at most 9.
fn pow10(n: u8) -> i64 {
    POW10.get(usize::from(n)).copied().unwrap_or(1)
}

/// A `smalldatetime`: days since 1900 and minutes into the day.
pub(crate) fn datetime4(days: u16, mins: u16) -> Time {
    instant(
        DAY_1900 + i64::from(days),
        i128::from(mins) * 60 * i128::from(NANOS_PER_SEC),
        0,
    )
}

/// A `datetime`: days since 1900 and three-hundredths of a second into the day.
pub(crate) fn datetime8(days: i32, ticks: u32) -> Time {
    let ms = (i128::from(ticks) * 10 + 1) / 3;
    instant(DAY_1900 + i64::from(days), ms * 1_000_000, 0)
}

/// A `date`'s days since 0001-01-01, as days since 1970-01-01.
pub(crate) fn date_days(b: [u8; 3]) -> i64 {
    DAY_ZERO + i64::from(u32::from_le_bytes([b[0], b[1], b[2], 0]))
}

/// A `time` of `scale`'s units, in nanoseconds.
pub(crate) fn time_nanos(b: &[u8], scale: u8) -> i64 {
    let mut v: i64 = 0;
    for &x in b.iter().rev().take(5) {
        v = (v << 8) | i64::from(x);
    }
    v * pow10(9 - scale.min(9))
}

/// `t` as a `datetime` (or a `smalldatetime` when `small`), its own clock's: fit's rounding to
/// three-hundredths of a second, or to the minute, carried into the next day.
pub(crate) fn datetime_bytes(t: &Time, small: bool) -> Result<Vec<u8>, String> {
    let (days, tod) = split(t, true);
    let mut days = days - DAY_1900;
    if small {
        let mut mins = (tod + 30 * NANOS_PER_SEC) / (60 * NANOS_PER_SEC);
        if mins == 1440 {
            days += 1;
            mins = 0;
        }
        let (Ok(d), Ok(m)) = (u16::try_from(days), u16::try_from(mins)) else {
            return Err("out of a smalldatetime's range".to_owned());
        };
        let mut b = d.to_le_bytes().to_vec();
        b.extend_from_slice(&m.to_le_bytes());
        return Ok(b);
    }
    let mut ticks = ((tod / 1_000_000) * 3 + 5) / 10;
    if ticks == 300 * DAY_SECS {
        days += 1;
        ticks = 0;
    }
    if !(-53_690..=2_958_463).contains(&days) {
        return Err("out of a datetime's range".to_owned());
    }
    let (Ok(d), Ok(k)) = (i32::try_from(days), u32::try_from(ticks)) else {
        return Err("out of a datetime's range".to_owned());
    };
    let mut b = d.to_le_bytes().to_vec();
    b.extend_from_slice(&k.to_le_bytes());
    Ok(b)
}

/// A time of day (`tod` nanoseconds, below a day) appended in `scale`'s units, rounded, at most
/// the day's last.
pub(crate) fn append_time(out: &mut Vec<u8>, tod: i64, scale: u8) {
    let scale = scale.min(7);
    let unit = pow10(9 - scale);
    let mut v = (tod.clamp(0, DAY_NANOS) + unit / 2) / unit;
    let last = DAY_SECS * pow10(scale) - 1;
    if v > last {
        v = last;
    }
    let bytes = v.to_le_bytes();
    out.extend_from_slice(bytes.get(..super::types::time_len(scale)).unwrap_or(&bytes));
}

/// A date (`days` since 1970-01-01) appended as days since 0001-01-01, within years 1 to 9999.
pub(crate) fn append_date(out: &mut Vec<u8>, days: i64) -> Result<(), String> {
    if !(1..=9999).contains(&year_of(days)) {
        return Err("out of a date's range".to_owned());
    }
    let n = u32::try_from(days - DAY_ZERO).map_err(|_| "out of a date's range".to_owned())?;
    let b = n.to_le_bytes();
    out.extend_from_slice(&b[..3]);
    Ok(())
}

/// The instant of a date and a time of day, at `offset` seconds east of UTC, the clock given
/// being that offset's.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn at(
    y: i64,
    mo: u32,
    d: u32,
    h: i64,
    mi: i64,
    s: i64,
    nanos: i64,
    offset: i32,
) -> Time {
    let days = days_from_civil(y, mo, d);
    let tod = ((h * 60 + mi) * 60 + s - i64::from(offset)) * NANOS_PER_SEC + nanos;
    instant(days, i128::from(tod), offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bases() {
        assert_eq!(days_from_civil(1, 1, 1), DAY_ZERO);
        assert_eq!(days_from_civil(1900, 1, 1), DAY_1900);
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        for (days, year) in [
            (DAY_ZERO, 1),
            (DAY_ZERO - 1, 0),
            (0, 1970),
            (days_from_civil(9999, 12, 31), 9999),
        ] {
            assert_eq!(year_of(days), year);
        }
        let t = at(2026, 11, 10, 13, 14, 15, 7, -3600);
        assert_eq!(
            split(&t, true),
            (
                days_from_civil(2026, 11, 10),
                (13 * 3600 + 14 * 60 + 15) * NANOS_PER_SEC + 7
            )
        );
        assert_eq!(
            split(&t, false).1,
            (14 * 3600 + 14 * 60 + 15) * NANOS_PER_SEC + 7
        );
        // Far ends do not overflow.
        let _ = split(
            &Time {
                secs: i64::MIN,
                nanos: u32::MAX,
                offset: i32::MIN,
            },
            true,
        );
        let _ = instant(i64::MAX, i128::MAX, 0);
        let _ = year_of(i64::MIN);
        let _ = days_from_civil(i64::MAX, 99, 99);
    }
}
