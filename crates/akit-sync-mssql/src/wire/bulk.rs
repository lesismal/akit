//! Bulk load (fit's `bulk.go`, without its network): `INSERT BULK`'s statement, and BULK
//! LOAD's COLMETADATA, rows and DONE (fit's I215 decision 8).
//!
//! The load goes: [`select_columns_sql`] read for the table's column types, and when one has
//! a collation [`COLLATIONS_SQL`] for their names; [`insert_bulk`] makes the statement, sent
//! as a batch; then a BULK LOAD message ([`PKT_BULK`](super::packet::PKT_BULK)) of
//! [`metadata`], a [`row`] for each row and [`done`].

use super::tokens::{TOK_COLMETADATA, TOK_DONE, TOK_ROW};
use super::types::*;
use super::value::{Value, append_type_info, append_value};
use super::{Error, append_b_varchar, refused};

/// The collations of a table's columns, `@p1` the table.
pub const COLLATIONS_SQL: &str = "SELECT name, collation_name FROM sys.columns WHERE object_id = OBJECT_ID(@p1) AND collation_name IS NOT NULL";

/// A bulk load's hints, as `INSERT BULK` takes them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BulkOptions {
    /// `CHECK_CONSTRAINTS`.
    pub check_constraints: bool,
    /// `FIRE_TRIGGERS`.
    pub fire_triggers: bool,
    /// `KEEP_NULLS`.
    pub keep_nulls: bool,
    /// `TABLOCK`.
    pub tab_lock: bool,
    /// `ROWS_PER_BATCH`: how many rows to expect; 0 says nothing.
    pub rows_per_batch: u64,
    /// `ORDER`: the columns the rows are sorted by, each with `ASC` or `DESC` if it is not
    /// ascending, as the table's clustered index is; the server then skips its sort.
    pub order: Vec<String>,
}

/// A name quoted as SQL Server's QUOTENAME does: in brackets, a `]` doubled.
#[must_use]
pub fn quote_name(s: &str) -> String {
    format!("[{}]", s.replace(']', "]]"))
}

/// The query whose COLMETADATA gives the types of `table`'s `columns`: `SELECT TOP 0`.
///
/// # Errors
///
/// [`Error::Refused`] for no columns.
pub fn select_columns_sql(table: &str, columns: &[&str]) -> Result<String, Error> {
    if columns.is_empty() {
        return Err(refused("a bulk load of no columns"));
    }
    let names: Vec<String> = columns.iter().map(|c| quote_name(c)).collect();
    Ok(format!("SELECT TOP 0 {} FROM {table}", names.join(", ")))
}

/// The `INSERT BULK` statement of `table`'s `columns` (their names as the caller gave them),
/// `cols` their types as the table has them, `collations` the collation names of those with
/// one (by column name), and the columns the load sends: text, ntext, image and xml as
/// `varchar(max)`, `nvarchar(max)`, `varbinary(max)` and `nvarchar(max)` (xml in
/// `db_collation`), which the server converts.
///
/// # Errors
///
/// [`Error::Refused`] for no columns, a column count that differs from the names', a
/// `sql_variant` column, or an order not a column and `ASC` or `DESC`.
pub fn insert_bulk(
    table: &str,
    columns: &[&str],
    mut cols: Vec<Column>,
    collations: &dyn Fn(&str) -> Option<String>,
    db_collation: Collation,
    opts: &BulkOptions,
) -> Result<(String, Vec<Column>), Error> {
    if columns.is_empty() {
        return Err(refused("a bulk load of no columns"));
    }
    if cols.len() != columns.len() {
        return Err(refused(format!(
            "{table} has {} of the {} columns named",
            cols.len(),
            columns.len()
        )));
    }
    let mut decls = Vec::with_capacity(cols.len());
    for (c, name) in cols.iter_mut().zip(columns) {
        if c.ty == TYPE_VARIANT {
            return Err(refused(format!(
                "the bulk load of the sql_variant column {} is not supported",
                c.name
            )));
        }
        match c.ty {
            TYPE_TEXT => (c.ty, c.size) = (TYPE_BIGVARCHAR, -1),
            TYPE_NTEXT => (c.ty, c.size) = (TYPE_NVARCHAR, -1),
            TYPE_IMAGE => (c.ty, c.size) = (TYPE_BIGVARBINARY, -1),
            TYPE_XML => (c.ty, c.size, c.collation) = (TYPE_NVARCHAR, -1, db_collation),
            _ => {}
        }
        let mut d = format!("{} {}", quote_name(name), c.type_name());
        if !c.collation.is_none() {
            if let Some(coll) = collations(&c.name) {
                d.push_str(" COLLATE ");
                d.push_str(&coll);
            }
        }
        decls.push(d);
    }
    let mut hints: Vec<String> = [
        (opts.check_constraints, "CHECK_CONSTRAINTS"),
        (opts.fire_triggers, "FIRE_TRIGGERS"),
        (opts.keep_nulls, "KEEP_NULLS"),
        (opts.tab_lock, "TABLOCK"),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .map(|(_, h)| (*h).to_owned())
    .collect();
    if opts.rows_per_batch > 0 {
        hints.push(format!("ROWS_PER_BATCH = {}", opts.rows_per_batch));
    }
    if !opts.order.is_empty() {
        let mut order = Vec::with_capacity(opts.order.len());
        for o in &opts.order {
            let t = o.trim();
            let (name, dir) = t.split_once(' ').unwrap_or((t, ""));
            let dir = dir.trim().to_uppercase();
            if !dir.is_empty() && dir != "ASC" && dir != "DESC" {
                return Err(refused(format!(
                    "the order {o:?} is not a column and ASC or DESC"
                )));
            }
            order.push(format!("{} {dir}", quote_name(name)).trim().to_owned());
        }
        hints.push(format!("ORDER({})", order.join(", ")));
    }
    let mut sql = format!("INSERT BULK {table} ({})", decls.join(", "));
    if !hints.is_empty() {
        sql.push_str(&format!(" WITH ({})", hints.join(", ")));
    }
    Ok((sql, cols))
}

/// BULK LOAD's COLMETADATA of the load's columns.
#[must_use]
pub fn metadata(cols: &[Column]) -> Vec<u8> {
    let mut b = vec![TOK_COLMETADATA];
    b.extend_from_slice(&u16::try_from(cols.len()).unwrap_or(u16::MAX).to_le_bytes());
    for c in cols {
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&c.flags.to_le_bytes());
        append_type_info(&mut b, c, true);
        append_b_varchar(&mut b, &c.name);
    }
    b
}

/// A ROW of `values`, one for each of `cols`, appended. On an error (a value its column
/// cannot take) nothing is appended, and the load goes on without the row.
///
/// # Errors
///
/// [`Error::Refused`] for a row of another length, or a value its column cannot take.
pub fn row(out: &mut Vec<u8>, cols: &[Column], values: &[Value]) -> Result<(), Error> {
    if values.len() != cols.len() {
        return Err(refused(format!(
            "a row of {} values for {} columns",
            values.len(),
            cols.len()
        )));
    }
    let start = out.len();
    out.push(TOK_ROW);
    for (c, v) in cols.iter().zip(values) {
        if let Err(e) = append_value(out, c, v) {
            out.truncate(start);
            let msg = match e {
                Error::Refused(s) | Error::Malformed(s) | Error::TooLarge(s) => s,
                _ => e.to_string(),
            };
            return Err(refused(format!("the column {}: {msg}", c.name)));
        }
    }
    Ok(())
}

/// The load's closing DONE, of `rows` rows.
#[must_use]
pub fn done(rows: u64) -> Vec<u8> {
    let mut b = vec![TOK_DONE, 0, 0, 0, 0];
    b.extend_from_slice(&rows.to_le_bytes());
    b
}
