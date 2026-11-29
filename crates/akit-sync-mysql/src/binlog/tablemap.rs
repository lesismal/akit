//! The table map and its optional metadata (fit's `tablemap.go`).

use std::sync::Arc;

use super::rd::{self, Rd};
use super::{Decoder, Error, EventType, MAX_COLUMNS, malformed, post_header};

#[allow(missing_docs)]
mod types {
    //! Column types, as the binlog has them.
    pub const TYPE_DECIMAL: u8 = 0x00;
    pub const TYPE_TINY: u8 = 0x01;
    pub const TYPE_SHORT: u8 = 0x02;
    pub const TYPE_LONG: u8 = 0x03;
    pub const TYPE_FLOAT: u8 = 0x04;
    pub const TYPE_DOUBLE: u8 = 0x05;
    pub const TYPE_NULL: u8 = 0x06;
    pub const TYPE_TIMESTAMP: u8 = 0x07;
    pub const TYPE_LONGLONG: u8 = 0x08;
    pub const TYPE_INT24: u8 = 0x09;
    pub const TYPE_DATE: u8 = 0x0a;
    pub const TYPE_TIME: u8 = 0x0b;
    pub const TYPE_DATETIME: u8 = 0x0c;
    pub const TYPE_YEAR: u8 = 0x0d;
    pub const TYPE_NEWDATE: u8 = 0x0e;
    pub const TYPE_VARCHAR: u8 = 0x0f;
    pub const TYPE_BIT: u8 = 0x10;
    pub const TYPE_TIMESTAMP2: u8 = 0x11;
    pub const TYPE_DATETIME2: u8 = 0x12;
    pub const TYPE_TIME2: u8 = 0x13;
    pub const TYPE_VECTOR: u8 = 0xf2;
    pub const TYPE_JSON: u8 = 0xf5;
    pub const TYPE_NEWDECIMAL: u8 = 0xf6;
    pub const TYPE_ENUM: u8 = 0xf7;
    pub const TYPE_SET: u8 = 0xf8;
    pub const TYPE_TINY_BLOB: u8 = 0xf9;
    pub const TYPE_MEDIUM_BLOB: u8 = 0xfa;
    pub const TYPE_LONG_BLOB: u8 = 0xfb;
    pub const TYPE_BLOB: u8 = 0xfc;
    pub const TYPE_VAR_STRING: u8 = 0xfd;
    pub const TYPE_STRING: u8 = 0xfe;
    pub const TYPE_GEOMETRY: u8 = 0xff;

    /// Optional metadata types.
    pub const META_SIGNEDNESS: u8 = 1;
    pub const META_DEFAULT_CHARSET: u8 = 2;
    pub const META_COLUMN_CHARSET: u8 = 3;
    pub const META_COLUMN_NAME: u8 = 4;
    pub const META_SET_STR_VALUE: u8 = 5;
    pub const META_ENUM_STR_VALUE: u8 = 6;
    pub const META_GEOMETRY_TYPE: u8 = 7;
    pub const META_SIMPLE_PRIMARY_KEY: u8 = 8;
    pub const META_PRIMARY_KEY_WITH_PREFIX: u8 = 9;
    pub const META_ENUM_AND_SET_DEFAULT_CHARSET: u8 = 10;
    pub const META_ENUM_AND_SET_COLUMN_CHARSET: u8 = 11;
    pub const META_COLUMN_VISIBILITY: u8 = 12;
}

pub use types::*;

/// The collation ID of binary strings.
pub const CHARSET_BINARY: u16 = 63;

/// A column of a table map: its type and metadata, and what the optional metadata told of it
/// (`binlog_row_metadata` `MINIMAL` or `FULL`, MySQL 8.0 and MariaDB 10.5 on). A source that
/// knows more (from `information_schema`) may fill in `name`, `unsigned`, `charset`,
/// `enum_values` and `set_values` in [`Decoder::on_table_map`], before the rows events of the
/// table map are decoded; the values decoded follow them:
///
/// - the integer types are `Int`, or `Uint` when `unsigned`; YEAR is an `Int`;
/// - FLOAT and DOUBLE are `Float`s (a FLOAT as its shortest decimal);
/// - DECIMAL is a `Decimal`, its text;
/// - DATE is a `Date`, DATETIME a `Time` in the decoder's location, TIMESTAMP a `Time` in UTC,
///   each with its fraction; a zero date, or one with zero parts, which neither can hold, is a
///   `String` of how MySQL writes it;
/// - TIME is a `String`, `[-]HH:MM:SS` with its fraction's digits;
/// - character strings (CHAR, VARCHAR, TEXT) are `String`s of their bytes, in the column's
///   character set (not converted; bytes that are not UTF-8, which a Rust string cannot hold,
///   make `Bytes`); binary ones (`charset` is [`CHARSET_BINARY`]: BINARY, VARBINARY, BLOB) are
///   `Bytes`; with the charset unknown (0), CHAR and VARCHAR are `String`s, BLOB and TEXT
///   `Bytes`;
/// - BIT is a `Uint`;
/// - ENUM and SET are `String`s of their names (a SET's joined by commas) when `enum_values` and
///   `set_values` are known, else a `Uint` of the index or the bits;
/// - JSON (MySQL's binary form) is `Json`, its text; GEOMETRY is `Bytes` (the SRID and the WKB);
///   VECTOR is `Bytes`;
/// - NULL is `Null`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Column {
    /// The column's type; a CHAR, ENUM or SET is [`TYPE_STRING`] in the table map, and its real
    /// type here.
    pub col_type: u8,
    /// The type's metadata (lengths, precision, fraction digits).
    pub meta: u16,
    /// Whether the column may be NULL.
    pub nullable: bool,
    /// The column's name, "" when unknown.
    pub name: String,
    /// Whether a numeric column is unsigned.
    pub unsigned: bool,
    /// The column's collation ID, 0 when unknown; [`CHARSET_BINARY`] for a binary string.
    pub charset: u16,
    /// An ENUM's names, `None` when unknown.
    pub enum_values: Option<Vec<String>>,
    /// A SET's names, `None` when unknown.
    pub set_values: Option<Vec<String>>,
    /// The type of a GEOMETRY column (0 for any).
    pub geometry_type: u64,
    /// An invisible column (MySQL 8.0.23).
    pub invisible: bool,
}

/// Ties a table ID to a table and its columns, for the rows events after it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableMap {
    /// The table's ID in this binlog.
    pub table_id: u64,
    /// The event's flags.
    pub flags: u16,
    /// The database.
    pub schema: String,
    /// The table.
    pub table: String,
    /// The columns.
    pub columns: Vec<Column>,
    /// The primary key's columns, by index, from `binlog_row_metadata=FULL`.
    pub primary_key: Vec<usize>,
    /// The length of each primary key column's prefix (0 for the whole).
    pub primary_key_prefix: Vec<u32>,
    /// The optional metadata the table map had, a bit for each type (`1 << META_SIGNEDNESS`,
    /// ...).
    pub metadata: u32,
}

impl Decoder {
    pub(crate) fn decode_table_map(&mut self, body: &[u8]) -> Result<Arc<TableMap>, Error> {
        let bad = || malformed("table map event");
        let mut r = Rd::new(body);
        let table_id = if post_header(self.fd.as_ref(), EventType::TABLE_MAP, 8) == 6 {
            u64::from(r.u32())
        } else {
            r.un(6)
        };
        let mut tm = TableMap {
            table_id,
            flags: r.u16(),
            ..TableMap::default()
        };
        let n = usize::from(r.u8());
        tm.schema = rd::text(r.take(n));
        r.take(1);
        let n = usize::from(r.u8());
        tm.table = rd::text(r.take(n));
        r.take(1);
        let (n, _) = r.len_enc();
        if r.bad {
            return Err(bad());
        }
        if n > MAX_COLUMNS as u64 || n > r.b.len() as u64 {
            return Err(malformed(format!("table map of {n} columns")));
        }
        let n = rd::size(n);
        let types = r.take(n);
        let mut meta = Rd::new(r.len_enc_bytes());
        let nulls = r.take(n.div_ceil(8));
        if r.bad {
            return Err(bad());
        }
        tm.columns = Vec::with_capacity(n);
        for (i, &t) in types.iter().enumerate() {
            let mut c = Column {
                col_type: t,
                nullable: bit_lsb(nulls, i),
                ..Column::default()
            };
            match t {
                TYPE_FLOAT | TYPE_DOUBLE | TYPE_BLOB | TYPE_TINY_BLOB | TYPE_MEDIUM_BLOB
                | TYPE_LONG_BLOB | TYPE_GEOMETRY | TYPE_JSON | TYPE_VECTOR | TYPE_TIMESTAMP2
                | TYPE_DATETIME2 | TYPE_TIME2 => c.meta = u16::from(meta.u8()),
                TYPE_VARCHAR | TYPE_VAR_STRING | TYPE_BIT => c.meta = meta.u16(),
                TYPE_NEWDECIMAL | TYPE_STRING | TYPE_ENUM | TYPE_SET => {
                    let hi = meta.u8();
                    c.meta = u16::from_be_bytes([hi, meta.u8()]);
                }
                _ => {}
            }
            if matches!(t, TYPE_STRING | TYPE_ENUM | TYPE_SET) {
                (c.col_type, c.meta) = string_type(t, c.meta);
            }
            tm.columns.push(c);
        }
        if meta.bad {
            return Err(malformed("table map's column metadata"));
        }
        let mariadb = self
            .fd
            .as_ref()
            .is_some_and(super::FormatDescription::mariadb);
        tm.optional(r.rest(), mariadb)?;
        if let Some(hook) = &mut self.on_table_map {
            hook(&mut tm);
        }
        let tm = Arc::new(tm);
        if self.tables.len() >= self.max_tables() {
            self.tables = std::collections::HashMap::new();
        }
        self.tables.insert(tm.table_id, Arc::clone(&tm));
        Ok(tm)
    }
}

/// Bit `i` of bitmap `b`, the lowest bit of each byte first.
pub(crate) fn bit_lsb(b: &[u8], i: usize) -> bool {
    b.get(i / 8).is_some_and(|c| c & (1u8 << (i % 8)) != 0)
}

/// Bit `i` of bitmap `b`, the highest bit of each byte first.
fn bit_msb(b: &[u8], i: usize) -> bool {
    b.get(i / 8).is_some_and(|c| c & (0x80u8 >> (i % 8)) != 0)
}

/// A STRING column's metadata: its real type (STRING, ENUM or SET) in the first byte and its
/// length in the second, with the length's two high bits in the first byte's bits 4 and 5,
/// inverted, for a CHAR of more than 255 bytes. Returns the real type and the length.
pub(crate) fn string_type(t: u8, meta: u16) -> (u8, u16) {
    if meta < 256 {
        return (t, meta);
    }
    let [mut hi, lo] = meta.to_be_bytes();
    let mut n = u16::from(lo);
    if hi & 0x30 != 0x30 {
        n |= u16::from((hi & 0x30) ^ 0x30) << 4;
        hi |= 0x30;
    }
    (hi, n)
}

/// The columns each piece of optional metadata covers.
fn is_numeric(t: u8) -> bool {
    matches!(
        t,
        TYPE_TINY
            | TYPE_SHORT
            | TYPE_INT24
            | TYPE_LONG
            | TYPE_LONGLONG
            | TYPE_FLOAT
            | TYPE_DOUBLE
            | TYPE_NEWDECIMAL
            | TYPE_DECIMAL
            | TYPE_YEAR
    )
}

fn is_character(t: u8) -> bool {
    matches!(
        t,
        TYPE_STRING
            | TYPE_VAR_STRING
            | TYPE_VARCHAR
            | TYPE_BLOB
            | TYPE_TINY_BLOB
            | TYPE_MEDIUM_BLOB
            | TYPE_LONG_BLOB
    )
}

/// MariaDB's character columns, which count GEOMETRY.
fn is_maria_character(t: u8) -> bool {
    is_character(t) || t == TYPE_GEOMETRY
}

fn is_enum_set(t: u8) -> bool {
    t == TYPE_ENUM || t == TYPE_SET
}

fn any(_: u8) -> bool {
    true
}

/// A collation ID: Go's `uint16(v)`, its low bits.
fn charset(v: u64) -> u16 {
    let [a, b, ..] = v.to_le_bytes();
    u16::from_le_bytes([a, b])
}

impl TableMap {
    /// Reads the optional metadata, type, length and value each.
    fn optional(&mut self, b: &[u8], mariadb: bool) -> Result<(), Error> {
        let mut r = Rd::new(b);
        let chars: fn(u8) -> bool = if mariadb {
            is_maria_character
        } else {
            is_character
        };
        while !r.b.is_empty() {
            let t = r.u8();
            let mut v = Rd::new(r.len_enc_bytes());
            if r.bad {
                return Err(malformed("table map's optional metadata"));
            }
            if t < 32 {
                self.metadata |= 1u32 << t;
            }
            match t {
                META_SIGNEDNESS => self.bits_to(&mut v, is_numeric, |c| c.unsigned = true)?,
                META_DEFAULT_CHARSET => self.default_charset(&mut v, chars)?,
                META_ENUM_AND_SET_DEFAULT_CHARSET => self.default_charset(&mut v, is_enum_set)?,
                META_COLUMN_CHARSET => {
                    self.each_column(&mut v, chars, |c, v| c.charset = charset(v.packed()))?;
                }
                META_ENUM_AND_SET_COLUMN_CHARSET => {
                    self.each_column(&mut v, is_enum_set, |c, v| c.charset = charset(v.packed()))?;
                }
                META_COLUMN_NAME => {
                    self.each_column(&mut v, any, |c, v| c.name = rd::text(v.len_enc_bytes()))?;
                }
                META_SET_STR_VALUE => {
                    self.each_column(&mut v, |t| t == TYPE_SET, |c, v| c.set_values = strings(v))?;
                }
                META_ENUM_STR_VALUE => self.each_column(
                    &mut v,
                    |t| t == TYPE_ENUM,
                    |c, v| c.enum_values = strings(v),
                )?,
                META_GEOMETRY_TYPE => self.each_column(
                    &mut v,
                    |t| t == TYPE_GEOMETRY,
                    |c, v| c.geometry_type = v.packed(),
                )?,
                META_SIMPLE_PRIMARY_KEY | META_PRIMARY_KEY_WITH_PREFIX => {
                    while !v.b.is_empty() && !v.bad {
                        let i = v.packed();
                        let p = if t == META_PRIMARY_KEY_WITH_PREFIX {
                            v.packed()
                        } else {
                            0
                        };
                        let i = rd::size(i);
                        if i >= self.columns.len() || self.primary_key.len() >= self.columns.len() {
                            v.bad = true;
                            break;
                        }
                        self.primary_key.push(i);
                        self.primary_key_prefix
                            .push(u32::try_from(p.min(1 << 31)).unwrap_or(1 << 31));
                    }
                }
                META_COLUMN_VISIBILITY => {
                    // A bit set is a visible column.
                    for c in &mut self.columns {
                        c.invisible = true;
                    }
                    self.bits_to(&mut v, any, |c| c.invisible = false)?;
                }
                _ => {}
            }
            if v.bad {
                return Err(malformed(format!("table map's optional metadata {t}")));
            }
        }
        Ok(())
    }

    /// Reads a bitmap, the highest bit first, of the columns of `which`, and calls `set` for
    /// each column whose bit is set.
    fn bits_to(
        &mut self,
        v: &mut Rd<'_>,
        which: fn(u8) -> bool,
        set: fn(&mut Column),
    ) -> Result<(), Error> {
        let mut k = 0usize;
        for c in &mut self.columns {
            if !which(c.col_type) {
                continue;
            }
            if k / 8 >= v.b.len() {
                return Err(malformed(
                    "table map's optional metadata: a bitmap too short",
                ));
            }
            if bit_msb(v.b, k) {
                set(c);
            }
            k = k.saturating_add(1);
        }
        v.b = &[];
        Ok(())
    }

    /// Calls `read` for each column of `which`, in order.
    fn each_column(
        &mut self,
        v: &mut Rd<'_>,
        which: fn(u8) -> bool,
        read: impl Fn(&mut Column, &mut Rd<'_>),
    ) -> Result<(), Error> {
        for (i, c) in self.columns.iter_mut().enumerate() {
            if !which(c.col_type) {
                continue;
            }
            read(c, v);
            if v.bad {
                return Err(malformed(format!(
                    "table map's optional metadata of column {i}"
                )));
            }
        }
        Ok(())
    }

    /// Reads a default charset and the columns of `which` that have another: pairs of the
    /// column's index among them and its charset.
    fn default_charset(&mut self, v: &mut Rd<'_>, which: fn(u8) -> bool) -> Result<(), Error> {
        let def = charset(v.packed());
        let mut cols = Vec::new();
        for (i, c) in self.columns.iter_mut().enumerate() {
            if which(c.col_type) {
                c.charset = def;
                cols.push(i);
            }
        }
        while !v.b.is_empty() && !v.bad {
            let i = v.packed();
            let cs = charset(v.packed());
            let col = cols
                .get(rd::size(i))
                .and_then(|&k| self.columns.get_mut(k))
                .ok_or_else(|| {
                    malformed(format!(
                        "table map's default charset of column {i} of {}",
                        cols.len()
                    ))
                })?;
            col.charset = cs;
        }
        Ok(())
    }
}

/// A count and as many length-encoded strings.
fn strings(r: &mut Rd<'_>) -> Option<Vec<String>> {
    let n = r.packed();
    if n > r.b.len() as u64 {
        r.bad = true;
        return None;
    }
    Some((0..n).map(|_| rd::text(r.len_enc_bytes())).collect())
}
