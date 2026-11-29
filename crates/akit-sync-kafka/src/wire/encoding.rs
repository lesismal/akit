//! Kafka's primitive types (fit's `encoding.go`): big-endian integers, strings and bytes behind
//! an int16 or int32 length (the non-flexible versions this client speaks), and the zig-zag
//! varints of record batches.

/// A response or a batch that ends before its fields do.
pub(crate) const SHORT: &str = "kafka: message too short";

/// Appends Kafka's types to a buffer.
#[derive(Debug, Default)]
pub(crate) struct Encoder {
    pub(crate) b: Vec<u8>,
}

impl Encoder {
    pub(crate) fn int8(&mut self, v: i8) {
        self.b.extend_from_slice(&v.to_be_bytes());
    }

    pub(crate) fn int16(&mut self, v: i16) {
        self.b.extend_from_slice(&v.to_be_bytes());
    }

    pub(crate) fn int32(&mut self, v: i32) {
        self.b.extend_from_slice(&v.to_be_bytes());
    }

    pub(crate) fn int64(&mut self, v: i64) {
        self.b.extend_from_slice(&v.to_be_bytes());
    }

    pub(crate) fn boolean(&mut self, v: bool) {
        self.b.push(u8::from(v));
    }

    /// A string behind an int16 length (cut at `i16::MAX`, which no name reaches).
    pub(crate) fn string(&mut self, s: &str) {
        let n = s.len().min(i16::MAX as usize);
        self.int16(i16::try_from(n).unwrap_or(i16::MAX));
        self.b
            .extend_from_slice(s.as_bytes().get(..n).unwrap_or_default());
    }

    /// -1 for `None`.
    pub(crate) fn nullable_string(&mut self, s: Option<&str>) {
        match s {
            Some(s) => self.string(s),
            None => self.int16(-1),
        }
    }

    /// Bytes behind an int32 length, -1 for `None`.
    pub(crate) fn bytes(&mut self, b: Option<&[u8]>) {
        match b {
            Some(b) => {
                self.int32(i32::try_from(b.len()).unwrap_or(i32::MAX));
                self.b.extend_from_slice(b);
            }
            None => self.int32(-1),
        }
    }

    /// A zig-zag varint, as Go's `binary.AppendVarint` writes it.
    pub(crate) fn varint(&mut self, v: i64) {
        // The zig-zag mapping: the sign in the lowest bit.
        #[allow(clippy::cast_sign_loss)]
        let mut u = ((v << 1) ^ (v >> 63)) as u64;
        while u >= 0x80 {
            self.b.push(u8::try_from(u & 0x7f).unwrap_or(0) | 0x80);
            u >>= 7;
        }
        self.b.push(u8::try_from(u).unwrap_or(0));
    }

    /// Bytes behind a varint length, -1 for `None`, as records have them.
    pub(crate) fn varbytes(&mut self, b: Option<&[u8]>) {
        match b {
            Some(b) => {
                self.varint(i64::try_from(b.len()).unwrap_or(i64::MAX));
                self.b.extend_from_slice(b);
            }
            None => self.varint(-1),
        }
    }
}

/// Reads what [`Encoder`] writes. The first error sticks: every later read returns zero values,
/// so a message is decoded field by field and checked once at its end.
#[derive(Debug)]
pub(crate) struct Decoder<'a> {
    pub(crate) b: &'a [u8],
    pub(crate) off: usize,
    pub(crate) err: Option<String>,
}

impl<'a> Decoder<'a> {
    pub(crate) fn new(b: &'a [u8]) -> Decoder<'a> {
        Decoder {
            b,
            off: 0,
            err: None,
        }
    }

    pub(crate) fn fail(&mut self, e: impl Into<String>) {
        if self.err.is_none() {
            self.err = Some(e.into());
        }
    }

    pub(crate) fn take(&mut self, n: usize) -> &'a [u8] {
        if self.err.is_some() {
            return &[];
        }
        let end = self.off.saturating_add(n);
        match self.b.get(self.off..end) {
            Some(s) => {
                self.off = end;
                s
            }
            None => {
                self.fail(SHORT);
                &[]
            }
        }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.b.len().saturating_sub(self.off)
    }

    fn fixed<const N: usize>(&mut self) -> [u8; N] {
        let mut a = [0u8; N];
        let s = self.take(N);
        if s.len() == N {
            a.copy_from_slice(s);
        }
        a
    }

    pub(crate) fn int8(&mut self) -> i8 {
        i8::from_be_bytes(self.fixed())
    }

    pub(crate) fn int16(&mut self) -> i16 {
        i16::from_be_bytes(self.fixed())
    }

    pub(crate) fn int32(&mut self) -> i32 {
        i32::from_be_bytes(self.fixed())
    }

    pub(crate) fn int64(&mut self) -> i64 {
        i64::from_be_bytes(self.fixed())
    }

    pub(crate) fn boolean(&mut self) -> bool {
        self.int8() != 0
    }

    pub(crate) fn string(&mut self) -> String {
        let n = self.int16();
        let Ok(n) = usize::try_from(n) else {
            return String::new();
        };
        String::from_utf8_lossy(self.take(n)).into_owned()
    }

    pub(crate) fn nullable_string(&mut self) -> Option<String> {
        let n = self.int16();
        let n = usize::try_from(n).ok()?;
        Some(String::from_utf8_lossy(self.take(n)).into_owned())
    }

    /// A slice of the message itself, `None` for -1.
    pub(crate) fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.int32();
        let n = usize::try_from(n).ok()?;
        Some(self.take(n))
    }

    /// An array's int32 count, bounded by what is left: no element is smaller than a byte, so a
    /// count past that is a corrupt message, not a reason to allocate.
    pub(crate) fn array_len(&mut self) -> usize {
        let n = self.int32();
        let Ok(n) = usize::try_from(n) else {
            return 0;
        };
        if n > self.remaining() {
            let left = self.remaining();
            self.fail(format!("kafka: array of {n} elements in {left} bytes"));
            return 0;
        }
        n
    }

    /// A zig-zag varint.
    pub(crate) fn varint(&mut self) -> i64 {
        if self.err.is_some() {
            return 0;
        }
        let mut u: u64 = 0;
        for i in 0..10u32 {
            let Some(&b) = self.b.get(self.off) else {
                self.fail(SHORT);
                return 0;
            };
            self.off = self.off.saturating_add(1);
            u |= u64::from(b & 0x7f) << i.saturating_mul(7);
            if b < 0x80 {
                if i == 9 && b > 1 {
                    break;
                }
                #[allow(clippy::cast_possible_wrap)]
                return ((u >> 1) as i64) ^ ((u & 1) as i64).wrapping_neg();
            }
        }
        self.fail(SHORT);
        0
    }

    /// A slice of the message behind a varint length, `None` for -1.
    pub(crate) fn varbytes(&mut self) -> Option<&'a [u8]> {
        let n = self.varint();
        if n < 0 {
            return None;
        }
        let Ok(n) = usize::try_from(n) else {
            self.fail(SHORT);
            return None;
        };
        if n > self.remaining() {
            self.fail(SHORT);
            return None;
        }
        Some(self.take(n))
    }

    /// The error, if any, as `what`'s.
    pub(crate) fn check(&self, what: &str) -> Result<(), String> {
        match &self.err {
            Some(e) => Err(format!("{what}: {e}")),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn round_trip() {
        let mut e = Encoder::default();
        e.int8(-3);
        e.int16(-300);
        e.int32(70000);
        e.int64(-1 << 40);
        e.boolean(true);
        e.string("ab");
        e.nullable_string(None);
        e.bytes(Some(b"xyz"));
        e.bytes(None);
        for v in [0, 1, -1, 63, -64, 64, 300, i64::MAX, i64::MIN] {
            e.varint(v);
        }
        e.varbytes(Some(b"q"));
        e.varbytes(None);
        let mut d = Decoder::new(&e.b);
        assert_eq!(d.int8(), -3);
        assert_eq!(d.int16(), -300);
        assert_eq!(d.int32(), 70000);
        assert_eq!(d.int64(), -1 << 40);
        assert!(d.boolean());
        assert_eq!(d.string(), "ab");
        assert_eq!(d.nullable_string(), None);
        assert_eq!(d.bytes(), Some(&b"xyz"[..]));
        assert_eq!(d.bytes(), None);
        for v in [0, 1, -1, 63, -64, 64, 300, i64::MAX, i64::MIN] {
            assert_eq!(d.varint(), v);
        }
        assert_eq!(d.varbytes(), Some(&b"q"[..]));
        assert_eq!(d.varbytes(), None);
        assert!(d.err.is_none());
        assert_eq!(d.remaining(), 0);
        // Go's varint of 300 is ac 04 zig-zagged: 600 = d8 04.
        let mut e = Encoder::default();
        e.varint(300);
        assert_eq!(e.b, [0xd8, 0x04]);
        // Short and oversized inputs stick their error.
        let mut d = Decoder::new(&[0, 0, 0, 9, 1]);
        assert_eq!(d.array_len(), 0);
        assert!(d.err.is_some());
        let mut d = Decoder::new(&[0x80; 11]);
        d.varint();
        assert!(d.err.is_some());
        let mut d = Decoder::new(&[0, 5, b'a']);
        d.string();
        assert!(d.check("x").is_err());
    }
}
