//! Requests (fit's `query.go`, without its network): SQL batches, RPC requests, ALL_HEADERS
//! with the transaction descriptor, the types of parameters, and the transactions' statements.

use super::packet::{PKT_RPC, PKT_SQL_BATCH};
use super::types::*;
use super::value::{Value, append_type_info, append_value, to_int};
use super::{Error, append_b_varchar, append_ucs2, append_us_varchar, refused, ucs2_len};

/// The id of `sp_executesql` among the procedures RPC names by number.
pub const PROC_EXECUTE_SQL: u16 = 10;

/// Committing the transaction, if there is one.
pub const COMMIT_SQL: &str = "IF @@TRANCOUNT > 0 COMMIT TRANSACTION";
/// Rolling the transaction back, if there is one.
pub const ROLLBACK_SQL: &str = "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION";

/// A parameter of a call, or an argument of a query given by name or type.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Param {
    /// The parameter's name, with its `@`; a query's arguments without one are `@p1`, `@p2`
    /// and on, by position.
    pub name: String,
    /// Its value.
    pub value: Value,
    /// Its SQL type, as [`parse_type`] reads it; when empty it comes of the value
    /// ([`type_of`]).
    pub ty: String,
    /// Whether it is an output parameter.
    pub output: bool,
}

impl Param {
    /// An argument of `value`, named by its position.
    #[must_use]
    pub fn value(value: Value) -> Param {
        Param {
            value,
            ..Param::default()
        }
    }
}

/// ALL_HEADERS with the transaction descriptor `tx` (zeros outside a transaction) and one
/// outstanding request, appended.
pub fn append_headers(b: &mut Vec<u8>, tx: &[u8; 8]) {
    b.extend_from_slice(&22u32.to_le_bytes());
    b.extend_from_slice(&18u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(tx);
    b.extend_from_slice(&1u32.to_le_bytes());
}

/// A SQL batch's payload: the headers, then the text in UTF-16LE.
#[must_use]
pub fn sql_batch(sql: &str, tx: &[u8; 8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(sql.len().saturating_mul(2).saturating_add(22));
    append_headers(&mut b, tx);
    append_ucs2(&mut b, sql);
    b
}

/// The type a value goes as when its parameter names none (fit's I215 decision 6): a bool
/// `bit`, the integers `bigint`, an f32 `real`, an f64 `float`, a string `nvarchar(4000)` or
/// `nvarchar(max)`, bytes `varbinary(8000)` or `varbinary(max)`, a time `datetimeoffset(7)`
/// (the instant kept whatever the column), a duration `time(7)`, a decimal `decimal(38, its
/// scale)`, a UUID `uniqueidentifier`, NULL `nvarchar(4000)`.
///
/// # Errors
///
/// [`Error::Refused`] for a decimal of more than 38 decimals or a uint past `bigint`.
pub fn type_of(v: &Value) -> Result<Column, Error> {
    Ok(match v {
        Value::Null => Column::new(TYPE_NVARCHAR, 8000),
        Value::Bool(_) => Column::new(TYPE_BITN, 1),
        Value::F32(_) => Column::new(TYPE_FLOATN, 4),
        Value::F64(_) => Column::new(TYPE_FLOATN, 8),
        Value::String(s) => Column::new(TYPE_NVARCHAR, if ucs2_len(s) > 4000 { -1 } else { 8000 }),
        Value::Bytes(b) => Column::new(TYPE_BIGVARBINARY, if b.len() > 8000 { -1 } else { 8000 }),
        Value::DateTime(_) => Column {
            scale: 7,
            ..Column::new(TYPE_DATETIMEOFFSET, 10)
        },
        Value::Duration(_) => Column {
            scale: 7,
            ..Column::new(TYPE_TIMEN, 5)
        },
        Value::Decimal(s) => {
            let frac = s.split_once('.').map_or(0, |(_, f)| f.len());
            let scale = u8::try_from(frac)
                .ok()
                .filter(|&f| f <= 38)
                .ok_or_else(|| refused(format!("{s} has more than 38 decimals")))?;
            Column {
                precision: 38,
                scale,
                ..Column::new(TYPE_DECIMALN, 17)
            }
        }
        Value::Uuid(_) => Column::new(TYPE_GUID, 16),
        Value::Int(_) | Value::Uint(_) => {
            if to_int(v).is_none() {
                return Err(refused(format!("{v:?} is not a type the client sends")));
            }
            Column::new(TYPE_INTN, 8)
        }
    })
}

/// The types of `params`: the type each names (char data in `collation`, the database's), or
/// its value's.
///
/// # Errors
///
/// [`Error::Refused`] for a name without its `@`, a type the client does not send, or a value
/// [`type_of`] refuses.
pub fn param_columns(params: &[Param], collation: Collation) -> Result<Vec<Column>, Error> {
    params
        .iter()
        .map(|p| {
            if !p.name.starts_with('@') {
                return Err(refused(format!("the parameter {:?} has no @", p.name)));
            }
            let c = if p.ty.is_empty() {
                type_of(&p.value)
            } else {
                parse_type(&p.ty, collation)
            };
            c.map_err(|e| refused(format!("the parameter {}: {}", p.name, inner(&e))))
        })
        .collect()
}

/// An error's message without its `mssql: `.
fn inner(e: &Error) -> String {
    match e {
        Error::Malformed(s) | Error::TooLarge(s) | Error::Refused(s) => s.clone(),
        _ => e.to_string(),
    }
}

/// The procedure an RPC request calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proc<'a> {
    /// By name.
    Name(&'a str),
    /// By its number among the system's (`sp_executesql`'s is [`PROC_EXECUTE_SQL`]).
    Id(u16),
}

/// An RPC request's payload: the headers, the procedure, and each parameter with its type
/// (`cols`, one for each) and value.
///
/// # Errors
///
/// [`Error::Refused`] for a value its parameter's type cannot take, or `cols` not one for each
/// parameter.
pub fn rpc_request(
    proc: Proc<'_>,
    params: &[Param],
    cols: &[Column],
    tx: &[u8; 8],
) -> Result<Vec<u8>, Error> {
    if params.len() != cols.len() {
        return Err(refused(
            "an RPC request whose parameters and types differ in number",
        ));
    }
    let mut b = Vec::new();
    append_headers(&mut b, tx);
    match proc {
        Proc::Id(id) => {
            b.extend_from_slice(&0xffffu16.to_le_bytes());
            b.extend_from_slice(&id.to_le_bytes());
        }
        Proc::Name(name) => append_us_varchar(&mut b, name),
    }
    b.extend_from_slice(&0u16.to_le_bytes());
    for (p, c) in params.iter().zip(cols) {
        append_b_varchar(&mut b, &p.name);
        b.push(u8::from(p.output));
        append_type_info(&mut b, c, false);
        append_value(&mut b, c, &p.value)
            .map_err(|e| refused(format!("the parameter {}: {}", p.name, inner(&e))))?;
    }
    Ok(b)
}

/// A query's request: a SQL batch when it has no arguments, otherwise `sp_executesql` with
/// them, those without a name `@p1`, `@p2` and on by position; the packet type and payload.
///
/// # Errors
///
/// As [`param_columns`] and [`rpc_request`].
pub fn query_request(
    sql: &str,
    args: &[Param],
    collation: Collation,
    tx: &[u8; 8],
) -> Result<(u8, Vec<u8>), Error> {
    if args.is_empty() {
        return Ok((PKT_SQL_BATCH, sql_batch(sql, tx)));
    }
    let mut params = Vec::with_capacity(args.len().saturating_add(2));
    params.push(Param {
        name: "@stmt".to_owned(),
        value: Value::String(sql.to_owned()),
        ..Param::default()
    });
    params.push(Param::default());
    for (i, a) in args.iter().enumerate() {
        let mut p = a.clone();
        if p.name.is_empty() {
            p.name = format!("@p{}", i.saturating_add(1));
        }
        params.push(p);
    }
    let cols = param_columns(params.get(2..).unwrap_or_default(), collation)?;
    let decl: Vec<String> = params
        .get(2..)
        .unwrap_or_default()
        .iter()
        .zip(&cols)
        .map(|(p, c)| {
            let out = if p.output { " OUTPUT" } else { "" };
            format!("{} {}{out}", p.name, c.type_name())
        })
        .collect();
    if let Some(head) = params.get_mut(1) {
        *head = Param {
            name: "@params".to_owned(),
            value: Value::String(decl.join(",")),
            ..Param::default()
        };
    }
    let ntext = Column::new(TYPE_NVARCHAR, -1);
    let mut all = vec![ntext.clone(), ntext];
    all.extend(cols);
    let body = rpc_request(Proc::Id(PROC_EXECUTE_SQL), &params, &all, tx)?;
    Ok((PKT_RPC, body))
}

/// The isolation levels [`begin_sql`] takes.
const ISOLATIONS: [&str; 5] = [
    "READ UNCOMMITTED",
    "READ COMMITTED",
    "REPEATABLE READ",
    "SNAPSHOT",
    "SERIALIZABLE",
];

/// The statement beginning a transaction, at `isolation` (`READ COMMITTED`, `SNAPSHOT`, ...,
/// any case) when it is not empty.
///
/// # Errors
///
/// [`Error::Refused`] for an isolation level SQL Server does not have.
pub fn begin_sql(isolation: &str) -> Result<String, Error> {
    if isolation.is_empty() {
        return Ok("BEGIN TRANSACTION".to_owned());
    }
    let up = isolation.to_uppercase();
    if !ISOLATIONS.contains(&up.as_str()) {
        return Err(refused(format!("{isolation:?} is not an isolation level")));
    }
    Ok(format!(
        "SET TRANSACTION ISOLATION LEVEL {up}; BEGIN TRANSACTION"
    ))
}
