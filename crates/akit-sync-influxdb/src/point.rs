//! A record as a time series point (fit's `syncinflux.Point` and `Mapping`), and the point as a
//! line of InfluxDB's line protocol (fit's `AppendLine`), in InfluxDB 2's and 3's flavor, 1's,
//! or TDengine's schemaless one. The `tdengine` sink shares it.

use std::borrow::Cow;

use akio_crypto::base64::STANDARD;
use akit_config::sync::{TsdbPart, TsdbPrecision, parse_tsdb_template};
use akit_sync::json::{append_float, parse_time};
use akit_sync::{Field, Kind, Record, Time, Value, append_plain, row_of, text_of};

/// Seconds from the Unix epoch to Go's zero time (0001-01-01T00:00:00Z), which fit takes as no
/// time at all.
const GO_ZERO_SECS: i64 = -62_135_596_800;

/// A point's tag: its key and its value's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    /// The tag's key, the row's field's name.
    pub key: String,
    /// Its value, as text.
    pub value: Vec<u8>,
}

/// A record as a time series point: a measurement (a super table for TDengine), tags, fields
/// and a time.
#[derive(Debug, Clone, PartialEq)]
pub struct Point<'r> {
    /// The measurement, as text.
    pub measurement: Vec<u8>,
    /// Sorted by key, none with an empty value.
    pub tags: Vec<Tag>,
    /// The fields, in the row's order, none null.
    pub fields: Vec<&'r Field>,
    /// The point's time.
    pub time: Time,
}

/// Turns records into points, as a sink's params say (fit's `Mapping`).
#[derive(Debug, Clone)]
pub struct Mapping {
    measurement: Vec<TsdbPart>,
    tags: Vec<String>,
    fields: Vec<String>,
    time_field: String,
}

impl Mapping {
    /// The mapping of a measurement template (`{namespace}` when empty), the tag fields, the
    /// fields (every other field of the row when none) and the field the time is read from (""
    /// for the commit time). akit-config checked them; a template that does not parse is the
    /// error.
    ///
    /// # Errors
    ///
    /// The template's error.
    pub fn new(
        measurement: &str,
        tags: &[String],
        fields: &[String],
        time_field: &str,
    ) -> Result<Mapping, String> {
        let t = if measurement.is_empty() {
            "{namespace}"
        } else {
            measurement
        };
        let measurement = parse_tsdb_template(t).map_err(|e| format!("measurement: {e}"))?;
        let mut tags = tags.to_vec();
        tags.sort();
        Ok(Mapping {
            measurement,
            tags,
            fields: fields.to_vec(),
            time_field: time_field.to_owned(),
        })
    }

    /// The tag fields, sorted.
    #[must_use]
    pub fn tag_names(&self) -> &[String] {
        &self.tags
    }

    /// `r`'s point; a record that cannot be one (no row, no field, a time that does not read)
    /// is an error, for good. `now` is the time of a record with neither a `time_field` nor a
    /// commit time.
    ///
    /// # Errors
    ///
    /// Why `r` is no point.
    pub fn point<'r>(&self, r: &'r Record, now: Time) -> Result<Point<'r>, String> {
        let row = row_of(r);
        if row.kind() != Kind::Map {
            return Err(format!(
                "a {}'s row is a {}, not a map to make a point of",
                r.op.map_or("record", akit_sync::Op::name),
                row.kind()
            ));
        }
        let measurement =
            expand(&self.measurement, r, row).map_err(|e| format!("measurement: {e}"))?;
        if measurement.is_empty() {
            return Err("the measurement is empty".into());
        }
        let mut tags = Vec::with_capacity(self.tags.len());
        for t in &self.tags {
            let Some(v) = row.get(t).filter(|v| !v.is_null()) else {
                continue;
            };
            let s = text_of(v);
            if !s.is_empty() {
                tags.push(Tag {
                    key: t.clone(),
                    value: s.into_owned(),
                });
            }
        }
        let mut fields = Vec::new();
        if self.fields.is_empty() {
            for f in row.fields() {
                if !self.tags.contains(&f.name) && f.name != self.time_field && !f.value.is_null() {
                    fields.push(f);
                }
            }
        } else {
            for name in &self.fields {
                if let Some(f) = row
                    .fields()
                    .iter()
                    .find(|f| f.name == *name)
                    .filter(|f| !f.value.is_null())
                {
                    fields.push(f);
                }
            }
        }
        if fields.is_empty() {
            return Err("the record has no field to write".into());
        }
        let mut time = r.commit_time.unwrap_or_default();
        if r.commit_time.is_none() {
            time.secs = GO_ZERO_SECS;
        }
        if !self.time_field.is_empty() {
            let tf = &self.time_field;
            let v = row
                .get(tf)
                .filter(|v| !v.is_null())
                .ok_or_else(|| format!("the record has no {tf}"))?;
            time = time_of(v).map_err(|e| format!("{tf}: {e}"))?;
        }
        if time.secs == GO_ZERO_SECS && time.nanos == 0 {
            time = now;
        }
        Ok(Point {
            measurement,
            tags,
            fields,
            time,
        })
    }
}

/// Expands a template for `r` (fit's `tmpl.Expand`): a field missing or null is an error.
///
/// # Errors
///
/// The field the record has not.
pub fn expand(parts: &[TsdbPart], r: &Record, row: &Value) -> Result<Vec<u8>, String> {
    let mut b = Vec::new();
    for p in parts {
        match p {
            TsdbPart::Text(t) => b.extend_from_slice(t.as_bytes()),
            TsdbPart::Namespace => b.extend_from_slice(r.namespace.as_bytes()),
            TsdbPart::Field(name) => {
                let v = row
                    .get(name)
                    .filter(|v| !v.is_null())
                    .ok_or_else(|| format!("the record has no {name}"))?;
                b.extend_from_slice(&text_of(v));
            }
        }
    }
    Ok(b)
}

/// The instant `n` nanoseconds after the epoch (Go's `time.Unix(0, n)`).
#[must_use]
pub fn unix_nanos(n: i64) -> Time {
    const NS: i64 = 1_000_000_000;
    Time::utc(
        n.div_euclid(NS),
        u32::try_from(n.rem_euclid(NS)).unwrap_or(0),
    )
}

/// Reads a `time_field`'s value (fit's `timeOf`): a time, a date, an int or uint of Unix
/// nanoseconds, or a string in RFC 3339.
///
/// # Errors
///
/// A value that is none of them.
pub fn time_of(v: &Value) -> Result<Time, String> {
    match v {
        Value::Time(t) => Ok(*t),
        Value::Date(d) => Ok(Time::utc(
            akit_observe::time::days_from_civil(d.year, d.month, d.day).saturating_mul(86_400),
            0,
        )),
        Value::Int(n) => Ok(unix_nanos(*n)),
        Value::Uint(u) => match i64::try_from(*u) {
            Ok(n) => Ok(unix_nanos(n)),
            Err(_) => Err(format!("{u} nanoseconds is past 2262")),
        },
        Value::String(s) => parse_time(s),
        _ => Err(format!("a {} is not a time", v.kind())),
    }
}

/// `t` in `prec`'s units since the Unix epoch (fit's `Precision.Stamp`, Go's `UnixNano`,
/// `UnixMicro`, `UnixMilli` and `Unix`, wrapping as Go's do past their range).
#[must_use]
pub fn stamp(t: &Time, prec: TsdbPrecision) -> i64 {
    let n = i64::from(t.nanos);
    match prec {
        TsdbPrecision::Nanoseconds => t.secs.wrapping_mul(1_000_000_000).wrapping_add(n),
        TsdbPrecision::Microseconds => t.secs.wrapping_mul(1_000_000).wrapping_add(n / 1_000),
        TsdbPrecision::Milliseconds => t.secs.wrapping_mul(1_000).wrapping_add(n / 1_000_000),
        TsdbPrecision::Seconds => t.secs,
    }
}

/// A dialect of the line protocol (fit's `Flavor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// InfluxDB 2 and 3: uints with `u`.
    Influx,
    /// InfluxDB 1: no `u`, uints past int64 refused.
    Influx1,
    /// TDengine's schemaless writes: `i64`, `u64` and `f64`.
    Tdengine,
}

/// Appends `p` as a line of the line protocol, with its time in `prec`, and a newline (fit's
/// `AppendLine`). On an error `b` may hold part of the line.
///
/// # Errors
///
/// A name or tag the line protocol cannot hold, a field's value it cannot.
pub fn append_line(
    b: &mut Vec<u8>,
    p: &Point<'_>,
    prec: TsdbPrecision,
    fl: Flavor,
) -> Result<(), String> {
    check_name(&p.measurement).map_err(|e| format!("the measurement {e}"))?;
    append_escaped(b, &p.measurement, b", ");
    for t in &p.tags {
        let errs: Vec<String> = [check_name(t.key.as_bytes()), check_name(&t.value)]
            .into_iter()
            .filter_map(Result::err)
            .collect();
        if !errs.is_empty() {
            return Err(format!("the tag {} {}", t.key, errs.join("\n")));
        }
        b.push(b',');
        append_escaped(b, t.key.as_bytes(), b",= ");
        b.push(b'=');
        append_escaped(b, &t.value, b",= ");
    }
    for (i, f) in p.fields.iter().enumerate() {
        check_name(f.name.as_bytes()).map_err(|e| format!("the field {e}"))?;
        b.push(if i == 0 { b' ' } else { b',' });
        append_escaped(b, f.name.as_bytes(), b",= ");
        b.push(b'=');
        append_value(b, &f.value, fl).map_err(|e| format!("the field {}: {e}", f.name))?;
    }
    b.push(b' ');
    b.extend_from_slice(stamp(&p.time, prec).to_string().as_bytes());
    b.push(b'\n');
    Ok(())
}

/// Refuses what the line protocol cannot hold in a name or a tag (fit's `checkName`): a line
/// break, or a trailing backslash, which would escape what follows.
fn check_name(s: &[u8]) -> Result<(), String> {
    if s.is_empty() {
        return Err("is empty".into());
    }
    if s.iter().any(|&c| c == b'\r' || c == b'\n') {
        return Err(format!(
            "{:?} holds a line break",
            String::from_utf8_lossy(s)
        ));
    }
    if s.last() == Some(&b'\\') {
        return Err(format!(
            "{:?} ends in a backslash",
            String::from_utf8_lossy(s)
        ));
    }
    Ok(())
}

fn append_escaped(b: &mut Vec<u8>, s: &[u8], special: &[u8]) {
    for &c in s {
        if special.contains(&c) {
            b.push(b'\\');
        }
        b.push(c);
    }
}

/// Go's `%v` of a float that is not finite.
fn not_finite(f: f64) -> &'static str {
    if f.is_nan() {
        "NaN"
    } else if f > 0.0 {
        "+Inf"
    } else {
        "-Inf"
    }
}

/// A decimal's text as a float (Go's `strconv.ParseFloat`).
///
/// # Errors
///
/// Text that is not a number.
pub fn decimal_float(s: &str) -> Result<f64, String> {
    let f = s.parse::<f64>().map_err(|_| {
        format!("the decimal {s}: strconv.ParseFloat: parsing {s:?}: invalid syntax")
    })?;
    if f.is_infinite() && !s.to_ascii_lowercase().contains("inf") {
        return Err(format!(
            "the decimal {s}: strconv.ParseFloat: parsing {s:?}: value out of range"
        ));
    }
    Ok(f)
}

/// Appends a field's value (fit's `appendValue`): ints, uints, floats and bools as such, every
/// other kind as a string of its text (a decimal as a float; bytes in base64, maps and arrays
/// as plain JSON).
fn append_value(b: &mut Vec<u8>, v: &Value, fl: Flavor) -> Result<(), String> {
    match v {
        Value::Bool(x) => b.extend_from_slice(if *x { b"true" } else { b"false" }),
        Value::Int(n) => {
            b.extend_from_slice(n.to_string().as_bytes());
            b.extend_from_slice(if fl == Flavor::Tdengine { b"i64" } else { b"i" });
        }
        Value::Uint(u) => {
            if fl == Flavor::Influx1 && i64::try_from(*u).is_err() {
                return Err(format!("{u} does not fit InfluxDB 1's integers"));
            }
            b.extend_from_slice(u.to_string().as_bytes());
            b.extend_from_slice(match fl {
                Flavor::Influx1 => b"i",
                Flavor::Tdengine => b"u64",
                Flavor::Influx => b"u",
            });
        }
        Value::Float(_) | Value::Decimal(_) => {
            let f = match v {
                Value::Decimal(s) => decimal_float(s)?,
                _ => v.as_float(),
            };
            if !f.is_finite() {
                return Err(format!(
                    "{} is not a number the line protocol takes",
                    not_finite(f)
                ));
            }
            let mut s = String::new();
            append_float(&mut s, f);
            b.extend_from_slice(s.as_bytes());
            if fl == Flavor::Tdengine {
                b.extend_from_slice(b"f64");
            }
        }
        _ => {
            let s: Cow<'_, [u8]> = match v {
                Value::Bytes(x) => {
                    let mut s = String::new();
                    STANDARD.encode_to(x, &mut s);
                    Cow::Owned(s.into_bytes())
                }
                Value::Array(_) | Value::Map(_) => {
                    let mut s = String::new();
                    append_plain(&mut s, v)?;
                    Cow::Owned(s.into_bytes())
                }
                _ => text_of(v),
            };
            b.push(b'"');
            for &c in s.iter() {
                if c == b'"' || c == b'\\' {
                    b.push(b'\\');
                }
                b.push(c);
            }
            b.push(b'"');
        }
    }
    Ok(())
}
