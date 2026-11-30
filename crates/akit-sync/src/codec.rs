//! The built-in codecs (I173, fit's `sync/codec.go`): `line`, `json` and `csv`, modules of
//! `sync.codecs` for the sources and sinks that read and write lines, here in `akit-sync` so that
//! every connector that takes a codec (files now; Kafka, HTTP and S3 later) has them; and
//! [`Registry::codec_of`], which makes the codec a connector's params name.

use std::sync::Arc;

use akit_config::sync::{Codec as Conf, CsvCodec as CsvConf, JsonForm, LineCodec as LineConf};

use crate::connector::{Codec, Registry};
use crate::json::{Kind, Node, parse};
use crate::record::{Op, Record};
use crate::transform::{append_plain, row_of, text_of};
use crate::value::{Field, Value};

/// The codec `line` (fit's `LineCodec`): a line is a message record whose `after` holds the line
/// as a string in `field`. Encoded, a record is that field's text, or its canonical JSON when its
/// row has none. A line that is not UTF-8 has its bad bytes replaced by U+FFFD.
#[derive(Debug, Clone, Default)]
pub struct LineCodec {
    field: String,
}

impl LineCodec {
    /// The codec its params `c` set.
    #[must_use]
    pub fn new(c: &LineConf) -> LineCodec {
        LineCodec {
            field: c.field().to_owned(),
        }
    }

    /// The field of `after` that holds the line.
    #[must_use]
    pub fn field(&self) -> &str {
        if self.field.is_empty() {
            "line"
        } else {
            &self.field
        }
    }

    /// The record `data` decodes to.
    #[must_use]
    pub fn record(&self, data: &[u8]) -> Record {
        Record {
            op: Some(Op::Message),
            after: Value::Map(vec![Field::new(
                self.field(),
                Value::String(String::from_utf8_lossy(data).into_owned()),
            )]),
            ..Record::default()
        }
    }
}

/// The codec `raw` (fit's `synckafka.Raw`, I192): a message's value as it is, a message record
/// whose `after` holds it, as bytes, in `field` (`value`). Encoded, a record is that field's bytes
/// or text, or its canonical JSON when its row has none, one after the other with nothing
/// between: a sink encodes one record a message, so a Kafka topic copied through `raw` is copied
/// byte for byte.
#[derive(Debug, Clone, Default)]
pub struct RawCodec {
    field: String,
}

impl RawCodec {
    /// The codec its params `c` set.
    #[must_use]
    pub fn new(c: &akit_config::sync::RawCodec) -> RawCodec {
        RawCodec {
            field: c.field().to_owned(),
        }
    }

    fn field(&self) -> &str {
        if self.field.is_empty() {
            "value"
        } else {
            &self.field
        }
    }
}

impl Codec for RawCodec {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        emit(Record {
            op: Some(Op::Message),
            after: Value::Map(vec![Field::new(self.field(), Value::Bytes(data.to_vec()))]),
            ..Record::default()
        });
        Ok(())
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        let start = b.len();
        for r in recs {
            if let Some(v) = row_of(r).get(self.field()) {
                b.extend_from_slice(&text_of(v));
            } else {
                let mut s = String::new();
                if let Err(e) = r.append_json(&mut s) {
                    b.truncate(start);
                    return Err(e);
                }
                b.extend_from_slice(s.as_bytes());
            }
        }
        Ok(())
    }
}

impl Codec for LineCodec {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        emit(self.record(data));
        Ok(())
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        let start = b.len();
        for r in recs {
            if let Some(v) = row_of(r).get(self.field()) {
                b.extend_from_slice(&text_of(v));
            } else {
                let mut s = String::new();
                if let Err(e) = r.append_json(&mut s) {
                    b.truncate(start);
                    return Err(e);
                }
                b.extend_from_slice(s.as_bytes());
            }
            b.push(b'\n');
        }
        Ok(())
    }
}

/// The codec `json` (fit's `JSONCodec`): with form `plain` a line is a JSON object, a message
/// record whose `after` holds its members ([`parse_plain`]'s values); with form `record` a record
/// in its canonical JSON, its position dropped. Encoded, a record is the same: its row as plain
/// JSON, or the whole record in its canonical form.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsonCodec {
    record: bool,
}

impl JsonCodec {
    /// The codec of `form`.
    #[must_use]
    pub fn new(form: JsonForm) -> JsonCodec {
        JsonCodec {
            record: form == JsonForm::Record,
        }
    }
}

impl Codec for JsonCodec {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        let src = std::str::from_utf8(data).map_err(|_| "the line is not UTF-8".to_owned())?;
        if self.record {
            let mut r = Record::from_json(src)?;
            r.position = None;
            r.pipeline = None;
            r.lineage = None;
            emit(r);
            return Ok(());
        }
        let v = parse_plain(src).map_err(|e| {
            if e == "more than one JSON value" {
                "the line holds more than one JSON value".to_owned()
            } else {
                e
            }
        })?;
        if !matches!(v, Value::Map(_)) {
            return Err("the line is not a JSON object".to_owned());
        }
        emit(Record {
            op: Some(Op::Message),
            after: v,
            ..Record::default()
        });
        Ok(())
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        let mut s = String::new();
        for r in recs {
            if self.record {
                r.append_json(&mut s)?;
            } else {
                append_plain(&mut s, row_of(r))?;
            }
            s.push('\n');
        }
        b.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

/// Reads one plain JSON value by the `json` codec's rules (fit's `ParsePlain`): objects keep
/// their members in order, a number without a fraction or exponent is an int, or a uint past
/// int64, any other a float, or a decimal past a float's range.
///
/// # Errors
///
/// What makes `src` not one JSON value.
pub fn parse_plain(src: &str) -> Result<Value, String> {
    let n = parse(src).map_err(|e| {
        if e == "more after the value" {
            "more than one JSON value".to_owned()
        } else {
            e
        }
    })?;
    Ok(plain(&n, src))
}

/// A node of a JSON document read as [`parse_plain`] reads a value.
pub(crate) fn plain_node(n: &Node, src: &str) -> Value {
    plain(n, src)
}

fn plain(n: &Node, src: &str) -> Value {
    match &n.kind {
        Kind::Null => Value::Null,
        Kind::Bool(b) => Value::Bool(*b),
        Kind::Str(s) => Value::String(s.clone()),
        Kind::Num => number(n.raw(src)),
        Kind::Arr(items) => Value::Array(items.iter().map(|i| plain(i, src)).collect()),
        Kind::Obj(members) => Value::Map(
            members
                .iter()
                .map(|(k, v)| Field::new(k.clone(), plain(v, src)))
                .collect(),
        ),
    }
}

fn number(s: &str) -> Value {
    if !s.contains(['.', 'e', 'E']) {
        if let Ok(i) = s.parse::<i64>() {
            return Value::Int(i);
        }
        if let Ok(u) = s.parse::<u64>() {
            return Value::Uint(u);
        }
    }
    match s.parse::<f64>() {
        Ok(f) if f.is_finite() => Value::Float(f),
        _ => Value::Decimal(s.to_owned()),
    }
}

/// The codec `csv` (fit's `CSVCodec`): a line is a row of values separated by `comma` and quoted
/// as RFC 4180 has them (Go's `encoding/csv`), a message record whose `after` holds the values as
/// strings named by `columns`, `c<n>` past them. Encoded, a record is its row's fields of those
/// names, or all of them, as text.
#[derive(Debug, Clone)]
pub struct CsvCodec {
    columns: Vec<String>,
    comma: char,
}

impl CsvCodec {
    /// The codec its params `c` set.
    #[must_use]
    pub fn new(c: &CsvConf) -> CsvCodec {
        CsvCodec {
            columns: c.columns.clone(),
            comma: c.comma,
        }
    }

    fn needs_quotes(&self, f: &str) -> bool {
        if f.is_empty() {
            return false;
        }
        if f == "\\." {
            return true;
        }
        if f.contains(['\n', '\r', '"']) || f.contains(self.comma) {
            return true;
        }
        f.chars().next().is_some_and(char::is_whitespace)
    }

    fn field(&self, b: &mut Vec<u8>, f: &str) {
        if !self.needs_quotes(f) {
            b.extend_from_slice(f.as_bytes());
            return;
        }
        b.push(b'"');
        for c in f.chars() {
            if c == '"' {
                b.extend_from_slice(b"\"\"");
            } else {
                let mut buf = [0; 4];
                b.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
        b.push(b'"');
    }

    /// The values of the first row `s` holds, as Go's `csv.Reader` reads them: empty lines
    /// skipped, a quoted field's `""` a quote and its CRLF a newline, a bare quote in a field
    /// not quoted refused.
    fn row(&self, s: &str) -> Result<Vec<String>, String> {
        const QUOTED: &str = "parse error: extraneous or missing \" in quoted field";
        let mut it = s.trim_start_matches(['\r', '\n']).chars().peekable();
        if it.peek().is_none() {
            return Err("EOF".to_owned());
        }
        let mut vals = Vec::new();
        loop {
            let mut v = String::new();
            if it.peek() == Some(&'"') {
                it.next();
                loop {
                    match it.next() {
                        None => return Err(QUOTED.to_owned()),
                        Some('"') => {
                            if it.peek() == Some(&'"') {
                                it.next();
                                v.push('"');
                            } else {
                                break;
                            }
                        }
                        Some('\r') if it.peek() == Some(&'\n') => {}
                        Some(c) => v.push(c),
                    }
                }
                vals.push(v);
                match it.next() {
                    None | Some('\n') => return Ok(vals),
                    Some('\r') if matches!(it.peek(), None | Some('\n')) => return Ok(vals),
                    Some(c) if c == self.comma => {}
                    Some(_) => return Err(QUOTED.to_owned()),
                }
                continue;
            }
            loop {
                match it.peek().copied() {
                    None | Some('\n') => {
                        if v.ends_with('\r') {
                            v.pop();
                        }
                        vals.push(v);
                        return Ok(vals);
                    }
                    Some(c) if c == self.comma => {
                        it.next();
                        vals.push(v);
                        break;
                    }
                    Some('"') => {
                        return Err("parse error: bare \" in non-quoted field".to_owned());
                    }
                    Some(c) => {
                        it.next();
                        v.push(c);
                    }
                }
            }
        }
    }
}

impl Codec for CsvCodec {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        let s = String::from_utf8_lossy(data);
        let vals = self.row(&s)?;
        let fields = vals
            .into_iter()
            .enumerate()
            .map(|(i, v)| {
                let name = self
                    .columns
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| format!("c{}", i.saturating_add(1)));
                Field::new(name, Value::String(v))
            })
            .collect();
        emit(Record {
            op: Some(Op::Message),
            after: Value::Map(fields),
            ..Record::default()
        });
        Ok(())
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        let mut sep = [0; 4];
        let sep = self.comma.encode_utf8(&mut sep).as_bytes().to_vec();
        for r in recs {
            let row = row_of(r);
            let mut first = true;
            let mut put = |b: &mut Vec<u8>, v: Option<&Value>| {
                if !first {
                    b.extend_from_slice(&sep);
                }
                first = false;
                let t = v.map(text_of).unwrap_or_default();
                self.field(b, &String::from_utf8_lossy(&t));
            };
            if self.columns.is_empty() {
                for f in row.fields() {
                    put(b, Some(&f.value));
                }
            } else {
                for c in &self.columns {
                    put(b, row.get(c));
                }
            }
            b.push(b'\n');
        }
        Ok(())
    }
}

impl Registry {
    /// The codec a connector's `codec` names, made of its params: `line` when `None`, the
    /// built-ins and `wasm` by their params, any other from the registry's `sync.codecs`.
    ///
    /// # Errors
    ///
    /// No such codec, or a plugin that does not load.
    pub fn codec_of(&self, c: Option<&Conf>) -> Result<Arc<dyn Codec>, String> {
        Ok(match c {
            None => Arc::new(LineCodec::default()),
            Some(Conf::Line(l)) => Arc::new(LineCodec::new(l)),
            Some(Conf::Json(j)) => Arc::new(JsonCodec::new(j.form)),
            Some(Conf::Csv(c)) => Arc::new(CsvCodec::new(c)),
            Some(Conf::Raw(r)) => Arc::new(RawCodec::new(r)),
            Some(Conf::CanalJson(c)) => Arc::new(crate::cdc::CanalJsonCodec::named(&c.time_zone)?),
            Some(Conf::Debezium) => Arc::new(crate::cdc::DebeziumCodec),
            Some(Conf::TicdcSimple(c)) => {
                Arc::new(crate::cdc::TicdcSimpleCodec::named(&c.time_zone)?)
            }
            Some(Conf::Wasm(w)) => Arc::new(crate::wasm::WasmCodec::new(w)?),
            Some(Conf::Module(m)) => return self.new_codec(&m.name, m.params.as_ref()),
        })
    }
}

#[cfg(test)]
mod tests;
