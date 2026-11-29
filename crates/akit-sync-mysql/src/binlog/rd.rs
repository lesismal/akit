//! The reader of an event's fields (fit's `rd`): a read past the end marks it bad and returns
//! zeros, so that a parser reads every field and checks once.

/// Reads the fields of an event, little-endian.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rd<'a> {
    /// What is left to read.
    pub(crate) b: &'a [u8],
    /// A read went past the end.
    pub(crate) bad: bool,
}

/// `n` as a `usize`; `usize::MAX`, which no read can take, when it does not fit.
pub(crate) fn size(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

impl<'a> Rd<'a> {
    pub(crate) fn new(b: &'a [u8]) -> Rd<'a> {
        Rd { b, bad: false }
    }

    fn fail(&mut self) {
        self.bad = true;
        self.b = &[];
    }

    /// The next `n` bytes; `None`, and the reader bad, when fewer are left.
    pub(crate) fn take_opt(&mut self, n: usize) -> Option<&'a [u8]> {
        match self.b.split_at_checked(n) {
            Some((v, rest)) => {
                self.b = rest;
                Some(v)
            }
            None => {
                self.fail();
                None
            }
        }
    }

    /// The next `n` bytes; none, and the reader bad, when fewer are left.
    pub(crate) fn take(&mut self, n: usize) -> &'a [u8] {
        self.take_opt(n).unwrap_or_default()
    }

    /// The next `N` bytes as an array; zeros when fewer are left.
    pub(crate) fn array<const N: usize>(&mut self) -> [u8; N] {
        self.take_opt(N)
            .and_then(|b| <[u8; N]>::try_from(b).ok())
            .unwrap_or([0; N])
    }

    pub(crate) fn u8(&mut self) -> u8 {
        let [c] = self.array::<1>();
        c
    }

    pub(crate) fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.array())
    }

    pub(crate) fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.array())
    }

    pub(crate) fn u56(&mut self) -> u64 {
        self.un(7)
    }

    pub(crate) fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.array())
    }

    /// An `n`-byte little-endian unsigned integer, `n` up to 8 (a longer one is bad).
    pub(crate) fn un(&mut self, n: usize) -> u64 {
        if n > 8 {
            self.fail();
            return 0;
        }
        le_uint(self.take(n))
    }

    /// A length-encoded integer, and whether it is the NULL marker, 0xfb.
    pub(crate) fn len_enc(&mut self) -> (u64, bool) {
        match self.u8() {
            0xfb => (0, true),
            0xfc => (u64::from(self.u16()), false),
            0xfd => (self.un(3), false),
            0xfe => (self.u64(), false),
            0xff => {
                self.fail();
                (0, false)
            }
            c => (u64::from(c), false),
        }
    }

    /// A length-encoded integer, as the optional metadata's.
    pub(crate) fn packed(&mut self) -> u64 {
        self.len_enc().0
    }

    /// A length-encoded string.
    pub(crate) fn len_enc_bytes(&mut self) -> &'a [u8] {
        let (n, _) = self.len_enc();
        self.take(size(n))
    }

    /// What is left, all of it.
    pub(crate) fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.b)
    }
}

/// `b`, at most 8 bytes, as a little-endian unsigned integer.
pub(crate) fn le_uint(b: &[u8]) -> u64 {
    let mut x = [0u8; 8];
    for (d, s) in x.iter_mut().zip(b) {
        *d = *s;
    }
    u64::from_le_bytes(x)
}

/// `b`, at most 8 bytes, as a big-endian unsigned integer.
pub(crate) fn be_uint(b: &[u8]) -> u64 {
    let mut x = [0u8; 8];
    let skip = 8usize.saturating_sub(b.len());
    for (d, s) in x.iter_mut().skip(skip).zip(b) {
        *d = *s;
    }
    u64::from_be_bytes(x)
}

/// `b` as text: a copy, its bytes that are not UTF-8 replaced.
pub(crate) fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}
