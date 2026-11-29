//! COPY (fit's `copy.go`): `COPY ... FROM STDIN` written as it goes, 64 KiB per CopyData, and
//! `COPY ... TO STDOUT` read into a writer.

use std::io::{Read, Write};

use akit_sync::Value;

use super::types::append_param;
use super::{Conn, Error, Rd, parse_error, query::rows_affected};

/// How much a [`CopyIn`] gathers before it writes.
pub(super) const COPY_FLUSH_BYTES: usize = 64 << 10;

/// A `COPY ... FROM STDIN` in progress. It holds its connection until it is closed or aborted;
/// dropped before, it is aborted.
#[derive(Debug)]
pub struct CopyIn<'a> {
    pub(super) c: &'a mut Conn,
    /// Where the open CopyData message's length goes.
    open: Option<usize>,
    row: Vec<u8>,
    done: bool,
}

impl Conn {
    /// Starts `sql`, a `COPY ... FROM STDIN`, and returns its writer: [`write`](CopyIn::write)
    /// the data in the COPY's format (or [`write_row`](CopyIn::write_row) for its text format)
    /// and [`close`](CopyIn::close) to finish, or [`abort`](CopyIn::abort).
    ///
    /// # Errors
    ///
    /// A statement that is not a `COPY FROM STDIN`, the server's error, or the connection's.
    pub fn copy_in(&mut self, sql: &str) -> Result<CopyIn<'_>, Error> {
        self.enter()?;
        self.send_query(sql)?;
        loop {
            match self.recv()? {
                b'G' => {
                    self.busy = true;
                    return Ok(CopyIn {
                        c: self,
                        open: None,
                        row: Vec::new(),
                        done: false,
                    });
                }
                b'E' => {
                    let e = parse_error(&self.msg).into();
                    return Err(self.drain_err(e));
                }
                b'Z' => {
                    self.ready();
                    return Err(Error::Other(
                        "the statement is not a COPY FROM STDIN".into(),
                    ));
                }
                b'T' | b'D' | b'C' | b'I' => {}
                t => return Err(self.unexpected(t, "COPY FROM STDIN")),
            }
        }
    }

    /// Runs a `COPY ... FROM STDIN` with the data read from `r`, and returns the rows copied.
    /// A source that fails aborts the copy.
    ///
    /// # Errors
    ///
    /// The source's error, the server's, or the connection's.
    pub fn copy_from(&mut self, sql: &str, r: &mut dyn Read) -> Result<i64, Error> {
        let mut w = self.copy_in(sql)?;
        let mut buf = vec![0u8; COPY_FLUSH_BYTES];
        loop {
            let n = match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    let e = Error::Other(format!("COPY's source: {e}"));
                    if w.c.err().is_none() {
                        let _ = w.abort(&e.to_string());
                    } else {
                        w.finish();
                    }
                    return Err(e);
                }
            };
            w.write(buf.get(..n).unwrap_or_default())?;
        }
        w.close()
    }

    /// Runs a `COPY ... TO STDOUT` and writes its data to `dst`, returning the rows copied. An
    /// error of `dst` breaks the connection, since the server's data cannot be stopped
    /// otherwise.
    ///
    /// # Errors
    ///
    /// The server's error, `dst`'s, or the connection's.
    pub fn copy_to(&mut self, sql: &str, dst: &mut dyn Write) -> Result<i64, Error> {
        self.enter()?;
        self.send_query(sql)?;
        let mut tag = String::new();
        let mut qerr: Option<Error> = None;
        loop {
            match self.recv()? {
                b'H' | b'c' | b'T' | b'D' | b'I' => {}
                b'd' => {
                    if let Err(e) = dst.write_all(&self.msg) {
                        return Err(self.failed(Error::Other(format!("COPY TO: {e}"))));
                    }
                }
                b'C' => tag = Rd(&self.msg).cstr().map(super::lossy).unwrap_or_default(),
                b'E' => {
                    if qerr.is_none() {
                        qerr = Some(parse_error(&self.msg).into());
                    }
                }
                b'G' => self.send_copy_fail("not a COPY TO STDOUT")?,
                b'Z' => {
                    self.ready();
                    return match qerr {
                        Some(e) => Err(e),
                        None => Ok(rows_affected(&tag)),
                    };
                }
                t => return Err(self.unexpected(t, "COPY TO STDOUT")),
            }
        }
    }
}

impl CopyIn<'_> {
    /// Sends `p` as COPY data.
    ///
    /// # Errors
    ///
    /// The copy is over, or the connection broke.
    pub fn write(&mut self, mut p: &[u8]) -> Result<usize, Error> {
        if self.done {
            return Err(Error::Other("the copy is over".into()));
        }
        let n = p.len();
        while !p.is_empty() {
            if self.open.is_none() {
                self.open = Some(self.c.begin(b'd'));
            }
            let k = p.len().min(COPY_FLUSH_BYTES);
            let (now, rest) = p.split_at(k);
            self.c.wbuf.extend_from_slice(now);
            p = rest;
            if self.c.wbuf.len() >= COPY_FLUSH_BYTES {
                self.flush()?;
            }
        }
        Ok(n)
    }

    fn flush(&mut self) -> Result<(), Error> {
        if let Some(i) = self.open.take() {
            self.c.end(i)?;
        }
        if let Err(e) = self.c.flush() {
            self.finish();
            return Err(e);
        }
        Ok(())
    }

    /// Sends one row in COPY's text format (the default format, with tabs and `\N`); values
    /// are written as query parameters are, bytes as `bytea`'s hex.
    ///
    /// # Errors
    ///
    /// A value with no text form (the row is not sent), or as [`write`](CopyIn::write).
    pub fn write_row(&mut self, values: &[Value]) -> Result<(), Error> {
        let mut row = std::mem::take(&mut self.row);
        row.clear();
        let r = append_copy_row(&mut row, values).and_then(|()| self.write(&row).map(|_| ()));
        self.row = row;
        r
    }

    /// Ends the data and returns the rows the server copied.
    ///
    /// # Errors
    ///
    /// The copy is over, the server refused the data, or the connection broke.
    pub fn close(&mut self) -> Result<i64, Error> {
        if self.done {
            return Err(Error::Other("the copy is over".into()));
        }
        let c = &mut *self.c;
        if let Some(i) = self.open.take() {
            c.end(i)?;
        }
        let i = c.begin(b'c');
        let r = c.end(i).and_then(|()| c.flush());
        if let Err(e) = r {
            self.finish();
            return Err(e);
        }
        let mut tag = String::new();
        let mut qerr: Option<Error> = None;
        loop {
            let t = match self.c.recv() {
                Ok(t) => t,
                Err(e) => {
                    self.finish();
                    return Err(e);
                }
            };
            match t {
                b'C' => tag = Rd(&self.c.msg).cstr().map(super::lossy).unwrap_or_default(),
                b'E' => {
                    if qerr.is_none() {
                        qerr = Some(parse_error(&self.c.msg).into());
                    }
                }
                b'Z' => {
                    self.c.ready();
                    self.finish();
                    return match qerr {
                        Some(e) => Err(e),
                        None => Ok(rows_affected(&tag)),
                    };
                }
                t => {
                    let e = self.c.unexpected(t, "COPY FROM STDIN");
                    self.finish();
                    return Err(e);
                }
            }
        }
    }

    /// Ends the copy with a CopyFail; the server rolls the COPY back. Nothing when it is over.
    ///
    /// # Errors
    ///
    /// The connection broke.
    pub fn abort(&mut self, reason: &str) -> Result<(), Error> {
        if self.done {
            return Ok(());
        }
        if self.open.take().is_some() {
            // The unsent data is dropped.
            self.c.wbuf.clear();
        }
        let r = self
            .c
            .send_copy_fail(reason)
            .and_then(|()| self.c.drain(None));
        self.finish();
        match r {
            // The server's answer to CopyFail.
            Err(Error::Server(_)) | Ok(()) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn finish(&mut self) {
        self.done = true;
        self.c.busy = false;
    }
}

impl Drop for CopyIn<'_> {
    fn drop(&mut self) {
        if !self.done && self.c.err().is_none() {
            let _ = self.abort("the copy was dropped");
        }
        self.finish();
    }
}

/// Appends a row in COPY's text format: values separated by tabs, `\N` for NULL, a newline at
/// the end, backslashes, tabs, newlines and carriage returns escaped; bytes as `bytea`'s hex.
///
/// # Errors
///
/// A value with no text form (a map).
pub fn append_copy_row(dst: &mut Vec<u8>, values: &[Value]) -> Result<(), Error> {
    let mut tmp = Vec::new();
    for (i, v) in values.iter().enumerate() {
        if i > 0 {
            dst.push(b'\t');
        }
        tmp.clear();
        if let Value::Bytes(b) = v {
            tmp.extend_from_slice(b"\\x");
            tmp.extend_from_slice(super::auth::hex(b).as_bytes());
        } else {
            match append_param(&mut tmp, 0, v) {
                Ok(true) => {}
                Ok(false) => {
                    dst.extend_from_slice(b"\\N");
                    continue;
                }
                Err(e) => {
                    return Err(Error::Other(format!(
                        "{} (column {})",
                        e.to_string().trim_start_matches("postgres: "),
                        i.saturating_add(1)
                    )));
                }
            }
        }
        for &c in &tmp {
            match c {
                b'\\' => dst.extend_from_slice(b"\\\\"),
                b'\t' => dst.extend_from_slice(b"\\t"),
                b'\n' => dst.extend_from_slice(b"\\n"),
                b'\r' => dst.extend_from_slice(b"\\r"),
                _ => dst.push(c),
            }
        }
    }
    dst.push(b'\n');
    Ok(())
}
