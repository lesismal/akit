//! The canonical JSON form of values and records (fit's `sync/json.go`), byte for byte as fit
//! writes it, so that a record, a dead letter or a checkpoint written by one is read by the other.
//!
//! null, true and false, strings and arrays are JSON's own; every other kind is an object of one
//! member named after the kind:
//!
//! ```text
//! {"int": -5}  {"uint": 5}  {"float": 1.5}  {"float": "NaN"}
//! {"decimal": "12.30"}  {"bytes": "<base64>"}
//! {"time": "2026-11-08T10:00:00.5+08:00"}  {"date": "2026-11-08"}
//! {"json": <the document, compacted>}  {"map": {"name": <value>, ...}}
//! ```
//!
//! A record is an object of its parts, those empty left out. A bare number is refused, since its
//! kind would be a guess. Strings are escaped as Go's `json.Marshal` escapes them (`<`, `>` and
//! `&` too), floats written as Go's `strconv.FormatFloat(f, 'g', -1, 64)`, times as Go's
//! `time.RFC3339Nano`.

use std::fmt::Write as _;

use akio_crypto::base64::STANDARD;

use crate::record::{Op, Record, Tx};
use crate::value::{Date, Field, KIND_NAMES, Time, Value};

/// How deep the JSON read may nest: bounds the reader's recursion on hostile input.
pub const MAX_DEPTH: usize = 512;

// ---- The writer.

/// Appends `s` as a JSON string, escaped as Go's `encoding/json` escapes it (fit's
/// `AppendJSONString`): `"`, `\`, the control characters, `<`, `>`, `&`, U+2028 and U+2029.
pub fn append_string(b: &mut String, s: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    b.push('"');
    for c in s.chars() {
        match c {
            '"' => b.push_str("\\\""),
            '\\' => b.push_str("\\\\"),
            '\n' => b.push_str("\\n"),
            '\r' => b.push_str("\\r"),
            '\t' => b.push_str("\\t"),
            '\u{8}' => b.push_str("\\b"),
            '\u{c}' => b.push_str("\\f"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                let _ = write!(b, "\\u{:04x}", u32::from(c));
            }
            c if u32::from(c) < 0x20 => {
                let n = u32::from(c);
                b.push_str("\\u00");
                for nibble in [n >> 4, n & 0xf] {
                    if let Some(h) = usize::try_from(nibble).ok().and_then(|i| HEX.get(i)) {
                        b.push(char::from(*h));
                    }
                }
            }
            c => b.push(c),
        }
    }
    b.push('"');
}

/// Appends `f` as Go's `strconv.AppendFloat(b, f, 'g', -1, 64)`: the shortest digits that read
/// back as `f`, with an exponent below 1e-4 and from 1e6 (`1e+06`, `1.5e-07`). `f` is finite.
pub fn append_float(b: &mut String, f: f64) {
    if f == 0.0 {
        b.push_str(if f.is_sign_negative() { "-0" } else { "0" });
        return;
    }
    // Rust's `{:e}` is the shortest round trip: `-1.25e-300`, `1e6`.
    let s = format!("{f:e}");
    let (neg, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.as_str()),
    };
    let (mant, exp) = s.split_once('e').unwrap_or((s, "0"));
    let exp: i64 = exp.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let nd = i64::try_from(digits.len()).unwrap_or(1);
    if neg {
        b.push('-');
    }
    if !(-4..6).contains(&exp) {
        let mut it = digits.chars();
        if let Some(c) = it.next() {
            b.push(c);
        }
        let rest: String = it.collect();
        if !rest.is_empty() {
            b.push('.');
            b.push_str(&rest);
        }
        b.push('e');
        b.push(if exp < 0 { '-' } else { '+' });
        let e = exp.unsigned_abs();
        if e < 10 {
            b.push('0');
        }
        let _ = write!(b, "{e}");
        return;
    }
    // %f with the digits' precision: dp digits before the point.
    let dp = exp.saturating_add(1);
    if dp <= 0 {
        b.push_str("0.");
        for _ in 0..dp.unsigned_abs() {
            b.push('0');
        }
        b.push_str(&digits);
        return;
    }
    let dpu = usize::try_from(dp).unwrap_or(0);
    if dp >= nd {
        b.push_str(&digits);
        for _ in 0..dp.saturating_sub(nd) {
            b.push('0');
        }
        return;
    }
    b.push_str(digits.get(..dpu).unwrap_or_default());
    b.push('.');
    b.push_str(digits.get(dpu..).unwrap_or_default());
}

/// Appends `t` as Go's `time.RFC3339Nano`: the fraction's trailing zeros dropped, `Z` in UTC.
pub(crate) fn append_time(b: &mut String, t: &Time) {
    let mut v = Vec::new();
    akit_observe::time::rfc3339_nano(&mut v, t.secs, t.nanos, t.offset);
    b.push_str(&String::from_utf8_lossy(&v));
}

fn append_date(b: &mut String, d: &Date) {
    let _ = write!(b, "{:04}-{:02}-{:02}", d.year, d.month, d.day);
}

impl Value {
    /// Appends the value's canonical JSON to `b`.
    ///
    /// # Errors
    ///
    /// A `json` value that is not JSON.
    pub fn append_json(&self, b: &mut String) -> Result<(), String> {
        match self {
            Value::Null => b.push_str("null"),
            Value::Bool(v) => b.push_str(if *v { "true" } else { "false" }),
            Value::String(s) => append_string(b, s),
            Value::Int(i) => {
                let _ = write!(b, "{{\"int\":{i}}}");
            }
            Value::Uint(u) => {
                let _ = write!(b, "{{\"uint\":{u}}}");
            }
            Value::Float(f) => {
                b.push_str("{\"float\":");
                if f.is_nan() {
                    b.push_str("\"NaN\"");
                } else if f.is_infinite() {
                    b.push_str(if *f > 0.0 { "\"+Inf\"" } else { "\"-Inf\"" });
                } else {
                    append_float(b, *f);
                }
                b.push('}');
            }
            Value::Decimal(s) => {
                b.push_str("{\"decimal\":");
                append_string(b, s);
                b.push('}');
            }
            Value::Bytes(v) => {
                b.push_str("{\"bytes\":\"");
                STANDARD.encode_to(v, b);
                b.push_str("\"}");
            }
            Value::Time(t) => {
                b.push_str("{\"time\":\"");
                append_time(b, t);
                b.push_str("\"}");
            }
            Value::Date(d) => {
                b.push_str("{\"date\":\"");
                append_date(b, d);
                b.push_str("\"}");
            }
            Value::Json(doc) => {
                b.push_str("{\"json\":");
                let c = compact(doc).map_err(|e| format!("a json value: {e}"))?;
                b.push_str(&c);
                b.push('}');
            }
            Value::Array(elems) => {
                b.push('[');
                for (i, e) in elems.iter().enumerate() {
                    if i > 0 {
                        b.push(',');
                    }
                    e.append_json(b)?;
                }
                b.push(']');
            }
            Value::Map(fields) => {
                b.push_str("{\"map\":{");
                for (i, f) in fields.iter().enumerate() {
                    if i > 0 {
                        b.push(',');
                    }
                    append_string(b, &f.name);
                    b.push(':');
                    f.value.append_json(b)?;
                }
                b.push_str("}}");
            }
        }
        Ok(())
    }

    /// The value's canonical JSON.
    ///
    /// # Errors
    ///
    /// A `json` value that is not JSON.
    pub fn to_json(&self) -> Result<String, String> {
        let mut b = String::new();
        self.append_json(&mut b)?;
        Ok(b)
    }

    /// Reads a value from its canonical JSON.
    ///
    /// # Errors
    ///
    /// What makes `data` not a value's canonical JSON.
    pub fn from_json(data: &str) -> Result<Value, String> {
        let n = parse(data)?;
        value(&n, data)
    }
}

impl Record {
    /// Appends the record's canonical JSON to `b`.
    ///
    /// # Errors
    ///
    /// A `json` value or a position that is not JSON.
    pub fn append_json(&self, b: &mut String) -> Result<(), String> {
        b.push('{');
        let mut first = true;
        let mut sep = |b: &mut String| {
            if !first {
                b.push(',');
            }
            first = false;
        };
        for (name, s) in [
            ("source", self.source.as_str()),
            ("namespace", self.namespace.as_str()),
            ("op", self.op.map_or("", Op::name)),
        ] {
            if !s.is_empty() {
                sep(b);
                append_string(b, name);
                b.push(':');
                append_string(b, s);
            }
        }
        for (name, v) in [
            ("key", &self.key),
            ("before", &self.before),
            ("after", &self.after),
        ] {
            if v.is_null() {
                continue;
            }
            sep(b);
            append_string(b, name);
            b.push(':');
            v.append_json(b).map_err(|e| format!("{name}: {e}"))?;
        }
        if let Some(t) = &self.commit_time {
            sep(b);
            b.push_str("\"commit_time\":\"");
            append_time(b, t);
            b.push('"');
        }
        if !self.tx_is_empty() {
            sep(b);
            b.push_str("\"tx\":{");
            let mut any = false;
            if !self.tx.id.is_empty() {
                b.push_str("\"id\":");
                append_string(b, &self.tx.id);
                any = true;
            }
            for (name, set) in [("first", self.tx.first), ("last", self.tx.last)] {
                if set {
                    if any {
                        b.push(',');
                    }
                    let _ = write!(b, "\"{name}\":true");
                    any = true;
                }
            }
            b.push('}');
        }
        if let Some(p) = self.position.as_deref().filter(|p| !p.is_empty()) {
            sep(b);
            b.push_str("\"position\":");
            b.push_str(&compact(p).map_err(|e| format!("position: {e}"))?);
        }
        b.push('}');
        Ok(())
    }

    /// The record's canonical JSON.
    ///
    /// # Errors
    ///
    /// A `json` value or a position that is not JSON.
    pub fn to_json(&self) -> Result<String, String> {
        let mut b = String::new();
        self.append_json(&mut b)?;
        Ok(b)
    }

    /// Reads a record from its canonical JSON.
    ///
    /// # Errors
    ///
    /// What makes `data` not a record's canonical JSON.
    pub fn from_json(data: &str) -> Result<Record, String> {
        let n = parse(data)?;
        record(&n, data)
    }
}

/// Appends `recs` to `b` as a JSON array of their canonical JSON (fit's `AppendBatchJSON`).
///
/// # Errors
///
/// A record that cannot be written, by its index.
pub fn append_batch(b: &mut String, recs: &[&Record]) -> Result<(), String> {
    b.push('[');
    for (i, r) in recs.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        r.append_json(b).map_err(|e| format!("record {i}: {e}"))?;
    }
    b.push(']');
    Ok(())
}

// ---- The reader: strict JSON (RFC 8259), keeping each value's span, a number's digits and an
// object's members in order, twice-given keys included.

#[derive(Debug)]
pub(crate) enum Kind {
    Null,
    Bool(bool),
    Num,
    Str(String),
    Arr(Vec<Node>),
    Obj(Vec<(String, Node)>),
}

#[derive(Debug)]
pub(crate) struct Node {
    pub(crate) kind: Kind,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

impl Node {
    pub(crate) fn raw<'a>(&self, src: &'a str) -> &'a str {
        src.get(self.start..self.end).unwrap_or_default()
    }

    fn what(&self, src: &str) -> String {
        match &self.kind {
            Kind::Arr(_) => "[".to_owned(),
            Kind::Obj(_) => "{".to_owned(),
            Kind::Str(s) => s.clone(),
            _ => self.raw(src).to_owned(),
        }
    }
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    depth: usize,
}

/// Parses `src` as one JSON value.
pub(crate) fn parse(src: &str) -> Result<Node, String> {
    let mut p = Parser {
        b: src.as_bytes(),
        i: 0,
        depth: 0,
    };
    p.ws();
    let n = p.value()?;
    p.ws();
    if p.i < p.b.len() {
        return Err("more after the value".to_owned());
    }
    Ok(n)
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn bump(&mut self) {
        self.i = self.i.saturating_add(1);
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.bump();
        }
    }

    fn err(&self, what: &str) -> String {
        format!("{what} at offset {}", self.i)
    }

    fn lit(&mut self, word: &[u8], k: Kind) -> Result<Kind, String> {
        let end = self.i.saturating_add(word.len());
        if self.b.get(self.i..end) == Some(word) {
            self.i = end;
            Ok(k)
        } else {
            Err(self.err("invalid character"))
        }
    }

    fn value(&mut self) -> Result<Node, String> {
        let start = self.i;
        let kind = match self.peek() {
            None => return Err("unexpected end of JSON input".to_owned()),
            Some(b'n') => self.lit(b"null", Kind::Null)?,
            Some(b't') => self.lit(b"true", Kind::Bool(true))?,
            Some(b'f') => self.lit(b"false", Kind::Bool(false))?,
            Some(b'"') => Kind::Str(self.string()?),
            Some(b'-' | b'0'..=b'9') => {
                self.number()?;
                Kind::Num
            }
            Some(b'[') => {
                self.enter()?;
                self.bump();
                let mut items = Vec::new();
                self.ws();
                if self.peek() == Some(b']') {
                    self.bump();
                } else {
                    loop {
                        self.ws();
                        items.push(self.value()?);
                        self.ws();
                        match self.peek() {
                            Some(b',') => self.bump(),
                            Some(b']') => {
                                self.bump();
                                break;
                            }
                            None => return Err("unexpected end of JSON input".to_owned()),
                            _ => return Err(self.err("invalid character after an array element")),
                        }
                    }
                }
                self.depth = self.depth.saturating_sub(1);
                Kind::Arr(items)
            }
            Some(b'{') => {
                self.enter()?;
                self.bump();
                let mut members = Vec::new();
                self.ws();
                if self.peek() == Some(b'}') {
                    self.bump();
                } else {
                    loop {
                        self.ws();
                        if self.peek() != Some(b'"') {
                            return Err(self.err("a name was expected"));
                        }
                        let key = self.string()?;
                        self.ws();
                        if self.peek() != Some(b':') {
                            return Err(self.err("':' was expected"));
                        }
                        self.bump();
                        self.ws();
                        members.push((key, self.value()?));
                        self.ws();
                        match self.peek() {
                            Some(b',') => self.bump(),
                            Some(b'}') => {
                                self.bump();
                                break;
                            }
                            None => return Err("unexpected end of JSON input".to_owned()),
                            _ => return Err(self.err("invalid character after an object member")),
                        }
                    }
                }
                self.depth = self.depth.saturating_sub(1);
                Kind::Obj(members)
            }
            Some(_) => return Err(self.err("invalid character")),
        };
        Ok(Node {
            kind,
            start,
            end: self.i,
        })
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth = self.depth.saturating_add(1);
        if self.depth > MAX_DEPTH {
            return Err(format!("nested deeper than {MAX_DEPTH}"));
        }
        Ok(())
    }

    fn digits(&mut self) -> usize {
        let start = self.i;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.bump();
        }
        self.i.saturating_sub(start)
    }

    fn number(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'-') {
            self.bump();
        }
        match self.peek() {
            Some(b'0') => self.bump(),
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return Err(self.err("invalid number")),
        }
        if self.peek() == Some(b'.') {
            self.bump();
            if self.digits() == 0 {
                return Err(self.err("invalid number"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.bump();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.bump();
            }
            if self.digits() == 0 {
                return Err(self.err("invalid number"));
            }
        }
        Ok(())
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let end = self.i.saturating_add(4);
        let h = self
            .b
            .get(self.i..end)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .ok_or_else(|| self.err("invalid \\u escape"))?;
        self.i = end;
        Ok(h)
    }

    /// A string, its escapes undone; a lone surrogate, or bytes not UTF-8, as U+FFFD, as Go
    /// reads them.
    fn string(&mut self) -> Result<String, String> {
        self.bump();
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return Err("unexpected end of JSON input".to_owned());
            };
            self.bump();
            match c {
                b'"' => break,
                b'\\' => {
                    let Some(e) = self.peek() else {
                        return Err("unexpected end of JSON input".to_owned());
                    };
                    self.bump();
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            if (0xd800..0xdc00).contains(&hi)
                                && self.b.get(self.i..self.i.saturating_add(2)) == Some(b"\\u")
                            {
                                let save = self.i;
                                self.i = self.i.saturating_add(2);
                                let lo = self.hex4()?;
                                if (0xdc00..0xe000).contains(&lo) {
                                    // Both halves are in their ranges: no overflow.
                                    #[allow(clippy::arithmetic_side_effects)]
                                    let c = 0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00);
                                    char::from_u32(c).unwrap_or('\u{fffd}')
                                } else {
                                    self.i = save;
                                    '\u{fffd}'
                                }
                            } else {
                                char::from_u32(hi).unwrap_or('\u{fffd}')
                            }
                        }
                        _ => return Err(self.err("invalid escape")),
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                c if c < 0x20 => return Err(self.err("a control character in a string")),
                c => out.push(c),
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
}

/// `doc`, JSON, compacted as Go's `json.Compact` does it: the space between tokens dropped,
/// strings and numbers as written.
///
/// # Errors
///
/// What makes `doc` not JSON.
pub fn compact(doc: &str) -> Result<String, String> {
    parse(doc)?;
    let mut out = String::with_capacity(doc.len());
    let mut in_str = false;
    let mut esc = false;
    for c in doc.chars() {
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
        } else if !matches!(c, ' ' | '\t' | '\n' | '\r') {
            out.push(c);
            in_str = c == '"';
        }
    }
    Ok(out)
}

/// `compact`, JSON compacted, as Go's `json.Marshal` writes a raw message: `<`, `>`, `&`,
/// U+2028 and U+2029 in its strings escaped.
pub(crate) fn escape_html(compact: &str) -> String {
    let mut out = String::with_capacity(compact.len());
    let mut in_str = false;
    let mut esc = false;
    for c in compact.chars() {
        if in_str && !esc && matches!(c, '<' | '>' | '&' | '\u{2028}' | '\u{2029}') {
            let _ = write!(out, "\\u{:04x}", u32::from(c));
            continue;
        }
        out.push(c);
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
        } else {
            in_str = c == '"';
        }
    }
    out
}

/// `compact`, JSON compacted, indented as Go's `json.Indent(dst, src, "", indent)` does it:
/// a line for each member and element, empty objects and arrays kept as `{}` and `[]`.
pub(crate) fn indent(compact: &str, step: &str) -> String {
    let mut out = String::with_capacity(compact.len().saturating_mul(2));
    let mut depth = 0usize;
    let mut need = false;
    let mut in_str = false;
    let mut esc = false;
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        for _ in 0..depth {
            out.push_str(step);
        }
    };
    for c in compact.chars() {
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        if need && c != '}' && c != ']' {
            need = false;
            depth = depth.saturating_add(1);
            newline(&mut out, depth);
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
            }
            '{' | '[' => {
                out.push(c);
                need = true;
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            '}' | ']' => {
                if need {
                    need = false;
                } else {
                    depth = depth.saturating_sub(1);
                    newline(&mut out, depth);
                }
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

// ---- The canonical form read.

fn value(n: &Node, src: &str) -> Result<Value, String> {
    match &n.kind {
        Kind::Null => Ok(Value::Null),
        Kind::Bool(b) => Ok(Value::Bool(*b)),
        Kind::Str(s) => Ok(Value::String(s.clone())),
        Kind::Num => {
            let t = n.raw(src);
            Err(format!(
                "the number {t} does not say its kind: write {{\"int\": {t}}}, {{\"uint\": {t}}} or {{\"float\": {t}}}"
            ))
        }
        Kind::Arr(items) => items
            .iter()
            .map(|e| value(e, src))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Kind::Obj(members) => {
            let mut it = members.iter();
            let Some((kind, v)) = it.next() else {
                return Err("} where a name was expected".to_owned());
            };
            let out = tagged(kind, v, src).map_err(|e| format!("{kind}: {e}"))?;
            if it.next().is_some() {
                return Err(format!("a {kind} value has more than one member"));
            }
            Ok(out)
        }
    }
}

fn tagged(kind: &str, n: &Node, src: &str) -> Result<Value, String> {
    if kind == "json" {
        return compact(n.raw(src)).map(Value::Json);
    }
    if kind == "map" {
        let Kind::Obj(members) = &n.kind else {
            return Err(format!("{} where {{ was expected", n.what(src)));
        };
        let mut fields: Vec<Field> = Vec::with_capacity(members.len());
        for (name, v) in members {
            if fields.iter().any(|f| f.name == *name) {
                return Err(format!("{name:?} is there twice"));
            }
            let v = value(v, src).map_err(|e| format!("{name}: {e}"))?;
            fields.push(Field::new(name.clone(), v));
        }
        return Ok(Value::Map(fields));
    }
    let raw = n.raw(src);
    let bad = || format!("{} is not a {kind}", n.what(src));
    match (kind, &n.kind) {
        ("int", Kind::Num) => raw.parse::<i64>().map(Value::Int).map_err(|_| {
            format!("strconv.ParseInt: parsing {raw:?}: invalid syntax or out of range")
        }),
        ("uint", Kind::Num) => raw.parse::<u64>().map(Value::Uint).map_err(|_| {
            format!("strconv.ParseUint: parsing {raw:?}: invalid syntax or out of range")
        }),
        ("float", Kind::Num) => match raw.parse::<f64>() {
            Ok(f) if f.is_finite() => Ok(Value::Float(f)),
            _ => Err(format!(
                "strconv.ParseFloat: parsing {raw:?}: value out of range"
            )),
        },
        ("float", Kind::Str(s)) => match s.as_str() {
            "NaN" => Ok(Value::Float(f64::NAN)),
            "+Inf" => Ok(Value::Float(f64::INFINITY)),
            "-Inf" => Ok(Value::Float(f64::NEG_INFINITY)),
            _ => Err(bad()),
        },
        ("decimal", Kind::Str(s)) => Ok(Value::Decimal(s.clone())),
        ("bytes", Kind::Str(s)) => STANDARD
            .decode(s)
            .map(Value::Bytes)
            .map_err(|_| format!("illegal base64 data in {s:?}")),
        ("time", Kind::Str(s)) => parse_time(s).map(Value::Time),
        ("date", Kind::Str(s)) => parse_date(s).map(Value::Date),
        _ if !KIND_NAMES.contains(&kind) => Err(format!("there is no kind {kind:?}")),
        _ => Err(bad()),
    }
}

fn num(s: &str, at: usize, len: usize) -> Option<u32> {
    let d = s.get(at..at.saturating_add(len))?;
    if !d.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    d.parse().ok()
}

fn days_in(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        _ => 28,
    }
}

fn ymd(s: &str) -> Option<(i64, u32, u32)> {
    if s.as_bytes().get(4) != Some(&b'-') || s.as_bytes().get(7) != Some(&b'-') {
        return None;
    }
    let (y, m, d) = (num(s, 0, 4)?, num(s, 5, 2)?, num(s, 8, 2)?);
    let y = i64::from(y);
    ((1..=12).contains(&m) && d >= 1 && d <= days_in(y, m)).then_some((y, m, d))
}

/// Parses `s` as Go's `time.Parse(time.RFC3339Nano, s)`: `2006-01-02T15:04:05.999999999Z07:00`.
/// The hours, minutes and seconds are checked to their ranges before any sum of them.
///
/// # Errors
///
/// What makes `s` not such a time.
#[allow(clippy::arithmetic_side_effects)]
pub fn parse_time(s: &str) -> Result<Time, String> {
    let bad = || format!("parsing time {s:?} as RFC 3339");
    let (y, mo, d) = ymd(s).ok_or_else(bad)?;
    if s.as_bytes().get(10) != Some(&b'T')
        || s.as_bytes().get(13) != Some(&b':')
        || s.as_bytes().get(16) != Some(&b':')
    {
        return Err(bad());
    }
    let (h, mi, sec) = (
        num(s, 11, 2).ok_or_else(bad)?,
        num(s, 14, 2).ok_or_else(bad)?,
        num(s, 17, 2).ok_or_else(bad)?,
    );
    if h > 23 || mi > 59 || sec > 59 {
        return Err(bad());
    }
    let mut rest = s.get(19..).ok_or_else(bad)?;
    let mut nanos = 0u32;
    if let Some(frac) = rest.strip_prefix('.') {
        let n = frac.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 || n > 9 {
            return Err(bad());
        }
        let digits = frac.get(..n).ok_or_else(bad)?;
        nanos = digits.parse::<u32>().map_err(|_| bad())?;
        for _ in n..9 {
            nanos = nanos.saturating_mul(10);
        }
        rest = frac.get(n..).ok_or_else(bad)?;
    }
    let offset: i32 = if rest == "Z" {
        0
    } else {
        let sign = match rest.as_bytes().first() {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => return Err(bad()),
        };
        if rest.len() != 6 || rest.as_bytes().get(3) != Some(&b':') {
            return Err(bad());
        }
        let (oh, om) = (
            num(rest, 1, 2).ok_or_else(bad)?,
            num(rest, 4, 2).ok_or_else(bad)?,
        );
        if oh > 24 || om > 59 {
            return Err(bad());
        }
        sign * i32::try_from(oh * 3600 + om * 60).map_err(|_| bad())?
    };
    let days = akit_observe::time::days_from_civil(y, mo, d);
    let local = days
        .saturating_mul(86_400)
        .saturating_add(i64::from(h * 3600 + mi * 60 + sec));
    Ok(Time {
        secs: local.saturating_sub(i64::from(offset)),
        nanos,
        offset,
    })
}

/// Parses `s` as Go's `time.Parse("2006-01-02", s)`.
pub(crate) fn parse_date(s: &str) -> Result<Date, String> {
    match ymd(s) {
        Some((year, month, day)) if s.len() == 10 => Ok(Date { year, month, day }),
        _ => Err(format!("parsing time {s:?} as \"2006-01-02\"")),
    }
}

fn str_of<'n>(n: &'n Node, name: &str) -> Result<&'n str, String> {
    match &n.kind {
        Kind::Str(s) => Ok(s),
        _ => Err(format!("{name}: not a string")),
    }
}

fn record(n: &Node, src: &str) -> Result<Record, String> {
    let Kind::Obj(members) = &n.kind else {
        return Err(format!("{} where {{ was expected", n.what(src)));
    };
    let mut out = Record::default();
    for (name, v) in members {
        match name.as_str() {
            "source" => out.source = str_of(v, name)?.to_owned(),
            "namespace" => out.namespace = str_of(v, name)?.to_owned(),
            "op" => {
                let s = str_of(v, name)?;
                out.op =
                    Some(Op::parse(s).ok_or_else(|| format!("op: {s:?} is not an operation"))?);
            }
            "commit_time" => {
                out.commit_time =
                    Some(parse_time(str_of(v, name)?).map_err(|e| format!("commit_time: {e}"))?);
            }
            "key" => out.key = value(v, src).map_err(|e| format!("key: {e}"))?,
            "before" => out.before = value(v, src).map_err(|e| format!("before: {e}"))?,
            "after" => out.after = value(v, src).map_err(|e| format!("after: {e}"))?,
            "tx" => out.tx = tx(v).map_err(|e| format!("tx: {e}"))?,
            "position" => out.position = Some(compact(v.raw(src))?),
            _ => return Err(format!("a record has no {name:?}")),
        }
    }
    Ok(out)
}

/// A record's `tx`, as Go's `json.Decoder.Decode` reads it into fit's struct: its names in any
/// case, other members ignored, null for none.
fn tx(n: &Node) -> Result<Tx, String> {
    let mut t = Tx::default();
    match &n.kind {
        Kind::Null => {}
        Kind::Obj(members) => {
            for (k, v) in members {
                match (k.to_ascii_lowercase().as_str(), &v.kind) {
                    (_, Kind::Null) => {}
                    ("id", Kind::Str(s)) => t.id.clone_from(s),
                    ("first", Kind::Bool(b)) => t.first = *b,
                    ("last", Kind::Bool(b)) => t.last = *b,
                    ("id" | "first" | "last", _) => {
                        return Err(format!("{k}: of the wrong type"));
                    }
                    _ => {}
                }
            }
        }
        _ => return Err("not an object".to_owned()),
    }
    Ok(t)
}

#[cfg(test)]
pub(crate) mod tests;
