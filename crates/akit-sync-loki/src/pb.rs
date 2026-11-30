//! Protocol buffers' wire format appended by hand (fit's `sync/internal/pb`), for the log sinks
//! that send it (loki's push, otlp_logs' export) without generated code: varints, fixed numbers,
//! length-delimited bytes and nested messages, and a reader of the few answers they parse.

/// The wire type of a varint.
pub const VARINT: u8 = 0;
/// The wire type of a fixed 64-bit number.
pub const FIXED64: u8 = 1;
/// The wire type of length-delimited bytes.
pub const BYTES: u8 = 2;
/// The wire type of a fixed 32-bit number.
pub const FIXED32: u8 = 5;

/// Appends `v` as a varint.
pub fn varint(b: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        b.push(u8::try_from(v & 0x7f).unwrap_or(0) | 0x80);
        v >>= 7;
    }
    b.push(u8::try_from(v).unwrap_or(0));
}

/// The length of `v`'s varint.
#[must_use]
pub fn varint_len(v: u64) -> usize {
    let bits = 64usize.saturating_sub(usize::try_from((v | 1).leading_zeros()).unwrap_or(0));
    bits.saturating_add(6) / 7
}

/// Appends a field's tag.
pub fn tag(b: &mut Vec<u8>, field: u32, wire: u8) {
    varint(b, u64::from(field) << 3 | u64::from(wire));
}

/// Appends a varint field, nothing when `v` is 0.
pub fn uint(b: &mut Vec<u8>, field: u32, v: u64) {
    if v != 0 {
        tag(b, field, VARINT);
        varint(b, v);
    }
}

/// Appends an int64 field (a varint of its two's complement), nothing when `v` is 0.
pub fn int(b: &mut Vec<u8>, field: u32, v: i64) {
    uint(b, field, u64::from_ne_bytes(v.to_ne_bytes()));
}

/// Appends a fixed64 field, nothing when `v` is 0.
pub fn fixed64(b: &mut Vec<u8>, field: u32, v: u64) {
    if v != 0 {
        tag(b, field, FIXED64);
        b.extend_from_slice(&v.to_le_bytes());
    }
}

/// Appends a string field, nothing when `s` is empty.
pub fn string(b: &mut Vec<u8>, field: u32, s: &[u8]) {
    if !s.is_empty() {
        bytes(b, field, s);
    }
}

/// Appends a bytes field, even when `p` is empty (as a oneof's member is).
pub fn bytes(b: &mut Vec<u8>, field: u32, p: &[u8]) {
    tag(b, field, BYTES);
    varint(b, u64::try_from(p.len()).unwrap_or(u64::MAX));
    b.extend_from_slice(p);
}

/// Appends a nested message field, its body what `f` appends: a byte is kept for the length,
/// and the body moved up when its length takes more (fit's `AppendMessage`). An empty message is
/// kept, as a oneof's member is.
pub fn message<T>(b: &mut Vec<u8>, field: u32, f: impl FnOnce(&mut Vec<u8>) -> T) -> T {
    tag(b, field, BYTES);
    let at = b.len();
    b.push(0);
    let out = f(b);
    let n = b.len().saturating_sub(at).saturating_sub(1);
    let mut len = Vec::with_capacity(10);
    varint(&mut len, u64::try_from(n).unwrap_or(u64::MAX));
    if let [one] = len.as_slice() {
        if let Some(x) = b.get_mut(at) {
            *x = *one;
        }
        return out;
    }
    // The length takes more than its byte: the body moves up.
    b.splice(at..at.saturating_add(1), len);
    out
}

/// A field read: its number and wire type, and its varint (or fixed) value or its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field<'a> {
    /// The field's number.
    pub num: u64,
    /// Its wire type.
    pub wire: u8,
    /// A varint's or a fixed number's value.
    pub value: u64,
    /// Length-delimited bytes.
    pub bytes: &'a [u8],
}

fn read_varint(b: &[u8]) -> Option<(u64, &[u8])> {
    let mut v: u64 = 0;
    for (i, &c) in b.iter().enumerate().take(10) {
        let shift = u32::try_from(i).ok()?.checked_mul(7)?;
        v |= u64::from(c & 0x7f).checked_shl(shift)?;
        if c < 0x80 {
            return Some((v, b.get(i.checked_add(1)?..)?));
        }
    }
    None
}

/// Reads the field at the start of `b` and returns it and the rest; `None` when it is
/// malformed (fit's `pb.Next`).
#[must_use]
pub fn next(b: &[u8]) -> Option<(Field<'_>, &[u8])> {
    let (t, b) = read_varint(b)?;
    let mut f = Field {
        num: t >> 3,
        wire: u8::try_from(t & 7).ok()?,
        value: 0,
        bytes: &[],
    };
    let rest = match f.wire {
        VARINT => {
            let (v, rest) = read_varint(b)?;
            f.value = v;
            rest
        }
        FIXED64 => {
            let (x, rest) = b.split_first_chunk::<8>()?;
            f.value = u64::from_le_bytes(*x);
            rest
        }
        FIXED32 => {
            let (x, rest) = b.split_first_chunk::<4>()?;
            f.value = u64::from(u32::from_le_bytes(*x));
            rest
        }
        BYTES => {
            let (l, rest) = read_varint(b)?;
            let l = usize::try_from(l).ok()?;
            f.bytes = rest.get(..l)?;
            rest.get(l..)?
        }
        _ => return None,
    };
    Some((f, rest))
}

/// The fields of a message, in order; `None` when it is malformed.
#[must_use]
pub fn fields(mut b: &[u8]) -> Option<Vec<Field<'_>>> {
    let mut out = Vec::new();
    while !b.is_empty() {
        let (f, rest) = next(b)?;
        out.push(f);
        b = rest;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    #[test]
    fn varints() {
        for v in [0u64, 1, 127, 128, 300, 1 << 35, u64::MAX] {
            let mut b = Vec::new();
            varint(&mut b, v);
            assert_eq!(b.len(), varint_len(v), "{v}");
            assert_eq!(read_varint(&b), Some((v, &[][..])));
        }
        let mut b = Vec::new();
        int(&mut b, 1, -1);
        assert_eq!(b.len(), 11);
        assert!(next(&[0x80]).is_none());
        assert!(next(&[0x0a, 5, 1]).is_none());
        assert!(next(&[0x0b]).is_none());
        assert!(next(&[0x09, 1, 2]).is_none());
        assert!(read_varint(&[0xff; 11]).is_none());
    }

    #[test]
    fn messages_move_up() {
        for n in [0usize, 1, 127, 128, 20_000] {
            let mut b = vec![9];
            message(&mut b, 3, |b| b.extend(std::iter::repeat_n(7u8, n)));
            let (f, rest) = next(b.get(1..).unwrap()).unwrap();
            assert_eq!((f.num, f.wire, f.bytes.len()), (3, BYTES, n));
            assert!(rest.is_empty());
        }
        let mut b = Vec::new();
        fixed64(&mut b, 1, 5);
        string(&mut b, 2, b"");
        let fs = fields(&b).unwrap();
        assert_eq!((fs.len(), fs[0].value), (1, 5));
    }
}
