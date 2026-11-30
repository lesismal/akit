//! The codec's tests, ported from fit's `sync/mssql/wire` (`client_test.go`, `edges_test.go`,
//! `auth_test.go`, the token builders of `fake_test.go`); the fake server itself comes with the
//! connection.
#![allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]

mod auth;
mod client;
mod entra;
mod fake;
mod fuzz;
mod requests;
mod tokens;
mod types;

use std::collections::HashMap;

use super::clock;
use super::login::TDS_VERSION;
use super::tokens::*;
use super::value::{append_type_info, append_value, read_type_info, read_value};
use super::*;

pub(super) fn bvarchar(s: &str) -> Vec<u8> {
    let mut b = Vec::new();
    append_b_varchar(&mut b, s);
    b
}

pub(super) fn t_done(tok: u8, status: u16, count: u64) -> Vec<u8> {
    let mut b = vec![tok];
    b.extend_from_slice(&status.to_le_bytes());
    b.extend_from_slice(&0xc1u16.to_le_bytes());
    b.extend_from_slice(&count.to_le_bytes());
    b
}

pub(super) fn t_colmeta(cols: &[Column]) -> Vec<u8> {
    let mut b = vec![TOK_COLMETADATA];
    b.extend_from_slice(&(cols.len() as u16).to_le_bytes());
    for c in cols {
        b.extend_from_slice(&c.user_type.to_le_bytes());
        b.extend_from_slice(&c.flags.to_le_bytes());
        append_type_info(&mut b, c, true);
        append_b_varchar(&mut b, &c.name);
    }
    b
}

pub(super) fn t_row(cols: &[Column], vals: &[Value]) -> Vec<u8> {
    let mut b = vec![TOK_ROW];
    for (c, v) in cols.iter().zip(vals) {
        append_value(&mut b, c, v).unwrap();
    }
    b
}

pub(super) fn t_nbcrow(cols: &[Column], vals: &[Value]) -> Vec<u8> {
    let mut bitmap = vec![0u8; cols.len().div_ceil(8)];
    let mut rest = Vec::new();
    for (i, (c, v)) in cols.iter().zip(vals).enumerate() {
        if *v == Value::Null {
            bitmap[i / 8] |= 1 << (i % 8);
            continue;
        }
        append_value(&mut rest, c, v).unwrap();
    }
    let mut b = vec![TOK_NBCROW];
    b.extend_from_slice(&bitmap);
    b.extend_from_slice(&rest);
    b
}

pub(super) fn t_message(tok: u8, num: i32, class: u8, msg: &str) -> Vec<u8> {
    let mut m = num.to_le_bytes().to_vec();
    m.extend_from_slice(&[1, class]);
    append_us_varchar(&mut m, msg);
    append_b_varchar(&mut m, "fake");
    append_b_varchar(&mut m, "proc");
    m.extend_from_slice(&7u32.to_le_bytes());
    let mut b = vec![tok];
    b.extend_from_slice(&(m.len() as u16).to_le_bytes());
    b.extend_from_slice(&m);
    b
}

pub(super) fn t_info(num: i32, msg: &str) -> Vec<u8> {
    t_message(TOK_INFO, num, 0, msg)
}

/// An ENVCHANGE of `typ` to `new_value` (with its length prefix), the old value empty.
pub(super) fn t_env(typ: u8, new_value: &[u8]) -> Vec<u8> {
    let mut body = vec![typ];
    body.extend_from_slice(new_value);
    body.push(0);
    let mut b = vec![TOK_ENVCHANGE];
    b.extend_from_slice(&(body.len() as u16).to_le_bytes());
    b.extend_from_slice(&body);
    b
}

pub(super) fn t_login_ack() -> Vec<u8> {
    let mut body = vec![1];
    body.extend_from_slice(&TDS_VERSION.to_be_bytes());
    append_b_varchar(&mut body, "Microsoft SQL Server");
    body.extend_from_slice(&[16, 0, 0x10, 0x2d]);
    let mut b = vec![TOK_LOGINACK];
    b.extend_from_slice(&(body.len() as u16).to_le_bytes());
    b.extend_from_slice(&body);
    b
}

pub(super) fn t_feature_ack() -> Vec<u8> {
    let mut b = vec![TOK_FEATUREEXTACK, 0x0a];
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&[1, 0xff]);
    b
}

pub(super) fn t_sspi(tok: &[u8]) -> Vec<u8> {
    let mut b = vec![TOK_SSPI];
    b.extend_from_slice(&(tok.len() as u16).to_le_bytes());
    b.extend_from_slice(tok);
    b
}

pub(super) fn t_return_status(v: i32) -> Vec<u8> {
    let mut b = vec![TOK_RETURNSTATUS];
    b.extend_from_slice(&v.to_le_bytes());
    b
}

pub(super) fn t_return_value(name: &str, c: &Column, v: &Value) -> Vec<u8> {
    let mut b = vec![TOK_RETURNVALUE];
    b.extend_from_slice(&1u16.to_le_bytes());
    append_b_varchar(&mut b, name);
    b.push(1);
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    append_type_info(&mut b, c, false);
    append_value(&mut b, c, v).unwrap();
    b
}

pub(super) fn cat(parts: &[Vec<u8>]) -> Vec<u8> {
    parts.concat()
}

/// What a connection keeps of an answer, as fit's `response` does.
#[derive(Debug, Default)]
pub(super) struct Session {
    pub(super) tokens: Vec<Token>,
    pub(super) rows: Vec<Vec<Value>>,
    pub(super) errors: Vec<ServerError>,
    pub(super) infos: Vec<ServerError>,
    pub(super) affected: u64,
    pub(super) status: Option<i32>,
    pub(super) outputs: HashMap<String, Value>,
    pub(super) database: String,
    pub(super) packet_size: usize,
    pub(super) collation: Collation,
    pub(super) tx: [u8; 8],
    pub(super) route: Option<(String, u16)>,
    pub(super) cols: Vec<Column>,
    pub(super) final_seen: bool,
}

impl Session {
    pub(super) fn apply(&mut self, t: &Token) {
        match t {
            Token::ColMetadata(c) => self.cols = c.clone().unwrap_or_default(),
            Token::Row(v) => self.rows.push(v.clone()),
            Token::Done(d) => {
                self.affected += d.affected();
                if d.is_final() {
                    self.final_seen = true;
                }
            }
            Token::ReturnStatus(s) => self.status = Some(*s),
            Token::ReturnValue { name, value, .. } => {
                self.outputs.insert(name.clone(), value.clone());
            }
            Token::Error(e) => self.errors.push(e.clone()),
            Token::Info(e) => self.infos.push(e.clone()),
            Token::EnvChange(e) => match e {
                EnvChange::Database(d) => self.database.clone_from(d),
                EnvChange::PacketSize(Some(n)) => self.packet_size = *n,
                EnvChange::Collation(Some(c)) => self.collation = *c,
                EnvChange::BeginTransaction(Some(d)) => self.tx = *d,
                EnvChange::Routing { host, port } => self.route = Some((host.clone(), *port)),
                e if e.ends_transaction() => self.tx = [0; 8],
                _ => {}
            },
            _ => {}
        }
        self.tokens.push(t.clone());
    }
}

/// A message of tokens read whole, to its final DONE, as fit's `drain`: the bytes ending before
/// it is an error.
pub(super) fn run(b: &[u8]) -> Result<Session, Error> {
    let mut d = Decoder::new(1 << 20);
    let mut s = Session::default();
    let mut pos = 0;
    while !s.final_seen {
        let (t, n) = d.next(&b[pos..])?;
        assert!(n > 0 && pos + n <= b.len());
        pos += n;
        s.apply(&t);
    }
    Ok(s)
}

/// The same, the message cut into packets of `size` and fed to the decoder a packet at a time,
/// as a connection reads it.
pub(super) fn run_packets(payload: &[u8], size: usize) -> Result<Session, Error> {
    let wire = packet::message(packet::PKT_REPLY, payload, size);
    let mut d = Decoder::new(1 << 20);
    let mut s = Session::default();
    let mut have: Vec<u8> = Vec::new();
    let mut at = 0;
    let mut need = 1;
    loop {
        while have.len() < need {
            let p = next_packet(&wire[at..])?;
            at += p.size();
            have.extend_from_slice(p.body);
            if p.header.eom() {
                break;
            }
        }
        match d.next(&have) {
            Ok((t, n)) => {
                have.drain(..n);
                need = 1;
                s.apply(&t);
                if s.final_seen {
                    return Ok(s);
                }
            }
            Err(Error::NeedMore { need: n }) if at < wire.len() => need = n,
            Err(e) => return Err(e),
        }
    }
}

/// A column of each type, and a value of it, as sent and as read back (fit's `allTypes`).
pub(super) fn all_types() -> (Vec<Column>, Vec<Value>, Vec<Value>) {
    let day = clock::at(2026, 11, 10, 0, 0, 0, 0, 0);
    let at = clock::at(2026, 11, 10, 13, 14, 15, 123_456_700, 0);
    let zoned = Time {
        offset: -(7 * 3600 + 30 * 60),
        ..at
    };
    let coll = Collation([0x09, 0x04, 0xd0, 0x00, 0x34]);
    let utf = Collation([0x09, 0x04, 0xd0, 0x04, 0x00]);
    let u = Uuid::parse("6F9619FF-8B86-D011-B42D-00C04FC964FF").unwrap();
    let long = "long ünïcode 𝄞 ".repeat(1000);
    let blob: Vec<u8> = [1u8, 2, 3, 250].repeat(5000);
    let hour = 3_600_000_000_000i64;
    let s = |x: &str| Value::String(x.to_owned());
    let dec = |x: &str| Value::Decimal(x.to_owned());
    let dt = Value::DateTime;
    let with = |ty: u8, size: i64, f: &dyn Fn(&mut Column)| {
        let mut c = Column::new(ty, size);
        f(&mut c);
        c
    };
    let coll_of = |c: Collation| move |x: &mut Column| x.collation = c;
    let none = |_: &mut Column| {};
    let ps = |p: u8, sc: u8| move |x: &mut Column| (x.precision, x.scale) = (p, sc);
    let sc = |sc: u8| move |x: &mut Column| x.scale = sc;
    let rows: Vec<(Column, Value, Value)> = vec![
        (with(TYPE_INT1, 1, &none), Value::Int(200), Value::Int(200)),
        (
            with(TYPE_BIT, 1, &none),
            Value::Bool(true),
            Value::Bool(true),
        ),
        (
            with(TYPE_INT2, 2, &none),
            Value::Int(-300),
            Value::Int(-300),
        ),
        (
            with(TYPE_INT4, 4, &none),
            Value::Int(-70000),
            Value::Int(-70000),
        ),
        (
            with(TYPE_INT8, 8, &none),
            Value::Int(i64::MIN),
            Value::Int(i64::MIN),
        ),
        (with(TYPE_INTN, 8, &none), Value::Uint(9), Value::Int(9)),
        (with(TYPE_INTN, 4, &none), Value::Null, Value::Null),
        (with(TYPE_BITN, 1, &none), Value::Int(0), Value::Bool(false)),
        (
            with(TYPE_FLOAT4, 4, &none),
            Value::F32(1.5),
            Value::F32(1.5),
        ),
        (
            with(TYPE_FLOAT8, 8, &none),
            Value::F64(2.25),
            Value::F64(2.25),
        ),
        (with(TYPE_FLOATN, 8, &none), Value::Int(3), Value::F64(3.0)),
        (
            with(TYPE_MONEY, 8, &none),
            s("-922337203685477.5808"),
            dec("-922337203685477.5808"),
        ),
        (
            with(TYPE_MONEY4, 4, &none),
            Value::F64(12.34),
            dec("12.3400"),
        ),
        (with(TYPE_MONEYN, 8, &none), dec("0.0001"), dec("0.0001")),
        (
            with(TYPE_DECIMALN, 17, &ps(38, 10)),
            s("-1234567890123456789012345678.0123456789"),
            dec("-1234567890123456789012345678.0123456789"),
        ),
        (with(TYPE_NUMERICN, 5, &ps(5, 2)), s("1.005"), dec("1.01")),
        (
            with(TYPE_DECIMALN, 9, &ps(18, 0)),
            Value::Int(-5),
            dec("-5"),
        ),
        (with(TYPE_DECIMALN, 13, &ps(28, 3)), dec(".5"), dec("0.500")),
        (
            with(TYPE_DATETIME, 8, &none),
            dt(at),
            dt(clock::at(2026, 11, 10, 13, 14, 15, 123_000_000, 0)),
        ),
        (
            with(TYPE_DATETIMEN, 8, &none),
            dt(clock::at(1899, 12, 31, 23, 59, 59, 998_000_000, 0)),
            dt(clock::at(1899, 12, 31, 23, 59, 59, 997_000_000, 0)),
        ),
        (
            with(TYPE_DATETIME4, 4, &none),
            dt(clock::at(2000, 1, 1, 10, 20, 31, 0, 0)),
            dt(clock::at(2000, 1, 1, 10, 21, 0, 0, 0)),
        ),
        (with(TYPE_DATEN, 3, &none), dt(day), dt(day)),
        (
            with(TYPE_DATEN, 3, &none),
            dt(clock::at(9999, 12, 31, 0, 0, 0, 0, 0)),
            dt(clock::at(9999, 12, 31, 0, 0, 0, 0, 0)),
        ),
        (
            with(TYPE_TIMEN, 5, &sc(7)),
            Value::Duration(13 * hour + 100),
            Value::Duration(13 * hour + 100),
        ),
        (
            with(TYPE_TIMEN, 3, &sc(0)),
            dt(at),
            Value::Duration(((13 * 60 + 14) * 60 + 15) * 1_000_000_000),
        ),
        (
            with(TYPE_TIMEN, 4, &sc(3)),
            Value::Duration(25 * hour),
            Value::Null,
        ),
        (with(TYPE_DATETIME2N, 8, &sc(7)), dt(at), dt(at)),
        (
            with(TYPE_DATETIME2N, 6, &sc(2)),
            dt(at),
            dt(clock::at(2026, 11, 10, 13, 14, 15, 120_000_000, 0)),
        ),
        (with(TYPE_DATETIMEOFFSET, 10, &sc(7)), dt(zoned), dt(zoned)),
        (with(TYPE_GUID, 16, &none), Value::Uuid(u), Value::Uuid(u)),
        (
            with(TYPE_GUID, 16, &none),
            s("{6f9619ff-8b86-d011-b42d-00c04fc964ff}"),
            Value::Uuid(u),
        ),
        (
            with(TYPE_BIGVARCHAR, 100, &coll_of(coll)),
            s("café €"),
            s("café €"),
        ),
        (with(TYPE_BIGCHAR, 4, &coll_of(coll)), s("ab  "), s("ab  ")),
        (with(TYPE_BIGVARCHAR, -1, &coll_of(utf)), s(&long), s(&long)),
        (
            with(TYPE_BIGVARCHAR, 10, &coll_of(coll)),
            Value::Bytes(b"raw".to_vec()),
            s("raw"),
        ),
        (
            with(TYPE_NVARCHAR, 200, &coll_of(coll)),
            s("日本語 𝄞"),
            s("日本語 𝄞"),
        ),
        (with(TYPE_NVARCHAR, -1, &coll_of(coll)), s(&long), s(&long)),
        (with(TYPE_NVARCHAR, -1, &coll_of(coll)), s(""), s("")),
        (
            with(TYPE_NVARCHAR, -1, &coll_of(coll)),
            Value::Null,
            Value::Null,
        ),
        (
            with(TYPE_NCHAR, 20, &coll_of(coll)),
            Value::Bytes(b"bytes".to_vec()),
            s("bytes"),
        ),
        (
            with(TYPE_NVARCHAR, 40, &coll_of(coll)),
            dec("1.5"),
            s("1.5"),
        ),
        (
            with(TYPE_BIGVARBINARY, 8000, &none),
            Value::Bytes(vec![0, 1, 2]),
            Value::Bytes(vec![0, 1, 2]),
        ),
        (
            with(TYPE_BIGVARBINARY, -1, &none),
            Value::Bytes(blob.clone()),
            Value::Bytes(blob),
        ),
        (
            with(TYPE_BIGBINARY, 8, &|x: &mut Column| x.user_type = 0x50),
            s("12345678"),
            Value::Bytes(b"12345678".to_vec()),
        ),
        (with(TYPE_XML, -1, &none), s("<a>1</a>"), s("<a>1</a>")),
        (
            with(TYPE_TEXT, i64::from(i32::MAX), &coll_of(coll)),
            s("text"),
            s("text"),
        ),
        (
            with(TYPE_NTEXT, i64::from(i32::MAX) - 1, &coll_of(coll)),
            s("ntext"),
            s("ntext"),
        ),
        (
            with(TYPE_IMAGE, i64::from(i32::MAX), &none),
            Value::Bytes(vec![9]),
            Value::Bytes(vec![9]),
        ),
        (
            with(TYPE_IMAGE, i64::from(i32::MAX), &none),
            Value::Null,
            Value::Null,
        ),
        (
            with(TYPE_UDT, -1, &|x: &mut Column| {
                x.udt_name = "hierarchyid".to_owned();
            }),
            Value::Bytes(vec![0x58]),
            Value::Bytes(vec![0x58]),
        ),
    ];
    let mut cols = Vec::new();
    let mut ins = Vec::new();
    let mut outs = Vec::new();
    for (i, (mut c, v, w)) in rows.into_iter().enumerate() {
        c.name = format!(
            "c{}{}",
            char::from(b'a' + (i % 26) as u8),
            char::from(b'a' + (i / 26) as u8)
        );
        c.flags = 1;
        cols.push(c);
        ins.push(v);
        outs.push(w);
    }
    (cols, ins, outs)
}

/// A UUID's bytes and a reader's, for the tests of the reader itself.
pub(super) fn reader(b: &[u8]) -> Reader<'_> {
    Reader::new(b)
}

/// A whole type and value read back.
pub(super) fn read_typed(b: &[u8], limit: usize) -> Result<Value, Error> {
    let mut r = Reader::new(b);
    let c = read_type_info(&mut r, true)?;
    read_value(&mut r, &c, limit)
}
