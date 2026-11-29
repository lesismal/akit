//! Packets: a connection's reads, reassembled past one payload, and its writes, split at one;
//! the length-encoded integers and strings, and [`Rd`], which reads a packet's fields.

use std::io::{self, Read, Write};

use super::{Conn, Error, Transport};

/// The largest payload of one packet on the wire; a longer one is sent as packets of this size
/// followed by a shorter one, which may be empty.
pub(crate) const MAX_PAYLOAD: usize = (1 << 24) - 1;

/// The largest reassembly or write buffer a connection keeps between packets; a larger one,
/// grown for a large row or statement, is let go once it is done with.
pub(crate) const KEEP_BUFFER: usize = 1 << 20;

/// The size of a connection's read buffer: a packet that fits is handed out from it, without a
/// copy.
pub(crate) const READ_BUFFER: usize = 64 << 10;

/// Where a packet read is: in the read buffer, or in the reassembly buffer. Valid until the
/// next read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Loc {
    /// `rb[start..end]`.
    Read(usize, usize),
    /// `rbuf`.
    Rbuf,
}

/// An error of the transport as the connection's.
pub(crate) fn io_err(e: &io::Error) -> Error {
    if let Some(akit_sync_net::NetError::Stopped) = akit_sync_net::net_error(e) {
        return Error::Stopped;
    }
    match e.kind() {
        io::ErrorKind::TimedOut => Error::TimedOut,
        io::ErrorKind::UnexpectedEof => Error::UnexpectedEof,
        _ => Error::Io(e.to_string()),
    }
}

impl Transport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Transport::Plain(io) => io.read(buf),
            Transport::Tls(t) => t.read(buf),
            Transport::Gone => Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed")),
        }
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        match self {
            Transport::Plain(io) => io.write_all(buf),
            Transport::Tls(t) => t.write_all(buf),
            Transport::Gone => Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed")),
        }
    }
}

impl Conn {
    /// Makes sure `need` bytes, at most [`READ_BUFFER`], are in the read buffer; `Eof` when the
    /// stream ends with none of them there, `UnexpectedEof` with some.
    fn fill(&mut self, need: usize) -> Result<(), Error> {
        if self.rpos.saturating_add(need) > self.rb.len() {
            self.rb.copy_within(self.rpos..self.rend, 0);
            self.rend = self.rend.saturating_sub(self.rpos);
            self.rpos = 0;
        }
        let start = self.rend.saturating_sub(self.rpos);
        while self.rend.saturating_sub(self.rpos) < need {
            let Some(dst) = self.rb.get_mut(self.rend..) else {
                return Err(Error::Malformed("the read buffer".to_owned()));
            };
            match self.t.read(dst) {
                Ok(0) if self.rend.saturating_sub(self.rpos) == start && start == 0 => {
                    return Err(Error::Eof);
                }
                Ok(0) => return Err(Error::UnexpectedEof),
                Ok(n) => self.rend = self.rend.saturating_add(n),
                Err(e) => return Err(io_err(&e)),
            }
        }
        Ok(())
    }

    /// Appends `n` bytes of the stream to `dst`: those buffered first, then straight from the
    /// transport.
    fn read_into(&mut self, dst: &mut Vec<u8>, mut n: usize) -> Result<(), Error> {
        let have = self.rend.saturating_sub(self.rpos).min(n);
        if let Some(b) = self.rb.get(self.rpos..self.rpos.saturating_add(have)) {
            dst.extend_from_slice(b);
        }
        self.rpos = self.rpos.saturating_add(have);
        n = n.saturating_sub(have);
        let mut at = dst.len();
        dst.resize(at.saturating_add(n), 0);
        while n > 0 {
            let Some(buf) = dst.get_mut(at..) else {
                break;
            };
            match self.t.read(buf) {
                Ok(0) => return Err(Error::UnexpectedEof),
                Ok(k) => {
                    at = at.saturating_add(k);
                    n = n.saturating_sub(k);
                }
                Err(e) => return Err(io_err(&e)),
            }
        }
        Ok(())
    }

    /// Reads one logical packet, reassembling the packets of a long one. The bytes, at
    /// [`pkt`](Conn::pkt), are valid until the next read.
    pub(crate) fn read_packet(&mut self) -> Result<Loc, Error> {
        if self.rbuf.capacity() > KEEP_BUFFER {
            self.rbuf = Vec::new();
        }
        self.rbuf.clear();
        loop {
            self.fill(4)?;
            let h = self
                .rb
                .get(self.rpos..self.rpos.saturating_add(4))
                .unwrap_or(&[0; 4]);
            let (n, seq) = match *h {
                [a, b, c, s] => (
                    usize::from(a) | usize::from(b) << 8 | usize::from(c) << 16,
                    s,
                ),
                _ => (0, 0),
            };
            self.rpos = self.rpos.saturating_add(4);
            if seq != self.seq {
                return Err(Error::Malformed(format!(
                    "packet {seq}, expected {}",
                    self.seq
                )));
            }
            self.seq = self.seq.wrapping_add(1);
            let total = self.rbuf.len().saturating_add(n);
            if total > self.max_packet {
                return Err(Error::PacketTooLarge(format!(
                    "a packet of {total} bytes or more, past max_packet_size {}",
                    self.max_packet
                )));
            }
            // A whole packet that fits the read buffer is handed out from it.
            if self.rbuf.is_empty() && n < MAX_PAYLOAD && n <= self.rb.len() {
                self.fill(n).map_err(no_eof)?;
                let start = self.rpos;
                self.rpos = self.rpos.saturating_add(n);
                return Ok(Loc::Read(start, self.rpos));
            }
            let mut rbuf = std::mem::take(&mut self.rbuf);
            let r = self.read_into(&mut rbuf, n);
            self.rbuf = rbuf;
            r.map_err(no_eof)?;
            if n < MAX_PAYLOAD {
                return Ok(Loc::Rbuf);
            }
        }
    }

    /// The bytes of a packet read.
    pub(crate) fn pkt(&self, loc: Loc) -> &[u8] {
        match loc {
            Loc::Read(start, end) => self.rb.get(start..end).unwrap_or(&[]),
            Loc::Rbuf => &self.rbuf,
        }
    }

    /// Whether bytes past the last packet read are buffered.
    pub(crate) fn buffered(&self) -> bool {
        self.rend > self.rpos
    }

    /// A packet's buffer, four bytes for the header first, filled in by
    /// [`write_packet`](Conn::write_packet).
    pub(crate) fn start_packet(&mut self) -> Vec<u8> {
        let mut b = std::mem::take(&mut self.wbuf);
        b.clear();
        b.extend_from_slice(&[0; 4]);
        b
    }

    /// A command's packet: a new sequence and the command's byte.
    pub(crate) fn start_command(&mut self, cmd: u8) -> Vec<u8> {
        self.seq = 0;
        let mut b = self.start_packet();
        b.push(cmd);
        b
    }

    /// Writes `b`, made by [`start_packet`](Conn::start_packet), as one logical packet, split
    /// at [`MAX_PAYLOAD`]. The buffer is kept for the next unless it grew past
    /// [`KEEP_BUFFER`].
    pub(crate) fn write_packet(&mut self, mut b: Vec<u8>) -> Result<(), Error> {
        let payload = b.len().saturating_sub(4);
        let r = if payload < MAX_PAYLOAD {
            if let Some(h) = b.get_mut(..4) {
                put_header(h, payload, self.seq);
            }
            self.seq = self.seq.wrapping_add(1);
            self.raw_write(&b)
        } else {
            self.write_split(b.get(4..).unwrap_or(&[]))
        };
        if b.capacity() <= KEEP_BUFFER {
            self.wbuf = b;
        }
        r
    }

    fn write_split(&mut self, mut data: &[u8]) -> Result<(), Error> {
        loop {
            let n = data.len().min(MAX_PAYLOAD);
            let mut h = [0u8; 4];
            put_header(&mut h, n, self.seq);
            self.seq = self.seq.wrapping_add(1);
            self.raw_write(&h)?;
            let (now, rest) = data.split_at(n);
            self.raw_write(now)?;
            data = rest;
            if n < MAX_PAYLOAD {
                return Ok(());
            }
        }
    }

    fn raw_write(&mut self, b: &[u8]) -> Result<(), Error> {
        #[cfg(test)]
        if let Some(n) = self.fail_writes.as_mut() {
            if *n == 0 {
                return Err(Error::Io("fake: write refused".to_owned()));
            }
            *n = n.saturating_sub(1);
        }
        self.t.write_all(b).map_err(|e| io_err(&e))
    }
}

/// An end of the stream inside a packet is an unexpected one.
fn no_eof(e: Error) -> Error {
    match e {
        Error::Eof => Error::UnexpectedEof,
        e => e,
    }
}

/// Writes a packet's header: the payload's length, three bytes, and the sequence.
pub(crate) fn put_header(h: &mut [u8], n: usize, seq: u8) {
    let l = u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
    if let Some(h) = h.get_mut(..4) {
        h.copy_from_slice(&[l[0], l[1], l[2], seq]);
    }
}

/// Appends `n` as a length-encoded integer.
pub(crate) fn append_len_enc(b: &mut Vec<u8>, n: u64) {
    let l = n.to_le_bytes();
    if n < 251 {
        b.push(l[0]);
    } else if n < 1 << 16 {
        b.extend_from_slice(&[0xfc, l[0], l[1]]);
    } else if n < 1 << 24 {
        b.extend_from_slice(&[0xfd, l[0], l[1], l[2]]);
    } else {
        b.push(0xfe);
        b.extend_from_slice(&l);
    }
}

/// Appends `s` with its length before it.
pub(crate) fn append_len_enc_bytes(b: &mut Vec<u8>, s: &[u8]) {
    append_len_enc(b, u64::try_from(s.len()).unwrap_or(u64::MAX));
    b.extend_from_slice(s);
}

/// Reads the fields of a packet; a read past its end marks it bad and returns zeros.
#[derive(Debug)]
pub(crate) struct Rd<'a> {
    b: &'a [u8],
    pos: usize,
    pub(crate) bad: bool,
}

impl<'a> Rd<'a> {
    pub(crate) fn new(b: &'a [u8]) -> Rd<'a> {
        Rd {
            b,
            pos: 0,
            bad: false,
        }
    }

    /// The bytes not read yet.
    pub(crate) fn left(&self) -> &'a [u8] {
        self.b.get(self.pos..).unwrap_or(&[])
    }

    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let v = self
            .pos
            .checked_add(n)
            .and_then(|end| self.b.get(self.pos..end));
        match v {
            Some(v) => {
                self.pos = self.pos.saturating_add(n);
                Some(v)
            }
            None => {
                self.bad = true;
                self.pos = self.b.len();
                None
            }
        }
    }

    fn arr<const N: usize>(&mut self) -> [u8; N] {
        self.take(N)
            .and_then(|b| b.try_into().ok())
            .unwrap_or([0; N])
    }

    pub(crate) fn u8(&mut self) -> u8 {
        self.arr::<1>()[0]
    }

    pub(crate) fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.arr())
    }

    pub(crate) fn u24(&mut self) -> u32 {
        let [a, b, c] = self.arr();
        u32::from_le_bytes([a, b, c, 0])
    }

    pub(crate) fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.arr())
    }

    pub(crate) fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.arr())
    }

    /// A length-encoded integer, and whether it is the NULL marker, 0xfb.
    pub(crate) fn len_enc(&mut self) -> (u64, bool) {
        match self.u8() {
            0xfb => (0, true),
            0xfc => (u64::from(self.u16()), false),
            0xfd => (u64::from(self.u24()), false),
            0xfe => (self.u64(), false),
            0xff => {
                self.bad = true;
                (0, false)
            }
            c => (u64::from(c), false),
        }
    }

    /// A length-encoded string's place in the packet: `None` for NULL or when bad.
    pub(crate) fn len_enc_span(&mut self) -> Option<(usize, usize)> {
        let (n, null) = self.len_enc();
        if null || self.bad {
            return None;
        }
        let n = usize::try_from(n).unwrap_or(usize::MAX);
        let start = self.pos;
        self.take(n)?;
        Some((start, self.pos))
    }

    /// A length-encoded string: `None` for NULL or when bad.
    pub(crate) fn len_enc_bytes(&mut self) -> Option<&'a [u8]> {
        let (s, e) = self.len_enc_span()?;
        self.b.get(s..e)
    }

    /// A string ended by a NUL, or by the packet's end.
    pub(crate) fn nul(&mut self) -> &'a [u8] {
        let left = self.left();
        match left.iter().position(|&c| c == 0) {
            Some(i) => {
                self.pos = self.pos.saturating_add(i).saturating_add(1);
                left.get(..i).unwrap_or(&[])
            }
            None => self.rest(),
        }
    }

    /// The bytes left.
    pub(crate) fn rest(&mut self) -> &'a [u8] {
        let v = self.left();
        self.pos = self.b.len();
        v
    }
}
