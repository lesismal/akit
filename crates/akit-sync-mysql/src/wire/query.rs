//! Text queries, transactions, and [`Rows`], a call's result sets read in either protocol.

use super::packet::{Loc, MAX_PAYLOAD, Rd};
use super::value::{Cell, Column, Param, Value, binary_value, parse_column, text_value};
use super::{
    COM_QUERY, COM_STMT_CLOSE, Conn, Error, ExecResult, MAX_COLUMNS, STATUS_MORE_RESULTS_EXIST,
    auth::CAP_DEPRECATE_EOF,
};

impl Conn {
    /// Runs `query` and returns the result of its last statement. With `args`, the query is
    /// prepared, executed once with them and closed; without them it is sent as text.
    ///
    /// # Errors
    ///
    /// The server's ([`Error::Server`], the connection stays usable), or the stream's.
    pub fn exec(&mut self, query: &str, args: &[Param<'_>]) -> Result<ExecResult, Error> {
        self.query(query, args)?.close()
    }

    /// Runs `query` and returns its rows, which borrow the connection until they are read or
    /// closed (dropping them reads what is left). With `args`, the query is prepared, executed
    /// with them and closed when the rows are.
    ///
    /// # Errors
    ///
    /// The server's, or the stream's.
    pub fn query(&mut self, query: &str, args: &[Param<'_>]) -> Result<Rows<'_>, Error> {
        if !args.is_empty() {
            let mut st = self.prepare(query)?;
            return st.run(self, args, true);
        }
        self.begin()?;
        let mut b = self.start_command(COM_QUERY);
        b.extend_from_slice(query.as_bytes());
        if let Err(e) = self.write_packet(b) {
            return Err(self.fail(e));
        }
        Rows::start(self, false, None)
    }

    /// Starts a transaction.
    ///
    /// # Errors
    ///
    /// As [`exec`](Conn::exec)'s.
    pub fn begin_transaction(&mut self) -> Result<(), Error> {
        self.exec("START TRANSACTION", &[]).map(|_| ())
    }

    /// Commits the transaction.
    ///
    /// # Errors
    ///
    /// As [`exec`](Conn::exec)'s.
    pub fn commit(&mut self) -> Result<(), Error> {
        self.exec("COMMIT", &[]).map(|_| ())
    }

    /// Rolls the transaction back.
    ///
    /// # Errors
    ///
    /// As [`exec`](Conn::exec)'s.
    pub fn rollback(&mut self) -> Result<(), Error> {
        self.exec("ROLLBACK", &[]).map(|_| ())
    }

    /// Reads `n` column definitions and, without `DEPRECATE_EOF`, the EOF after them.
    pub(crate) fn read_columns(&mut self, n: usize, cols: &mut Vec<Column>) -> Result<(), Error> {
        for _ in 0..n {
            let loc = match self.read_packet() {
                Ok(l) => l,
                Err(e) => return Err(self.fail(e)),
            };
            match parse_column(self.pkt(loc)) {
                Some(c) => cols.push(c),
                None => {
                    return Err(self.fail(Error::Malformed("column definition".to_owned())));
                }
            }
        }
        self.columns_eof()
    }

    /// Reads `n` column definitions, and the EOF after them, without parsing them.
    pub(crate) fn skip_columns(&mut self, n: usize) -> Result<(), Error> {
        for _ in 0..n {
            if let Err(e) = self.read_packet() {
                return Err(self.fail(e));
            }
        }
        self.columns_eof()
    }

    /// Reads the EOF after column definitions, which a server sends unless
    /// `CLIENT_DEPRECATE_EOF` is agreed.
    fn columns_eof(&mut self) -> Result<(), Error> {
        if self.caps & CAP_DEPRECATE_EOF == 0 {
            let loc = match self.read_packet() {
                Ok(l) => l,
                Err(e) => return Err(self.fail(e)),
            };
            if self.pkt(loc).first() != Some(&0xfe) {
                return Err(self.fail(Error::Malformed("no EOF after the columns".to_owned())));
            }
        }
        Ok(())
    }

    /// Closes statement `id` on the server; `COM_STMT_CLOSE` has no answer.
    pub(crate) fn close_stmt(&mut self, id: u32) -> Result<(), Error> {
        let mut b = self.start_command(COM_STMT_CLOSE);
        b.extend_from_slice(&id.to_le_bytes());
        match self.write_packet(b) {
            Ok(()) => Ok(()),
            Err(e) => Err(self.fail(e)),
        }
    }
}

/// A call's result: one or more result sets, each of rows or of an [`ExecResult`] alone. It
/// borrows the connection until it is read to its end or closed; dropping it reads what is left
/// (as [`close`](Rows::close) does, its error then seen by the connection's next call when it
/// broke it).
pub struct Rows<'c> {
    c: &'c mut Conn,
    binary: bool,
    cols: Vec<Column>,
    cells: Vec<Cell>,
    row: Option<Loc>,
    res: ExecResult,
    err: Option<Error>,
    /// Reading the rows of a result set.
    in_set: bool,
    /// The call's last result set is read.
    ended: bool,
    /// A statement prepared for the rows alone, closed when the call ends.
    close_stmt: Option<u32>,
    /// The call is ended: the connection is free.
    done: bool,
}

impl std::fmt::Debug for Rows<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rows")
            .field("columns", &self.cols.len())
            .field("err", &self.err)
            .field("in_set", &self.in_set)
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

impl Drop for Rows<'_> {
    fn drop(&mut self) {
        if !self.done {
            self.close_inner();
        }
    }
}

impl<'c> Rows<'c> {
    /// Reads the first result of a call begun and sent; `close_stmt`, when set, is closed when
    /// the call ends.
    pub(crate) fn start(
        c: &'c mut Conn,
        binary: bool,
        close_stmt: Option<u32>,
    ) -> Result<Rows<'c>, Error> {
        c.rows_open = true;
        let mut r = Rows {
            c,
            binary,
            cols: Vec::new(),
            cells: Vec::new(),
            row: None,
            res: ExecResult::default(),
            err: None,
            in_set: false,
            ended: false,
            close_stmt,
            done: false,
        };
        r.read_header();
        r.settle();
        match r.err.take() {
            Some(e) => {
                r.err = Some(e.clone());
                Err(e)
            }
            None => Ok(r),
        }
    }

    /// Ends the call once its last result is read.
    fn settle(&mut self) {
        if !self.done && self.c.rows_open && self.ended && !self.in_set {
            self.finish();
        }
    }

    /// Reads what starts a result: an OK, an ERR or the count of columns and their
    /// definitions.
    fn read_header(&mut self) {
        self.cols.clear();
        self.row = None;
        self.in_set = false;
        let loc = match self.c.read_packet() {
            Ok(l) => l,
            Err(e) => {
                self.err = Some(self.c.fail(e));
                return;
            }
        };
        match self.c.pkt(loc).first() {
            Some(0x00) => {
                match self.c.parse_ok(loc) {
                    Ok(res) => {
                        self.ended = res.status & STATUS_MORE_RESULTS_EXIST == 0;
                        self.res = res;
                    }
                    Err(e) => self.err = Some(e),
                }
                return;
            }
            Some(0xff) => {
                self.err = Some(self.c.parse_err(loc));
                self.ended = true;
                return;
            }
            Some(0xfb) => {
                // LOAD DATA LOCAL INFILE, which the client did not offer: an empty file, and
                // the server's answer to it.
                let b = self.c.start_packet();
                if let Err(e) = self.c.write_packet(b) {
                    self.err = Some(self.c.fail(e));
                    return;
                }
                self.read_header();
                if self.err.is_none() {
                    self.err = Some(Error::Other("LOAD DATA LOCAL is not supported".to_owned()));
                }
                self.in_set = false;
                self.ended = true;
                return;
            }
            _ => {}
        }
        let mut r = Rd::new(self.c.pkt(loc));
        let (n, _) = r.len_enc();
        if r.bad || n == 0 || n > MAX_COLUMNS {
            self.err = Some(self.c.fail(Error::Malformed("column count".to_owned())));
            return;
        }
        let n = usize::try_from(n).unwrap_or(0);
        let mut cols = std::mem::take(&mut self.cols);
        let r = self.c.read_columns(n, &mut cols);
        self.cols = cols;
        if let Err(e) = r {
            self.err = Some(e);
            return;
        }
        self.in_set = true;
        self.res = ExecResult::default();
    }

    /// The current result set's columns; none for an [`ExecResult`] alone.
    #[must_use]
    pub fn columns(&self) -> &[Column] {
        &self.cols
    }

    /// The current row's value of column `i`.
    #[must_use]
    pub fn value(&self, i: usize) -> Option<Value<'_>> {
        let loc = self.row?;
        let cell = self.cells.get(i)?;
        Some(cell.value(self.c.pkt(loc)))
    }

    /// The current row's values, by column.
    pub fn values(&self) -> impl ExactSizeIterator<Item = Value<'_>> + '_ {
        let p = self.row.map_or(&[][..], |loc| self.c.pkt(loc));
        let cells = if self.row.is_some() {
            self.cells.as_slice()
        } else {
            &[]
        };
        cells.iter().map(move |c| c.value(p))
    }

    /// The current result set's: what a statement without rows answered, or the status and
    /// warnings at the end of the rows.
    #[must_use]
    pub fn result(&self) -> &ExecResult {
        &self.res
    }

    /// The error that ended the rows, if any.
    #[must_use]
    pub fn err(&self) -> Option<&Error> {
        self.err.as_ref()
    }

    /// Reads the next row of the current result set: false at its end.
    ///
    /// # Errors
    ///
    /// The error that ended the rows: the server's (an interrupted query), or the stream's,
    /// which breaks the connection.
    pub fn next_row(&mut self) -> Result<bool, Error> {
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        self.row = None;
        if !self.in_set {
            return Ok(false);
        }
        if let Some(e) = self.c.err() {
            let e = e.clone();
            self.in_set = false;
            self.err = Some(e.clone());
            return Err(e);
        }
        let loc = match self.c.read_packet() {
            Ok(l) => l,
            Err(e) => return Err(self.broke(e)),
        };
        let p = self.c.pkt(loc);
        let Some(&first) = p.first() else {
            return Err(self.broke(Error::Malformed("empty row".to_owned())));
        };
        let deprecate = self.c.caps & CAP_DEPRECATE_EOF != 0;
        if first == 0xfe && (p.len() < 9 || deprecate && p.len() < MAX_PAYLOAD) {
            self.in_set = false;
            match self.c.parse_ok(loc) {
                Ok(res) => {
                    self.ended = res.status & STATUS_MORE_RESULTS_EXIST == 0;
                    self.res = res;
                    self.settle();
                    return match self.err.clone() {
                        Some(e) => Err(e),
                        None => Ok(false),
                    };
                }
                Err(e) => {
                    self.err = Some(e.clone());
                    return Err(e);
                }
            }
        }
        if first == 0xff {
            self.in_set = false;
            let e = self.c.parse_err(loc);
            self.err = Some(e.clone());
            self.ended = true;
            self.settle();
            return Err(e);
        }
        let r = if self.binary {
            binary_row(p, &self.cols, &mut self.cells)
        } else {
            text_row(p, &self.cols, &mut self.cells)
        };
        match r {
            Ok(()) => {
                self.row = Some(loc);
                Ok(true)
            }
            Err(e) => Err(self.broke(e)),
        }
    }

    /// The rows end on `e`, an error of the stream, which breaks the connection.
    fn broke(&mut self, e: Error) -> Error {
        self.in_set = false;
        let e = self.c.fail(e);
        self.err = Some(e.clone());
        e
    }

    /// Moves to the next result of the call, reading what is left of the current one; false
    /// when there is none.
    ///
    /// # Errors
    ///
    /// The error that ended the rows.
    pub fn next_result_set(&mut self) -> Result<bool, Error> {
        while self.in_set && self.next_row()? {}
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        if self.ended {
            return Ok(false);
        }
        self.read_header();
        self.settle();
        match &self.err {
            Some(e) => Err(e.clone()),
            None => Ok(true),
        }
    }

    /// Ends the call: the connection is free, and a statement prepared for the rows alone is
    /// closed.
    fn finish(&mut self) {
        self.done = true;
        self.row = None;
        self.c.rows_open = false;
        if let Some(id) = self.close_stmt.take() {
            if let Err(e) = self.c.close_stmt(id) {
                self.err.get_or_insert(e);
            }
        }
    }

    fn close_inner(&mut self) {
        while self.err.is_none() && !(self.ended && !self.in_set) {
            if self.in_set {
                while let Ok(true) = self.next_row() {}
                continue;
            }
            self.read_header();
        }
        self.settle();
        // A call ended by an error is over too, whatever it left.
        self.done = true;
        self.row = None;
    }

    /// Reads the rows and results left, ending the call, and returns the last result's
    /// [`ExecResult`].
    ///
    /// # Errors
    ///
    /// The error that ended the rows.
    pub fn close(mut self) -> Result<ExecResult, Error> {
        self.close_inner();
        match &self.err {
            Some(e) => Err(e.clone()),
            None => Ok(std::mem::take(&mut self.res)),
        }
    }
}

fn text_row(p: &[u8], cols: &[Column], cells: &mut Vec<Cell>) -> Result<(), Error> {
    let mut r = Rd::new(p);
    cells.clear();
    for col in cols {
        let span = r.len_enc_span();
        if r.bad {
            return Err(Error::Malformed("text row".to_owned()));
        }
        let v = text_value(col, p, span)
            .map_err(|e| Error::Malformed(format!("column {}: {e}", col.name)))?;
        cells.push(v);
    }
    if !r.left().is_empty() {
        return Err(Error::Malformed(
            "text row longer than its columns".to_owned(),
        ));
    }
    Ok(())
}

fn binary_row(p: &[u8], cols: &[Column], cells: &mut Vec<Cell>) -> Result<(), Error> {
    if let Some(&h) = p.first().filter(|&&h| h != 0) {
        return Err(Error::Malformed(format!("binary row header 0x{h:x}")));
    }
    let mut r = Rd::new(p);
    r.u8();
    let nulls = r.take(cols.len().saturating_add(9) / 8);
    cells.clear();
    for (i, col) in cols.iter().enumerate() {
        let bit = i.saturating_add(2);
        let null = nulls
            .and_then(|n| n.get(bit / 8))
            .is_some_and(|b| b & (1 << (bit % 8)) != 0);
        if null {
            cells.push(Cell::Null);
            continue;
        }
        let v = binary_value(col, &mut r);
        if r.bad {
            return Err(Error::Malformed(format!("binary row, column {}", col.name)));
        }
        cells.push(v);
    }
    if r.bad || !r.left().is_empty() {
        return Err(Error::Malformed(
            "binary row longer than its columns".to_owned(),
        ));
    }
    Ok(())
}
