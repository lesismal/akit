//! Cron schedules of five fields, as crontab(5) writes them (fit's `internal/cron`, its I167):
//! a sync job's `job.schedule`, and the times it names.
//!
//! The fields are minute (0-59), hour (0-23), day of the month (1-31), month (1-12 or jan-dec)
//! and day of the week (0-7 or sun-sat, 0 and 7 both Sunday). Each is `*`, a value, a range
//! `a-b`, a list of them split by commas, and any of `*` or a range followed by `/step`. As in
//! Vixie cron, when both days are restricted (neither starts with `*`), a day matching either
//! runs. The descriptors `@yearly` (`@annually`), `@monthly`, `@weekly`, `@daily` (`@midnight`)
//! and `@hourly` stand for their schedules. There is no seconds field, nor `@reboot` or `@every`.
//!
//! [`Schedule::next`] takes the zone as a function of an instant to its offset, so that this
//! crate needs no zone of its own: akit-sync gives it akit-observe's `Zone::offset`.

/// A parsed schedule: bit `n` of a field set when the value `n` matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Schedule {
    minute: u64,
    hour: u64,
    dom: u64,
    month: u64,
    dow: u64,
    dom_star: bool,
    dow_star: bool,
}

const DESCRIPTORS: &[(&str, &str)] = &[
    ("@yearly", "0 0 1 1 *"),
    ("@annually", "0 0 1 1 *"),
    ("@monthly", "0 0 1 * *"),
    ("@weekly", "0 0 * * 0"),
    ("@daily", "0 0 * * *"),
    ("@midnight", "0 0 * * *"),
    ("@hourly", "0 * * * *"),
];

const MONTHS: &[&str] = &[
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const DAYS: &[&str] = &["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// How far [`Schedule::next`] looks: a schedule such as `0 0 30 2 *` names no time.
pub const MAX_YEARS: i64 = 5;

const DAY: i64 = 86_400;

/// Parses a schedule of five fields, or a descriptor.
///
/// # Errors
///
/// What is wrong with it, as fit's `cron.Parse` says.
pub fn parse(spec: &str) -> Result<Schedule, String> {
    let mut s = spec.trim();
    if s.starts_with('@') {
        let lower = s.to_ascii_lowercase();
        match DESCRIPTORS.iter().find(|(n, _)| *n == lower) {
            Some((_, d)) => s = d,
            None => {
                return Err(format!(
                    "{s:?} is not a descriptor: @yearly, @annually, @monthly, @weekly, @daily, @midnight or @hourly"
                ));
            }
        }
    }
    let f: Vec<&str> = s.split_whitespace().collect();
    if f.len() != 5 {
        return Err(format!(
            "{spec:?} has {} fields, not 5: minute, hour, day of the month, month and day of the week",
            f.len()
        ));
    }
    let parts: [(&str, u32, u32, &[&str], u32); 5] = [
        ("minute", 0, 59, &[], 0),
        ("hour", 0, 23, &[], 0),
        ("day of the month", 1, 31, &[], 0),
        ("month", 1, 12, MONTHS, 1),
        ("day of the week", 0, 7, DAYS, 0),
    ];
    let mut bits = [0u64; 5];
    for (i, (name, lo, hi, names, names_lo)) in parts.iter().enumerate() {
        let text = f.get(i).copied().unwrap_or_default();
        let b =
            field(text, *lo, *hi, names, *names_lo).map_err(|e| format!("{name} {text:?}: {e}"))?;
        if let Some(slot) = bits.get_mut(i) {
            *slot = b;
        }
    }
    let [minute, hour, dom, month, mut dow] = bits;
    if dow & bit(7) != 0 {
        dow |= 1; // 7 is Sunday too
    }
    Ok(Schedule {
        minute,
        hour,
        dom,
        month,
        dow,
        dom_star: f.get(2).is_some_and(|s| s.starts_with('*')),
        dow_star: f.get(4).is_some_and(|s| s.starts_with('*')),
    })
}

fn field(s: &str, lo: u32, hi: u32, names: &[&str], names_lo: u32) -> Result<u64, String> {
    let mut bits = 0u64;
    let span = hi.saturating_sub(lo).saturating_add(1);
    for item in s.split(',') {
        let (rng, step_text) = match item.split_once('/') {
            Some((r, st)) => (r, Some(st)),
            None => (item, None),
        };
        let mut step = 1u32;
        if let Some(st) = step_text {
            match st.parse::<u32>() {
                Ok(n) if (1..=span).contains(&n) && is_digits(st) => step = n,
                _ => {
                    return Err(format!("the step {st:?} is not a number from 1 to {span}"));
                }
            }
        }
        let (a, b) = if rng == "*" {
            (lo, hi)
        } else {
            match rng.split_once('-') {
                Some((first, last)) => {
                    let a = value(first, lo, hi, names, names_lo)?;
                    let b = value(last, lo, hi, names, names_lo)?;
                    if b < a {
                        return Err(format!("the range {rng:?} runs backwards"));
                    }
                    (a, b)
                }
                None => {
                    if step_text.is_some() {
                        return Err("a step follows * or a range".into());
                    }
                    let a = value(rng, lo, hi, names, names_lo)?;
                    (a, a)
                }
            }
        };
        let mut v = a;
        while v <= b {
            bits |= bit(v);
            v = v.saturating_add(step);
        }
    }
    Ok(bits)
}

/// Bit `n`; none past 63.
fn bit(n: u32) -> u64 {
    1u64.checked_shl(n).unwrap_or(0)
}

/// Whether `s` is a number as Go's `strconv.Atoi` reads one: an optional sign, then digits.
fn is_digits(s: &str) -> bool {
    let d = s.strip_prefix(['+', '-']).unwrap_or(s);
    !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
}

fn value(s: &str, lo: u32, hi: u32, names: &[&str], names_lo: u32) -> Result<u32, String> {
    if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(s)) {
        return Ok(u32::try_from(i).unwrap_or(0).saturating_add(names_lo));
    }
    match s.parse::<i64>() {
        Ok(v) if is_digits(s) && v >= i64::from(lo) && v <= i64::from(hi) => {
            Ok(u32::try_from(v).unwrap_or(lo))
        }
        _ => Err(format!("{s:?} is not a value from {lo} to {hi}")),
    }
}

/// Days since 1970-01-01 of the civil date `y-m-d` (Howard Hinnant's algorithm); `d` past the
/// month's end runs into the next, as Go's `time.Date` normalizes it.
#[allow(clippy::arithmetic_side_effects)]
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of `days` since 1970-01-01.
#[allow(clippy::arithmetic_side_effects)]
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The instant, in seconds since 1970, of the wall time `local` (seconds since 1970 on the
/// zone's clock), as Go's `time.Date` takes it: the offset at the first guess, or, when that is
/// not the offset then, the offset then.
fn utc_of(offset: &dyn Fn(i64) -> i32, local: i64) -> i64 {
    let first = i64::from(offset(local));
    let guess = local.saturating_sub(first);
    let then = i64::from(offset(guess));
    if then == first {
        guess
    } else {
        local.saturating_sub(then)
    }
}

impl Schedule {
    /// The first time after `t` (seconds since 1970) the schedule names, on the wall clock of the
    /// zone whose offset east of UTC at an instant `offset` gives; `None` when there is none
    /// within [`MAX_YEARS`] years. Times a daylight saving change skips are not run; a time it
    /// repeats runs once, at the instant Go's `time.Date` picks for it.
    #[must_use]
    pub fn next(&self, t: i64, offset: &dyn Fn(i64) -> i32) -> Option<i64> {
        // Within a few thousand years of 1970: every sum below stays far from overflowing.
        let t = t.clamp(-(1 << 40), 1 << 40);
        let local = t.saturating_add(i64::from(offset(t)));
        let first = local.div_euclid(DAY);
        let (y, m, d) = civil(first);
        let end = days_from_civil(y.saturating_add(MAX_YEARS), m, d);
        let mut day = first;
        while day <= end {
            let (_, month, dom) = civil(day);
            let wd = day.saturating_add(4).rem_euclid(7); // 1970-01-01 was a Thursday
            if self.month & bit(month) != 0 && self.day_matches(dom, wd) {
                for h in 0..24i64 {
                    if self.hour & bit(u32::try_from(h).unwrap_or(64)) == 0 {
                        continue;
                    }
                    for mi in 0..60i64 {
                        if self.minute & bit(u32::try_from(mi).unwrap_or(64)) == 0 {
                            continue;
                        }
                        let wall = day
                            .saturating_mul(DAY)
                            .saturating_add(h.saturating_mul(3600))
                            .saturating_add(mi.saturating_mul(60));
                        let c = utc_of(offset, wall);
                        if c.saturating_add(i64::from(offset(c))) != wall {
                            continue; // a wall time the zone skips
                        }
                        if c > t {
                            return Some(c);
                        }
                    }
                }
            }
            day = day.saturating_add(1);
        }
        None
    }

    fn day_matches(&self, dom: u32, wd: i64) -> bool {
        let dom = self.dom & bit(dom) != 0;
        let dow = self.dow & bit(u32::try_from(wd).unwrap_or(64)) != 0;
        if self.dom_star || self.dow_star {
            dom && dow
        } else {
            dom || dow
        }
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    /// fit's `TestParseErrors`.
    #[test]
    fn parse_errors() {
        for spec in [
            "",
            "* * * *",
            "* * * * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "* * * * 8",
            "5-1 * * * *",
            "*/0 * * * *",
            "5/2 * * * *",
            "a * * * *",
            "@reboot",
            "@every 1m",
            "1,,2 * * * *",
        ] {
            assert!(parse(spec).is_err(), "{spec:?} parsed");
        }
        parse("0-59/2 0-23/3 1-31/2 JAN-DEC/2 SUN-SAT").unwrap();
    }

    fn utc(_: i64) -> i32 {
        0
    }

    #[test]
    fn next_in_utc() {
        // 2026-11-08T10:07:30Z, a Sunday.
        let from = days_from_civil(2026, 11, 8) * DAY + 10 * 3600 + 7 * 60 + 30;
        let at = |y, m, d, h: i64, mi: i64| days_from_civil(y, m, d) * DAY + h * 3600 + mi * 60;
        for (spec, want) in [
            ("* * * * *", Some(at(2026, 11, 8, 10, 8))),
            ("*/15 * * * *", Some(at(2026, 11, 8, 10, 15))),
            ("0 3 * * *", Some(at(2026, 11, 9, 3, 0))),
            ("30 2 1 jan *", Some(at(2027, 1, 1, 2, 30))),
            ("0 0 * * mon-fri", Some(at(2026, 11, 9, 0, 0))),
            ("0 0 * * 7", Some(at(2026, 11, 15, 0, 0))),
            ("0 12 13 * 5", Some(at(2026, 11, 13, 12, 0))),
            ("0 12 10 * 5", Some(at(2026, 11, 10, 12, 0))),
            ("5,10-12 8 * * *", Some(at(2026, 11, 9, 8, 5))),
            ("@hourly", Some(at(2026, 11, 8, 11, 0))),
            ("@weekly", Some(at(2026, 11, 15, 0, 0))),
            ("@yearly", Some(at(2027, 1, 1, 0, 0))),
            ("0 0 29 2 *", Some(at(2028, 2, 29, 0, 0))),
            ("0 0 30 2 *", None),
        ] {
            assert_eq!(parse(spec).unwrap().next(from, &utc), want, "{spec}");
        }
    }

    #[test]
    fn civil_round_trips() {
        for days in [-1_000_000, -1, 0, 1, 20_000, 2_932_896] {
            let (y, m, d) = civil(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
    }
}
