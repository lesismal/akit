//! MySQL's binary JSON (`sql-common/json_binary`, fit's `json.go`): a type byte, then the value;
//! objects and arrays are a count and a size, then an entry per key (its offset and length) and
//! per value (its type and its offset, or the value itself when it fits), offsets from the
//! container's start. And partial JSON updates, applied to the value before them.

use akit_sync::Value;

use super::rd::{Rd, le_uint, size};
use super::rows::RowDecoder;
use super::tablemap::{
    Column, TYPE_DATE, TYPE_DATETIME, TYPE_NEWDECIMAL, TYPE_TIME, TYPE_TIMESTAMP,
};
use super::values::{blob, decode_decimal, format_time};
use super::{Error, MAX_JSON_DEPTH, malformed, too_large, unsupported};

// JSON value types.
const JSON_SMALL_OBJECT: u8 = 0x00;
const JSON_LARGE_OBJECT: u8 = 0x01;
const JSON_SMALL_ARRAY: u8 = 0x02;
const JSON_LARGE_ARRAY: u8 = 0x03;
pub(crate) const JSON_LITERAL: u8 = 0x04;
pub(crate) const JSON_INT16: u8 = 0x05;
pub(crate) const JSON_UINT16: u8 = 0x06;
const JSON_INT32: u8 = 0x07;
const JSON_UINT32: u8 = 0x08;
const JSON_INT64: u8 = 0x09;
const JSON_UINT64: u8 = 0x0a;
const JSON_DOUBLE: u8 = 0x0b;
const JSON_STRING: u8 = 0x0c;
const JSON_OPAQUE: u8 = 0x0f;

/// A JSON document parsed: an object (keys, quoted, and values), an array or a scalar (its
/// text).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JNode {
    Object(Vec<String>, Vec<JNode>),
    Array(Vec<JNode>),
    Scalar(String),
}

/// Parses one document within a budget of its text's length: offsets may point many entries at
/// one value, which must not make the text grow past what the bytes can mean.
struct JsonParser {
    budget: usize,
}

fn json_budget(n: usize) -> usize {
    n.saturating_mul(16).saturating_add(64)
}

impl RowDecoder<'_> {
    /// A JSON column: its length in `meta` bytes, then the binary document. Returns the
    /// document's text and its bytes.
    pub(crate) fn json<'a>(
        &mut self,
        r: &mut Rd<'a>,
        c: &Column,
    ) -> Result<(Value, &'a [u8]), Error> {
        let b = blob(r, c)?;
        if b.is_empty() {
            // An empty value is what MySQL writes for a JSON column without one, read as the
            // JSON null.
            return Ok((Value::Json("null".to_owned()), b));
        }
        let n = parse_json(b)?;
        Ok((Value::Json(n.to_text()), b))
    }

    /// Column `i`'s changes, applied to the before image's value.
    pub(crate) fn partial_json(&mut self, r: &mut Rd<'_>, i: usize) -> Result<Value, Error> {
        let n = r.u32();
        let b = r.take(size(u64::from(n)));
        if r.bad {
            return Err(malformed("a partial JSON update"));
        }
        let Some(Some(before)) = self.before.get(i) else {
            return Err(unsupported(
                "a partial JSON update without the value before it (binlog_row_image must be FULL)",
            ));
        };
        let mut doc = parse_json(before)?;
        let budget = json_budget(before.len().saturating_add(b.len()));
        let mut d = Rd::new(b);
        while !d.b.is_empty() {
            let op = d.u8();
            let path = d.len_enc_bytes();
            let mut v = None;
            if op != JSON_DIFF_REMOVE {
                let vb = d.len_enc_bytes();
                let Some((&t, rest)) = vb.split_first().filter(|_| !d.bad) else {
                    return Err(malformed("a partial JSON update's value"));
                };
                let mut p = JsonParser { budget };
                v = Some(p.value(t, rest, 0)?);
            }
            if d.bad || op > JSON_DIFF_REMOVE {
                return Err(malformed("a partial JSON update"));
            }
            doc = apply_diff(doc, op, path, v)?;
        }
        Ok(Value::Json(doc.to_text()))
    }
}

/// Parses a binary JSON document.
pub(crate) fn parse_json(b: &[u8]) -> Result<JNode, Error> {
    let Some((&t, rest)) = b.split_first() else {
        return Err(malformed("an empty JSON document"));
    };
    let mut p = JsonParser {
        budget: json_budget(b.len()),
    };
    p.value(t, rest, 0)
}

/// The first `N` bytes of `b`, `None` when it is shorter.
fn first<const N: usize>(b: &[u8]) -> Option<[u8; N]> {
    b.get(..N).and_then(|b| <[u8; N]>::try_from(b).ok())
}

/// Go's `strconv.FormatFloat(f, 'g', -1, 64)`: the shortest digits that read back as `f`, with
/// an exponent below 1e-4 and from 1e6 on (`1e+06`, `1.5e-07`).
pub(crate) fn format_g(f: f64) -> String {
    // Rust's `{:e}` writes the shortest digits too: `-1.5e-7`, `1e21`, `0e0`.
    let e = format!("{f:e}");
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let (sign, mant) = match mant.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mant),
    };
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let n = digits.len();
    match usize::try_from(exp) {
        Ok(e) if e < 6 => {
            // The point inside the digits, or zeros after them.
            let int_len = e.saturating_add(1);
            match digits.split_at_checked(int_len) {
                Some((a, b)) if !b.is_empty() => format!("{sign}{a}.{b}"),
                _ => format!("{sign}{digits}{}", "0".repeat(int_len.saturating_sub(n))),
            }
        }
        Err(_) if exp >= -4 => {
            let zeros = usize::try_from(exp.saturating_neg().saturating_sub(1)).unwrap_or(0);
            format!("{sign}0.{}{digits}", "0".repeat(zeros))
        }
        _ => {
            let (d0, rest) = digits.split_at(n.min(1));
            let point = if rest.is_empty() { "" } else { "." };
            let es = if exp < 0 { '-' } else { '+' };
            format!("{sign}{d0}{point}{rest}e{es}{:02}", exp.unsigned_abs())
        }
    }
}

impl JsonParser {
    fn spend(&mut self, n: usize) -> Result<(), Error> {
        match self.budget.checked_sub(n) {
            Some(b) => {
                self.budget = b;
                Ok(())
            }
            None => Err(too_large("a JSON document's text")),
        }
    }

    fn value(&mut self, t: u8, b: &[u8], depth: usize) -> Result<JNode, Error> {
        if depth > MAX_JSON_DEPTH {
            return Err(malformed(format!(
                "a JSON document deeper than {MAX_JSON_DEPTH}"
            )));
        }
        let text = match t {
            JSON_SMALL_OBJECT | JSON_LARGE_OBJECT | JSON_SMALL_ARRAY | JSON_LARGE_ARRAY => {
                return self.container(t, b, depth);
            }
            JSON_LITERAL => match b.first() {
                Some(&c) => return self.literal(c),
                None => None,
            },
            JSON_INT16 => first::<2>(b).map(|x| i16::from_le_bytes(x).to_string()),
            JSON_UINT16 => first::<2>(b).map(|x| u16::from_le_bytes(x).to_string()),
            JSON_INT32 => first::<4>(b).map(|x| i32::from_le_bytes(x).to_string()),
            JSON_UINT32 => first::<4>(b).map(|x| u32::from_le_bytes(x).to_string()),
            JSON_INT64 => first::<8>(b).map(|x| i64::from_le_bytes(x).to_string()),
            JSON_UINT64 => first::<8>(b).map(|x| u64::from_le_bytes(x).to_string()),
            JSON_DOUBLE => first::<8>(b)
                .map(f64::from_le_bytes)
                .filter(|f| f.is_finite())
                .map(format_g),
            JSON_STRING => json_var_string(b).map(quote),
            JSON_OPAQUE => match b.split_first() {
                Some((&ot, rest)) => match json_var_string(rest) {
                    Some(data) => Some(opaque(ot, data)?),
                    None => None,
                },
                None => None,
            },
            _ => return Err(malformed(format!("JSON type {t}"))),
        };
        match text {
            Some(s) => self.scalar(s),
            None => Err(malformed(format!("a JSON value of type {t}"))),
        }
    }

    fn scalar(&mut self, s: String) -> Result<JNode, Error> {
        self.spend(s.len())?;
        Ok(JNode::Scalar(s))
    }

    fn literal(&mut self, c: u8) -> Result<JNode, Error> {
        let s = match c {
            0 => "null",
            1 => "true",
            2 => "false",
            _ => return Err(malformed(format!("JSON literal {c}"))),
        };
        self.scalar(s.to_owned())
    }

    fn container(&mut self, t: u8, b: &[u8], depth: usize) -> Result<JNode, Error> {
        let large = t == JSON_LARGE_OBJECT || t == JSON_LARGE_ARRAY;
        let obj = t == JSON_SMALL_OBJECT || t == JSON_LARGE_OBJECT;
        let w: usize = if large { 4 } else { 2 };
        let word = |b: &[u8], at: usize| -> Option<usize> {
            let end = at.checked_add(w)?;
            Some(size(le_uint(b.get(at..end)?)))
        };
        let bad = || malformed("a JSON container");
        let count = word(b, 0).ok_or_else(bad)?;
        let sz = word(b, w).ok_or_else(bad)?;
        let b = b.get(..sz).ok_or_else(bad)?;
        // The entries' sizes, in bytes: none of these overflow, count being below b's length.
        let key_entry = w.saturating_add(2);
        let val_entry = w.saturating_add(1);
        let mut head = w.saturating_mul(2);
        if obj {
            head = head.saturating_add(count.saturating_mul(key_entry));
        }
        if count > b.len() || head.saturating_add(count.saturating_mul(val_entry)) > b.len() {
            return Err(malformed(format!("a JSON container of {count} elements")));
        }
        self.spend(count.saturating_add(2))?;
        let mut keys = Vec::new();
        if obj {
            keys.reserve(count);
            for i in 0..count {
                let at = w
                    .saturating_mul(2)
                    .saturating_add(i.saturating_mul(key_entry));
                let off = word(b, at).ok_or_else(bad)?;
                let kl = at
                    .checked_add(w)
                    .and_then(|k| first::<2>(b.get(k..)?))
                    .map(u16::from_le_bytes)
                    .ok_or_else(bad)?;
                let key = off
                    .checked_add(usize::from(kl))
                    .and_then(|end| b.get(off..end))
                    .ok_or_else(|| malformed("a JSON key"))?;
                let k = quote(key);
                self.spend(k.len().saturating_add(1))?;
                keys.push(k);
            }
        }
        let mut vals = Vec::with_capacity(count);
        for i in 0..count {
            let at = head.saturating_add(i.saturating_mul(val_entry));
            let vt = *b.get(at).ok_or_else(bad)?;
            let inline_at = at.saturating_add(1);
            let inline = b
                .get(inline_at..inline_at.saturating_add(w))
                .ok_or_else(bad)?;
            let inlined = matches!(vt, JSON_LITERAL | JSON_INT16 | JSON_UINT16)
                || large && matches!(vt, JSON_INT32 | JSON_UINT32);
            let v = if inlined {
                self.value(vt, inline, depth.saturating_add(1))?
            } else {
                let off = size(le_uint(inline));
                let Some(rest) = b.get(off..).filter(|r| !r.is_empty()) else {
                    return Err(malformed("a JSON value's offset"));
                };
                self.value(vt, rest, depth.saturating_add(1))?
            };
            vals.push(v);
        }
        Ok(if obj {
            JNode::Object(keys, vals)
        } else {
            JNode::Array(vals)
        })
    }
}

/// A length, seven bits a byte, the lowest first, then as many bytes.
fn json_var_string(b: &[u8]) -> Option<&[u8]> {
    let mut n = 0u64;
    for (i, &c) in b.iter().enumerate().take(5) {
        n |= u64::from(c & 0x7f)
            .checked_shl(7u32.saturating_mul(u32::try_from(i).unwrap_or(u32::MAX)))
            .unwrap_or(0);
        if c & 0x80 == 0 {
            let rest = b.get(i.checked_add(1)?..)?;
            return rest.get(..size(n));
        }
    }
    None
}

/// The text of an opaque JSON value of MySQL type `t`: a DECIMAL as its number, a date or time
/// as a string as MySQL writes it, anything else as `"base64:type<t>:<base64>"`.
fn opaque(t: u8, data: &[u8]) -> Result<String, Error> {
    match t {
        TYPE_NEWDECIMAL => {
            let [p, s] = first::<2>(data).ok_or_else(|| malformed("a JSON decimal"))?;
            let mut r = Rd::new(data.get(2..).unwrap_or_default());
            decode_decimal(&mut r, p, s)
        }
        TYPE_DATE | TYPE_DATETIME | TYPE_TIMESTAMP | TYPE_TIME => {
            let v = first::<8>(data)
                .map(i64::from_le_bytes)
                .ok_or_else(|| malformed("a JSON date or time"))?;
            let neg = v < 0;
            let v = v.unsigned_abs();
            let us = v % (1 << 24);
            let x = v >> 24;
            if t == TYPE_TIME {
                return Ok(quote(
                    format_time(neg, (x >> 12) % (1 << 10), (x >> 6) % 64, x % 64, us, 6)
                        .as_bytes(),
                ));
            }
            let (ymd, hms) = (x >> 17, x % (1 << 17));
            let ym = ymd >> 5;
            let mut s = format!("{:04}-{:02}-{:02}", ym / 13, ym % 13, ymd % 32);
            if t != TYPE_DATE {
                s.push_str(&format!(
                    " {:02}:{:02}:{:02}.{us:06}",
                    hms >> 12,
                    (hms >> 6) % 64,
                    hms % 64
                ));
            }
            Ok(quote(s.as_bytes()))
        }
        _ => Ok(quote(
            format!(
                "base64:type{t}:{}",
                akio_crypto::base64::STANDARD.encode(data)
            )
            .as_bytes(),
        )),
    }
}

/// `s` as a JSON string; bytes that are not UTF-8 become U+FFFD, one for each, as Go's
/// `utf8.DecodeRune` reads them.
pub(crate) fn quote(mut s: &[u8]) -> String {
    let mut b = String::with_capacity(s.len().saturating_add(2));
    b.push('"');
    while !s.is_empty() {
        let (valid, skip) = match std::str::from_utf8(s) {
            Ok(v) => (v, s.len()),
            Err(e) => {
                let (v, _) = s.split_at(e.valid_up_to());
                (
                    std::str::from_utf8(v).unwrap_or_default(),
                    e.valid_up_to().saturating_add(1),
                )
            }
        };
        for c in valid.chars() {
            match c {
                '"' => b.push_str("\\\""),
                '\\' => b.push_str("\\\\"),
                '\n' => b.push_str("\\n"),
                '\r' => b.push_str("\\r"),
                '\t' => b.push_str("\\t"),
                '\u{8}' => b.push_str("\\b"),
                '\u{c}' => b.push_str("\\f"),
                c if c < ' ' => b.push_str(&format!("\\u{:04x}", u32::from(c))),
                c => b.push(c),
            }
        }
        if skip > valid.len() {
            b.push('\u{fffd}');
        }
        s = s.get(skip..).unwrap_or_default();
    }
    b.push('"');
    b
}

impl JNode {
    /// The node's JSON text, as MySQL writes it.
    pub(crate) fn to_text(&self) -> String {
        let mut b = String::new();
        self.write(&mut b);
        b
    }

    fn write(&self, b: &mut String) {
        match self {
            JNode::Object(keys, vals) => {
                b.push('{');
                for (i, (k, v)) in keys.iter().zip(vals).enumerate() {
                    if i > 0 {
                        b.push_str(", ");
                    }
                    b.push_str(k);
                    b.push_str(": ");
                    v.write(b);
                }
                b.push('}');
            }
            JNode::Array(vals) => {
                b.push('[');
                for (i, v) in vals.iter().enumerate() {
                    if i > 0 {
                        b.push_str(", ");
                    }
                    v.write(b);
                }
                b.push(']');
            }
            JNode::Scalar(s) => b.push_str(s),
        }
    }

    /// The position of leg `l` in the node, `None` if none.
    fn find(&self, l: &PathLeg) -> Option<usize> {
        match (self, l) {
            (JNode::Object(keys, _), PathLeg::Key(k)) => keys.iter().position(|x| x == k),
            (JNode::Array(vals), PathLeg::Index(i)) if *i < vals.len() => Some(*i),
            _ => None,
        }
    }

    fn child_mut(&mut self, i: usize) -> Option<&mut JNode> {
        match self {
            JNode::Object(_, vals) | JNode::Array(vals) => vals.get_mut(i),
            JNode::Scalar(_) => None,
        }
    }
}

// Partial JSON updates (binlog_row_value_options=PARTIAL_JSON): the after value of a JSON column
// is a list of changes to the before value, each an operation, a path and (but for a removal) a
// binary value.
pub(crate) const JSON_DIFF_REPLACE: u8 = 0;
pub(crate) const JSON_DIFF_INSERT: u8 = 1;
pub(crate) const JSON_DIFF_REMOVE: u8 = 2;

/// A step of a JSON path: a member's key (quoted, as the document's keys are kept) or an
/// array's index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PathLeg {
    Key(String),
    Index(usize),
}

/// A path as MySQL writes a partial update's: `$`, then `.key`, `."quoted key"` or `[n]` legs.
pub(crate) fn parse_path(path: &[u8]) -> Result<Vec<PathLeg>, Error> {
    let bad = |what: &str| malformed(format!("{what} {}", String::from_utf8_lossy(path)));
    let Some(mut s) = path.strip_prefix(b"$") else {
        return Err(bad("JSON path"));
    };
    let mut legs = Vec::new();
    while let Some((&c, rest)) = s.split_first() {
        match c {
            b'.' => {
                s = rest;
                let key;
                if s.first() == Some(&b'"') {
                    let mut end = 1usize;
                    while let Some(&c) = s.get(end) {
                        if c == b'"' {
                            break;
                        }
                        if c == b'\\' {
                            end = end.saturating_add(1);
                        }
                        end = end.saturating_add(1);
                    }
                    let lit = s
                        .get(..end.saturating_add(1))
                        .filter(|_| end < s.len())
                        .ok_or_else(|| bad("JSON path's key"))?;
                    key = go_unquote(lit).ok_or_else(|| bad("JSON path's key"))?;
                    s = s.get(end.saturating_add(1)..).unwrap_or_default();
                } else {
                    let end = s
                        .iter()
                        .position(|c| *c == b'.' || *c == b'[')
                        .unwrap_or(s.len());
                    let (k, rest) = s.split_at(end);
                    key = k.to_vec();
                    s = rest;
                }
                legs.push(PathLeg::Key(quote(&key)));
            }
            b'[' => {
                let end = s
                    .iter()
                    .position(|c| *c == b']')
                    .ok_or_else(|| bad("JSON path's index"))?;
                let inner = s.get(1..end).unwrap_or_default();
                let n = std::str::from_utf8(inner)
                    .ok()
                    .and_then(|t| t.trim().parse::<i64>().ok())
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| bad("JSON path's index"))?;
                legs.push(PathLeg::Index(n));
                s = s.get(end.saturating_add(1)..).unwrap_or_default();
            }
            _ => return Err(bad("JSON path at")),
        }
    }
    Ok(legs)
}

/// A Go double-quoted string literal's bytes, as `strconv.Unquote` reads it; `None` when it is
/// not one.
fn go_unquote(lit: &[u8]) -> Option<Vec<u8>> {
    let inner = lit.strip_prefix(b"\"")?.strip_suffix(b"\"")?;
    let mut out = Vec::with_capacity(inner.len());
    let mut i = inner.iter().copied().peekable();
    let hex = |i: &mut std::iter::Peekable<std::iter::Copied<std::slice::Iter<'_, u8>>>,
               n: usize|
     -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let d = char::from(i.next()?).to_digit(16)?;
            v = v.checked_mul(16)?.checked_add(d)?;
        }
        Some(v)
    };
    while let Some(c) = i.next() {
        match c {
            b'"' | b'\n' => return None,
            b'\\' => match i.next()? {
                b'a' => out.push(7),
                b'b' => out.push(8),
                b'f' => out.push(12),
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'v' => out.push(11),
                b'\\' => out.push(b'\\'),
                b'"' => out.push(b'"'),
                b'x' => out.push(u8::try_from(hex(&mut i, 2)?).ok()?),
                b'u' => push_char(&mut out, hex(&mut i, 4)?)?,
                b'U' => push_char(&mut out, hex(&mut i, 8)?)?,
                d @ b'0'..=b'7' => {
                    let mut v = u32::from(d.saturating_sub(b'0'));
                    for _ in 0..2 {
                        let d = char::from(i.next()?).to_digit(8)?;
                        v = v.checked_mul(8)?.checked_add(d)?;
                    }
                    out.push(u8::try_from(v).ok()?);
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    Some(out)
}

fn push_char(out: &mut Vec<u8>, v: u32) -> Option<()> {
    let c = char::from_u32(v)?;
    let mut buf = [0u8; 4];
    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    Some(())
}

/// Applies one change to `doc` and returns the document after it.
pub(crate) fn apply_diff(
    mut doc: JNode,
    op: u8,
    path: &[u8],
    v: Option<JNode>,
) -> Result<JNode, Error> {
    let p = || String::from_utf8_lossy(path).into_owned();
    let legs = parse_path(path)?;
    let Some((last, parents)) = legs.split_last() else {
        return match (op, v) {
            (JSON_DIFF_REPLACE, Some(v)) => Ok(v),
            _ => Err(malformed("a JSON update of the whole document")),
        };
    };
    let mut parent = &mut doc;
    for l in parents {
        let i = parent
            .find(l)
            .ok_or_else(|| malformed(format!("JSON path {} not in the document", p())))?;
        parent = parent
            .child_mut(i)
            .ok_or_else(|| malformed(format!("JSON path {} not in the document", p())))?;
    }
    let i = parent.find(last);
    let fail = || malformed(format!("JSON update {op} of {}", p()));
    match (op, i, parent, last, v) {
        (JSON_DIFF_REMOVE, Some(i), JNode::Object(keys, vals), _, _) => {
            if i < vals.len() && i < keys.len() {
                vals.remove(i);
                keys.remove(i);
            }
        }
        (JSON_DIFF_REMOVE, Some(i), JNode::Array(vals), _, _) => {
            if i < vals.len() {
                vals.remove(i);
            }
        }
        (JSON_DIFF_REPLACE, Some(i), parent, _, Some(v)) => {
            let slot = parent.child_mut(i).ok_or_else(fail)?;
            *slot = v;
        }
        (JSON_DIFF_INSERT, None, JNode::Object(keys, vals), PathLeg::Key(k), Some(v)) => {
            // Keys are kept in the binary form's order, by length, then by bytes.
            let at = keys
                .iter()
                .position(|x| x.len() > k.len() || x.len() == k.len() && x > k)
                .unwrap_or(keys.len());
            keys.insert(at, k.clone());
            vals.insert(at.min(vals.len()), v);
        }
        (JSON_DIFF_INSERT, _, JNode::Array(vals), PathLeg::Index(n), Some(v)) => {
            vals.insert((*n).min(vals.len()), v);
        }
        _ => return Err(fail()),
    }
    Ok(doc)
}
