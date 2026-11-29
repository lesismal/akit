//! Multi-row inserts with parameters, in as few statements as the placeholder limit and the
//! server's `max_allowed_packet` allow.

use std::collections::HashMap;

use super::value::{Param, Value};
use super::{Conn, Error, ExecResult, Stmt};

/// The most parameters a statement may have.
pub const MAX_PLACEHOLDERS: usize = 65535;

impl Conn {
    /// The server's `max_allowed_packet`, asked once per connection.
    ///
    /// # Errors
    ///
    /// The query's, or no positive number read.
    pub fn max_allowed_packet(&mut self) -> Result<usize, Error> {
        if self.max_allow > 0 {
            return Ok(self.max_allow);
        }
        let mut rows = self.query("SELECT @@max_allowed_packet", &[])?;
        let mut n = 0usize;
        if rows.next_row()? {
            n = match rows.value(0) {
                Some(Value::Int(v)) => usize::try_from(v).unwrap_or(0),
                Some(Value::Uint(v)) => usize::try_from(v).unwrap_or(usize::MAX),
                _ => 0,
            };
        }
        rows.close()?;
        if n == 0 {
            return Err(Error::Other("max_allowed_packet not read".to_owned()));
        }
        self.max_allow = n;
        Ok(n)
    }

    /// Runs `head`, then `(?, ...)` for each row joined by commas, then `tail`: `head` as
    /// `INSERT INTO t (a, b) VALUES` and `tail` as `""` or `ON DUPLICATE KEY UPDATE ...`, with
    /// each row's values as its parameters. The rows go in as few statements as the placeholder
    /// limit and the server's `max_allowed_packet` allow, in order, each prepared once for its
    /// count of rows and closed at the end; every row must have as many values as the first.
    /// The result's `affected_rows` are the statements', summed, and its `last_insert_id` the
    /// first statement's. A failure past the first statement leaves the ones before it done,
    /// unless they run in a transaction.
    ///
    /// # Errors
    ///
    /// Rows of no values or of different lengths, `max_allowed_packet` not read, the server's,
    /// or the stream's.
    pub fn insert_rows<'a, R: AsRef<[Param<'a>]>>(
        &mut self,
        head: &str,
        rows: &[R],
        tail: &str,
    ) -> Result<ExecResult, Error> {
        let mut stmts: HashMap<usize, Stmt> = HashMap::new();
        let r = self.insert_prepared(head, rows, tail, &mut stmts);
        for st in stmts.values_mut() {
            if self.err().is_none() && !self.rows_open {
                let _ = st.close(self);
            }
        }
        r
    }

    fn insert_prepared<'a, R: AsRef<[Param<'a>]>>(
        &mut self,
        head: &str,
        mut rows: &[R],
        tail: &str,
        stmts: &mut HashMap<usize, Stmt>,
    ) -> Result<ExecResult, Error> {
        let mut total = ExecResult::default();
        let Some(ncols) = check_rows(rows)? else {
            return Ok(total);
        };
        let max_packet = self.max_allowed_packet()?;
        // The execute packet's fixed part, and room for headers and slack.
        let budget = max_packet.saturating_sub(1024);
        let tuple = format!("({}?)", "?,".repeat(ncols.saturating_sub(1)));
        let max_rows = MAX_PLACEHOLDERS.checked_div(ncols).unwrap_or(1);

        let mut first = true;
        let mut args: Vec<Param<'a>> =
            Vec::with_capacity(rows.len().min(max_rows).saturating_mul(ncols));
        while !rows.is_empty() {
            // The rows that fit: their values and types, and the SQL, which is sent in the
            // prepare.
            let (mut n, mut size) = (0usize, 0usize);
            while n < rows.len() && n < max_rows {
                let rs = rows.get(n).map_or(0, |r| row_size(r.as_ref()));
                let more = n.saturating_add(1);
                let sql_size = head
                    .len()
                    .saturating_add(tail.len())
                    .saturating_add(more.saturating_mul(tuple.len().saturating_add(1)));
                let packet = size
                    .saturating_add(rs)
                    .saturating_add(more.saturating_mul(ncols) / 8)
                    .saturating_add(16);
                if n > 0 && (packet > budget || sql_size > budget) {
                    break;
                }
                size = size.saturating_add(rs);
                n = more;
            }
            if let std::collections::hash_map::Entry::Vacant(slot) = stmts.entry(n) {
                let mut sql = String::with_capacity(
                    head.len()
                        .saturating_add(tail.len())
                        .saturating_add(n.saturating_mul(tuple.len().saturating_add(1)))
                        .saturating_add(2),
                );
                sql.push_str(head);
                sql.push(' ');
                for i in 0..n {
                    if i > 0 {
                        sql.push(',');
                    }
                    sql.push_str(&tuple);
                }
                if !tail.is_empty() {
                    sql.push(' ');
                    sql.push_str(tail);
                }
                slot.insert(self.prepare(&sql)?);
            }
            args.clear();
            let (now, rest) = rows.split_at(n.min(rows.len()));
            for r in now {
                args.extend_from_slice(r.as_ref());
            }
            let Some(st) = stmts.get_mut(&n) else {
                return Err(Error::Other("a statement lost".to_owned()));
            };
            let res = st.exec(self, &args)?;
            total.affected_rows = total.affected_rows.saturating_add(res.affected_rows);
            total.status = res.status;
            total.warnings = total.warnings.saturating_add(res.warnings);
            if first {
                total.last_insert_id = res.last_insert_id;
                first = false;
            }
            rows = rest;
        }
        Ok(total)
    }
}

/// The count of values of each row: `None` for no rows.
pub(crate) fn check_rows<'a, R: AsRef<[Param<'a>]>>(rows: &[R]) -> Result<Option<usize>, Error> {
    let Some(r0) = rows.first() else {
        return Ok(None);
    };
    let ncols = r0.as_ref().len();
    if ncols == 0 || ncols > MAX_PLACEHOLDERS {
        return Err(Error::Other(format!("rows of {ncols} values")));
    }
    for (i, r) in rows.iter().enumerate() {
        let n = r.as_ref().len();
        if n != ncols {
            return Err(Error::Other(format!(
                "row {i} has {n} values, the first {ncols}"
            )));
        }
    }
    Ok(Some(ncols))
}

/// About what a row's values take in an execute packet.
pub(crate) fn row_size(r: &[Param<'_>]) -> usize {
    r.iter().fold(0usize, |n, v| {
        let extra = match v {
            Param::Str(s) => s.len(),
            Param::Bytes(b) => b.len(),
            Param::SystemTime(_) | Param::DateTime(_) | Param::Time(_) => 4,
            _ => 0,
        };
        n.saturating_add(2 + 9).saturating_add(extra)
    })
}
