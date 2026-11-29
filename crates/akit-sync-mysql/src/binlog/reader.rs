//! The reader of binlog files (fit's `reader.go`).

use std::io::{self, BufReader, Read};

use super::{Decoder, Error, ErrorKind, Event, EventType, HEADER_SIZE, Header, malformed};
use super::{too_large, unsupported};

/// Begins every binlog file.
pub const MAGIC: [u8; 4] = [0xfe, b'b', b'i', b'n'];

/// The reader's buffer is let go after an event past this size, once a smaller one comes.
const KEEP_BUFFER: usize = 1 << 20;

/// The most bytes read at once into an event's buffer, which doubles from there: it grows with
/// what is read, not with what the header says, which a cut or corrupt file may make large.
const READ_STEP: usize = 64 << 10;

/// Reads the events of a binlog file. It reads with whatever blocks: a pipeline's thread, never
/// an I/O thread.
#[derive(Debug)]
pub struct Reader<R: Read> {
    /// Decodes the events; its bounds apply.
    pub decoder: Decoder,
    r: BufReader<R>,
    buf: Vec<u8>,
    pos: u64,
}

fn io_error(what: &str, pos: u64, e: &io::Error) -> Error {
    Error::new(ErrorKind::Io(e.kind()), format!("{what} at {pos}: {e}"))
}

/// Reads `buf` full; how many bytes were read when the reader ended first.
fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while let Some(rest) = buf.get_mut(n..).filter(|b| !b.is_empty()) {
        match r.read(rest) {
            Ok(0) => break,
            Ok(k) => n = n.saturating_add(k),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

impl<R: Read> Reader<R> {
    /// A reader of the binlog file `r`, after checking its magic number.
    ///
    /// # Errors
    ///
    /// A file that cannot be read, or that is not a binlog file ([`ErrorKind::Malformed`]).
    pub fn new(r: R) -> Result<Reader<R>, Error> {
        let mut r = BufReader::with_capacity(READ_STEP, r);
        let mut m = [0u8; 4];
        let n =
            read_full(&mut r, &mut m).map_err(|e| io_error("reading the magic number", 0, &e))?;
        if n < m.len() {
            return Err(Error::new(
                ErrorKind::Io(io::ErrorKind::UnexpectedEof),
                "reading the magic number",
            ));
        }
        if m != MAGIC {
            return Err(malformed("not a binlog file"));
        }
        Ok(Reader {
            decoder: Decoder::new(),
            r,
            buf: Vec::new(),
            pos: 4,
        })
    }

    /// The offset of the next event in the file.
    #[must_use]
    pub fn position(&self) -> u64 {
        self.pos
    }

    /// Reads and decodes the next event; `None` at the file's end. An encrypted file
    /// (MariaDB's `Start_encryption`) is refused.
    ///
    /// # Errors
    ///
    /// A file cut inside an event (`ErrorKind::Io(UnexpectedEof)`), an event past
    /// [`Decoder::max_event_size`], or one that does not decode.
    pub fn next_event(&mut self) -> Result<Option<Event>, Error> {
        let pos = self.pos;
        let mut head = [0u8; HEADER_SIZE];
        let got =
            read_full(&mut self.r, &mut head).map_err(|e| io_error("reading an event", pos, &e))?;
        if got == 0 {
            return Ok(None);
        }
        if got < HEADER_SIZE {
            return Err(Error::new(
                ErrorKind::Io(io::ErrorKind::UnexpectedEof),
                format!("reading an event at {pos}"),
            ));
        }
        let h = Header::parse(&head)?;
        let n = usize::try_from(h.size).unwrap_or(usize::MAX);
        if n < HEADER_SIZE {
            return Err(malformed(format!("an event of {n} bytes at {pos}")));
        }
        let max = self.decoder.max_event();
        if n > max {
            return Err(too_large(format!(
                "an event of {n} bytes at {pos}, past MaxEventSize {max}"
            )));
        }
        if self.buf.capacity() > KEEP_BUFFER && n <= KEEP_BUFFER {
            self.buf = Vec::new();
        }
        self.buf.clear();
        self.buf.extend_from_slice(&head);
        while self.buf.len() < n {
            let have = self.buf.len();
            let k = n.saturating_sub(have).min(have.max(READ_STEP));
            self.buf.resize(have.saturating_add(k), 0);
            let tail = self.buf.get_mut(have..).unwrap_or_default();
            let got =
                read_full(&mut self.r, tail).map_err(|e| io_error("reading an event", pos, &e))?;
            if got < k {
                return Err(Error::new(
                    ErrorKind::Io(io::ErrorKind::UnexpectedEof),
                    format!("reading an event at {pos}"),
                ));
            }
        }
        let ev = self
            .decoder
            .decode(&self.buf)
            .map_err(|e| e.context(&format!("at {pos}")))?;
        self.pos = pos.saturating_add(u64::from(h.size));
        if ev.header.event_type == EventType::MARIA_START_ENCRYPTION {
            return Err(unsupported("an encrypted binlog file"));
        }
        Ok(Some(ev))
    }

    /// The capacity of the reader's buffer, for the tests.
    #[cfg(test)]
    pub(crate) fn buffer_capacity(&self) -> usize {
        self.buf.capacity()
    }
}
