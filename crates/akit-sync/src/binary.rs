//! The binary form of records (fit's `sync/binary.go`, its I165b planning decision 8), which a
//! WASM plugin that asks for it (`akit_sync_form`) reads and writes instead of the canonical
//! JSON: what the JSON says with names and quotes it says with lengths and tags, so neither side
//! scans text. Byte for byte fit's, so that one plugin runs on both.
//!
//! A str is a uvarint length and its bytes. A value is a tag byte, `0x10` plus its [`Kind`], and
//! what the kind holds:
//!
//! ```text
//! 0x10 null   nothing          0x16 string   str
//! 0x11 bool   a byte, 0 or 1   0x17 bytes    str
//! 0x12 int    a zigzag varint  0x18 time     varint Unix seconds, uvarint
//! 0x13 uint   a uvarint                      nanoseconds, varint offset
//! 0x14 float  8 bytes, its                   seconds east of UTC
//!             IEEE bits, LE    0x19 date     varint year, month and day bytes
//! 0x15 decimal str             0x1A json     str, the document
//! 0x1B array  the length of the rest, 4 bytes LE; a uvarint count, the values
//! 0x1C map    the length of the rest, 4 bytes LE; a uvarint count, each field's name (a str)
//!             and value
//! 0x1F        str, a value in its canonical JSON
//! ```
//!
//! A record is its op (a byte, 0 for none), its flags (1 the transaction's first, 2 its last),
//! source and namespace (strs), key, before and after (values), the commit time (a str, RFC 3339
//! with nanoseconds, empty for none), the transaction's id and the position's JSON (strs, empty
//! for none). A batch is a uvarint count and its records; what a plugin hands back is any number
//! of a uvarint index, the input's record it comes from, and a record.
//!
//! [`BinaryReader::record_of`] takes a value, commit time or position a plugin handed back byte
//! for byte as the batch's record had it from that record, rather than reading it again (fit's
//! decision 8 of I165b); akit's values are owned, so it is cloned, not shared.

use std::collections::HashSet;
use std::sync::Arc;

use crate::json::{self, MAX_DEPTH};
use crate::record::{Op, Record, Tx};
use crate::value::{Date, Field, Kind, Time, Value};

/// The tag of a value of kind null; a kind's tag is this plus the kind's number.
pub const TAG: u8 = 0x10;
/// The tag of a value written as its canonical JSON.
pub const CANONICAL: u8 = 0x1F;

const TX_FIRST: u8 = 1;
const TX_LAST: u8 = 2;

/// The ops, by their number in the binary form (0 is none).
const OPS: [Op; 5] = [Op::Insert, Op::Update, Op::Delete, Op::Ddl, Op::Message];

const SHORT: &str = "binary records cut short";

fn op_byte(op: Option<Op>) -> u8 {
    op.and_then(|o| OPS.iter().position(|x| *x == o))
        .and_then(|i| u8::try_from(i.saturating_add(1)).ok())
        .unwrap_or(0)
}

/// Appends `v` as a uvarint.
pub fn append_uvarint(b: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        b.push(u8::try_from(v & 0x7f).unwrap_or(0) | 0x80);
        v >>= 7;
    }
    b.push(u8::try_from(v).unwrap_or(0));
}

fn append_varint(b: &mut Vec<u8>, v: i64) {
    // Zigzag: 0, -1, 1, -2 ... as 0, 1, 2, 3 ...
    let u = (v.wrapping_shl(1) ^ (v >> 63)) as u64;
    append_uvarint(b, u);
}

fn append_str(b: &mut Vec<u8>, s: &[u8]) {
    append_uvarint(b, u64::try_from(s.len()).unwrap_or(u64::MAX));
    b.extend_from_slice(s);
}

fn kind_tag(k: Kind) -> u8 {
    TAG.saturating_add(k as u8)
}

/// Appends `v` in the binary form.
pub fn append_value(b: &mut Vec<u8>, v: &Value) {
    b.push(kind_tag(v.kind()));
    match v {
        Value::Null => {}
        Value::Bool(x) => b.push(u8::from(*x)),
        Value::Int(i) => append_varint(b, *i),
        Value::Uint(u) => append_uvarint(b, *u),
        Value::Float(f) => b.extend_from_slice(&f.to_bits().to_le_bytes()),
        Value::Decimal(s) | Value::String(s) | Value::Json(s) => append_str(b, s.as_bytes()),
        Value::Bytes(x) => append_str(b, x),
        Value::Time(t) => {
            append_varint(b, t.secs);
            append_uvarint(b, u64::from(t.nanos));
            append_varint(b, i64::from(t.offset));
        }
        Value::Date(d) => {
            append_varint(b, d.year);
            b.push(u8::try_from(d.month).unwrap_or(0));
            b.push(u8::try_from(d.day).unwrap_or(0));
        }
        Value::Array(elems) => {
            let at = b.len();
            b.extend_from_slice(&[0; 4]);
            append_uvarint(b, u64::try_from(elems.len()).unwrap_or(u64::MAX));
            for e in elems {
                append_value(b, e);
            }
            put_len(b, at);
        }
        Value::Map(fields) => {
            let at = b.len();
            b.extend_from_slice(&[0; 4]);
            append_uvarint(b, u64::try_from(fields.len()).unwrap_or(u64::MAX));
            for f in fields {
                append_str(b, f.name.as_bytes());
                append_value(b, &f.value);
            }
            put_len(b, at);
        }
    }
}

/// Writes at `at` the length of what follows its 4 bytes.
fn put_len(b: &mut [u8], at: usize) {
    let n = b.len().saturating_sub(at).saturating_sub(4);
    let n = u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
    if let Some(dst) = b.get_mut(at..at.saturating_add(4)) {
        dst.copy_from_slice(&n);
    }
}

/// Where a part of a record is in a batch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Span {
    a: usize,
    b: usize,
}

/// Where a record's values, and its commit time's and position's text, are in a batch.
#[derive(Debug, Clone, Copy, Default)]
struct Spans {
    vals: [Span; 3],
    ct: Span,
    pos: Span,
}

/// Appends `r` in the binary form.
pub fn append_record(b: &mut Vec<u8>, r: &Record) {
    append_record_at(b, r, &mut Spans::default());
}

fn append_record_at(b: &mut Vec<u8>, r: &Record, sp: &mut Spans) {
    let mut flags = 0;
    if r.tx.first {
        flags |= TX_FIRST;
    }
    if r.tx.last {
        flags |= TX_LAST;
    }
    b.push(op_byte(r.op));
    b.push(flags);
    append_str(b, r.source.as_bytes());
    append_str(b, r.namespace.as_bytes());
    for (k, v) in [&r.key, &r.before, &r.after].into_iter().enumerate() {
        let a = b.len();
        append_value(b, v);
        if let Some(s) = sp.vals.get_mut(k) {
            *s = Span { a, b: b.len() };
        }
    }
    let mut ct = String::new();
    if let Some(t) = &r.commit_time {
        json::append_time(&mut ct, t);
    }
    append_str(b, ct.as_bytes());
    sp.ct = Span {
        a: b.len().saturating_sub(ct.len()),
        b: b.len(),
    };
    append_str(b, r.tx.id.as_bytes());
    let pos = r.position.as_deref().unwrap_or_default();
    append_str(b, pos.as_bytes());
    sp.pos = Span {
        a: b.len().saturating_sub(pos.len()),
        b: b.len(),
    };
}

/// Appends `recs` as a batch in the binary form.
pub fn append_batch(b: &mut Vec<u8>, recs: &[&Record]) {
    append_uvarint(b, u64::try_from(recs.len()).unwrap_or(u64::MAX));
    for r in recs {
        append_record(b, r);
    }
}

/// A batch in the binary form that knows where its records' parts are, so that a
/// [`BinaryReader`] reading the records a plugin made of it ([`BinaryReader::record_of`]) takes
/// a part handed back as it was from the batch's record, not reading it again.
#[derive(Debug, Default)]
pub struct BinaryBatch {
    /// The batch, as [`append_batch`] writes it.
    pub buf: Vec<u8>,
    recs: Vec<Arc<Record>>,
    spans: Vec<Spans>,
}

impl BinaryBatch {
    /// Writes `recs` into `buf`, over what it held.
    pub fn reset(&mut self, recs: &[Arc<Record>]) {
        self.buf.clear();
        append_uvarint(&mut self.buf, u64::try_from(recs.len()).unwrap_or(u64::MAX));
        self.spans.clear();
        self.recs.clear();
        for r in recs {
            let mut sp = Spans::default();
            append_record_at(&mut self.buf, r, &mut sp);
            self.spans.push(sp);
            self.recs.push(Arc::clone(r));
        }
    }

    /// Lets go of the records it holds.
    pub fn clear(&mut self) {
        self.buf.clear();
        self.recs.clear();
        self.spans.clear();
    }
}

/// Reads records in the binary form, out of one copy of what it was given.
#[derive(Debug, Default)]
pub struct BinaryReader {
    buf: Vec<u8>,
    i: usize,
}

/// What a record read was made of: the batch's record and where its parts are.
struct From<'a> {
    buf: &'a [u8],
    rec: &'a Record,
    sp: &'a Spans,
}

impl BinaryReader {
    /// A reader of a copy of `data`.
    #[must_use]
    pub fn new(data: &[u8]) -> BinaryReader {
        BinaryReader {
            buf: data.to_vec(),
            i: 0,
        }
    }

    /// Whether there is more to read.
    #[must_use]
    pub fn more(&self) -> bool {
        self.i < self.buf.len()
    }

    fn left(&self) -> usize {
        self.buf.len().saturating_sub(self.i)
    }

    /// Reads a uvarint, as a batch's count and an emitted record's index are written.
    ///
    /// # Errors
    ///
    /// One cut short, or past 64 bits.
    pub fn uvarint(&mut self) -> Result<u64, String> {
        let mut u: u64 = 0;
        let mut shift = 0u32;
        while shift < 64 {
            let c = self.byte()?;
            if c < 0x80 {
                if shift == 63 && c > 1 {
                    break;
                }
                return Ok(u | (u64::from(c) << shift));
            }
            u |= u64::from(c & 0x7f) << shift;
            shift = shift.saturating_add(7);
        }
        Err("a uvarint past 64 bits".into())
    }

    fn varint(&mut self) -> Result<i64, String> {
        let u = self.uvarint()?;
        Ok(((u >> 1) as i64) ^ ((u & 1) as i64).wrapping_neg())
    }

    fn byte(&mut self) -> Result<u8, String> {
        let c = *self.buf.get(self.i).ok_or(SHORT)?;
        self.i = self.i.saturating_add(1);
        Ok(c)
    }

    /// Reads a str, and returns where it is.
    fn span(&mut self) -> Result<Span, String> {
        let n = self.uvarint()?;
        let n = usize::try_from(n)
            .ok()
            .filter(|n| *n <= self.left())
            .ok_or(SHORT)?;
        let a = self.i;
        self.i = self.i.saturating_add(n);
        Ok(Span { a, b: self.i })
    }

    fn bytes_at(&self, s: Span) -> &[u8] {
        self.buf.get(s.a..s.b).unwrap_or_default()
    }

    fn text(&mut self, what: &str) -> Result<String, String> {
        let s = self.span()?;
        String::from_utf8(self.bytes_at(s).to_vec()).map_err(|_| format!("{what} is not UTF-8"))
    }

    /// Reads a count of things each at least `min` bytes long, which what is left must hold.
    fn count(&mut self, min: usize) -> Result<usize, String> {
        let n = self.uvarint()?;
        usize::try_from(n)
            .ok()
            .filter(|n| Some(*n) <= self.left().checked_div(min.max(1)))
            .ok_or_else(|| SHORT.into())
    }

    /// Reads a record.
    ///
    /// # Errors
    ///
    /// What is wrong with it.
    pub fn record(&mut self) -> Result<Record, String> {
        self.read_record(None)
    }

    /// Reads a record a plugin made of `bb`'s record `i`: its values, commit time and position
    /// that are byte for byte as that record had them are taken from it.
    ///
    /// # Errors
    ///
    /// What is wrong with it.
    pub fn record_of(&mut self, bb: Option<&BinaryBatch>, i: usize) -> Result<Record, String> {
        let from = bb.and_then(|bb| {
            Some(From {
                buf: &bb.buf,
                rec: bb.recs.get(i)?,
                sp: bb.spans.get(i)?,
            })
        });
        self.read_record(from.as_ref())
    }

    /// Whether what is at the reader starts with the bytes `s` of `f`'s batch, passed over if
    /// so.
    fn same(&mut self, f: &From<'_>, s: Span) -> bool {
        let want = f.buf.get(s.a..s.b).unwrap_or_default();
        let end = self.i.saturating_add(want.len());
        if self.buf.get(self.i..end) == Some(want) {
            self.i = end;
            return true;
        }
        false
    }

    fn read_record(&mut self, f: Option<&From<'_>>) -> Result<Record, String> {
        let op = self.byte()?;
        let op = match op {
            0 => None,
            n => Some(
                *OPS.get(usize::from(n).saturating_sub(1))
                    .ok_or_else(|| format!("op {n} is not an operation"))?,
            ),
        };
        let flags = self.byte()?;
        if flags & !(TX_FIRST | TX_LAST) != 0 {
            return Err(format!("a record's flags {flags:#x}"));
        }
        let mut rec = Record {
            op,
            source: self.text("source")?,
            namespace: self.text("namespace")?,
            ..Record::default()
        };
        rec.tx.first = flags & TX_FIRST != 0;
        rec.tx.last = flags & TX_LAST != 0;
        for k in 0..3 {
            let kept = f.and_then(|f| {
                let s = *f.sp.vals.get(k)?;
                self.same(f, s)
                    .then_some([&f.rec.key, &f.rec.before, &f.rec.after])
            });
            let v = match kept.and_then(|vs| vs.get(k).copied()) {
                Some(v) => v.clone(),
                None => self.value(0)?,
            };
            match k {
                0 => rec.key = v,
                1 => rec.before = v,
                _ => rec.after = v,
            }
        }
        let ct = self.span()?;
        if ct.b > ct.a {
            let text = self.bytes_at(ct);
            rec.commit_time = match f {
                Some(f) if f.buf.get(f.sp.ct.a..f.sp.ct.b) == Some(text) => f.rec.commit_time,
                _ => {
                    let s = std::str::from_utf8(text)
                        .map_err(|_| "commit_time: not UTF-8".to_owned())?;
                    Some(json::parse_time(s).map_err(|e| format!("commit_time: {e}"))?)
                }
            };
        }
        rec.tx = Tx {
            id: self.text("the transaction's id")?,
            ..rec.tx
        };
        let pos = self.span()?;
        if pos.b > pos.a {
            let text = self.bytes_at(pos);
            rec.position = match f {
                Some(f) if f.buf.get(f.sp.pos.a..f.sp.pos.b) == Some(text) => {
                    f.rec.position.clone()
                }
                _ => {
                    let s = std::str::from_utf8(text)
                        .ok()
                        .filter(|s| json::parse(s).is_ok())
                        .ok_or("position: not JSON")?;
                    Some(s.to_owned())
                }
            };
        }
        Ok(rec)
    }

    /// Reads a value, nested `depth` deep.
    ///
    /// Arrays and maps recurse through [`container`](Self::container) and this alone, whose
    /// frames are small; the rest is read by [`scalar`](Self::scalar), never inlined here, so
    /// that values nested [`MAX_DEPTH`] deep fit a thread's stack.
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        let tag = *self.buf.get(self.i).ok_or(SHORT)?;
        match tag.checked_sub(TAG).and_then(|k| KINDS.get(usize::from(k))) {
            Some(kind @ (Kind::Array | Kind::Map)) => {
                self.i = self.i.saturating_add(1);
                self.container(*kind, depth)
            }
            _ => self.scalar(),
        }
    }

    /// Reads a value that is not an array nor a map.
    #[inline(never)]
    fn scalar(&mut self) -> Result<Value, String> {
        let tag = self.byte()?;
        if tag == CANONICAL {
            let s = self.span()?;
            let doc = std::str::from_utf8(self.bytes_at(s))
                .map_err(|_| "a value in canonical JSON: not UTF-8".to_owned())?;
            return Value::from_json(doc).map_err(|e| format!("a value in canonical JSON: {e}"));
        }
        let kind = tag
            .checked_sub(TAG)
            .and_then(|k| KINDS.get(usize::from(k)).copied())
            .ok_or_else(|| format!("a value's tag {tag:#x}"))?;
        Ok(match kind {
            Kind::Null => Value::Null,
            Kind::Bool => match self.byte()? {
                0 => Value::Bool(false),
                1 => Value::Bool(true),
                c => return Err(format!("a bool of {c}")),
            },
            Kind::Int => Value::Int(self.varint()?),
            Kind::Uint => Value::Uint(self.uvarint()?),
            Kind::Float => {
                let end = self.i.saturating_add(8);
                let b: [u8; 8] = self
                    .buf
                    .get(self.i..end)
                    .and_then(|b| b.try_into().ok())
                    .ok_or(SHORT)?;
                self.i = end;
                Value::Float(f64::from_bits(u64::from_le_bytes(b)))
            }
            Kind::Decimal => Value::Decimal(self.text("a decimal")?),
            Kind::String => Value::String(self.text("a string")?),
            Kind::Bytes => {
                let s = self.span()?;
                Value::Bytes(self.bytes_at(s).to_vec())
            }
            Kind::Json => {
                let s = self.span()?;
                let doc = std::str::from_utf8(self.bytes_at(s))
                    .ok()
                    .filter(|d| json::parse(d).is_ok())
                    .ok_or("a json value that is not JSON")?;
                Value::Json(doc.to_owned())
            }
            Kind::Time => self.time()?,
            Kind::Date => {
                let y = self.varint()?;
                let (m, d) = (self.byte()?, self.byte()?);
                if !(-1_000_000..=1_000_000).contains(&y)
                    || !(1..=12).contains(&m)
                    || !(1..=31).contains(&d)
                {
                    return Err(format!("the date {y}-{m}-{d}"));
                }
                Value::Date(Date::new(y, u32::from(m), u32::from(d)))
            }
            Kind::Array | Kind::Map => return Err(format!("a value's tag {tag:#x}")),
        })
    }

    fn time(&mut self) -> Result<Value, String> {
        let secs = self.varint()?;
        let nanos = self.uvarint()?;
        let off = self.varint()?;
        let nanos = u32::try_from(nanos)
            .ok()
            .filter(|n| *n < 1_000_000_000)
            .ok_or("a time out of range")?;
        let offset = i32::try_from(off)
            .ok()
            .filter(|o| *o > -86_400 && *o < 86_400)
            .ok_or("a time out of range")?;
        Ok(Value::Time(Time {
            secs,
            nanos,
            offset,
        }))
    }

    /// Reads an array's or a map's length, count and what it holds.
    #[inline(never)]
    fn container(&mut self, kind: Kind, depth: usize) -> Result<Value, String> {
        if depth >= MAX_DEPTH {
            return Err("values nested too deep".into());
        }
        let end = self.i.saturating_add(4);
        let size: [u8; 4] = self
            .buf
            .get(self.i..end)
            .and_then(|b| b.try_into().ok())
            .ok_or(SHORT)?;
        self.i = end;
        let size = usize::try_from(u32::from_le_bytes(size))
            .ok()
            .filter(|n| *n <= self.left())
            .ok_or(SHORT)?;
        let end = self.i.saturating_add(size);
        let v = if kind == Kind::Array {
            let n = self.count(1)?;
            let mut elems = Vec::with_capacity(n);
            for _ in 0..n {
                elems.push(self.value(depth.saturating_add(1))?);
            }
            Value::Array(elems)
        } else {
            let n = self.count(2)?;
            let mut fields: Vec<Field> = Vec::with_capacity(n);
            // A name is looked for among those before it in a set once there are many, so
            // that a map of many fields costs no more than their count.
            let mut seen: Option<HashSet<String>> = None;
            for _ in 0..n {
                let name = self.text("a field's name")?;
                let twice = match &mut seen {
                    Some(s) => !s.insert(name.clone()),
                    None => {
                        let t = fields.iter().any(|f| f.name == name);
                        if fields.len() >= 16 {
                            seen = Some(fields.iter().map(|f| f.name.clone()).collect());
                            if let Some(s) = &mut seen {
                                s.insert(name.clone());
                            }
                        }
                        t
                    }
                };
                if twice {
                    return Err(format!("{name:?} is there twice"));
                }
                let value = self
                    .value(depth.saturating_add(1))
                    .map_err(|e| format!("{name}: {e}"))?;
                fields.push(Field { name, value });
            }
            Value::Map(fields)
        };
        if self.i != end {
            return Err(format!("a {}'s length is not what it holds", kind.name()));
        }
        Ok(v)
    }
}

/// The kinds, by their number in the binary form.
const KINDS: [Kind; 13] = [
    Kind::Null,
    Kind::Bool,
    Kind::Int,
    Kind::Uint,
    Kind::Float,
    Kind::Decimal,
    Kind::String,
    Kind::Bytes,
    Kind::Time,
    Kind::Date,
    Kind::Json,
    Kind::Array,
    Kind::Map,
];

/// Reads a batch in the binary form, as [`append_batch`] writes it.
///
/// # Errors
///
/// What is wrong with it.
pub fn parse_batch(data: &[u8]) -> Result<Vec<Record>, String> {
    let mut r = BinaryReader::new(data);
    let n = r.count(5)?;
    let mut recs = Vec::with_capacity(n);
    for i in 0..n {
        recs.push(r.record().map_err(|e| format!("record {i}: {e}"))?);
    }
    if r.more() {
        return Err("more after the batch".into());
    }
    Ok(recs)
}

#[cfg(test)]
mod tests;
