//! RESP, the protocol of Redis and Valkey, in its versions 2 and 3 (fit's `sync/redis/wire`):
//! commands encoded as arrays of bulk strings, and replies parsed from the bytes that have
//! arrived, within bounds, without waiting for more: [`parse`] says `None` while a reply is not
//! all there, so the connection's reader can wait and try again.

use std::borrow::Cow;

/// A reply.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// RESP3's null, or RESP2's null bulk string or array.
    Null,
    /// A simple string, as `+OK`.
    Simple(String),
    /// An error the server answered with (`-` or RESP3's blob error).
    Error(String),
    /// An integer.
    Int(i64),
    /// A bulk string (binary safe).
    Bulk(Vec<u8>),
    /// An array.
    Array(Vec<Reply>),
    /// A double: its text, and its value.
    Double(String, f64),
    /// A boolean.
    Bool(bool),
    /// A big number, as its text.
    BigNumber(String),
    /// A verbatim string, without its format.
    Verbatim(Vec<u8>),
    /// A map: its keys and values, one after the other.
    Map(Vec<Reply>),
    /// A set.
    Set(Vec<Reply>),
    /// A push (RESP3's out-of-band messages), which a pipeline drops.
    Push(Vec<Reply>),
}

impl Reply {
    /// The kind's name, for errors (fit's `Kind.String`).
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Reply::Null => "null",
            Reply::Simple(_) => "simple string",
            Reply::Error(_) => "error",
            Reply::Int(_) => "integer",
            Reply::Bulk(_) => "bulk string",
            Reply::Array(_) => "array",
            Reply::Double(..) => "double",
            Reply::Bool(_) => "boolean",
            Reply::BigNumber(_) => "big number",
            Reply::Verbatim(_) => "verbatim string",
            Reply::Map(_) => "map",
            Reply::Set(_) => "set",
            Reply::Push(_) => "push",
        }
    }

    /// The text of the kinds that have one: a string of any kind, an integer or a double.
    #[must_use]
    pub fn text(&self) -> Option<Cow<'_, [u8]>> {
        match self {
            Reply::Simple(s) | Reply::BigNumber(s) | Reply::Double(s, _) => {
                Some(Cow::Borrowed(s.as_bytes()))
            }
            Reply::Bulk(b) | Reply::Verbatim(b) => Some(Cow::Borrowed(b)),
            Reply::Int(n) => Some(Cow::Owned(n.to_string().into_bytes())),
            _ => None,
        }
    }

    /// [`text`](Reply::text) as a string, lossily.
    #[must_use]
    pub fn text_str(&self) -> Option<String> {
        self.text()
            .map(|t| String::from_utf8_lossy(&t).into_owned())
    }

    /// The elements of an array, a set or a push; none for the others.
    #[must_use]
    pub fn elems(&self) -> &[Reply] {
        match self {
            Reply::Array(e) | Reply::Set(e) | Reply::Push(e) | Reply::Map(e) => e,
            _ => &[],
        }
    }

    /// A map's keys and values one after the other: RESP3's map, or the even array RESP2 has for
    /// one.
    #[must_use]
    pub fn pairs(&self) -> Option<&[Reply]> {
        match self {
            Reply::Map(e) => Some(e),
            Reply::Array(e) if e.len() % 2 == 0 => Some(e),
            _ => None,
        }
    }

    /// The error the server answered with, when it is one.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        match self {
            Reply::Error(e) => Some(e),
            _ => None,
        }
    }
}

/// An error's code: its first word, as `ERR`, `WRONGTYPE` or `NOAUTH`.
#[must_use]
pub fn code(err: &str) -> &str {
    err.split_once(' ').map_or(err, |(c, _)| c)
}

/// What a reply may hold (fit's `Limits`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes of one string.
    pub max_bulk: usize,
    /// The most elements of one reply, its nested aggregates' counted too.
    pub max_elems: usize,
    /// The most bytes of one reply's strings, together.
    pub max_bytes: usize,
    /// How deep aggregates may nest.
    pub max_depth: usize,
}

/// fit's `DefaultMaxBulk`: 64 MiB.
pub const DEFAULT_MAX_BULK: usize = 64 << 20;
/// fit's `DefaultMaxElems`.
pub const DEFAULT_MAX_ELEMS: usize = 1 << 20;
/// fit's `DefaultMaxBytes`: 256 MiB.
pub const DEFAULT_MAX_BYTES: usize = 256 << 20;
/// fit's `DefaultMaxDepth`.
pub const DEFAULT_MAX_DEPTH: usize = 8;

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_bulk: DEFAULT_MAX_BULK,
            max_elems: DEFAULT_MAX_ELEMS,
            max_bytes: DEFAULT_MAX_BYTES,
            max_depth: DEFAULT_MAX_DEPTH,
        }
    }
}

/// Appends a command, an array of bulk strings, to `b`.
pub fn encode(b: &mut Vec<u8>, args: &[Vec<u8>]) {
    b.push(b'*');
    b.extend_from_slice(args.len().to_string().as_bytes());
    b.extend_from_slice(b"\r\n");
    for a in args {
        b.push(b'$');
        b.extend_from_slice(a.len().to_string().as_bytes());
        b.extend_from_slice(b"\r\n");
        b.extend_from_slice(a);
        b.extend_from_slice(b"\r\n");
    }
}

/// A reply at the start of `buf`, within `lim`: the reply and the bytes it took, `None` while it
/// is not all there.
///
/// # Errors
///
/// Bytes that are not RESP, or a reply past `lim`: the connection cannot be read on.
pub fn parse(buf: &[u8], lim: &Limits) -> Result<Option<(Reply, usize)>, String> {
    let mut p = Parser {
        buf,
        at: 0,
        elems: lim.max_elems,
        bytes: lim.max_bytes,
        lim,
    };
    match p.value(0)? {
        Some(v) => Ok(Some((v, p.at))),
        None => Ok(None),
    }
}

struct Parser<'a> {
    buf: &'a [u8],
    at: usize,
    elems: usize,
    bytes: usize,
    lim: &'a Limits,
}

/// The longest line read before its end: a length, a number or a simple string.
const MAX_LINE: usize = 64 << 10;

impl Parser<'_> {
    /// A line without its CRLF; `None` while it has not all arrived.
    fn line(&mut self) -> Result<Option<&[u8]>, String> {
        let rest = self.buf.get(self.at..).unwrap_or_default();
        let Some(nl) = rest.iter().position(|b| *b == b'\n') else {
            if rest.len() > MAX_LINE {
                return Err("redis: a reply's line is too long".to_owned());
            }
            return Ok(None);
        };
        if nl > MAX_LINE {
            return Err("redis: a reply's line is too long".to_owned());
        }
        let Some(l) = rest.get(..nl).and_then(|l| l.strip_suffix(b"\r")) else {
            return Err("redis: a reply that is not RESP".to_owned());
        };
        self.at = self.at.saturating_add(nl).saturating_add(1);
        Ok(Some(l))
    }

    fn value(&mut self, depth: usize) -> Result<Option<Reply>, String> {
        let Some(l) = self.line()? else {
            return Ok(None);
        };
        let Some((&kind, rest)) = l.split_first() else {
            return Err("redis: an empty line in a reply".to_owned());
        };
        let rest = rest.to_vec();
        let text = || String::from_utf8_lossy(&rest).into_owned();
        Ok(Some(match kind {
            b'+' => Reply::Simple(text()),
            b'-' => Reply::Error(text()),
            b':' => Reply::Int(
                text()
                    .parse()
                    .map_err(|_| format!("redis: an integer of {:?}", text()))?,
            ),
            b'_' => Reply::Null,
            b'#' => match rest.as_slice() {
                b"t" => Reply::Bool(true),
                b"f" => Reply::Bool(false),
                _ => return Err(format!("redis: a boolean of {:?}", text())),
            },
            b',' => {
                let s = text();
                let f = match s.as_str() {
                    "inf" | "+inf" => f64::INFINITY,
                    "-inf" => f64::NEG_INFINITY,
                    "nan" | "-nan" => f64::NAN,
                    _ => s.parse().map_err(|_| format!("redis: a double of {s:?}"))?,
                };
                Reply::Double(s, f)
            }
            b'(' => Reply::BigNumber(text()),
            b'$' | b'!' | b'=' => {
                let Some(n) = length(&rest)? else {
                    return Ok(Some(Reply::Null));
                };
                let Some(s) = self.bulk(n)? else {
                    return Ok(None);
                };
                match kind {
                    b'!' => Reply::Error(String::from_utf8_lossy(&s).into_owned()),
                    b'=' => match s.get(3) {
                        Some(b':') => Reply::Verbatim(s.get(4..).unwrap_or_default().to_vec()),
                        _ => {
                            return Err("redis: a verbatim string without its format".to_owned());
                        }
                    },
                    _ => Reply::Bulk(s),
                }
            }
            b'*' | b'~' | b'>' | b'%' | b'|' => {
                let Some(n) = length(&rest)? else {
                    return Ok(Some(Reply::Null));
                };
                if depth >= self.lim.max_depth {
                    return Err(format!(
                        "redis: a reply nested more than {} deep",
                        self.lim.max_depth
                    ));
                }
                let count = if matches!(kind, b'%' | b'|') {
                    n.saturating_mul(2)
                } else {
                    n
                };
                if count > self.elems {
                    return Err(format!(
                        "redis: a reply of more than {} elements",
                        self.lim.max_elems
                    ));
                }
                self.elems = self.elems.saturating_sub(count);
                let mut elems = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    match self.value(depth.saturating_add(1))? {
                        Some(v) => elems.push(v),
                        None => return Ok(None),
                    }
                }
                match kind {
                    b'~' => Reply::Set(elems),
                    b'>' => Reply::Push(elems),
                    b'%' => Reply::Map(elems),
                    // An attribute: what it says of the reply after it is dropped.
                    b'|' => return self.value(depth),
                    _ => Reply::Array(elems),
                }
            }
            k => return Err(format!("redis: a reply of type {:?}", char::from(k))),
        }))
    }

    /// A string of `n` bytes and its CRLF; `None` while it has not all arrived.
    fn bulk(&mut self, n: usize) -> Result<Option<Vec<u8>>, String> {
        if n > self.lim.max_bulk {
            return Err(format!(
                "redis: a string of {n} bytes, more than {}",
                self.lim.max_bulk
            ));
        }
        if n > self.bytes {
            return Err(format!(
                "redis: a reply of more than {} bytes",
                self.lim.max_bytes
            ));
        }
        self.bytes = self.bytes.saturating_sub(n);
        let end = self.at.saturating_add(n);
        let Some(tail) = self.buf.get(end..end.saturating_add(2)) else {
            return Ok(None);
        };
        if tail != b"\r\n" {
            return Err("redis: a string not followed by CRLF".to_owned());
        }
        let s = self.buf.get(self.at..end).unwrap_or_default().to_vec();
        self.at = end.saturating_add(2);
        Ok(Some(s))
    }
}

/// An aggregate's or a string's length; `None` is null (-1).
fn length(b: &[u8]) -> Result<Option<usize>, String> {
    let s = String::from_utf8_lossy(b);
    match s.parse::<i64>() {
        Ok(-1) => Ok(None),
        Ok(n) if n >= 0 => usize::try_from(n)
            .map(Some)
            .map_err(|_| format!("redis: a length of {s:?}")),
        _ => Err(format!("redis: a length of {s:?}")),
    }
}
