//! The rows events (fit's `rows.go`): `WRITE`, `UPDATE` and `DELETE_ROWS` v1 and v2, MySQL's
//! partial JSON updates and MariaDB's compressed rows.

use std::fmt;
use std::sync::Arc;

use akit_sync::Value;

use super::rd::Rd;
use super::tablemap::{TYPE_JSON, bit_lsb};
use super::{Decoder, Error, ErrorKind, EventType, TableMap, malformed, post_header, too_large};

/// What a rows event does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowsKind {
    /// `WRITE_ROWS`.
    Insert,
    /// `UPDATE_ROWS`.
    Update,
    /// `DELETE_ROWS`.
    Delete,
}

impl fmt::Display for RowsKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RowsKind::Insert => "insert",
            RowsKind::Update => "update",
            RowsKind::Delete => "delete",
        })
    }
}

/// The rows flag that marks a statement's last rows event.
pub const ROWS_STMT_END: u16 = 0x0001;

/// The table ID of the empty rows event MySQL may write to end a statement.
pub(crate) const DUMMY_TABLE_ID: u64 = (1 << 48) - 1;

/// A rows event: the rows one statement wrote, deleted or changed in one table.
#[derive(Debug, Clone)]
pub struct Rows {
    /// What the statement did.
    pub kind: RowsKind,
    /// The table's ID.
    pub table_id: u64,
    /// The table map of `table_id`; `None` for the dummy event that ends a statement without
    /// rows.
    pub table: Option<Arc<TableMap>>,
    /// The event's flags.
    pub flags: u16,
    /// A v2 event's extra data, as written.
    pub extra: Vec<u8>,
    /// Which columns the before image (of an update or a delete) or the only image (of an
    /// insert) has, by index. A column not present (`binlog_row_image` `MINIMAL` or `NOBLOB`)
    /// is null in the row.
    pub present: Vec<bool>,
    /// Which columns an update's after image has.
    pub present_after: Vec<bool>,
    /// The rows.
    pub rows: Vec<Row>,
}

/// One row of a rows event, its values by column index: `before` for an update and a delete,
/// `after` for an insert and an update. A partial JSON update's after value is the whole
/// document, the before one with the changes applied.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    /// The row before, of an update and a delete.
    pub before: Option<Vec<Value>>,
    /// The row after, of an insert and an update.
    pub after: Option<Vec<Value>>,
}

fn rows_kind(t: EventType) -> RowsKind {
    match t {
        EventType::WRITE_ROWS_V1
        | EventType::WRITE_ROWS_V2
        | EventType::MARIA_WRITE_ROWS_COMPRESSED_V1
        | EventType::MARIA_WRITE_ROWS_COMPRESSED_V2 => RowsKind::Insert,
        EventType::UPDATE_ROWS_V1
        | EventType::UPDATE_ROWS_V2
        | EventType::PARTIAL_UPDATE_ROWS
        | EventType::MARIA_UPDATE_ROWS_COMPRESSED_V1
        | EventType::MARIA_UPDATE_ROWS_COMPRESSED_V2 => RowsKind::Update,
        _ => RowsKind::Delete,
    }
}

fn is_v2(t: EventType) -> bool {
    matches!(
        t,
        EventType::WRITE_ROWS_V2
            | EventType::UPDATE_ROWS_V2
            | EventType::DELETE_ROWS_V2
            | EventType::PARTIAL_UPDATE_ROWS
            | EventType::MARIA_WRITE_ROWS_COMPRESSED_V2
            | EventType::MARIA_UPDATE_ROWS_COMPRESSED_V2
            | EventType::MARIA_DELETE_ROWS_COMPRESSED_V2
    )
}

fn is_compressed(t: EventType) -> bool {
    t >= EventType::MARIA_WRITE_ROWS_COMPRESSED_V1
        && t <= EventType::MARIA_DELETE_ROWS_COMPRESSED_V2
}

/// `n` bits of `b`, the lowest first.
pub(crate) fn bitmap(b: &[u8], n: usize) -> Vec<bool> {
    (0..n).map(|i| bit_lsb(b, i)).collect()
}

impl Decoder {
    pub(crate) fn decode_rows(&mut self, t: EventType, body: &[u8]) -> Result<Rows, Error> {
        let bad = || malformed(format!("{t} event"));
        let mut r = Rd::new(body);
        let v2 = is_v2(t);
        let table_id = if post_header(self.fd.as_ref(), t, if v2 { 10 } else { 8 }) == 6 {
            u64::from(r.u32())
        } else {
            r.un(6)
        };
        let mut rows = Rows {
            kind: rows_kind(t),
            table_id,
            table: None,
            flags: r.u16(),
            extra: Vec::new(),
            present: Vec::new(),
            present_after: Vec::new(),
            rows: Vec::new(),
        };
        if v2 {
            let n = usize::from(r.u16());
            match n.checked_sub(2) {
                Some(n) => rows.extra = r.take(n).to_vec(),
                None => r.bad = true,
            }
        }
        let (n, _) = r.len_enc();
        if r.bad {
            return Err(bad());
        }
        if rows.table_id == DUMMY_TABLE_ID && n == 0 {
            return Ok(rows);
        }
        let Some(tm) = self.tables.get(&rows.table_id).cloned() else {
            return Err(Error::new(
                ErrorKind::NoTableMap,
                format!("table {}", rows.table_id),
            ));
        };
        if n != tm.columns.len() as u64 {
            return Err(malformed(format!(
                "{t} event of {n} columns for {}.{} of {}",
                tm.schema,
                tm.table,
                tm.columns.len()
            )));
        }
        let n = tm.columns.len();
        rows.present = bitmap(r.take(n.div_ceil(8)), n);
        if rows.kind == RowsKind::Update {
            rows.present_after = bitmap(r.take(n.div_ceil(8)), n);
        }
        if r.bad {
            return Err(bad());
        }
        let data = r.rest();
        let owned;
        let data = if is_compressed(t) {
            owned = self.uncompress(data)?;
            &owned[..]
        } else {
            data
        };
        let budget = self.max_rows().max(body.len().saturating_mul(2));
        let mut dec = RowDecoder {
            location: self.location.as_ref(),
            tm: &tm,
            partial: t == EventType::PARTIAL_UPDATE_ROWS,
            budget: i64::try_from(budget).unwrap_or(i64::MAX),
            before: Vec::new(),
        };
        let mut r = Rd::new(data);
        let ctx = |e: Error| e.context(&format!("{}.{}", tm.schema, tm.table));
        while !r.b.is_empty() {
            let mut row = Row::default();
            match rows.kind {
                RowsKind::Insert => {
                    row.after = Some(dec.image(&mut r, &rows.present, false).map_err(ctx)?);
                }
                RowsKind::Delete => {
                    row.before = Some(dec.image(&mut r, &rows.present, false).map_err(ctx)?);
                }
                RowsKind::Update => {
                    row.before = Some(dec.image(&mut r, &rows.present, false).map_err(ctx)?);
                    let partial = dec.partial;
                    row.after = Some(
                        dec.image(&mut r, &rows.present_after, partial)
                            .map_err(ctx)?,
                    );
                }
            }
            rows.rows.push(row);
        }
        rows.table = Some(tm);
        Ok(rows)
    }
}

/// Decodes the rows of one event.
pub(crate) struct RowDecoder<'d> {
    pub(crate) location: Option<&'d akit_observe::Zone>,
    pub(crate) tm: &'d TableMap,
    pub(crate) partial: bool,
    /// What is left of the bound of the event's values.
    pub(crate) budget: i64,
    /// The raw JSON of the last before image's columns, which a partial update's diffs apply
    /// to.
    pub(crate) before: Vec<Option<Vec<u8>>>,
}

/// The length of a value's text, as the sync role reckons it.
fn text_len(v: &Value) -> usize {
    match v {
        Value::Decimal(s) | Value::String(s) | Value::Json(s) => s.len(),
        Value::Bytes(b) => b.len(),
        _ => 0,
    }
}

fn spend(budget: &mut i64, n: usize) {
    *budget = budget.saturating_sub(i64::try_from(n).unwrap_or(i64::MAX));
}

impl RowDecoder<'_> {
    /// One image of a row: (after a partial update's value options and its partial bits) the
    /// null bits of the present columns, then their values.
    fn image(
        &mut self,
        r: &mut Rd<'_>,
        present: &[bool],
        after: bool,
    ) -> Result<Vec<Value>, Error> {
        let start = r.b.len();
        let cols = &self.tm.columns;
        let present_at = |i: usize| present.get(i).copied().unwrap_or(false);
        let mut partial_bits = None;
        if after {
            let (opts, _) = r.len_enc();
            if opts & 1 != 0 {
                // PARTIAL_JSON_UPDATES
                let nj = cols
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| present_at(*i) && c.col_type == TYPE_JSON)
                    .count();
                partial_bits = Some(bitmap(r.take(nj.div_ceil(8)), nj));
            }
        }
        let np = present.iter().filter(|p| **p).count();
        let nulls = bitmap(r.take(np.div_ceil(8)), np);
        if r.bad {
            return Err(malformed("a row's null bits"));
        }
        let keep_json = self.partial && !after;
        if keep_json {
            self.before.clear();
        }
        // Checked here too, not only after a value as fit does: rows of nulls alone take
        // their 32 bytes a value as well.
        spend(&mut self.budget, cols.len().saturating_mul(32));
        if self.budget < 0 {
            return Err(too_large("a rows event's values past MaxRowsSize"));
        }
        let mut vals = vec![Value::Null; cols.len()];
        let (mut k, mut j) = (0usize, 0usize);
        for (i, c) in cols.iter().enumerate() {
            if keep_json {
                self.before.push(None);
            }
            if !present_at(i) {
                continue;
            }
            let null = nulls.get(k).copied().unwrap_or(false);
            k = k.saturating_add(1);
            let mut is_partial = false;
            if c.col_type == TYPE_JSON {
                if let Some(bits) = &partial_bits {
                    is_partial = bits.get(j).copied().unwrap_or(false);
                    j = j.saturating_add(1);
                }
            }
            if null {
                continue;
            }
            let v = if is_partial {
                self.partial_json(r, i)
            } else if keep_json && c.col_type == TYPE_JSON {
                self.json(r, c).map(|(v, raw)| {
                    if let Some(b) = self.before.get_mut(i) {
                        *b = Some(raw.to_vec());
                    }
                    v
                })
            } else {
                self.value(r, c)
            };
            let v = v.map_err(|e| e.context(&format!("column {i} ({})", c.name)))?;
            // A value cut short is an error, of every type: fit takes zeros for a few (BIT,
            // DATE, YEAR, the old TIME, DATETIME and TIMESTAMP).
            if r.bad {
                return Err(malformed(format!(
                    "column {i} ({}): a value cut short",
                    c.name
                )));
            }
            spend(&mut self.budget, text_len(&v));
            if self.budget < 0 {
                return Err(too_large("a rows event's values past MaxRowsSize"));
            }
            if let Some(slot) = vals.get_mut(i) {
                *slot = v;
            }
        }
        if r.b.len() == start {
            return Err(malformed("an empty row"));
        }
        Ok(vals)
    }
}
