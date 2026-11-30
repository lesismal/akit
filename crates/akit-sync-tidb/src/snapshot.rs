//! What the snapshot asks of TiDB (fit's `snapshot.go`): a connection ([`Db`], the MySQL client
//! or the tests' fake), the tables' schemas from `information_schema`, and a row's values typed
//! as the change codecs type a change's.

use akit_observe::Zone;
use akit_sync::cdc::{MysqlType, clock, mysql_text};
use akit_sync::{Ctx, Date, Field, Time, Value};
use akit_sync_mysql::wire::{self, Conn, DateTime, Param};
use akit_sync_net::Net;

/// The most bytes of values one page of the snapshot holds: a page past them ends early, and
/// the next begins after its last row's key.
pub(crate) const MAX_PAGE_BYTES: usize = 64 << 20;
/// The most rows a query of `information_schema` may give: a table's columns (TiDB has at most
/// 4,096) or its key's.
pub(crate) const MAX_SCHEMA_ROWS: usize = 4096;
/// The most bytes a query of `information_schema` or of the current timestamp may give.
pub(crate) const MAX_SCHEMA_BYTES: usize = 16 << 20;

/// A value of a row, owned (the client's borrow its buffer until the next row).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Cell {
    Null,
    Int(i64),
    Uint(u64),
    Float(f32),
    Double(f64),
    DateTime(DateTime),
    /// A `TIME`, in microseconds.
    Time(i64),
    Bytes(Vec<u8>),
}

impl Cell {
    fn of(v: wire::Value<'_>) -> Cell {
        match v {
            wire::Value::Null => Cell::Null,
            wire::Value::Int(i) => Cell::Int(i),
            wire::Value::Uint(u) => Cell::Uint(u),
            wire::Value::Float(f) => Cell::Float(f),
            wire::Value::Double(f) => Cell::Double(f),
            wire::Value::DateTime(d) => Cell::DateTime(d),
            wire::Value::Time(t) => Cell::Time(t),
            wire::Value::Bytes(b) => Cell::Bytes(b.to_vec()),
        }
    }

    fn size(&self) -> usize {
        match self {
            Cell::Bytes(b) => b.len().saturating_add(16),
            _ => 16,
        }
    }

    /// Its text (fit's `str`): bytes as text, numbers in decimal, null empty.
    pub(crate) fn text(&self) -> String {
        match self {
            Cell::Null => String::new(),
            Cell::Int(i) => i.to_string(),
            Cell::Uint(u) => u.to_string(),
            Cell::Float(f) => f.to_string(),
            Cell::Double(f) => f.to_string(),
            Cell::DateTime(d) => d.to_string(),
            Cell::Time(t) => clock(*t),
            Cell::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        }
    }
}

/// A statement's parameter, owned.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Arg {
    Null,
    Int(i64),
    Uint(u64),
    Double(f64),
    Str(String),
    Bytes(Vec<u8>),
    DateTime(DateTime),
}

impl Arg {
    fn param(&self) -> Param<'_> {
        match self {
            Arg::Null => Param::Null,
            Arg::Int(i) => Param::Int(*i),
            Arg::Uint(u) => Param::Uint(*u),
            Arg::Double(f) => Param::Double(*f),
            Arg::Str(s) => Param::Str(s),
            Arg::Bytes(b) => Param::Bytes(b),
            Arg::DateTime(d) => Param::DateTime(*d),
        }
    }

    /// A key's value as a statement's parameter (fit's `arg`): times and dates as `DATETIME`s
    /// in UTC, the connection's zone.
    pub(crate) fn of(v: &Value) -> Arg {
        match v {
            Value::Int(i) => Arg::Int(*i),
            Value::Uint(u) => Arg::Uint(*u),
            Value::Float(f) => Arg::Double(*f),
            Value::Bytes(b) => Arg::Bytes(b.clone()),
            Value::Time(t) => {
                Arg::DateTime(DateTime::from_unix(t.secs, t.nanos / 1000, &Zone::utc()))
            }
            Value::Date(d) => Arg::DateTime(DateTime {
                year: u16::try_from(d.year).unwrap_or(0),
                month: u8::try_from(d.month).unwrap_or(0),
                day: u8::try_from(d.day).unwrap_or(0),
                ..DateTime::default()
            }),
            Value::Null => Arg::Null,
            v => Arg::Str(v.text().to_owned()),
        }
    }
}

/// A query's rows: at most the rows and bytes asked, `cut` when it held more.
#[derive(Debug, Default)]
pub(crate) struct Page {
    pub(crate) rows: Vec<Vec<Cell>>,
    pub(crate) cut: bool,
}

/// What the source asks of a connection to TiDB: the MySQL client ([`WireDb`]), or the tests'
/// fake.
pub(crate) trait Db {
    /// Runs a statement.
    fn exec(&mut self, query: &str, args: &[Arg]) -> Result<(), String>;
    /// Runs a query and reads its rows, at most `max_bytes` of them (the rest read and left).
    fn query(&mut self, query: &str, args: &[Arg], max_bytes: usize) -> Result<Page, String>;
    /// Closes the connection.
    fn close(&mut self);
}

/// The MySQL client as a [`Db`].
pub(crate) struct WireDb(pub(crate) Conn);

impl WireDb {
    pub(crate) fn dial(net: &Net, cfg: &wire::Config, ctx: &Ctx) -> Result<WireDb, String> {
        Conn::dial(net, cfg.clone(), ctx)
            .map(WireDb)
            .map_err(|e| e.to_string())
    }
}

impl Db for WireDb {
    fn exec(&mut self, query: &str, args: &[Arg]) -> Result<(), String> {
        let params: Vec<Param<'_>> = args.iter().map(Arg::param).collect();
        self.0
            .exec(query, &params)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn query(&mut self, query: &str, args: &[Arg], max_bytes: usize) -> Result<Page, String> {
        let params: Vec<Param<'_>> = args.iter().map(Arg::param).collect();
        let mut rows = self.0.query(query, &params).map_err(|e| e.to_string())?;
        let mut page = Page::default();
        let mut bytes = 0usize;
        while rows.next_row().map_err(|e| e.to_string())? {
            if bytes >= max_bytes {
                page.cut = true;
                break;
            }
            let row: Vec<Cell> = rows.values().map(Cell::of).collect();
            bytes = row.iter().fold(bytes, |n, c| n.saturating_add(c.size()));
            page.rows.push(row);
        }
        rows.close().map_err(|e| e.to_string())?;
        Ok(page)
    }

    fn close(&mut self) {
        let _ = self.0.close();
    }
}

/// A table's column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Column {
    pub(crate) name: String,
    pub(crate) typ: MysqlType,
    /// An `ENUM`'s or a `SET`'s elements; `None` for another type.
    pub(crate) elements: Option<Vec<String>>,
}

/// A table's columns and primary key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Table {
    pub(crate) db: String,
    pub(crate) name: String,
    pub(crate) cols: Vec<Column>,
    pub(crate) key: Vec<String>,
}

/// Reads a table's columns and primary key from `information_schema` (fit's `schema`).
pub(crate) fn schema(c: &mut dyn Db, ns: &str) -> Result<Table, String> {
    let (db, name) = ns.split_once('.').unwrap_or((ns, ""));
    let args = [Arg::Str(db.to_owned()), Arg::Str(name.to_owned())];
    let cols = c
        .query(
            "SELECT COLUMN_NAME, COLUMN_TYPE FROM information_schema.columns WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
            &args,
            MAX_SCHEMA_BYTES,
        )
        .map_err(|e| format!("tidb: the columns of {ns}: {e}"))?;
    if cols.rows.is_empty() {
        return Err(format!("tidb: no table {ns}"));
    }
    if cols.cut || cols.rows.len() > MAX_SCHEMA_ROWS {
        return Err(format!(
            "tidb: {ns} has more than {MAX_SCHEMA_ROWS} columns"
        ));
    }
    let mut t = Table {
        db: db.to_owned(),
        name: name.to_owned(),
        cols: Vec::with_capacity(cols.rows.len()),
        key: Vec::new(),
    };
    for r in &cols.rows {
        let ct = r.get(1).map(Cell::text).unwrap_or_default();
        t.cols.push(Column {
            name: r.first().map(Cell::text).unwrap_or_default(),
            typ: MysqlType::parse(&ct),
            elements: elements(&ct),
        });
    }
    let keys = c
        .query(
            "SELECT COLUMN_NAME FROM information_schema.key_column_usage WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? AND CONSTRAINT_NAME = 'PRIMARY' ORDER BY ORDINAL_POSITION",
            &args,
            MAX_SCHEMA_BYTES,
        )
        .map_err(|e| format!("tidb: the primary key of {ns}: {e}"))?;
    if keys.cut || keys.rows.len() > MAX_SCHEMA_ROWS {
        return Err(format!(
            "tidb: the primary key of {ns} has too many columns"
        ));
    }
    t.key = keys
        .rows
        .iter()
        .map(|r| r.first().map(Cell::text).unwrap_or_default())
        .collect();
    Ok(t)
}

/// An `ENUM`'s or a `SET`'s elements from its column type, as `enum('a','b')` (fit's
/// `elements`); `None` for another type.
pub(crate) fn elements(ct: &str) -> Option<Vec<String>> {
    let lower = ct.to_lowercase();
    if !lower.starts_with("enum(") && !lower.starts_with("set(") {
        return None;
    }
    let open = ct.find('(').map_or(0, |i| i.saturating_add(1));
    let close = ct.rfind(')').unwrap_or(ct.len()).max(open);
    let inner = ct.get(open..close).unwrap_or_default();
    Some(
        inner
            .split("','")
            .map(|e| e.trim_matches('\'').replace("''", "'"))
            .collect(),
    )
}

/// A name quoted for MySQL.
pub(crate) fn quote(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// A row's key: its columns of `cols`, null where it lacks one (fit's `keyOf` of the source).
pub(crate) fn key_of(row: &Value, cols: &[String]) -> Value {
    Value::Map(
        cols.iter()
            .map(|c| Field::new(c.clone(), row.get(c).cloned().unwrap_or_default()))
            .collect(),
    )
}

/// A column's value of what the client read, typed as the `canal_json` and `ticdc_simple`
/// codecs type the column's changes (fit's `value`).
pub(crate) fn value(col: &Column, v: Cell) -> Value {
    match v {
        Cell::Null => Value::Null,
        Cell::Int(i) => Value::Int(i),
        Cell::Uint(u) => Value::Uint(u),
        // A FLOAT as its shortest text, as fit's FormatFloat(f, 'g', -1, 32).
        Cell::Float(f) => Value::Float(f.to_string().parse().unwrap_or(f64::from(f))),
        Cell::Double(f) => Value::Float(f),
        Cell::DateTime(d) => {
            if col.typ.base == "date" {
                Value::Date(Date::new(
                    i64::from(d.year),
                    u32::from(d.month),
                    u32::from(d.day),
                ))
            } else {
                let (secs, us) = d.to_unix(&Zone::utc());
                Value::Time(Time::utc(secs, us.saturating_mul(1000)))
            }
        }
        Cell::Time(us) => Value::String(clock(us)),
        Cell::Bytes(b) => {
            if col.typ.base == "bit" {
                Value::Uint(
                    b.iter()
                        .fold(0u64, |u, &c| u.wrapping_shl(8) | u64::from(c)),
                )
            } else {
                let s = String::from_utf8_lossy(&b).into_owned();
                mysql_text(&col.typ, &s, &b, &Zone::utc())
            }
        }
    }
}
