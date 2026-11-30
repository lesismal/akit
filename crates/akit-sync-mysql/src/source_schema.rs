//! What the source knows of the tables it reads (fit's `source_schema.go`): a table map's columns
//! completed from `information_schema` when the binlog does not name them
//! (`binlog_row_metadata=MINIMAL`), each table's key, and the table a DDL changes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use akit_config::sync::MysqlSource as Params;
use akit_sync::Ctx;

use crate::binlog::{
    CHARSET_BINARY, META_COLUMN_NAME, META_SIGNEDNESS, TYPE_ENUM, TYPE_SET, TableMap,
};
use crate::source::{Dialer, LogFn, LogLevel, SrcConn, included, str_of};

/// The most tables (and table IDs) whose columns and keys are kept: past it, they are forgotten
/// at the next transaction's start and read again as their table maps come.
pub(crate) const MAX_TABLES: usize = 4096;

/// The character set the source puts on a column `information_schema` says is of characters:
/// the source keeps a string's bytes as they are, so only binary or not matters.
const CHARSET_TEXT: u16 = 45; // utf8mb4_general_ci

/// A table's columns as `information_schema` has them, in order, and its primary key's columns,
/// by index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TableInfo {
    pub(crate) cols: Vec<ColInfo>,
    pub(crate) pk: Vec<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ColInfo {
    pub(crate) name: String,
    pub(crate) data_type: String,
    pub(crate) unsigned: bool,
    pub(crate) binary: bool,
    /// The values of an ENUM or a SET.
    pub(crate) enums: Option<Vec<String>>,
}

impl TableInfo {
    pub(crate) fn index(&self, name: &str) -> Option<usize> {
        self.cols
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
    }
}

/// Reads table `db.name`'s columns and primary key from `information_schema`; no columns when
/// there is no such table.
pub(crate) fn read_table(c: &mut dyn SrcConn, db: &str, name: &str) -> Result<TableInfo, String> {
    let rows = c
        .query_all(
            "SELECT COLUMN_NAME, DATA_TYPE, COLUMN_TYPE, COLLATION_NAME FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
            &[db, name],
        )
        .map_err(|e| format!("mysql: the columns of {db}.{name}: {e}"))?;
    let mut ti = TableInfo::default();
    for r in &rows {
        let cell = |i: usize| str_of(r.get(i).and_then(Option::as_deref));
        let mut ci = ColInfo {
            name: cell(0).to_owned(),
            data_type: cell(1).to_ascii_lowercase(),
            ..ColInfo::default()
        };
        let ct = cell(2).to_ascii_lowercase();
        ci.unsigned = ct.contains(" unsigned");
        match ci.data_type.as_str() {
            "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob"
            | "geometry" | "point" | "linestring" | "polygon" | "multipoint"
            | "multilinestring" | "multipolygon" | "geometrycollection" | "geomcollection"
            | "vector" => ci.binary = r.get(3).is_none_or(Option::is_none),
            "enum" | "set" => ci.enums = Some(enum_values(cell(2))),
            _ => {}
        }
        ti.cols.push(ci);
    }
    let rows = c
        .query_all(
            "SELECT COLUMN_NAME FROM information_schema.STATISTICS \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? AND INDEX_NAME = 'PRIMARY' ORDER BY SEQ_IN_INDEX",
            &[db, name],
        )
        .map_err(|e| format!("mysql: the primary key of {db}.{name}: {e}"))?;
    for r in &rows {
        if let Some(i) = ti.index(str_of(r.first().and_then(Option::as_deref))) {
            ti.pk.push(i);
        }
    }
    Ok(ti)
}

/// The values of `enum('a','b''c')` or `set(...)`.
pub(crate) fn enum_values(col_type: &str) -> Vec<String> {
    let Some(i) = col_type.find('(') else {
        return Vec::new();
    };
    let mut s = col_type
        .as_bytes()
        .get(i.saturating_add(1)..)
        .unwrap_or_default();
    let mut out = Vec::new();
    loop {
        let Some((b'\'', rest)) = s.split_first() else {
            return out;
        };
        s = rest;
        let mut v = Vec::new();
        while let Some((&c, rest)) = s.split_first() {
            if c == b'\'' {
                if let Some((b'\'', rest2)) = rest.split_first() {
                    v.push(b'\'');
                    s = rest2;
                    continue;
                }
                s = rest;
                break;
            }
            match (c, rest.split_first()) {
                (b'\\', Some((&n, rest2))) => {
                    v.push(n);
                    s = rest2;
                }
                _ => {
                    v.push(c);
                    s = rest;
                }
            }
        }
        out.push(String::from_utf8_lossy(&v).into_owned());
        match s.split_first() {
            Some((b',', rest)) => s = rest,
            _ => return out,
        }
    }
}

/// Whether a table map has optional metadata of type `t`.
fn has_meta(tm: &TableMap, t: u8) -> bool {
    1u32.checked_shl(u32::from(t))
        .is_some_and(|b| tm.metadata & b != 0)
}

/// What the source knows of the tables it reads, shared by the stream and the decoder's table
/// map hook: the second connection (for `information_schema` and `SHOW BINARY LOGS`), the
/// columns read by `db.table`, the key of each table map's table by table ID, and an error the
/// hook met, which the stream returns.
pub(crate) struct Schema {
    p: Arc<Params>,
    dial: Dialer,
    ctx: Ctx,
    log: LogFn,
    meta: Option<Box<dyn SrcConn>>,
    pub(crate) tables: HashMap<String, TableInfo>,
    pub(crate) keys: HashMap<u64, Vec<usize>>,
    pub(crate) err: Option<String>,
}

pub(crate) fn lock(m: &Mutex<Schema>) -> MutexGuard<'_, Schema> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Schema {
    pub(crate) fn new(p: Arc<Params>, dial: Dialer, ctx: Ctx, log: LogFn) -> Schema {
        Schema {
            p,
            dial,
            ctx,
            log,
            meta: None,
            tables: HashMap::new(),
            keys: HashMap::new(),
            err: None,
        }
    }

    /// The second connection, made when first needed.
    pub(crate) fn meta_conn(&mut self) -> Result<&mut Box<dyn SrcConn>, String> {
        if self.meta.is_none() {
            self.meta = Some((self.dial)(&self.ctx).map_err(|e| e.to_string())?);
        }
        self.meta
            .as_mut()
            .ok_or_else(|| "mysql: no connection".to_owned())
    }

    /// Closes the second connection after an error, so that the next use makes a new one.
    pub(crate) fn drop_meta(&mut self) {
        if let Some(mut c) = self.meta.take() {
            c.close();
        }
    }

    /// Forgets the tables' columns and keys once there are more than [`MAX_TABLES`]: at a
    /// transaction's start, whose table maps all come after it.
    pub(crate) fn bound(&mut self) {
        if self.tables.len() > MAX_TABLES {
            self.tables.clear();
        }
        if self.keys.len() > MAX_TABLES {
            self.keys.clear();
        }
    }

    /// Completes a table map of a table read with what its optional metadata lacks, from
    /// `information_schema`, and works out its key's columns (fit's `onTableMap`). An error is
    /// kept for the stream, which returns it after the decode that called this.
    pub(crate) fn complete(&mut self, tm: &mut TableMap) {
        let ns = format!("{}.{}", tm.schema, tm.table);
        if !included(&self.p, &ns) {
            self.keys.remove(&tm.table_id);
            return;
        }
        let full = has_meta(tm, META_COLUMN_NAME);
        let mut pk = Vec::new();
        if !full {
            if !self.tables.contains_key(&ns) {
                let read = match self.meta_conn() {
                    Ok(c) => read_table(c.as_mut(), &tm.schema, &tm.table),
                    Err(e) => Err(e),
                };
                let ti = match read {
                    Ok(ti) => ti,
                    Err(e) => {
                        self.drop_meta();
                        self.err = Some(e);
                        return;
                    }
                };
                if ti.cols.len() != tm.columns.len() {
                    (self.log)(
                        LogLevel::Warn,
                        &format!(
                            "{ns} has {} columns in information_schema and {} in the binlog, which was written \
                             before a change of the table: columns past the first {} are named @n by their \
                             position (binlog_row_metadata=FULL names them all)",
                            ti.cols.len(),
                            tm.columns.len(),
                            ti.cols.len().min(tm.columns.len())
                        ),
                    );
                }
                self.tables.insert(ns.clone(), ti);
            }
            let Some(ti) = self.tables.get(&ns) else {
                return;
            };
            let signed = has_meta(tm, META_SIGNEDNESS);
            for (i, c) in tm.columns.iter_mut().enumerate() {
                let Some(ci) = ti.cols.get(i) else {
                    c.name = format!("@{}", i.saturating_add(1));
                    continue;
                };
                c.name.clone_from(&ci.name);
                if !signed {
                    c.unsigned = ci.unsigned;
                }
                if c.charset == 0 {
                    c.charset = if ci.binary {
                        CHARSET_BINARY
                    } else {
                        CHARSET_TEXT
                    };
                }
                if c.enum_values.is_none() && c.col_type == TYPE_ENUM {
                    c.enum_values.clone_from(&ci.enums);
                }
                if c.set_values.is_none() && c.col_type == TYPE_SET {
                    c.set_values.clone_from(&ci.enums);
                }
            }
            pk = ti
                .pk
                .iter()
                .copied()
                .filter(|i| *i < tm.columns.len())
                .collect();
        }
        let key = if let Some(names) = self.p.keys.get(&ns) {
            let mut key = Vec::with_capacity(names.len());
            for n in names {
                match tm
                    .columns
                    .iter()
                    .position(|c| c.name.eq_ignore_ascii_case(n))
                {
                    Some(i) => key.push(i),
                    None => {
                        self.err = Some(format!(
                            "mysql: keys names column {n:?}, which {ns} does not have"
                        ));
                        return;
                    }
                }
            }
            key
        } else if full {
            tm.primary_key.clone()
        } else {
            pk
        };
        self.keys.insert(tm.table_id, key);
    }
}

impl Drop for Schema {
    fn drop(&mut self) {
        self.drop_meta();
    }
}

/// Skips ASCII whitespace (Go's `\s`).
fn skip_ws(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|c| c.is_ascii_whitespace()).count();
    s.get(n..).unwrap_or_default()
}

/// `s` after keyword `kw` (any case) and the whitespace after it, which there must be.
fn keyword<'a>(s: &'a [u8], kw: &str) -> Option<&'a [u8]> {
    let head = s.get(..kw.len())?;
    if !head.eq_ignore_ascii_case(kw.as_bytes()) {
        return None;
    }
    let rest = s.get(kw.len()..)?;
    if !rest.first().is_some_and(u8::is_ascii_whitespace) {
        return None;
    }
    Some(skip_ws(rest))
}

/// A table's name in a DDL, quoted with backticks or not, and what follows it.
fn identifier(s: &[u8]) -> Option<(String, &[u8])> {
    if let Some(rest) = s.strip_prefix(b"`") {
        let mut v = Vec::new();
        let mut r = rest;
        loop {
            match r.split_first() {
                Some((b'`', after)) => {
                    if let Some(after2) = after.strip_prefix(b"`") {
                        v.push(b'`');
                        r = after2;
                        continue;
                    }
                    if v.is_empty() {
                        return None;
                    }
                    return Some((String::from_utf8_lossy(&v).into_owned(), after));
                }
                Some((&c, after)) => {
                    v.push(c);
                    r = after;
                }
                None => return None,
            }
        }
    }
    let n = s
        .iter()
        .take_while(|c| !c.is_ascii_whitespace() && !matches!(c, b'.' | b',' | b';' | b'(' | b'`'))
        .count();
    if n == 0 {
        return None;
    }
    let (id, rest) = s.split_at_checked(n)?;
    Some((String::from_utf8_lossy(id).into_owned(), rest))
}

/// The table a DDL changes, `db.table`, with `db` the statement's default database unless it
/// names one; `None` when it is not a table's DDL (fit's `ddlTableRE`).
pub(crate) fn ddl_table(sql: &str, db: &str) -> Option<String> {
    let mut s = sql.trim().as_bytes();
    s = ["CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME"]
        .iter()
        .find_map(|k| keyword(s, k))?;
    while let Some(r) = ["TEMPORARY", "ONLINE", "OFFLINE", "IGNORE"]
        .iter()
        .find_map(|k| keyword(s, k))
    {
        s = r;
    }
    if let Some(r) = keyword(s, "TABLE") {
        s = r;
    } else {
        let after_prefix = ["UNIQUE", "FULLTEXT", "SPATIAL"]
            .iter()
            .find_map(|k| keyword(s, k))
            .and_then(|r| keyword(r, "INDEX"));
        let r = after_prefix.or_else(|| keyword(s, "INDEX"))?;
        let (_, r) = identifier(r)?;
        if !r.first().is_some_and(u8::is_ascii_whitespace) {
            return None;
        }
        s = keyword(skip_ws(r), "ON")?;
    }
    if let Some(r) = keyword(s, "IF") {
        let r = keyword(r, "NOT").unwrap_or(r);
        if let Some(r) = keyword(r, "EXISTS") {
            s = r;
        }
    }
    let (a, rest) = identifier(s)?;
    let qualified = skip_ws(rest)
        .strip_prefix(b".")
        .and_then(|r| identifier(skip_ws(r)));
    match qualified {
        Some((b, _)) => Some(format!("{a}.{b}")),
        None if db.is_empty() => None,
        None => Some(format!("{db}.{a}")),
    }
}

/// A statement's first word, `#` for a comment.
pub(crate) fn first_word(s: &str) -> &str {
    if s.starts_with('#') || s.starts_with("/*") {
        return "#";
    }
    match s.find([' ', '\t', '\n', '\r', '(', ';']) {
        Some(i) => s.get(..i).unwrap_or(s),
        None => s,
    }
}

/// Whether a statement of first word `word` (in capitals) is a DDL.
pub(crate) fn is_ddl(word: &str) -> bool {
    matches!(word, "CREATE" | "ALTER" | "DROP" | "RENAME" | "TRUNCATE")
}
