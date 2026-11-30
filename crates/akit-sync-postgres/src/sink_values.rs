//! The sink's values and names (fit's `sync/postgres/sink/values.go`): a record's value as the
//! parameter or COPY field the client writes, and a table's name quoted.

use akit_sync::{Value, append_plain};

use crate::wire::quote_identifier;

/// `v` as the client writes it for a statement's parameter or a COPY row, as text the column's
/// type reads, which the server infers from the column (fit's `Param`): null as NULL; a bool, an
/// int, a uint or a float as their text (NaN and the infinities as PostgreSQL spells them); a
/// decimal as its text; a string as it is (a NUL byte, which PostgreSQL's text cannot hold, is
/// an error); bytes as `bytea`'s hex text (`\x0102`), in statements as in COPY, so that a row is
/// the same whether it was copied or inserted; a time as the timestamp of its own wall clock and
/// offset, which a `timestamptz` column reads as the instant and a `timestamp` column as the wall
/// clock; a date as `YYYY-MM-DD`; JSON as its text; an array as an array literal of its elements
/// (maps in it as JSON); a map as a JSON object, for a `json` or `jsonb` column.
///
/// # Errors
///
/// A NUL byte in a string, or a NUL character in a map's JSON; a map holding what JSON cannot
/// say (a NaN).
pub fn param(v: &Value) -> Result<Value, String> {
    Ok(match v {
        Value::Null => Value::Null,
        Value::Bool(b) => Value::Bool(*b),
        Value::Int(i) => Value::Int(*i),
        Value::Uint(u) => Value::Uint(*u),
        Value::Float(f) => Value::Float(*f),
        Value::Decimal(s) => Value::Decimal(s.clone()),
        Value::String(s) => {
            if s.contains('\0') {
                return Err("a string holds a NUL byte, which PostgreSQL's text cannot".into());
            }
            Value::String(s.clone())
        }
        Value::Bytes(b) => Value::String(bytea_hex(b)),
        Value::Time(t) => Value::Time(*t),
        Value::Date(d) => Value::Date(*d),
        Value::Json(s) => Value::Json(s.clone()),
        Value::Array(elems) => Value::Array(elems.iter().map(param).collect::<Result<_, _>>()?),
        Value::Map(_) => {
            let mut b = String::new();
            append_plain(&mut b, v)?;
            if b.contains("\\u0000") {
                return Err("a map holds a NUL character, which PostgreSQL's jsonb cannot".into());
            }
            Value::Json(b)
        }
    })
}

/// `b` as `bytea`'s hex text: `\x0102`.
fn bytea_hex(b: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(b.len().saturating_mul(2).saturating_add(2));
    s.push_str("\\x");
    for c in b {
        let _ = write!(s, "{c:02x}");
    }
    s
}

/// A column's or a table's name quoted, `"a""b"`; a name with a NUL byte, which no statement can
/// carry, is refused.
///
/// # Errors
///
/// The name holds a NUL byte.
pub fn ident(name: &str) -> Result<String, String> {
    if name.contains('\0') {
        return Err(format!("the name {name:?} holds a NUL byte"));
    }
    Ok(quote_identifier(name))
}

/// A table's name quoted, split at its first dot into the schema and the table (fit's
/// `QuoteTable`): `shop.orders` is `"shop"."orders"`, `orders` is `"orders"`, found by the
/// `search_path`.
///
/// # Errors
///
/// The name holds a NUL byte.
pub fn quote_table(name: &str) -> Result<String, String> {
    match name.split_once('.') {
        Some((schema, table)) => Ok(format!("{}.{}", ident(schema)?, ident(table)?)),
        None => ident(name),
    }
}
