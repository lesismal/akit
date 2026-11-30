//! TDS's data types, collations and code pages, uniqueidentifiers, and columns (fit's
//! `types.go`, its first half).

use std::fmt;

use super::value::Value;
use super::{Error, refused};

/// `NULLTYPE`.
pub const TYPE_NULL: u8 = 0x1f;
/// `tinyint`, fixed.
pub const TYPE_INT1: u8 = 0x30;
/// `bit`, fixed.
pub const TYPE_BIT: u8 = 0x32;
/// `smallint`, fixed.
pub const TYPE_INT2: u8 = 0x34;
/// `int`, fixed.
pub const TYPE_INT4: u8 = 0x38;
/// `smalldatetime`, fixed.
pub const TYPE_DATETIME4: u8 = 0x3a;
/// `real`, fixed.
pub const TYPE_FLOAT4: u8 = 0x3b;
/// `money`, fixed.
pub const TYPE_MONEY: u8 = 0x3c;
/// `datetime`, fixed.
pub const TYPE_DATETIME: u8 = 0x3d;
/// `float`, fixed.
pub const TYPE_FLOAT8: u8 = 0x3e;
/// `smallmoney`, fixed.
pub const TYPE_MONEY4: u8 = 0x7a;
/// `bigint`, fixed.
pub const TYPE_INT8: u8 = 0x7f;
/// `uniqueidentifier`.
pub const TYPE_GUID: u8 = 0x24;
/// The integers, nullable.
pub const TYPE_INTN: u8 = 0x26;
/// `decimal`, legacy.
pub const TYPE_DECIMAL: u8 = 0x37;
/// `numeric`, legacy.
pub const TYPE_NUMERIC: u8 = 0x3f;
/// `bit`, nullable.
pub const TYPE_BITN: u8 = 0x68;
/// `decimal`.
pub const TYPE_DECIMALN: u8 = 0x6a;
/// `numeric`.
pub const TYPE_NUMERICN: u8 = 0x6c;
/// `real` and `float`, nullable.
pub const TYPE_FLOATN: u8 = 0x6d;
/// `money` and `smallmoney`, nullable.
pub const TYPE_MONEYN: u8 = 0x6e;
/// `datetime` and `smalldatetime`, nullable.
pub const TYPE_DATETIMEN: u8 = 0x6f;
/// `date`.
pub const TYPE_DATEN: u8 = 0x28;
/// `time`.
pub const TYPE_TIMEN: u8 = 0x29;
/// `datetime2`.
pub const TYPE_DATETIME2N: u8 = 0x2a;
/// `datetimeoffset`.
pub const TYPE_DATETIMEOFFSET: u8 = 0x2b;
/// `char`, legacy.
pub const TYPE_CHAR: u8 = 0x2f;
/// `varchar`, legacy.
pub const TYPE_VARCHAR: u8 = 0x27;
/// `binary`, legacy.
pub const TYPE_BINARY: u8 = 0x2d;
/// `varbinary`, legacy.
pub const TYPE_VARBINARY: u8 = 0x25;
/// `varbinary`.
pub const TYPE_BIGVARBINARY: u8 = 0xa5;
/// `varchar`.
pub const TYPE_BIGVARCHAR: u8 = 0xa7;
/// `binary`.
pub const TYPE_BIGBINARY: u8 = 0xad;
/// `char`.
pub const TYPE_BIGCHAR: u8 = 0xaf;
/// `nvarchar`.
pub const TYPE_NVARCHAR: u8 = 0xe7;
/// `nchar`.
pub const TYPE_NCHAR: u8 = 0xef;
/// `xml`.
pub const TYPE_XML: u8 = 0xf1;
/// A CLR type: `geography`, `geometry`, `hierarchyid`, a user's.
pub const TYPE_UDT: u8 = 0xf0;
/// `text`.
pub const TYPE_TEXT: u8 = 0x23;
/// `image`.
pub const TYPE_IMAGE: u8 = 0x22;
/// `ntext`.
pub const TYPE_NTEXT: u8 = 0x63;
/// `sql_variant`.
pub const TYPE_VARIANT: u8 = 0x62;

/// The user type of a `rowversion` (`timestamp`) column, sent as `binary(8)`.
pub(crate) const USER_TYPE_TIMESTAMP: u32 = 0x50;

/// The size of a fixed type's value, `None` for the others.
pub(crate) fn fixed_size(t: u8) -> Option<usize> {
    match t {
        TYPE_NULL => Some(0),
        TYPE_INT1 | TYPE_BIT => Some(1),
        TYPE_INT2 => Some(2),
        TYPE_INT4 | TYPE_DATETIME4 | TYPE_FLOAT4 | TYPE_MONEY4 => Some(4),
        TYPE_MONEY | TYPE_DATETIME | TYPE_FLOAT8 | TYPE_INT8 => Some(8),
        _ => None,
    }
}

/// The bytes a `time` of `scale` takes.
pub(crate) fn time_len(scale: u8) -> usize {
    match scale {
        0..=2 => 3,
        3..=4 => 4,
        _ => 5,
    }
}

/// The bytes a decimal of precision `p` takes, its sign byte included.
pub(crate) fn decimal_len(p: u8) -> usize {
    match p {
        0..=9 => 5,
        10..=19 => 9,
        20..=28 => 13,
        _ => 17,
    }
}

/// A `uniqueidentifier`, in the order of its text (RFC 4122), not the mixed byte order SQL
/// Server sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct Uuid(pub [u8; 16]);

impl Uuid {
    /// A UUID's text, with or without braces and dashes.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when `s` is not 32 hex digits so written.
    pub fn parse(s: &str) -> Result<Uuid, Error> {
        let bad = || refused(format!("{s:?} is not a uniqueidentifier"));
        let t: Vec<u8> = s
            .trim_matches(|c| c == '{' || c == '}')
            .bytes()
            .filter(|&b| b != b'-')
            .collect();
        if t.len() != 32 {
            return Err(bad());
        }
        let mut u = [0u8; 16];
        for (o, pair) in u.iter_mut().zip(t.chunks_exact(2)) {
            let hi = pair.first().and_then(|&c| hex_digit(c)).ok_or_else(bad)?;
            let lo = pair.get(1).and_then(|&c| hex_digit(c)).ok_or_else(bad)?;
            *o = (hi << 4) | lo;
        }
        Ok(Uuid(u))
    }

    /// The UUID in SQL Server's byte order, or back: its first three groups byte-swapped.
    #[must_use]
    pub fn swapped(self) -> Uuid {
        let mut u = self.0;
        u[..4].reverse();
        u[4..6].reverse();
        u[6..8].reverse();
        Uuid(u)
    }
}

fn hex_digit(c: u8) -> Option<u8> {
    char::from(c)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, b) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{b:02X}")?;
        }
        Ok(())
    }
}

/// A COLLATION as TDS sends it: the LCID and flags, then the sort ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Collation(pub [u8; 5]);

impl Collation {
    /// Whether it is a UTF-8 collation (SQL Server 2019 and later, `_UTF8`).
    #[must_use]
    pub fn utf8(self) -> bool {
        self.0[3] & 0x04 != 0
    }

    /// The collation's locale.
    #[must_use]
    pub fn lcid(self) -> u32 {
        u32::from_le_bytes([self.0[0], self.0[1], self.0[2], self.0[3]]) & 0xfffff
    }

    /// Whether it is all zeros: no collation.
    #[must_use]
    pub fn is_none(self) -> bool {
        self.0 == [0; 5]
    }

    /// The code page char and varchar values are in: 65001 for a UTF-8 collation, 1252 for the
    /// Latin collations, 0 for one the client does not decode (whose non-ASCII values come as
    /// their bytes).
    #[must_use]
    pub fn code_page(self) -> u32 {
        if self.utf8() {
            return 65001;
        }
        let sort = self.0[4];
        if sort != 0 {
            if matches!(sort, 51..=54 | 183..=186 | 71 | 72) {
                return 1252;
            }
            return 0;
        }
        match self.lcid() & 0x3ff {
            0x03 | 0x06 | 0x07 | 0x09 | 0x0a | 0x0b | 0x0c | 0x0f | 0x10 | 0x13 | 0x14 | 0x16
            | 0x1d | 0x21 | 0x2d | 0x36 | 0x38 | 0x3e | 0x41 | 0x56 => 1252,
            _ => 0,
        }
    }
}

/// The characters of the bytes 0x80 to 0x9f in code page 1252; the rest are Latin-1's.
const CP1252: [u32; 32] = [
    0x20ac, 0x81, 0x201a, 0x0192, 0x201e, 0x2026, 0x2020, 0x2021, 0x02c6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x8d, 0x017d, 0x8f, 0x90, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014,
    0x02dc, 0x2122, 0x0161, 0x203a, 0x0153, 0x9d, 0x017e, 0x0178,
];

/// A char or varchar value decoded in the collation's code page: a string, or its bytes when
/// the client cannot decode it (or a UTF-8 collation's value is not UTF-8).
pub(crate) fn decode_chars(c: Collation, b: &[u8]) -> Value {
    if b.is_ascii() {
        return Value::String(b.iter().map(|&x| char::from(x)).collect());
    }
    match c.code_page() {
        65001 => match String::from_utf8(b.to_vec()) {
            Ok(s) => Value::String(s),
            Err(e) => Value::Bytes(e.into_bytes()),
        },
        1252 => Value::String(
            b.iter()
                .map(|&x| {
                    let high = usize::from(x)
                        .checked_sub(0x80)
                        .and_then(|i| CP1252.get(i))
                        .and_then(|&u| char::from_u32(u));
                    high.unwrap_or(char::from(x))
                })
                .collect(),
        ),
        _ => Value::Bytes(b.to_vec()),
    }
}

/// `s` encoded in the collation's code page.
pub(crate) fn encode_chars(c: Collation, s: &str) -> Result<Vec<u8>, Error> {
    let cp = c.code_page();
    if cp == 65001 {
        return Ok(s.as_bytes().to_vec());
    }
    let mut b = Vec::with_capacity(s.len());
    for r in s.chars() {
        let u = u32::from(r);
        let byte = match u8::try_from(u) {
            Ok(x) if x < 0x80 || cp == 1252 && x >= 0xa0 => Some(x),
            _ if cp == 1252 => CP1252
                .iter()
                .position(|&x| x == u)
                .and_then(|i| u8::try_from(i).ok())
                .map(|i| 0x80 | i),
            _ => None,
        };
        if let Some(x) = byte {
            b.push(x);
            continue;
        }
        return Err(refused(format!(
            "{r:?} is not in the column's code page {cp} (use nvarchar)"
        )));
    }
    Ok(b)
}

/// How a type's values carry their length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Fixed,
    Byte,
    UShort,
    Plp,
    Text,
    Variant,
}

/// A column of a result set, or the type of a parameter or of a bulk load's column.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Column {
    /// The column's name.
    pub name: String,
    /// The user type: [`USER_TYPE_TIMESTAMP`](Column::is_timestamp) for a rowversion.
    pub user_type: u32,
    /// The flags: nullable, identity, computed.
    pub flags: u16,
    /// The TDS type, one of the `TYPE_` constants.
    pub ty: u8,
    /// The type's length in bytes; -1 for the max types, xml and CLR types (PLP streams).
    pub size: i64,
    /// A decimal's precision.
    pub precision: u8,
    /// A decimal's scale, or a time's.
    pub scale: u8,
    /// The collation of char data.
    pub collation: Collation,
    /// A CLR type's name (`geography`, `hierarchyid`).
    pub udt_name: String,
}

impl Column {
    /// A column of type `ty` and `size`, the rest empty.
    #[must_use]
    pub fn new(ty: u8, size: i64) -> Column {
        Column {
            ty,
            size,
            ..Column::default()
        }
    }

    /// Whether the column may hold NULL.
    #[must_use]
    pub fn nullable(&self) -> bool {
        self.flags & 0x01 != 0
    }

    /// Whether it is an identity column.
    #[must_use]
    pub fn identity(&self) -> bool {
        self.flags & 0x10 != 0
    }

    /// Whether it is computed.
    #[must_use]
    pub fn computed(&self) -> bool {
        self.flags & 0x20 != 0
    }

    /// Whether it is a `rowversion` (`timestamp`).
    #[must_use]
    pub fn is_timestamp(&self) -> bool {
        self.user_type == USER_TYPE_TIMESTAMP
    }

    pub(crate) fn kind(&self) -> Kind {
        match self.ty {
            TYPE_NULL | TYPE_INT1 | TYPE_BIT | TYPE_INT2 | TYPE_INT4 | TYPE_DATETIME4
            | TYPE_FLOAT4 | TYPE_MONEY | TYPE_DATETIME | TYPE_FLOAT8 | TYPE_MONEY4 | TYPE_INT8 => {
                Kind::Fixed
            }
            TYPE_BIGVARBINARY | TYPE_BIGVARCHAR | TYPE_BIGBINARY | TYPE_BIGCHAR | TYPE_NVARCHAR
            | TYPE_NCHAR => {
                if self.size < 0 {
                    Kind::Plp
                } else {
                    Kind::UShort
                }
            }
            TYPE_XML | TYPE_UDT => Kind::Plp,
            TYPE_TEXT | TYPE_IMAGE | TYPE_NTEXT => Kind::Text,
            TYPE_VARIANT => Kind::Variant,
            _ => Kind::Byte,
        }
    }

    /// The column's type as SQL writes it: `int`, `decimal(18,2)`, `nvarchar(max)`,
    /// `datetime2(7)`.
    #[must_use]
    pub fn type_name(&self) -> String {
        let sized = |name: &str, div: i64| {
            if self.size < 0 {
                format!("{name}(max)")
            } else {
                format!("{name}({})", self.size.checked_div(div).unwrap_or(0).max(1))
            }
        };
        let small = self.size == 4;
        let s = match self.ty {
            TYPE_INT1 => "tinyint",
            TYPE_BIT | TYPE_BITN => "bit",
            TYPE_INT2 => "smallint",
            TYPE_INT4 => "int",
            TYPE_INT8 => "bigint",
            TYPE_INTN => match self.size {
                1 => "tinyint",
                2 => "smallint",
                4 => "int",
                8 => "bigint",
                _ => "",
            },
            TYPE_FLOAT4 => "real",
            TYPE_FLOAT8 => "float",
            TYPE_FLOATN if small => "real",
            TYPE_FLOATN => "float",
            TYPE_MONEY => "money",
            TYPE_MONEY4 => "smallmoney",
            TYPE_MONEYN if small => "smallmoney",
            TYPE_MONEYN => "money",
            TYPE_DATETIME => "datetime",
            TYPE_DATETIME4 => "smalldatetime",
            TYPE_DATETIMEN if small => "smalldatetime",
            TYPE_DATETIMEN => "datetime",
            TYPE_DECIMAL | TYPE_DECIMALN => {
                return format!("decimal({},{})", self.precision, self.scale);
            }
            TYPE_NUMERIC | TYPE_NUMERICN => {
                return format!("numeric({},{})", self.precision, self.scale);
            }
            TYPE_GUID => "uniqueidentifier",
            TYPE_DATEN => "date",
            TYPE_TIMEN => return format!("time({})", self.scale),
            TYPE_DATETIME2N => return format!("datetime2({})", self.scale),
            TYPE_DATETIMEOFFSET => return format!("datetimeoffset({})", self.scale),
            TYPE_BIGCHAR | TYPE_CHAR => return sized("char", 1),
            TYPE_BIGVARCHAR | TYPE_VARCHAR => return sized("varchar", 1),
            TYPE_NCHAR => return sized("nchar", 2),
            TYPE_NVARCHAR => return sized("nvarchar", 2),
            TYPE_BIGBINARY | TYPE_BINARY if self.is_timestamp() => "timestamp",
            TYPE_BIGBINARY | TYPE_BINARY => return sized("binary", 1),
            TYPE_BIGVARBINARY | TYPE_VARBINARY => return sized("varbinary", 1),
            TYPE_XML => "xml",
            TYPE_TEXT => "text",
            TYPE_NTEXT => "ntext",
            TYPE_IMAGE => "image",
            TYPE_VARIANT => "sql_variant",
            TYPE_UDT => return self.udt_name.clone(),
            t => return format!("type 0x{t:02x}"),
        };
        s.to_owned()
    }
}

/// The column type of a SQL type name, as a parameter's or a bulk load's: `bit`, `tinyint`,
/// `smallint`, `int`, `bigint`, `real`, `float`, `decimal(p,s)`, `numeric(p,s)`, `money`,
/// `smallmoney`, `date`, `time(s)`, `datetime`, `smalldatetime`, `datetime2(s)`,
/// `datetimeoffset(s)`, `uniqueidentifier`, `char(n)`, `varchar(n|max)`, `nchar(n)`,
/// `nvarchar(n|max)`, `binary(n)`, `varbinary(n|max)`, `xml`. A char or varchar has the
/// collation given.
///
/// # Errors
///
/// [`Error::Refused`] for a name not among them or arguments out of their ranges.
pub fn parse_type(decl: &str, coll: Collation) -> Result<Column, Error> {
    let bad = || refused(format!("{decl:?} is not a type the client sends"));
    let s = decl.trim().to_lowercase();
    let (name, args) = match s.split_once('(') {
        Some((n, a)) => (n.trim(), a),
        None => (s.as_str(), ""),
    };
    let mut nums: Vec<&str> = Vec::new();
    if !args.is_empty() {
        let inner = args
            .strip_suffix(')')
            .ok_or_else(|| refused(format!("{decl:?} is not a type")))?;
        nums = inner.split(',').map(str::trim).collect();
    }
    // The argument `i`, `def` when it is not given; within `lo..=|hi|`, or max when `hi` is
    // negative.
    let arg = |i: usize, def: i64, lo: i64, hi: i64| -> Option<i64> {
        let Some(a) = nums.get(i) else {
            return Some(def);
        };
        if *a == "max" && hi < 0 {
            return Some(-1);
        }
        let v: i64 = a.parse().ok()?;
        (v >= lo && v <= hi.saturating_abs()).then_some(v)
    };
    let fixed = |ty: u8, size: i64| -> Result<Column, Error> {
        if nums.is_empty() {
            Ok(Column {
                collation: coll,
                ..Column::new(ty, size)
            })
        } else {
            Err(bad())
        }
    };
    match name {
        "bit" => fixed(TYPE_BITN, 1),
        "tinyint" => fixed(TYPE_INTN, 1),
        "smallint" => fixed(TYPE_INTN, 2),
        "int" => fixed(TYPE_INTN, 4),
        "bigint" => fixed(TYPE_INTN, 8),
        "real" => fixed(TYPE_FLOATN, 4),
        "float" => fixed(TYPE_FLOATN, 8),
        "money" => fixed(TYPE_MONEYN, 8),
        "smallmoney" => fixed(TYPE_MONEYN, 4),
        "datetime" => fixed(TYPE_DATETIMEN, 8),
        "smalldatetime" => fixed(TYPE_DATETIMEN, 4),
        "date" => fixed(TYPE_DATEN, 3),
        "uniqueidentifier" => fixed(TYPE_GUID, 16),
        "xml" => fixed(TYPE_XML, -1),
        "decimal" | "numeric" => {
            let p = arg(0, 18, 1, 38).ok_or_else(bad)?;
            let sc = arg(1, 0, 0, p).ok_or_else(bad)?;
            if nums.len() > 2 {
                return Err(bad());
            }
            let p = u8::try_from(p).map_err(|_| bad())?;
            let ty = if name == "numeric" {
                TYPE_NUMERICN
            } else {
                TYPE_DECIMALN
            };
            Ok(Column {
                precision: p,
                scale: u8::try_from(sc).map_err(|_| bad())?,
                collation: coll,
                ..Column::new(ty, size_of(decimal_len(p)))
            })
        }
        "time" | "datetime2" | "datetimeoffset" => {
            let sc = arg(0, 7, 0, 7).ok_or_else(bad)?;
            if nums.len() > 1 {
                return Err(bad());
            }
            let scale = u8::try_from(sc).map_err(|_| bad())?;
            let (ty, extra) = match name {
                "time" => (TYPE_TIMEN, 0),
                "datetime2" => (TYPE_DATETIME2N, 3),
                _ => (TYPE_DATETIMEOFFSET, 5),
            };
            Ok(Column {
                scale,
                collation: coll,
                ..Column::new(ty, size_of(time_len(scale)).saturating_add(extra))
            })
        }
        "char" | "varchar" | "binary" | "varbinary" | "nchar" | "nvarchar" => {
            let (mut hi, div): (i64, i64) = if name.starts_with('n') {
                (4000, 2)
            } else {
                (8000, 1)
            };
            if matches!(name, "varchar" | "varbinary" | "nvarchar") {
                hi = hi.saturating_neg();
            }
            let n = arg(0, 1, 1, hi).ok_or_else(bad)?;
            if nums.len() > 1 {
                return Err(bad());
            }
            let ty = match name {
                "char" => TYPE_BIGCHAR,
                "varchar" => TYPE_BIGVARCHAR,
                "binary" => TYPE_BIGBINARY,
                "varbinary" => TYPE_BIGVARBINARY,
                "nchar" => TYPE_NCHAR,
                _ => TYPE_NVARCHAR,
            };
            let size = if n < 0 { -1 } else { n.saturating_mul(div) };
            Ok(Column {
                collation: coll,
                ..Column::new(ty, size)
            })
        }
        _ => Err(bad()),
    }
}

/// A small length as a column's size.
pub(crate) fn size_of(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}
