//! A JSON value written as the BSON value it holds (fit's `appendJSON`): an object a document,
//! an array an array; an integer an int64, or a decimal128 past its range when 34 digits hold
//! it; another number a double.

use super::bson::{MAX_DEPTH, TYPE_ARRAY, TYPE_DOCUMENT};
use super::decimal128::Decimal128;
use super::encode::{Bson, append_elem, append_key, end_document, itoa};
use super::errors::{Error, other};

/// Appends the JSON document `doc` as the element `key`, at `depth`.
pub(crate) fn append_json(
    dst: &mut Vec<u8>,
    key: &str,
    doc: &str,
    depth: usize,
) -> Result<(), Error> {
    let mut p = Parser {
        b: doc.as_bytes(),
        i: 0,
    };
    p.value(dst, key, depth)
        .map_err(|e| other(format!("a JSON value: {e}")))?;
    p.ws();
    if p.i < p.b.len() {
        return Err(other("a JSON value: more after it"));
    }
    Ok(())
}

/// The message of an error of the writer.
fn msg(e: Error) -> String {
    match e {
        Error::Other(m) | Error::Malformed(m) => m,
        e => e.to_string(),
    }
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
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

    fn expect(&mut self, c: u8) -> Result<(), String> {
        self.ws();
        match self.peek() {
            Some(x) if x == c => {
                self.bump();
                Ok(())
            }
            Some(x) => Err(format!(
                "invalid character {:?} at offset {}, wanting {:?}",
                char::from(x),
                self.i,
                char::from(c)
            )),
            None => Err("unexpected end of JSON input".to_owned()),
        }
    }

    fn value(&mut self, dst: &mut Vec<u8>, key: &str, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err(format!("nested deeper than {MAX_DEPTH}"));
        }
        self.ws();
        match self.peek() {
            Some(b'{') => {
                self.bump();
                append_key(dst, TYPE_DOCUMENT, key).map_err(msg)?;
                let start = dst.len();
                dst.extend_from_slice(&[0; 4]);
                self.ws();
                if self.peek() == Some(b'}') {
                    self.bump();
                } else {
                    loop {
                        self.ws();
                        if self.peek() != Some(b'"') {
                            return Err(format!("an object's key at offset {}", self.i));
                        }
                        let k = self.string()?;
                        self.expect(b':')?;
                        self.value(dst, &k, depth.saturating_add(1))?;
                        self.ws();
                        match self.peek() {
                            Some(b',') => self.bump(),
                            Some(b'}') => {
                                self.bump();
                                break;
                            }
                            _ => return Err(format!("an object cut at offset {}", self.i)),
                        }
                    }
                }
                end_document(dst, start).map_err(msg)
            }
            Some(b'[') => {
                self.bump();
                append_key(dst, TYPE_ARRAY, key).map_err(msg)?;
                let start = dst.len();
                dst.extend_from_slice(&[0; 4]);
                self.ws();
                if self.peek() == Some(b']') {
                    self.bump();
                } else {
                    let mut n = 0usize;
                    loop {
                        self.value(dst, &itoa(n), depth.saturating_add(1))?;
                        n = n.saturating_add(1);
                        self.ws();
                        match self.peek() {
                            Some(b',') => self.bump(),
                            Some(b']') => {
                                self.bump();
                                break;
                            }
                            _ => return Err(format!("an array cut at offset {}", self.i)),
                        }
                    }
                }
                end_document(dst, start).map_err(msg)
            }
            Some(b'"') => {
                let s = self.string()?;
                append_elem(dst, key, &Bson::String(s)).map_err(msg)
            }
            Some(b't') => self.literal(dst, key, "true", Bson::Bool(true)),
            Some(b'f') => self.literal(dst, key, "false", Bson::Bool(false)),
            Some(b'n') => self.literal(dst, key, "null", Bson::Null),
            Some(b'-' | b'0'..=b'9') => {
                let n = self.number()?;
                append_elem(dst, key, &n).map_err(msg)
            }
            Some(c) => Err(format!(
                "invalid character {:?} at offset {}",
                char::from(c),
                self.i
            )),
            None => Err("unexpected end of JSON input".to_owned()),
        }
    }

    fn literal(&mut self, dst: &mut Vec<u8>, key: &str, word: &str, v: Bson) -> Result<(), String> {
        let end = self.i.saturating_add(word.len());
        if self.b.get(self.i..end) != Some(word.as_bytes()) {
            return Err(format!("invalid literal at offset {}", self.i));
        }
        self.i = end;
        append_elem(dst, key, &v).map_err(msg)
    }

    fn digits(&mut self) -> usize {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.bump();
        }
        self.i.saturating_sub(start)
    }

    fn number(&mut self) -> Result<Bson, String> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.bump();
        }
        match self.peek() {
            Some(b'0') => self.bump(),
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return Err(format!("a number at offset {start}")),
        }
        if self.peek() == Some(b'.') {
            self.bump();
            if self.digits() == 0 {
                return Err(format!("a number's fraction at offset {}", self.i));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.bump();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.bump();
            }
            if self.digits() == 0 {
                return Err(format!("a number's exponent at offset {}", self.i));
            }
        }
        let s = std::str::from_utf8(self.b.get(start..self.i).unwrap_or_default())
            .map_err(|e| e.to_string())?;
        if let Ok(i) = s.parse::<i64>() {
            return Ok(Bson::Int64(i));
        }
        if !s.contains(['.', 'e', 'E'])
            && let Ok(d) = Decimal128::parse(s)
        {
            return Ok(Bson::Decimal128(d));
        }
        // Past a double's range is an infinity, as Go's decoder gives it.
        s.parse::<f64>()
            .map(Bson::Double)
            .map_err(|e| format!("a number {s}: {e}"))
    }

    fn hex4(&mut self) -> Option<u32> {
        let end = self.i.saturating_add(4);
        let h = std::str::from_utf8(self.b.get(self.i..end)?).ok()?;
        if !h.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(h, 16).ok()?;
        self.i = end;
        Some(v)
    }

    /// Reads a string whose opening quote is next.
    fn string(&mut self) -> Result<String, String> {
        self.bump();
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return Err("a string cut".to_owned());
            };
            self.bump();
            match c {
                b'"' => break,
                b'\\' => {
                    let Some(e) = self.peek() else {
                        return Err("a string cut".to_owned());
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
                        b'u' => self.unicode()?,
                        _ => return Err(format!("an escape at offset {}", self.i)),
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                0..0x20 => return Err(format!("a control character at offset {}", self.i)),
                _ => out.push(c),
            }
        }
        String::from_utf8(out).map_err(|e| e.to_string())
    }

    /// Reads the rest of a `\u` escape, a surrogate pair's second half too; a lone surrogate
    /// is U+FFFD, as Go's decoder reads it.
    // The halves are within their ranges: the sum is below 0x110000.
    #[allow(clippy::arithmetic_side_effects)]
    fn unicode(&mut self) -> Result<char, String> {
        let at = self.i;
        let hi = self
            .hex4()
            .ok_or_else(|| format!("a \\u escape at offset {at}"))?;
        if (0xD800..0xDC00).contains(&hi) {
            let save = self.i;
            if self.b.get(self.i..self.i.saturating_add(2)) == Some(b"\\u") {
                self.i = self.i.saturating_add(2);
                if let Some(lo) = self.hex4()
                    && (0xDC00..0xE000).contains(&lo)
                {
                    let c = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                    return Ok(char::from_u32(c).unwrap_or('\u{FFFD}'));
                }
            }
            self.i = save;
            return Ok('\u{FFFD}');
        }
        Ok(char::from_u32(hi).unwrap_or('\u{FFFD}'))
    }
}
