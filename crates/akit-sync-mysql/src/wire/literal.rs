//! Multi-row inserts with their values written as SQL literals, sent as text queries.

use akit_observe::Zone;

use super::insert::check_rows;
use super::value::{DateTime, Param};
use super::{COM_QUERY, Conn, Error, ExecResult, Rows};

/// The server status flag saying the session's `sql_mode` has `NO_BACKSLASH_ESCAPES`, in which
/// a backslash in a string literal is itself.
pub const STATUS_NO_BACKSLASH_ESCAPES: u16 = 0x0200;

/// Whether a collation's character set never has the bytes of `'`, `"` and `\` inside a
/// character of several bytes, so that escaping a literal byte by byte is exact: utf8mb4,
/// utf8mb3, latin1, ascii and binary. GBK, Big5, SJIS, CP932 and GB18030 have them, and their
/// connections are sent parameters instead.
pub(crate) fn ascii_safe(collation: u8) -> bool {
    matches!(collation,
        45 | 46 | 224..=247 | 255 // utf8mb4
        | 33 | 83 | 192..=215 | 223 // utf8mb3
        | 5 | 8 | 15 | 31 | 47..=49 | 94 // latin1
        | 11 | 65 | 63) // ascii, binary
}

impl Conn {
    /// [`insert_rows`](Conn::insert_rows) with the rows' values written in the statements as
    /// literals and each statement sent as a text query: one round trip a statement, where a
    /// prepared one takes a prepare's and an execute's, and no statement left to close. Each
    /// value's literal stands for what `insert_rows` sends as its parameter, so that a column
    /// gets the same value either way: integers as numbers, floats in their shortest exponent
    /// form (a `DOUBLE`, as the binary protocol sends them), strings and bytes as quoted
    /// strings of the connection's character set, times as `DATETIME` text in
    /// [`Config::location`](super::Config::location), `TIME`s as `TIME` text; strings escaped
    /// as the session's `sql_mode` reads them (its `NO_BACKSLASH_ESCAPES`, from the server's
    /// last status). A statement takes as many rows as `max_allowed_packet` allows. On a
    /// connection whose character set could hide a quote inside a character (a
    /// [`Config::collation`](super::Config::collation) other than utf8mb4's, utf8mb3's,
    /// latin1's, ascii's or binary's) it is `insert_rows`.
    ///
    /// # Errors
    ///
    /// As `insert_rows`', and a float that has no literal (NaN, infinite).
    pub fn insert_rows_text<'a, R: AsRef<[Param<'a>]>>(
        &mut self,
        head: &str,
        mut rows: &[R],
        tail: &str,
    ) -> Result<ExecResult, Error> {
        if !ascii_safe(self.cfg.collation) {
            return self.insert_rows(head, rows, tail);
        }
        let mut total = ExecResult::default();
        if check_rows(rows)?.is_none() {
            return Ok(total);
        }
        let max_packet = self.max_allowed_packet()?;
        // The command byte, and slack.
        let budget = max_packet.saturating_sub(1024);
        let mut first = true;
        let mut at = 0usize;
        while !rows.is_empty() {
            self.begin()?;
            let mut b = self.start_command(COM_QUERY);
            b.extend_from_slice(head.as_bytes());
            b.push(b' ');
            let mut n = 0usize;
            for row in rows {
                let mark = b.len();
                if n > 0 {
                    b.push(b',');
                }
                b.push(b'(');
                for (j, v) in row.as_ref().iter().enumerate() {
                    if j > 0 {
                        b.push(b',');
                    }
                    if let Err(e) = self.append_literal(&mut b, *v) {
                        self.give_back(b);
                        return Err(Error::Other(format!(
                            "{} (row {}, value {})",
                            e.to_string().trim_start_matches("mysql: "),
                            at.saturating_add(n).saturating_add(1),
                            j.saturating_add(1)
                        )));
                    }
                }
                b.push(b')');
                // The packet's payload past its 4-byte header, the tail with its space.
                if n > 0 && b.len().saturating_sub(3).saturating_add(tail.len()) > budget {
                    b.truncate(mark);
                    break;
                }
                n = n.saturating_add(1);
            }
            if !tail.is_empty() {
                b.push(b' ');
                b.extend_from_slice(tail.as_bytes());
            }
            if let Err(e) = self.write_packet(b) {
                return Err(self.fail(e));
            }
            let res = Rows::start(self, false, None)?.close()?;
            total.affected_rows = total.affected_rows.saturating_add(res.affected_rows);
            total.status = res.status;
            total.warnings = total.warnings.saturating_add(res.warnings);
            if first {
                total.last_insert_id = res.last_insert_id;
                first = false;
            }
            rows = rows.get(n..).unwrap_or(&[]);
            at = at.saturating_add(n);
        }
        Ok(total)
    }

    /// Keeps a write buffer not sent, for the next.
    fn give_back(&mut self, b: Vec<u8>) {
        if b.capacity() <= super::packet::KEEP_BUFFER {
            self.wbuf = b;
        }
    }

    /// Appends `v` as an SQL literal, the value `insert_rows` would send as its parameter,
    /// escaped as the session's `sql_mode` reads it.
    pub(crate) fn append_literal(&self, b: &mut Vec<u8>, v: Param<'_>) -> Result<(), Error> {
        let no_backslash = self.status & STATUS_NO_BACKSLASH_ESCAPES != 0;
        append_literal(b, v, no_backslash, &self.cfg.location)
    }
}

/// Appends `v` as an SQL literal: strings escaped for `NO_BACKSLASH_ESCAPES` or not, times in
/// `zone`.
pub(crate) fn append_literal(
    b: &mut Vec<u8>,
    v: Param<'_>,
    no_backslash: bool,
    zone: &Zone,
) -> Result<(), Error> {
    match v {
        Param::Null => b.extend_from_slice(b"NULL"),
        Param::Bool(v) => b.push(if v { b'1' } else { b'0' }),
        Param::Int(v) => b.extend_from_slice(v.to_string().as_bytes()),
        Param::Uint(v) => b.extend_from_slice(v.to_string().as_bytes()),
        Param::Float(v) => append_float(b, f64::from(v))?,
        Param::Double(v) => append_float(b, v)?,
        Param::Str(s) => append_quoted(b, s.as_bytes(), no_backslash),
        Param::Bytes(s) => append_quoted(b, s, no_backslash),
        Param::SystemTime(t) => append_date_time_text(b, DateTime::from_system_time(t, zone)),
        Param::DateTime(d) => append_date_time_text(b, d),
        Param::Time(d) => append_time_text(b, d),
    }
    Ok(())
}

/// Writes `f` with an exponent, which MySQL reads as a `DOUBLE` (without one, 0.1 is a
/// `DECIMAL`), in the fewest digits that read back as `f`: Go's `strconv`'s `'e'`, `-1`.
pub(crate) fn append_float(b: &mut Vec<u8>, f: f64) -> Result<(), Error> {
    if !f.is_finite() {
        return Err(Error::Other(format!("{f} has no literal")));
    }
    let s = format!("{f:e}");
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    b.extend_from_slice(mant.as_bytes());
    b.push(b'e');
    let (sign, digits) = match exp.strip_prefix('-') {
        Some(d) => (b'-', d),
        None => (b'+', exp),
    };
    b.push(sign);
    if digits.len() < 2 {
        b.push(b'0');
    }
    b.extend_from_slice(digits.as_bytes());
    Ok(())
}

/// The letter MySQL's own escaping writes after a backslash for `c`; `None` for the bytes
/// written as they are.
fn escape(c: u8) -> Option<u8> {
    match c {
        0 => Some(b'0'),
        b'\n' => Some(b'n'),
        b'\r' => Some(b'r'),
        0x1a => Some(b'Z'),
        b'\'' | b'"' | b'\\' => Some(c),
        _ => None,
    }
}

/// Appends `s` quoted: with `NO_BACKSLASH_ESCAPES` the quote doubled alone, otherwise the
/// characters MySQL's own escaping escapes, each after a backslash.
pub(crate) fn append_quoted(b: &mut Vec<u8>, s: &[u8], no_backslash: bool) {
    b.push(b'\'');
    for &c in s {
        if no_backslash {
            b.push(c);
            if c == b'\'' {
                b.push(b'\'');
            }
        } else if let Some(e) = escape(c) {
            b.extend_from_slice(&[b'\\', e]);
        } else {
            b.push(c);
        }
    }
    b.push(b'\'');
}

/// Writes `n` in at least `width` digits, zeros first.
fn append_digits(b: &mut Vec<u8>, n: u64, width: usize) {
    let s = n.to_string();
    for _ in s.len()..width {
        b.push(b'0');
    }
    b.extend_from_slice(s.as_bytes());
}

/// Writes `d` as text, as much of it as the binary protocol would send: the date alone, the
/// seconds too, or the microseconds.
pub(crate) fn append_date_time_text(b: &mut Vec<u8>, d: DateTime) {
    b.push(b'\'');
    append_digits(b, u64::from(d.year), 4);
    b.push(b'-');
    append_digits(b, u64::from(d.month), 2);
    b.push(b'-');
    append_digits(b, u64::from(d.day), 2);
    if d.hour != 0 || d.minute != 0 || d.second != 0 || d.microsecond != 0 {
        b.push(b' ');
        append_digits(b, u64::from(d.hour), 2);
        b.push(b':');
        append_digits(b, u64::from(d.minute), 2);
        b.push(b':');
        append_digits(b, u64::from(d.second), 2);
        if d.microsecond != 0 {
            b.push(b'.');
            append_digits(b, u64::from(d.microsecond), 6);
        }
    }
    b.push(b'\'');
}

/// Writes `d` microseconds as `TIME` text, `[-]HH:MM:SS[.ffffff]`, its hours past 24 as they
/// are.
pub(crate) fn append_time_text(b: &mut Vec<u8>, d: i64) {
    b.push(b'\'');
    if d < 0 {
        b.push(b'-');
    }
    let d = d.unsigned_abs();
    let us = d % 1_000_000;
    let s = d / 1_000_000;
    append_digits(b, s / 3600, 2);
    b.push(b':');
    append_digits(b, s / 60 % 60, 2);
    b.push(b':');
    append_digits(b, s % 60, 2);
    if us != 0 {
        b.push(b'.');
        append_digits(b, us, 6);
    }
    b.push(b'\'');
}
