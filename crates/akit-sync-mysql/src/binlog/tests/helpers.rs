//! Builders of events for the unit tests (fit's `helpers_test.go`).

use akit_sync::Value;

use super::super::json::{JSON_INT16, JSON_LITERAL, JSON_UINT16};
use super::super::*;

pub(crate) fn le(v: u64, n: usize) -> Vec<u8> {
    (0..n).map(|i| (v >> (8 * i)) as u8).collect()
}

pub(crate) fn be(v: u64, n: usize) -> Vec<u8> {
    let mut b = le(v, n);
    b.reverse();
    b
}

pub(crate) fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

pub(crate) fn lenenc(n: usize) -> Vec<u8> {
    if n < 251 {
        vec![n as u8]
    } else if n < 1 << 16 {
        cat(&[&[0xfc], &le(n as u64, 2)])
    } else if n < 1 << 24 {
        cat(&[&[0xfd], &le(n as u64, 3)])
    } else {
        cat(&[&[0xfe], &le(n as u64, 8)])
    }
}

pub(crate) fn lstr(s: &str) -> Vec<u8> {
    lbytes(s.as_bytes())
}

pub(crate) fn lbytes(s: &[u8]) -> Vec<u8> {
    cat(&[&lenenc(s.len()), s])
}

/// An event of type `t` with `body`, and a CRC32 when `crc`.
pub(crate) fn event(t: EventType, body: &[u8], crc: bool) -> Vec<u8> {
    let mut size = HEADER_SIZE + body.len();
    if crc {
        size += 4;
    }
    let mut b = cat(&[
        &le(1, 4),
        &[t.0],
        &le(1, 4),
        &le(size as u64, 4),
        &le(0, 4),
        &le(0, 2),
        body,
    ]);
    if crc {
        let sum = akio_crypto::crc::crc32(&b);
        b.extend_from_slice(&sum.to_le_bytes());
    }
    b
}

/// Recomputes the CRC32 at the end of `b`.
pub(crate) fn fix_crc(b: &mut [u8]) {
    let n = b.len() - 4;
    let sum = akio_crypto::crc::crc32(&b[..n]);
    b[n..].copy_from_slice(&sum.to_le_bytes());
}

/// MySQL 8's post-header lengths.
pub(crate) fn post_headers() -> Vec<u8> {
    let mut ph = vec![0u8; 42];
    let at = |t: EventType| usize::from(t.0) - 1;
    ph[at(EventType::QUERY)] = 13;
    ph[at(EventType::ROTATE)] = 8;
    ph[at(EventType::TABLE_MAP)] = 8;
    for t in [
        EventType::WRITE_ROWS_V1,
        EventType::UPDATE_ROWS_V1,
        EventType::DELETE_ROWS_V1,
    ] {
        ph[at(t)] = 8;
    }
    for t in [
        EventType::WRITE_ROWS_V2,
        EventType::UPDATE_ROWS_V2,
        EventType::DELETE_ROWS_V2,
        EventType::PARTIAL_UPDATE_ROWS,
    ] {
        ph[at(t)] = 10;
    }
    ph[at(EventType::GTID)] = 42;
    ph
}

/// A format description of `version`, with the post-header lengths `ph`, and the checksum
/// algorithm `alg` (none for an old version).
pub(crate) fn fde(version: &str, hl: u8, ph: &[u8], alg: u8) -> Vec<u8> {
    let mut v = vec![0u8; 50];
    v[..version.len()].copy_from_slice(version.as_bytes());
    let mut body = cat(&[&le(4, 2), &v, &le(0, 4), &[hl], ph]);
    if !has_checksum_alg(version) {
        return event(EventType::FORMAT_DESCRIPTION, &body, false);
    }
    body.push(alg);
    event(EventType::FORMAT_DESCRIPTION, &body, true)
}

/// A decoder after a MySQL 8.0 format description with CRC32 checksums.
pub(crate) fn new_decoder() -> Decoder {
    let mut d = Decoder::new();
    must(&mut d, &fde("8.0.40", 19, &post_headers(), CHECKSUM_CRC32));
    d
}

pub(crate) fn must(d: &mut Decoder, b: &[u8]) -> Event {
    match d.decode(b) {
        Ok(ev) => ev,
        Err(e) => panic!("decode {}: {e}", EventType(b[4])),
    }
}

/// The kind of `r`'s error, `None` for none.
pub(crate) fn kind<T>(r: Result<T, Error>) -> Option<ErrorKind> {
    r.err().map(|e| e.kind())
}

macro_rules! body {
    ($ev:expr, $v:ident) => {
        match $ev.body {
            Body::$v(x) => x,
            b => panic!("not a {}: {b:?}", stringify!($v)),
        }
    };
}
pub(crate) use body;

/// A table map's body: every column nullable.
pub(crate) fn tm_body(
    id: u64,
    schema: &str,
    table: &str,
    types: &[u8],
    meta: &[u8],
    opt: &[u8],
) -> Vec<u8> {
    let nulls = vec![0xffu8; types.len().div_ceil(8)];
    cat(&[
        &le(id, 6),
        &le(1, 2),
        &[schema.len() as u8],
        schema.as_bytes(),
        &[0],
        &[table.len() as u8],
        table.as_bytes(),
        &[0],
        &lenenc(types.len()),
        types,
        &lenenc(meta.len()),
        meta,
        &nulls,
        opt,
    ])
}

pub(crate) fn all_bits(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n.div_ceil(8)];
    for i in 0..n {
        b[i / 8] |= 1 << (i % 8);
    }
    b
}

/// A rows event's body of `n` columns, all present.
pub(crate) fn rows_body(id: u64, v2: bool, update: bool, n: usize, rows: &[u8]) -> Vec<u8> {
    let mut b = cat(&[&le(id, 6), &le(u64::from(ROWS_STMT_END), 2)]);
    if v2 {
        b.extend(le(2, 2));
    }
    b = cat(&[&b, &lenenc(n), &all_bits(n)]);
    if update {
        b.extend(all_bits(n));
    }
    cat(&[&b, rows])
}

/// Decodes one value of a column of type `typ` and `meta` from `data`, in a table of that
/// column alone, after `set` changes its column.
pub(crate) fn decode_value(
    d: &mut Decoder,
    typ: u8,
    meta: &[u8],
    data: &[u8],
    set: Option<fn(&mut Column)>,
) -> Result<Value, Error> {
    if let Some(set) = set {
        d.on_table_map = Some(Box::new(move |tm: &mut TableMap| set(&mut tm.columns[0])));
    }
    must(
        d,
        &event(
            EventType::TABLE_MAP,
            &tm_body(7, "db", "t", &[typ], meta, &[]),
            true,
        ),
    );
    d.on_table_map = None;
    let e = d.decode(&event(
        EventType::WRITE_ROWS_V2,
        &rows_body(7, true, false, 1, &cat(&[&[0], data])),
        true,
    ))?;
    let rows = body!(e, Rows);
    Ok(rows.rows[0].after.as_ref().unwrap()[0].clone())
}

/// MariaDB's compressed data: `0x82`, the length in two bytes, zlib's stream.
pub(crate) fn compress(b: &[u8]) -> Vec<u8> {
    let z = akio_deflate::compress(akio_deflate::Format::Zlib, akio_deflate::Level::DEFAULT, b);
    cat(&[&[0x82, (b.len() >> 8) as u8, b.len() as u8], &z])
}

/// MySQL's binary JSON, encoded for the tests.
#[derive(Debug, Clone)]
pub(crate) enum J {
    /// A document already encoded, inside another.
    Raw(Vec<u8>),
    Null,
    Bool(bool),
    I16(i16),
    U16(u16),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    F64(f64),
    Str(Vec<u8>),
    Opaque(u8, Vec<u8>),
    Obj(Vec<(&'static str, J)>),
    Arr(Vec<J>),
    /// A large container.
    Large(Box<J>),
}

pub(crate) fn js(s: &str) -> J {
    J::Str(s.as_bytes().to_vec())
}

/// `v`'s binary JSON, its type byte first.
pub(crate) fn jdoc(v: &J) -> Vec<u8> {
    let (t, b) = jenc(v);
    cat(&[&[t], &b])
}

fn jvar(mut n: usize) -> Vec<u8> {
    let mut b = Vec::new();
    loop {
        let c = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            b.push(c);
            return b;
        }
        b.push(c | 0x80);
    }
}

fn jenc(v: &J) -> (u8, Vec<u8>) {
    match v {
        J::Raw(x) => (x[0], x[1..].to_vec()),
        J::Null => (JSON_LITERAL, vec![0]),
        J::Bool(true) => (JSON_LITERAL, vec![1]),
        J::Bool(false) => (JSON_LITERAL, vec![2]),
        J::I16(x) => (JSON_INT16, le(*x as u64, 2)),
        J::U16(x) => (JSON_UINT16, le(u64::from(*x), 2)),
        J::I32(x) => (0x07, le(*x as u64, 4)),
        J::U32(x) => (0x08, le(u64::from(*x), 4)),
        J::I64(x) => (0x09, le(*x as u64, 8)),
        J::U64(x) => (0x0a, le(*x, 8)),
        J::F64(x) => (0x0b, le(x.to_bits(), 8)),
        J::Str(x) => (0x0c, cat(&[&jvar(x.len()), x])),
        J::Opaque(t, data) => (0x0f, cat(&[&[*t], &jvar(data.len()), data])),
        J::Obj(o) => jcontainer(Some(o), &[], false),
        J::Arr(a) => jcontainer(None, a, false),
        J::Large(x) => match &**x {
            J::Obj(o) => jcontainer(Some(o), &[], true),
            J::Arr(a) => jcontainer(None, a, true),
            _ => panic!("jenc"),
        },
    }
}

fn jcontainer(o: Option<&Vec<(&'static str, J)>>, a: &[J], large: bool) -> (u8, Vec<u8>) {
    let w = if large { 4 } else { 2 };
    let vals: Vec<J> = match o {
        Some(o) => o.iter().map(|(_, v)| v.clone()).collect(),
        None => a.to_vec(),
    };
    let n = vals.len();
    let mut head = 2 * w + n * (1 + w);
    if o.is_some() {
        head += n * (w + 2);
    }
    let mut keys = Vec::new();
    let mut entries = Vec::new();
    let mut data = Vec::new();
    let mut off = head;
    if let Some(o) = o {
        for (k, _) in o {
            off += k.len();
        }
        let mut koff = head;
        for (k, _) in o {
            entries.extend(le(koff as u64, w));
            entries.extend(le(k.len() as u64, 2));
            koff += k.len();
            keys.extend_from_slice(k.as_bytes());
        }
    }
    for v in &vals {
        let (t, b) = jenc(v);
        let inline = t == JSON_LITERAL
            || t == JSON_INT16
            || t == JSON_UINT16
            || large && (t == 0x07 || t == 0x08);
        if inline {
            entries.push(t);
            entries.extend(&b);
            entries.extend(vec![0u8; w - b.len()]);
            continue;
        }
        entries.push(t);
        entries.extend(le((off + data.len()) as u64, w));
        data.extend(b);
    }
    let body = cat(&[&entries, &keys, &data]);
    let size = 2 * w + body.len();
    let mut t = if o.is_some() { 0x00 } else { 0x02 };
    if large {
        t += 1;
    }
    (t, cat(&[&le(n as u64, w), &le(size as u64, w), &body]))
}
