//! The replica's commands: one answered by OK (`COM_REGISTER_SLAVE`), and the binlog's stream,
//! its events read one at a time.

use super::{Conn, Error};

/// `COM_BINLOG_DUMP`.
pub const COM_BINLOG_DUMP: u8 = 0x12;
/// `COM_REGISTER_SLAVE`.
pub const COM_REGISTER_SLAVE: u8 = 0x15;
/// `COM_BINLOG_DUMP_GTID`.
pub const COM_BINLOG_DUMP_GTID: u8 = 0x1e;

impl Conn {
    /// Sends command `cmd` with `body`, answered by OK or ERR, as `COM_REGISTER_SLAVE` is.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`] on a connection that streams the binlog, the server's, or the stream's.
    pub fn command(&mut self, cmd: u8, body: &[u8]) -> Result<(), Error> {
        if self.dumping {
            return Err(Error::Busy);
        }
        self.simple(cmd, body)
    }

    /// Sends a command that starts the binlog's stream, `COM_BINLOG_DUMP` or
    /// `COM_BINLOG_DUMP_GTID` with `body`, whose events [`read_event`](Conn::read_event) then
    /// reads. The connection is the stream's from then on: any other call is
    /// [`Error::Busy`], and [`close`](Conn::close) ends it without `COM_QUIT`.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`] on a connection that streams already, or the stream's.
    pub fn start_binlog(&mut self, cmd: u8, body: &[u8]) -> Result<(), Error> {
        if self.dumping {
            return Err(Error::Busy);
        }
        self.begin()?;
        let mut b = self.start_command(cmd);
        b.extend_from_slice(body);
        if let Err(e) = self.write_packet(b) {
            return Err(self.fail(e));
        }
        self.dumping = true;
        Ok(())
    }

    /// Reads the stream's next event, its header, body and checksum, borrowed until the next
    /// call. Each wait is bounded by [`Config::timeout`](super::Config::timeout), which must be
    /// longer than the heartbeat period the replica asked for.
    ///
    /// # Errors
    ///
    /// [`Error::Eof`] when the server ends the stream (a dump with `BINLOG_DUMP_NON_BLOCK` at
    /// the binlog's end), [`Error::Server`] when it refuses it (a position it no longer has);
    /// both leave the connection closed. The stream's otherwise.
    pub fn read_event(&mut self) -> Result<&[u8], Error> {
        if !self.dumping {
            return Err(Error::Malformed("no binlog stream started".to_owned()));
        }
        self.begin_any()?;
        let loc = match self.read_packet() {
            Ok(l) => l,
            Err(e) => return Err(self.fail(e)),
        };
        let p = self.pkt(loc);
        match p.first() {
            Some(0x00) => {}
            Some(0xff) => {
                let e = self.parse_err(loc);
                self.fail(e.clone());
                return Err(e);
            }
            Some(0xfe) if p.len() < 9 => {
                self.fail(Error::Eof);
                return Err(Error::Eof);
            }
            f => {
                let f = f.copied().unwrap_or(0);
                return Err(self.fail(Error::Malformed(format!(
                    "a binlog packet beginning 0x{f:x}"
                ))));
            }
        }
        Ok(self.pkt(loc).get(1..).unwrap_or(&[]))
    }
}
