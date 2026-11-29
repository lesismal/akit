//! Prepared statements, executed in the binary protocol.

use super::packet::{KEEP_BUFFER, Rd};
use super::value::{Column, Param, append_param};
use super::{COM_STMT_EXECUTE, COM_STMT_PREPARE, COM_STMT_RESET, Conn, Error, ExecResult, Rows};

/// A prepared statement of its connection: a handle, run with the connection it was prepared
/// on.
#[derive(Debug)]
pub struct Stmt {
    conn: u64,
    id: u32,
    /// The count of the parameters, whose definitions the server sends and the client does not
    /// keep: [`Conn::insert_rows`]' statements have thousands, and nothing reads them.
    nparams: usize,
    cols: Vec<Column>,
    closed: bool,
}

impl Conn {
    /// Prepares `query`, its parameters marked by `?`.
    ///
    /// # Errors
    ///
    /// The server's (a syntax error), or the stream's.
    pub fn prepare(&mut self, query: &str) -> Result<Stmt, Error> {
        self.begin()?;
        let mut b = self.start_command(COM_STMT_PREPARE);
        b.extend_from_slice(query.as_bytes());
        if let Err(e) = self.write_packet(b) {
            return Err(self.fail(e));
        }
        let loc = match self.read_packet() {
            Ok(l) => l,
            Err(e) => return Err(self.fail(e)),
        };
        let p = self.pkt(loc);
        match p.first() {
            Some(0xff) => return Err(self.parse_err(loc)),
            Some(0x00) => {}
            f => {
                let f = f.copied().unwrap_or(0);
                return Err(self.fail(Error::Malformed(format!("answer 0x{f:x} to a prepare"))));
            }
        }
        let mut r = Rd::new(p);
        r.u8();
        let id = r.u32();
        let ncols = usize::from(r.u16());
        let nparams = usize::from(r.u16());
        if r.bad {
            return Err(self.fail(Error::Malformed("prepare OK".to_owned())));
        }
        let mut st = Stmt {
            conn: self.id(),
            id,
            nparams,
            cols: Vec::new(),
            closed: false,
        };
        if nparams > 0 {
            self.skip_columns(nparams)?;
        }
        if ncols > 0 {
            self.read_columns(ncols, &mut st.cols)?;
        }
        Ok(st)
    }
}

impl Stmt {
    /// The count of the statement's parameters.
    #[must_use]
    pub fn num_params(&self) -> usize {
        self.nparams
    }

    /// The columns the statement's rows have, as the server described them when preparing it.
    #[must_use]
    pub fn columns(&self) -> &[Column] {
        &self.cols
    }

    /// The server's ID of the statement.
    #[must_use]
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Executes the statement on `c` with `args` and returns the result of its last result set.
    ///
    /// # Errors
    ///
    /// The statement closed or of another connection, as many arguments as parameters not
    /// given, the server's, or the stream's.
    pub fn exec(&mut self, c: &mut Conn, args: &[Param<'_>]) -> Result<ExecResult, Error> {
        self.run(c, args, false)?.close()
    }

    /// Executes the statement on `c` with `args` and returns its rows, in the binary protocol.
    ///
    /// # Errors
    ///
    /// As [`exec`](Stmt::exec)'s.
    pub fn query<'c>(&mut self, c: &'c mut Conn, args: &[Param<'_>]) -> Result<Rows<'c>, Error> {
        self.run(c, args, false)
    }

    /// Executes the statement; with `close_after`, it is closed when the call ends (and when it
    /// cannot run).
    pub(crate) fn run<'c>(
        &mut self,
        c: &'c mut Conn,
        args: &[Param<'_>],
        close_after: bool,
    ) -> Result<Rows<'c>, Error> {
        if self.conn != c.id() {
            return Err(Error::Other(format!(
                "statement {} is another connection's",
                self.id
            )));
        }
        if self.closed {
            return Err(Error::Other(format!("statement {} is closed", self.id)));
        }
        if args.len() != self.nparams {
            let e = Error::Other(format!(
                "{} arguments for {} parameters",
                args.len(),
                self.nparams
            ));
            if close_after && c.begin().is_ok() {
                self.closed = true;
                let _ = c.close_stmt(self.id);
            }
            return Err(e);
        }
        c.begin()?;
        let mut b = c.start_command(COM_STMT_EXECUTE);
        b.extend_from_slice(&self.id.to_le_bytes());
        b.push(0); // no cursor
        b.extend_from_slice(&1u32.to_le_bytes()); // iterations
        if !args.is_empty() {
            let at = b.len();
            b.resize(at.saturating_add(args.len().saturating_add(7) / 8), 0);
            b.push(1); // types follow
            let mut ts = std::mem::take(&mut c.ptypes);
            let mut vs = std::mem::take(&mut c.pvals);
            ts.clear();
            vs.clear();
            for (i, a) in args.iter().enumerate() {
                if append_param(&mut ts, &mut vs, *a, &c.cfg.location) {
                    if let Some(byte) = b.get_mut(at.saturating_add(i / 8)) {
                        *byte |= 1 << (i % 8);
                    }
                }
            }
            b.extend_from_slice(&ts);
            b.extend_from_slice(&vs);
            if vs.capacity() <= KEEP_BUFFER {
                c.ptypes = ts;
                c.pvals = vs;
            }
        }
        if let Err(e) = c.write_packet(b) {
            return Err(c.fail(e));
        }
        if close_after {
            self.closed = true;
        }
        Rows::start(c, true, close_after.then_some(self.id))
    }

    /// Resets the statement's state on the server (`COM_STMT_RESET`).
    ///
    /// # Errors
    ///
    /// The server's, or the stream's.
    pub fn reset(&self, c: &mut Conn) -> Result<(), Error> {
        c.simple(COM_STMT_RESET, &self.id.to_le_bytes())
    }

    /// Closes the statement on the server; `COM_STMT_CLOSE` has no answer. Closing it again is
    /// nothing.
    ///
    /// # Errors
    ///
    /// The connection broken, or the close's write failing (which breaks it).
    pub fn close(&mut self, c: &mut Conn) -> Result<(), Error> {
        if self.closed {
            return Ok(());
        }
        c.begin()?;
        self.closed = true;
        c.close_stmt(self.id)
    }
}
