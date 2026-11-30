//! Protocol buffers by hand (fit's `proto.go`): Pulsar's commands are protocol buffers
//! (`PulsarApi.proto`), and the few fields the client sends and reads are written and read here,
//! with no code generated.

use super::errors::{Error, Kind};

/// The wire types used.
pub(crate) const WIRE_VARINT: u8 = 0;
pub(crate) const WIRE_64: u8 = 1;
pub(crate) const WIRE_BYTES: u8 = 2;
pub(crate) const WIRE_32: u8 = 5;

/// Appends `v` as a varint.
pub(crate) fn put_uvarint(b: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        b.push(u8::try_from(v & 0x7f).unwrap_or(0) | 0x80);
        v >>= 7;
    }
    b.push(u8::try_from(v).unwrap_or(0));
}

/// Reads a varint at the start of `b`: its value and its length, `None` when it is cut or longer
/// than 64 bits (Go's `binary.Uvarint`).
pub(crate) fn uvarint(b: &[u8]) -> Option<(u64, usize)> {
    let mut v: u64 = 0;
    for (i, &c) in b.iter().enumerate().take(10) {
        if i == 9 && c > 1 {
            return None;
        }
        let shift = u32::try_from(i).unwrap_or(0).saturating_mul(7);
        v |= u64::from(c & 0x7f).checked_shl(shift).unwrap_or(0);
        if c < 0x80 {
            return Some((v, i.saturating_add(1)));
        }
    }
    None
}

/// A protocol buffer being written, its fields appended in order.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Pb(pub(crate) Vec<u8>);

impl Pb {
    pub(crate) fn new() -> Pb {
        Pb(Vec::new())
    }

    #[must_use]
    pub(crate) fn tag(mut self, f: u32, wt: u8) -> Pb {
        put_uvarint(&mut self.0, u64::from(f) << 3 | u64::from(wt));
        self
    }

    /// A varint field: a uint32, uint64 or enum, or an int32 or int64 as its two's complement,
    /// as protobuf writes a negative one.
    #[must_use]
    pub(crate) fn uint(self, f: u32, v: u64) -> Pb {
        let mut p = self.tag(f, WIRE_VARINT);
        put_uvarint(&mut p.0, v);
        p
    }

    #[must_use]
    pub(crate) fn int(self, f: u32, v: i64) -> Pb {
        self.uint(f, u64::from_ne_bytes(v.to_ne_bytes()))
    }

    #[must_use]
    pub(crate) fn bool(self, f: u32, v: bool) -> Pb {
        self.uint(f, u64::from(v))
    }

    #[must_use]
    pub(crate) fn bytes(self, f: u32, v: &[u8]) -> Pb {
        let mut p = self.tag(f, WIRE_BYTES);
        put_uvarint(&mut p.0, u64::try_from(v.len()).unwrap_or(u64::MAX));
        p.0.extend_from_slice(v);
        p
    }

    #[must_use]
    pub(crate) fn str(self, f: u32, v: &str) -> Pb {
        self.bytes(f, v.as_bytes())
    }

    /// A field of an embedded message.
    #[must_use]
    pub(crate) fn msg(self, f: u32, m: &Pb) -> Pb {
        self.bytes(f, &m.0)
    }
}

/// Reads a protocol buffer's fields one after the other; the first malformed one ends it, and
/// [`check`](PbReader::check) says so.
#[derive(Debug)]
pub(crate) struct PbReader<'a> {
    b: &'a [u8],
    failed: bool,
    /// The wire type of the field last read.
    pub(crate) wt: u8,
}

impl<'a> PbReader<'a> {
    pub(crate) fn new(b: &'a [u8]) -> PbReader<'a> {
        PbReader {
            b,
            failed: false,
            wt: 0,
        }
    }

    /// The next field's number, `None` at the end or once it failed.
    pub(crate) fn field(&mut self) -> Option<u32> {
        if self.failed || self.b.is_empty() {
            return None;
        }
        let t = self.varint();
        let n = t >> 3;
        if self.failed || n == 0 || n > 1 << 29 {
            self.fail();
            return None;
        }
        self.wt = u8::try_from(t & 7).unwrap_or(7);
        u32::try_from(n).ok()
    }

    fn fail(&mut self) {
        self.failed = true;
        self.b = &[];
    }

    fn varint(&mut self) -> u64 {
        match uvarint(self.b) {
            Some((v, n)) => {
                self.b = self.b.get(n..).unwrap_or_default();
                v
            }
            None => {
                self.fail();
                0
            }
        }
    }

    /// A varint field's value.
    pub(crate) fn uint(&mut self) -> u64 {
        if self.wt != WIRE_VARINT {
            self.fail();
            return 0;
        }
        self.varint()
    }

    /// A varint field's value as an int64 (an int32 as protobuf writes a negative one).
    pub(crate) fn int(&mut self) -> i64 {
        i64::from_ne_bytes(self.uint().to_ne_bytes())
    }

    /// An int32 field's value: an int64's low 32 bits, as protobuf reads one.
    pub(crate) fn int32(&mut self) -> i32 {
        i32::from_ne_bytes(
            u32::try_from(self.uint() & 0xffff_ffff)
                .unwrap_or(0)
                .to_ne_bytes(),
        )
    }

    /// A length-delimited field's value.
    pub(crate) fn bytes(&mut self) -> &'a [u8] {
        if self.wt != WIRE_BYTES {
            self.fail();
            return &[];
        }
        let n = self.varint();
        let Some(v) = usize::try_from(n).ok().and_then(|n| self.b.get(..n)) else {
            self.fail();
            return &[];
        };
        self.b = self.b.get(v.len()..).unwrap_or_default();
        v
    }

    /// A string field's value; bytes that are not UTF-8 are replaced, as they are kept nowhere
    /// they would matter.
    pub(crate) fn str(&mut self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }

    /// Passes over a field the client does not read.
    pub(crate) fn skip(&mut self) {
        match self.wt {
            WIRE_VARINT => {
                self.varint();
            }
            WIRE_64 | WIRE_32 => {
                let n = if self.wt == WIRE_32 { 4 } else { 8 };
                match self.b.get(n..) {
                    Some(rest) => self.b = rest,
                    None => self.fail(),
                }
            }
            WIRE_BYTES => {
                self.bytes();
            }
            _ => self.fail(),
        }
    }

    /// Whether every field read was well formed.
    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.failed {
            Err(Error::new(
                Kind::Frame,
                "pulsar: a malformed protocol buffer",
            ))
        } else {
            Ok(())
        }
    }
}
