//! Queries (fit's `query.go`): the simple query protocol, and the extended one with its
//! prepared statements and streamed rows.

use akit_sync::Value;

use super::types::{OID_BYTEA, append_param, binary_oid, decode_binary};
use super::{Conn, Error, Rd, lossy, parse_error};

/// A column of a result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Field {
    /// The column's name.
    pub name: String,
    /// The table's OID, 0 when it is not a table's column.
    pub table_oid: u32,
    /// The column's number in its table.
    pub column: i16,
    /// The type's OID.
    pub type_oid: u32,
    /// The type's size (negative for variable sizes).
    pub type_size: i16,
    /// The type modifier.
    pub type_mod: i32,
    /// 0 text, 1 binary.
    pub format: i16,
}

/// One statement's result from the simple query protocol: its columns, its rows as text (`None`
/// for NULL), and its command tag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryResult {
    /// The columns, none for a statement without rows.
    pub fields: Vec<Field>,
    /// The rows.
    pub rows: Vec<Vec<Option<Vec<u8>>>>,
    /// The command tag (`SELECT 1`, `INSERT 0 5`).
    pub tag: String,
}

impl QueryResult {
    /// The value of the column named `name` in the first row, as text; "" when there is none.
    #[must_use]
    pub fn col(&self, name: &str) -> String {
        let Some(row) = self.rows.first() else {
            return String::new();
        };
        self.fields
            .iter()
            .position(|f| f.name == name)
            .and_then(|i| row.get(i))
            .and_then(Option::as_deref)
            .map(lossy)
            .unwrap_or_default()
    }
}

/// The count at the end of a command tag (`INSERT 0 5`, `UPDATE 3`, `COPY 10`), or -1.
#[must_use]
pub fn rows_affected(tag: &str) -> i64 {
    tag.rsplit_once(' ')
        .and_then(|(_, n)| n.parse().ok())
        .unwrap_or(-1)
}

/// A `RowDescription`'s columns.
fn parse_fields(b: &[u8]) -> Option<Vec<Field>> {
    let mut r = Rd(b);
    let n = r.u16()?;
    let mut fs = Vec::with_capacity(usize::from(n).min(b.len()));
    for _ in 0..n {
        let name = lossy(r.cstr()?);
        fs.push(Field {
            name,
            table_oid: r.u32()?,
            column: r.i16()?,
            type_oid: r.u32()?,
            type_size: r.i16()?,
            type_mod: r.i32()?,
            format: r.i16()?,
        });
    }
    Some(fs)
}

/// A `DataRow`'s values as the ranges of `b` they take (`None` for NULL), appended to `dst`.
fn split_row(dst: &mut Vec<Option<(usize, usize)>>, b: &[u8]) -> bool {
    let mut r = Rd(b);
    let Some(n) = r.u16() else {
        return false;
    };
    for _ in 0..n {
        let Some(l) = r.i32() else {
            return false;
        };
        let Ok(l) = usize::try_from(l) else {
            dst.push(None);
            continue;
        };
        let at = b.len().saturating_sub(r.0.len());
        if r.take(l).is_none() {
            return false;
        }
        dst.push(Some((at, at.saturating_add(l))));
    }
    true
}

/// The bytes of `b` a range of [`split_row`] takes.
fn slice(b: &[u8], v: Option<(usize, usize)>) -> Option<&[u8]> {
    v.map(|(from, to)| b.get(from..to).unwrap_or_default())
}

/// A prepared statement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stmt {
    name: String,
    params: Vec<u32>,
    fields: Vec<Field>,
}

impl Stmt {
    /// The statement's name ("" for the unnamed one).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The types of the statement's parameters.
    #[must_use]
    pub fn params(&self) -> &[u32] {
        &self.params
    }

    /// The statement's result columns, none when it returns none.
    #[must_use]
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }
}

impl Conn {
    /// Runs `sql`, which may hold several statements, with the simple query protocol, and
    /// returns each statement's result with its rows as text. It keeps every row, up to
    /// [`Config::max_message_bytes`](super::Config::max_message_bytes) in all: it is meant for
    /// commands and small answers (`SHOW`, the replication commands); [`query`](Conn::query)
    /// streams rows.
    ///
    /// # Errors
    ///
    /// The server's error (the first one), rows past the bound, or the connection's.
    pub fn simple_query(&mut self, sql: &str) -> Result<Vec<QueryResult>, Error> {
        self.enter()?;
        self.send_query(sql)?;
        let mut out: Vec<QueryResult> = Vec::new();
        let mut cur = false;
        let mut qerr: Option<Error> = None;
        let max = self.cfg.max_message_bytes;
        let mut budget = max;
        loop {
            match self.recv()? {
                b'T' => {
                    let Some(fs) = parse_fields(&self.msg) else {
                        return Err(self.proto_err("RowDescription"));
                    };
                    out.push(QueryResult {
                        fields: fs,
                        ..QueryResult::default()
                    });
                    cur = true;
                }
                b'D' => {
                    if !cur {
                        return Err(self.unexpected(b'D', "a simple query"));
                    }
                    if self.msg.len() > budget {
                        budget = 0;
                        qerr.get_or_insert_with(|| {
                            Error::Other(format!("a simple query's rows beyond {max} bytes"))
                        });
                        continue;
                    }
                    budget = budget.saturating_sub(self.msg.len());
                    let mut ranges = Vec::new();
                    if !split_row(&mut ranges, &self.msg) {
                        return Err(self.proto_err("DataRow"));
                    }
                    let row = ranges
                        .into_iter()
                        .map(|v| slice(&self.msg, v).map(<[u8]>::to_vec))
                        .collect();
                    if let Some(r) = out.last_mut() {
                        r.rows.push(row);
                    }
                }
                b'C' => {
                    let tag = Rd(&self.msg).cstr().map(lossy).unwrap_or_default();
                    if !cur {
                        out.push(QueryResult::default());
                    }
                    if let Some(r) = out.last_mut() {
                        r.tag = tag;
                    }
                    cur = false;
                }
                b'I' => cur = false,
                b'E' => {
                    if qerr.is_none() {
                        qerr = Some(parse_error(&self.msg).into());
                    }
                }
                b'G' => {
                    // COPY FROM STDIN: refused here.
                    self.send_copy_fail("use copy_in for COPY FROM STDIN")?;
                }
                b'H' | b'd' | b'c' => {} // COPY TO STDOUT: discarded
                b'Z' => {
                    self.ready();
                    return qerr.map_or(Ok(out), Err);
                }
                t => return Err(self.unexpected(t, "a simple query")),
            }
        }
    }

    /// Runs one statement and returns its command tag. Without arguments it uses the simple
    /// query protocol (and `sql` may hold several statements, the last one's tag returned);
    /// with them, the extended one.
    ///
    /// # Errors
    ///
    /// As [`simple_query`](Conn::simple_query) and [`query`](Conn::query).
    pub fn exec(&mut self, sql: &str, args: &[Value]) -> Result<String, Error> {
        if args.is_empty() {
            let res = self.simple_query(sql)?;
            return Ok(res.last().map(|r| r.tag.clone()).unwrap_or_default());
        }
        let mut rows = self.query(sql, args)?;
        rows.close()?;
        Ok(rows.tag().to_owned())
    }

    /// Parses `sql` as a statement named `name` ("" for the unnamed one, which the next
    /// `prepare` or `query` replaces), and describes it.
    ///
    /// # Errors
    ///
    /// The server's error, or the connection's.
    pub fn prepare(&mut self, name: &str, sql: &str) -> Result<Stmt, Error> {
        self.enter()?;
        let i = self.begin(b'P');
        self.wbuf.extend_from_slice(name.as_bytes());
        self.wbuf.push(0);
        self.wbuf.extend_from_slice(sql.as_bytes());
        self.wbuf.extend_from_slice(&[0, 0, 0]);
        self.end(i)?;
        let i = self.begin(b'D');
        self.wbuf.push(b'S');
        self.wbuf.extend_from_slice(name.as_bytes());
        self.wbuf.push(0);
        self.end(i)?;
        let i = self.begin(b'S');
        self.end(i)?;
        self.flush()?;
        let mut st = Stmt {
            name: name.to_owned(),
            ..Stmt::default()
        };
        loop {
            match self.recv()? {
                b'1' | b'n' => {}
                b't' => {
                    let mut r = Rd(&self.msg);
                    let params = r
                        .u16()
                        .and_then(|n| (0..n).map(|_| r.u32()).collect::<Option<Vec<u32>>>());
                    let Some(params) = params else {
                        return Err(self.proto_err("ParameterDescription"));
                    };
                    st.params = params;
                }
                b'T' => {
                    let Some(fs) = parse_fields(&self.msg) else {
                        return Err(self.proto_err("RowDescription"));
                    };
                    st.fields = fs;
                }
                b'E' => {
                    let e = parse_error(&self.msg).into();
                    return Err(self.drain_err(e));
                }
                b'Z' => {
                    self.ready();
                    for f in &mut st.fields {
                        if binary_oid(f.type_oid) {
                            f.format = 1;
                        }
                    }
                    return Ok(st);
                }
                t => return Err(self.unexpected(t, "Parse")),
            }
        }
    }

    /// Deallocates the statement.
    ///
    /// # Errors
    ///
    /// The server's error, or the connection's.
    pub fn close_stmt(&mut self, st: &Stmt) -> Result<(), Error> {
        self.enter()?;
        let i = self.begin(b'C');
        self.wbuf.push(b'S');
        self.wbuf.extend_from_slice(st.name.as_bytes());
        self.wbuf.push(0);
        self.end(i)?;
        let i = self.begin(b'S');
        self.end(i)?;
        self.flush()?;
        self.drain(None)
    }

    /// Prepares `sql` as the unnamed statement and runs it with `args`: two round trips, the
    /// first learning the parameters' and the columns' types.
    ///
    /// # Errors
    ///
    /// As [`prepare`](Conn::prepare) and [`query_stmt`](Conn::query_stmt).
    pub fn query(&mut self, sql: &str, args: &[Value]) -> Result<Rows<'_>, Error> {
        let st = self.prepare("", sql)?;
        self.query_stmt(&st, args)
    }

    /// Runs the statement with `args` and streams its rows, which hold the connection until
    /// they are read to the end, closed or dropped.
    ///
    /// # Errors
    ///
    /// Arguments that do not fit the statement, the server's error, or the connection's.
    pub fn query_stmt(&mut self, st: &Stmt, args: &[Value]) -> Result<Rows<'_>, Error> {
        if args.len() != st.params.len() {
            return Err(Error::Other(format!(
                "{} arguments for {} parameters",
                args.len(),
                st.params.len()
            )));
        }
        let (Ok(nargs), Ok(nfields)) = (u16::try_from(args.len()), u16::try_from(st.fields.len()))
        else {
            return Err(Error::Other("too many parameters or columns".into()));
        };
        self.enter()?;
        let start = self.wbuf.len();
        let i = self.begin(b'B');
        self.wbuf.push(0); // the unnamed portal
        self.wbuf.extend_from_slice(st.name.as_bytes());
        self.wbuf.push(0);
        self.wbuf.extend_from_slice(&nargs.to_be_bytes());
        for (a, &oid) in args.iter().zip(&st.params) {
            let f: u16 = u16::from(matches!(a, Value::Bytes(_)) && oid == OID_BYTEA);
            self.wbuf.extend_from_slice(&f.to_be_bytes());
        }
        self.wbuf.extend_from_slice(&nargs.to_be_bytes());
        for (j, (a, &oid)) in args.iter().zip(&st.params).enumerate() {
            let at = self.wbuf.len();
            self.wbuf.extend_from_slice(&[0; 4]);
            match append_param(&mut self.wbuf, oid, a) {
                Ok(true) => {
                    let n = self.wbuf.len().saturating_sub(at).saturating_sub(4);
                    let n = i32::try_from(n).unwrap_or(i32::MAX);
                    if let Some(s) = self.wbuf.get_mut(at..).and_then(|s| s.get_mut(..4)) {
                        s.copy_from_slice(&n.to_be_bytes());
                    }
                }
                Ok(false) => {
                    self.wbuf.truncate(at);
                    self.wbuf.extend_from_slice(&(-1i32).to_be_bytes());
                }
                Err(e) => {
                    self.wbuf.truncate(start);
                    return Err(Error::Other(format!(
                        "{} (parameter ${})",
                        e.to_string().trim_start_matches("postgres: "),
                        j.saturating_add(1)
                    )));
                }
            }
        }
        self.wbuf.extend_from_slice(&nfields.to_be_bytes());
        for f in &st.fields {
            self.wbuf.extend_from_slice(&f.format.to_be_bytes());
        }
        if let Err(e) = self.end(i) {
            self.wbuf.truncate(start);
            return Err(e);
        }
        let i = self.begin(b'E');
        self.wbuf.extend_from_slice(&[0, 0, 0, 0, 0]);
        self.end(i)?;
        let i = self.begin(b'S');
        self.end(i)?;
        self.flush()?;
        match self.recv()? {
            b'2' => {}
            b'E' => {
                let e = parse_error(&self.msg).into();
                return Err(self.drain_err(e));
            }
            t => return Err(self.unexpected(t, "Bind")),
        }
        self.busy = true;
        Ok(Rows {
            c: self,
            fields: st.fields.clone(),
            raw: Vec::new(),
            vals: Vec::new(),
            tag: String::new(),
            err: None,
            done: false,
        })
    }
}

/// A statement's result, read a row at a time. It holds its connection until it is read to the
/// end or closed; dropped before, it reads the rest.
#[derive(Debug)]
pub struct Rows<'a> {
    c: &'a mut Conn,
    fields: Vec<Field>,
    raw: Vec<Option<(usize, usize)>>,
    vals: Vec<Value>,
    tag: String,
    err: Option<Error>,
    done: bool,
}

impl Rows<'_> {
    /// The result's columns.
    #[must_use]
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// Reads the next row; false at the end or on an error ([`err`](Rows::err)).
    pub fn next_row(&mut self) -> bool {
        if self.done {
            return false;
        }
        loop {
            let t = match self.c.recv() {
                Ok(t) => t,
                Err(e) => {
                    self.finish(Some(e));
                    return false;
                }
            };
            match t {
                b'D' => {
                    if self.err.is_some() {
                        continue;
                    }
                    self.raw.clear();
                    if !split_row(&mut self.raw, &self.c.msg) || self.raw.len() != self.fields.len()
                    {
                        let e = self.c.proto_err("DataRow");
                        self.finish(Some(e));
                        return false;
                    }
                    self.vals.clear();
                    for (v, f) in self.raw.iter().zip(&self.fields) {
                        let Some(b) = slice(&self.c.msg, *v) else {
                            self.vals.push(Value::Null);
                            continue;
                        };
                        if f.format == 1 {
                            match decode_binary(f.type_oid, b) {
                                Ok(x) => self.vals.push(x),
                                Err(e) => {
                                    self.err = Some(Error::Other(format!(
                                        "{} (column {:?})",
                                        e.to_string().trim_start_matches("postgres: "),
                                        f.name
                                    )));
                                    break;
                                }
                            }
                        } else {
                            self.vals.push(Value::String(lossy(b)));
                        }
                    }
                    if self.err.is_some() {
                        continue;
                    }
                    return true;
                }
                b'C' => self.tag = Rd(&self.c.msg).cstr().map(lossy).unwrap_or_default(),
                b'I' | b's' | b'n' => {}
                b'E' => {
                    if self.err.is_none() {
                        self.err = Some(parse_error(&self.c.msg).into());
                    }
                }
                b'Z' => {
                    self.c.ready();
                    self.finish(None);
                    return false;
                }
                t => {
                    let e = self.c.unexpected(t, "rows");
                    self.finish(Some(e));
                    return false;
                }
            }
        }
    }

    fn finish(&mut self, err: Option<Error>) {
        if self.done {
            return;
        }
        self.done = true;
        self.c.busy = false;
        if self.err.is_none() {
            self.err = err;
        }
    }

    /// The row's values, typed as [`decode_binary`] says for the types read in binary and
    /// strings for the others; until the next [`next`](Rows::next_row).
    #[must_use]
    pub fn values(&self) -> &[Value] {
        &self.vals
    }

    /// The row's values as the server sent them (`None` for NULL), until the next
    /// [`next`](Rows::next_row).
    #[must_use]
    pub fn raw_values(&self) -> Vec<Option<&[u8]>> {
        self.raw.iter().map(|v| slice(&self.c.msg, *v)).collect()
    }

    /// The error that ended the rows, if any.
    #[must_use]
    pub fn err(&self) -> Option<&Error> {
        self.err.as_ref()
    }

    /// The command tag, once the rows are read.
    #[must_use]
    pub fn tag(&self) -> &str {
        &self.tag
    }

    /// Reads the rest of the rows and returns [`err`](Rows::err).
    ///
    /// # Errors
    ///
    /// What ended the rows.
    pub fn close(&mut self) -> Result<(), Error> {
        while self.next_row() {}
        self.err.clone().map_or(Ok(()), Err)
    }
}

impl Drop for Rows<'_> {
    fn drop(&mut self) {
        while self.next_row() {}
    }
}
