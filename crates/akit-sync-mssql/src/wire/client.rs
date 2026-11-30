//! The calls (fit's `query.go` and `bulk.go`, their network halves): batches and
//! `sp_executesql`, stored procedures, result sets read row by row, bulk load, and
//! transactions through SQL with the descriptor from ENVCHANGE in every request's headers.

use std::collections::HashMap;
use std::fmt;

use akit_sync::Ctx;

use super::bulk::{self, BulkOptions, COLLATIONS_SQL};
use super::conn::{Answer, Call, Conn, Step, Watch, cancelled};
use super::packet::{MessageWriter, PKT_BULK, PKT_RPC};
use super::query::{self, COMMIT_SQL, Param, Proc, ROLLBACK_SQL};
use super::types::Column;
use super::value::Value;
use super::{Error, malformed};

impl Conn {
    /// Runs `sql`, a batch of statements, or one statement with `args` (through
    /// `sp_executesql`; arguments without a name are `@p1`, `@p2` and on), and returns the rows
    /// the statements changed.
    ///
    /// # Errors
    ///
    /// [`Error::Server`] for the server's errors (the connection goes on), [`Error::Refused`]
    /// for an argument the client does not send, [`Error::Cancelled`] when `ctx` ends,
    /// [`Error::Broken`] or [`Error::Closed`] for a connection that cannot go on.
    pub fn exec(&mut self, ctx: &Ctx, sql: &str, args: &[Param]) -> Result<u64, Error> {
        let (ty, body) = query::query_request(sql, args, self.collation, &self.tx)?;
        let mut call = self.request(ctx, ty, &body)?;
        let mut ans = Answer::default();
        let mut err = None;
        while !ans.last {
            if let Err(e) = self.step(&mut ans, Watch::Call(ctx)) {
                err = Some(e);
                break;
            }
        }
        let err = err.or_else(|| ans.error());
        self.end(&mut call, &mut ans, err)?;
        Ok(ans.affected)
    }

    /// Runs `sql`, as [`exec`](Conn::exec) does, and returns its answer at its first result
    /// set. The connection takes no other call until the rows are read to their end or closed.
    ///
    /// # Errors
    ///
    /// As [`exec`](Conn::exec)'s, for what comes before the first result set.
    pub fn query(&mut self, ctx: &Ctx, sql: &str, args: &[Param]) -> Result<Rows<'_>, Error> {
        let (ty, body) = query::query_request(sql, args, self.collation, &self.tx)?;
        let call = self.request(ctx, ty, &body)?;
        Rows::start(self, call)
    }

    /// Runs the stored procedure `proc` with `params`, and returns its answer at its first
    /// result set; its return status and output parameters are the rows' once read.
    ///
    /// # Errors
    ///
    /// As [`query`](Conn::query)'s; a parameter without its `@` is refused.
    pub fn call(&mut self, ctx: &Ctx, proc: &str, params: &[Param]) -> Result<Rows<'_>, Error> {
        let cols = query::param_columns(params, self.collation)?;
        let body = query::rpc_request(Proc::Name(proc), params, &cols, &self.tx)?;
        let call = self.request(ctx, PKT_RPC, &body)?;
        Rows::start(self, call)
    }

    /// Runs a query and returns its first result set whole: its columns and rows, at most
    /// [`Config::max_value_bytes`](super::Config::max_value_bytes) of values. The rest of the
    /// answer is cancelled.
    ///
    /// # Errors
    ///
    /// As [`query`](Conn::query)'s; [`Error::TooLarge`] for rows past the bound.
    pub fn query_all(
        &mut self,
        ctx: &Ctx,
        sql: &str,
        args: &[Param],
    ) -> Result<(Vec<Column>, Vec<Vec<Value>>), Error> {
        let limit = self.cfg.max_value_bytes;
        let mut rows = self.query(ctx, sql, args)?;
        let mut out = Vec::new();
        let mut size: usize = 0;
        while let Ok(Some(r)) = rows.next_row() {
            size = size.saturating_add(r.iter().map(value_size).sum());
            if size > limit {
                drop(rows.close());
                return Err(Error::TooLarge(format!(
                    "a result set past the bound of {limit} bytes"
                )));
            }
            out.push(r);
        }
        let cols = rows.columns().to_vec();
        rows.close()?;
        Ok((cols, out))
    }

    /// Begins a transaction, at `isolation` (`READ COMMITTED`, `SNAPSHOT`, ...) when it is not
    /// empty; the calls after it run in it until [`commit`](Conn::commit) or
    /// [`rollback`](Conn::rollback), its descriptor in their headers.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for an isolation level SQL Server does not have,
    /// [`Error::Malformed`] when the server began none, or [`exec`](Conn::exec)'s.
    pub fn begin(&mut self, ctx: &Ctx, isolation: &str) -> Result<(), Error> {
        let sql = query::begin_sql(isolation)?;
        self.exec(ctx, &sql, &[])?;
        if !self.in_transaction() {
            return Err(malformed("the server began no transaction"));
        }
        Ok(())
    }

    /// Commits the transaction.
    ///
    /// # Errors
    ///
    /// As [`exec`](Conn::exec)'s.
    pub fn commit(&mut self, ctx: &Ctx) -> Result<(), Error> {
        self.exec(ctx, COMMIT_SQL, &[]).map(|_| ())
    }

    /// Rolls the transaction back.
    ///
    /// # Errors
    ///
    /// As [`exec`](Conn::exec)'s.
    pub fn rollback(&mut self, ctx: &Ctx) -> Result<(), Error> {
        self.exec(ctx, ROLLBACK_SQL, &[]).map(|_| ())
    }

    /// Starts a bulk load of `table`, a name as SQL writes it (`dbo.orders`,
    /// `[my db].dbo.[order]`), into `columns`, by name; their types are the table's, read
    /// first. Rows written to the [`Bulk`] go to the server in BULK LOAD packets as they fill.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for no columns, a `sql_variant` column or a bad order, the server's
    /// errors reading the table or refusing `INSERT BULK`, or [`exec`](Conn::exec)'s.
    pub fn begin_bulk(
        &mut self,
        ctx: &Ctx,
        table: &str,
        columns: &[&str],
        opts: &BulkOptions,
    ) -> Result<Bulk<'_>, Error> {
        let sql = bulk::select_columns_sql(table, columns)?;
        let (cols, _) = self.query_all(ctx, &sql, &[])?;
        let mut collations = HashMap::new();
        if cols.iter().any(|c| !c.collation.is_none()) {
            let arg = Param::value(Value::String(table.to_owned()));
            let (_, rows) = self.query_all(ctx, COLLATIONS_SQL, &[arg])?;
            for r in rows {
                if let [Value::String(name), Value::String(coll)] = r.as_slice() {
                    collations.insert(name.clone(), coll.clone());
                }
            }
        }
        let (sql, cols) = bulk::insert_bulk(
            table,
            columns,
            cols,
            &|n| collations.get(n).cloned(),
            self.collation,
            opts,
        )?;
        self.exec(ctx, &sql, &[])?;
        self.usable()?;
        if ctx.is_done() {
            return Err(cancelled("the bulk load"));
        }
        let call = self.begin_call(ctx);
        let w = MessageWriter::new(PKT_BULK, self.packet_size);
        let mut b = Bulk {
            conn: self,
            call,
            cols,
            w,
            out: Vec::new(),
            buf: Vec::new(),
            rows: 0,
            sent: false,
            err: None,
        };
        let meta = bulk::metadata(&b.cols);
        b.write(&meta)?;
        Ok(b)
    }

    /// Bulk-loads `rows` (a value for each of `columns` in each) into `table`, as
    /// [`begin_bulk`](Conn::begin_bulk) and [`Bulk::write_row`] do, and returns the rows the
    /// server took. A row its columns cannot take ends the load: the connection is closed,
    /// the server discarding the load, and the row's error returned.
    ///
    /// # Errors
    ///
    /// As [`begin_bulk`](Conn::begin_bulk)'s and [`Bulk::close`]'s, and a row refused.
    pub fn bulk_insert<I>(
        &mut self,
        ctx: &Ctx,
        table: &str,
        columns: &[&str],
        opts: &BulkOptions,
        rows: I,
    ) -> Result<u64, Error>
    where
        I: IntoIterator<Item = Vec<Value>>,
    {
        let mut b = self.begin_bulk(ctx, table, columns, opts)?;
        for r in rows {
            if let Err(e) = b.write_row(&r) {
                b.abandon(&e);
                return Err(e);
            }
        }
        b.close()
    }
}

/// About how many bytes a value takes, to bound [`Conn::query_all`].
fn value_size(v: &Value) -> usize {
    16usize.saturating_add(match v {
        Value::Decimal(s) | Value::String(s) => s.len(),
        Value::Bytes(b) => b.len(),
        _ => 0,
    })
}

/// The answer of a query or a call: its result sets, read one row at a time (fit's `Rows`).
/// Read it to its end or close it before the connection's next call; dropping it closes it.
pub struct Rows<'c> {
    conn: &'c mut Conn,
    call: Call,
    ans: Answer,
    /// The current result set has rows to read.
    set: bool,
    /// The answer is read whole.
    done: bool,
    /// A result set began where the last one ended: its columns.
    pending: Option<Option<Vec<Column>>>,
    cols: Vec<Column>,
    err: Option<Error>,
}

impl fmt::Debug for Rows<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rows")
            .field("columns", &self.cols.len())
            .field("done", &self.done)
            .field("err", &self.err)
            .finish_non_exhaustive()
    }
}

impl Drop for Rows<'_> {
    fn drop(&mut self) {
        if !self.done {
            drop(self.close());
        }
    }
}

impl<'c> Rows<'c> {
    /// Reads to the answer's first result set, or its end.
    fn start(conn: &'c mut Conn, call: Call) -> Result<Rows<'c>, Error> {
        let mut r = Rows {
            conn,
            call,
            ans: Answer::default(),
            set: false,
            done: false,
            pending: None,
            cols: Vec::new(),
            err: None,
        };
        if !r.advance() {
            if let Some(e) = r.err.take() {
                return Err(e);
            }
        }
        Ok(r)
    }

    fn step(&mut self) -> Result<Step, Error> {
        let ctx = self.call.ctx.clone();
        self.conn.step(&mut self.ans, Watch::Call(&ctx))
    }

    /// Reads to the next result set's first row, true, or the answer's end, false.
    fn advance(&mut self) -> bool {
        while !self.ans.last {
            match self.step() {
                Err(e) => {
                    self.fail(e);
                    return false;
                }
                Ok(Step::Columns(Some(c))) => {
                    self.cols = c;
                    self.set = true;
                    return true;
                }
                Ok(_) => {}
            }
        }
        self.finish();
        false
    }

    /// Ends the answer with `e`.
    fn fail(&mut self, e: Error) {
        if !self.done {
            self.done = true;
            self.set = false;
            self.err = self.conn.end(&mut self.call, &mut self.ans, Some(e)).err();
        }
    }

    /// Ends an answer read whole.
    fn finish(&mut self) {
        if !self.done {
            self.done = true;
            self.set = false;
            let e = self.ans.error();
            self.err = self.conn.end(&mut self.call, &mut self.ans, e).err();
        }
    }

    /// The current result set's columns.
    #[must_use]
    pub fn columns(&self) -> &[Column] {
        &self.cols
    }

    /// The current result set's next row, `None` at its end.
    ///
    /// # Errors
    ///
    /// The answer's error, once its rows are read: the first server error, a broken
    /// connection, or the context's end.
    pub fn next_row(&mut self) -> Result<Option<Vec<Value>>, Error> {
        while self.set {
            match self.step() {
                Err(e) => self.fail(e),
                Ok(Step::Row(v)) => return Ok(Some(v)),
                Ok(Step::Done) => {
                    self.set = false;
                    if self.ans.last {
                        self.finish();
                    }
                }
                Ok(Step::Columns(c)) => {
                    // A result set with no DONE between: the next one.
                    self.set = false;
                    self.pending = Some(c);
                }
                Ok(Step::Other) => {}
            }
        }
        match &self.err {
            Some(e) => Err(e.clone()),
            None => Ok(None),
        }
    }

    /// Moves to the answer's next result set, false when there is none.
    ///
    /// # Errors
    ///
    /// As [`next_row`](Rows::next_row)'s.
    pub fn next_result_set(&mut self) -> Result<bool, Error> {
        while self.next_row()?.is_some() {}
        if let Some(c) = self.pending.take() {
            self.cols = c.unwrap_or_default();
            self.set = true;
            return Ok(true);
        }
        if self.done {
            return Ok(false);
        }
        let more = self.advance();
        match &self.err {
            Some(e) => Err(e.clone()),
            None => Ok(more),
        }
    }

    /// The rows the statements changed, once the answer is read.
    #[must_use]
    pub fn affected(&self) -> u64 {
        self.ans.affected
    }

    /// A procedure's return status, once the answer is read.
    #[must_use]
    pub fn return_status(&self) -> Option<i32> {
        self.ans.status
    }

    /// The output parameters, by name with its `@`, once the answer is read.
    #[must_use]
    pub fn outputs(&self) -> &[(String, Value)] {
        &self.ans.outputs
    }

    /// The output parameter `name` (with its `@`).
    #[must_use]
    pub fn output(&self, name: &str) -> Option<&Value> {
        self.ans
            .outputs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
    }

    /// Ends the answer, cancelling what is left of it with an attention, and returns its
    /// error. Closing it again returns the same.
    ///
    /// # Errors
    ///
    /// The answer's error.
    pub fn close(&mut self) -> Result<(), Error> {
        if !self.done {
            if self.conn.broken.is_none() {
                self.call.cancel = true;
                self.conn.attention();
            }
            while !self.ans.last && self.conn.broken.is_none() {
                if self.conn.step(&mut self.ans, Watch::None).is_err() {
                    break;
                }
            }
            self.done = true;
            self.set = false;
            let mut e = self.ans.error();
            if !self.ans.last {
                e.clone_from(&self.conn.broken);
            }
            self.err = self.conn.end(&mut self.call, &mut self.ans, e).err();
        }
        match &self.err {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }
}

/// A bulk load under way ([`Conn::begin_bulk`]): rows written go to the server in BULK LOAD
/// packets as they fill, and [`close`](Bulk::close) ends the load. Dropping it unclosed closes
/// the connection, the load half sent (the server discards it).
pub struct Bulk<'c> {
    conn: &'c mut Conn,
    call: Call,
    cols: Vec<Column>,
    w: MessageWriter,
    out: Vec<u8>,
    buf: Vec<u8>,
    rows: u64,
    /// A packet of the message was sent.
    sent: bool,
    err: Option<Error>,
}

impl fmt::Debug for Bulk<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bulk")
            .field("columns", &self.cols.len())
            .field("rows", &self.rows)
            .field("err", &self.err)
            .finish_non_exhaustive()
    }
}

impl Drop for Bulk<'_> {
    fn drop(&mut self) {
        if self.err.is_none() {
            self.abandon(&Error::Broken(
                "mssql: a bulk load dropped unclosed, the connection closed".to_owned(),
            ));
        }
    }
}

impl Bulk<'_> {
    /// The load's columns, as the table has them (text, ntext, image and xml as the max types).
    #[must_use]
    pub fn columns(&self) -> &[Column] {
        &self.cols
    }

    /// Ends the load without finishing it: the connection is closed with `why`.
    fn abandon(&mut self, why: &Error) {
        if self.err.is_none() {
            self.err = Some(why.clone());
            self.conn.fail(why.clone());
            self.conn
                .end(&mut self.call, &mut Answer::default(), None)
                .ok();
        }
    }

    /// Adds `b` to the message, sending the packets that fill. The call's context ending
    /// between two packets closes the connection.
    fn write(&mut self, b: &[u8]) -> Result<(), Error> {
        self.w.write(b, &mut self.out);
        self.flush_packets()
    }

    fn flush_packets(&mut self) -> Result<(), Error> {
        if self.out.is_empty() {
            return Ok(());
        }
        let out = std::mem::take(&mut self.out);
        let ctx = self.call.ctx.clone();
        let r = self.conn.write_packets(&out, Some(&ctx), !self.sent);
        self.out = out;
        self.out.clear();
        self.sent = true;
        if let Err(e) = r {
            let e = match e {
                // Not a packet went: the connection cannot go on all the same, the load begun.
                Error::Cancelled(_) if self.conn.broken.is_none() => self.conn.fail(e),
                e => e,
            };
            self.err = Some(e.clone());
            return Err(e);
        }
        Ok(())
    }

    /// Adds a row, a value for each column. A value its column cannot take is an error that
    /// leaves the load going, without the row; an error sending it ends the load and closes
    /// the connection.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for the row, or the load's error.
    pub fn write_row(&mut self, values: &[Value]) -> Result<(), Error> {
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        let mut buf = std::mem::take(&mut self.buf);
        buf.clear();
        let r = bulk::row(&mut buf, &self.cols, values);
        let r = match r {
            Ok(()) => self.write(&buf),
            Err(e) => Err(e),
        };
        self.buf = buf;
        r?;
        self.rows = self.rows.saturating_add(1);
        Ok(())
    }

    /// Ends the load and returns the rows the server took.
    ///
    /// # Errors
    ///
    /// The load's error, the server's, or [`Conn::exec`]'s.
    pub fn close(&mut self) -> Result<u64, Error> {
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        self.write(&bulk::done(self.rows))?;
        self.w.finish(&mut self.out);
        self.flush_packets()?;
        self.err = Some(Error::Refused("the bulk load is closed".to_owned()));
        let ctx = self.call.ctx.clone();
        let mut ans = Answer::default();
        let mut err = None;
        while !ans.last {
            if let Err(e) = self.conn.step(&mut ans, Watch::Call(&ctx)) {
                err = Some(e);
                break;
            }
        }
        let err = err.or_else(|| ans.error());
        self.conn.end(&mut self.call, &mut ans, err)?;
        Ok(ans.affected)
    }
}
