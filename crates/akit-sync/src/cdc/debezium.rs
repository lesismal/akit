//! The codec `debezium` (fit's `synckafka.Debezium`, `debezium.go`).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{
    GoObj, clock_nanos, date_of_days, go_base64, go_lossy, split_namespace, time_millis, unix_milli,
};
use crate::codec::plain_node;
use crate::connector::Codec;
use crate::json::{Kind, Node, append_string, compact, escape_html, parse, parse_time};
use crate::record::{Op, Record};
use crate::transform::append_plain;
use crate::value::{Field, Time, Value};

/// The longest Kafka Connect `Decimal` read, in bytes of its unscaled value (2,466 digits): a
/// longer one stays its base64 text, as does a scale past [`MAX_DECIMAL_SCALE`].
pub const MAX_DECIMAL_BYTES: usize = 1024;
/// The largest Kafka Connect `Decimal` scale read.
pub const MAX_DECIMAL_SCALE: usize = 4096;

/// The connector an event's `source` names (fit writes `fit`).
pub const DEBEZIUM_CONNECTOR: &str = "akit";

/// The codec `debezium`: Debezium's JSON change events, with or without the schema envelope, as
/// Debezium's connectors and TiCDC (protocol `debezium`) write them: `op` `c` and `r` an insert,
/// `u` an update, `d` a delete, of `source`'s `db.table` (`schema.table` when `source` has a
/// schema), committed at `source.ts_ms`; with a schema, values are typed by it (bytes from base64,
/// Kafka Connect's `Decimal`, Debezium's dates, times and timestamps, JSON), without one as plain
/// JSON. The message's key, Debezium's key event, is the record's key
/// ([`Codec::decode_key`]). Encoded, a record is an event without a schema.
#[derive(Debug, Clone, Copy, Default)]
pub struct DebeziumCodec;

/// A field of a Debezium schema (fit's `dbzField`).
#[derive(Debug, Clone, Default)]
struct DbzField {
    field: String,
    typ: String,
    name: String,
    parameters: BTreeMap<String, String>,
    fields: Vec<DbzField>,
}

impl DbzField {
    fn read(o: GoObj<'_>) -> Result<DbzField, String> {
        Ok(DbzField {
            field: o.string("field")?,
            typ: o.string("type")?,
            name: o.string("name")?,
            parameters: o.string_map("parameters")?,
            fields: o
                .objects("fields")?
                .into_iter()
                .map(DbzField::read)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// The payload and its schema of a message with the schema envelope (an object of `schema` and
/// `payload` alone), or the message itself without one (fit's `unwrap`).
fn unwrap(root: &Node) -> Result<(&Node, Option<DbzField>), String> {
    let members: &[(String, Node)] = match &root.kind {
        Kind::Obj(m) => m,
        Kind::Null => &[],
        _ => return Err("json: cannot unmarshal the message into a map".to_owned()),
    };
    // A map: the last of a key given twice, keys as they are.
    let get = |k: &str| members.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v);
    let mut keys: Vec<&str> = members.iter().map(|(k, _)| k.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    let payload = get("payload");
    let has_schema = get("schema").is_some();
    let Some(payload) = payload else {
        return Ok((root, None));
    };
    if keys.len() > 2 || (keys.len() == 2 && !has_schema) {
        return Ok((root, None));
    }
    let schema = match get("schema") {
        Some(s) if !matches!(s.kind, Kind::Null) => Some(DbzField::read(GoObj::of(s, "schema")?)?),
        _ => None,
    };
    Ok((payload, schema))
}

/// A JSON value read as plain JSON, then typed by its schema (fit's `typed`).
fn typed(raw: Option<&Node>, src: &str, schema: Option<&DbzField>) -> Value {
    let Some(n) = raw.filter(|n| !matches!(n.kind, Kind::Null)) else {
        return Value::Null;
    };
    let v = plain_node(n, src);
    match schema {
        Some(f) => by_field(v, f),
        None => v,
    }
}

/// Types `v` by the schema's field `f` (fit's `byField`).
fn by_field(v: Value, f: &DbzField) -> Value {
    if v.is_null() {
        return v;
    }
    let v = match v {
        Value::Map(fields) if !f.fields.is_empty() => {
            return Value::Map(
                fields
                    .into_iter()
                    .map(|x| match f.fields.iter().find(|s| s.field == x.name) {
                        Some(s) => Field::new(x.name, by_field(x.value, s)),
                        None => x,
                    })
                    .collect(),
            );
        }
        v => v,
    };
    let n = v.as_int();
    let n128 = i128::from(n);
    match f.name.as_str() {
        "io.debezium.time.Date" => return Value::Date(date_of_days(n)),
        "io.debezium.time.Timestamp" | "org.apache.kafka.connect.data.Timestamp" => {
            return Value::Time(time_millis(n));
        }
        "io.debezium.time.MicroTimestamp" => {
            return Value::Time(nanos_time(n128.saturating_mul(1000)));
        }
        "io.debezium.time.NanoTimestamp" => return Value::Time(nanos_time(n128)),
        "io.debezium.time.ZonedTimestamp" => {
            return match parse_time(v.text()) {
                Ok(t) => Value::Time(t),
                Err(_) => v,
            };
        }
        "io.debezium.time.Time" | "org.apache.kafka.connect.data.Time" => {
            return Value::String(clock_nanos(n128.saturating_mul(1_000_000)));
        }
        "io.debezium.time.MicroTime" => {
            return Value::String(clock_nanos(n128.saturating_mul(1000)));
        }
        "io.debezium.time.NanoTime" => return Value::String(clock_nanos(n128)),
        "io.debezium.data.Json" => return Value::Json(v.text().to_owned()),
        "org.apache.kafka.connect.data.Decimal" => {
            let Some(b) = go_base64(v.text()) else {
                return v;
            };
            let scale = f
                .parameters
                .get("scale")
                .and_then(|s| super::go_parse_int(s))
                .unwrap_or(0);
            return match decimal_of(&b, scale) {
                Some(d) => Value::Decimal(d),
                None => v,
            };
        }
        "io.debezium.data.Bits" => {
            return match go_base64(v.text()) {
                Some(b) if b.len() <= 8 => {
                    Value::Uint(b.iter().rev().fold(0u64, |u, &c| u << 8 | u64::from(c)))
                }
                _ => v,
            };
        }
        _ => {}
    }
    if f.typ == "bytes" {
        if let Some(b) = go_base64(v.text()) {
            return Value::Bytes(b);
        }
    }
    v
}

/// `ns` nanoseconds since the epoch, in UTC.
fn nanos_time(ns: i128) -> Time {
    let secs = ns.div_euclid(1_000_000_000);
    Time::utc(
        i64::try_from(secs).unwrap_or(if secs < 0 { i64::MIN } else { i64::MAX }),
        u32::try_from(ns.rem_euclid(1_000_000_000)).unwrap_or(0),
    )
}

/// The big-endian two's complement unscaled value `b` at `scale` as a decimal's text (fit's
/// `decimalOf`); `None` past [`MAX_DECIMAL_BYTES`] or [`MAX_DECIMAL_SCALE`].
#[allow(clippy::arithmetic_side_effects)] // digits and bytes are below 256 and 10
fn decimal_of(b: &[u8], scale: i64) -> Option<String> {
    if b.len() > MAX_DECIMAL_BYTES || scale > i64::try_from(MAX_DECIMAL_SCALE).unwrap_or(0) {
        return None;
    }
    let neg = b.first().is_some_and(|&c| c & 0x80 != 0);
    let mut mag: Vec<u8> = b.to_vec();
    if neg {
        // Two's complement: invert and add one.
        for c in &mut mag {
            *c = !*c;
        }
        for c in mag.iter_mut().rev() {
            let (v, carry) = c.overflowing_add(1);
            *c = v;
            if !carry {
                break;
            }
        }
    }
    // Repeated division by 10 of the base-256 magnitude.
    let mut digits = Vec::new();
    let mut start = mag.iter().position(|&c| c != 0).unwrap_or(mag.len());
    while start < mag.len() {
        let mut rem = 0u32;
        for c in mag.iter_mut().skip(start) {
            let cur = rem << 8 | u32::from(*c);
            *c = u8::try_from(cur / 10).unwrap_or(0);
            rem = cur % 10;
        }
        digits.push(b'0' + u8::try_from(rem).unwrap_or(0));
        while mag.get(start) == Some(&0) {
            start += 1;
        }
    }
    if digits.is_empty() {
        digits.push(b'0');
    }
    digits.reverse();
    let mut s = String::from_utf8(digits).ok()?;
    if neg && s != "0" {
        s.insert(0, '-');
    }
    let Ok(scale) = usize::try_from(scale) else {
        return Some(s);
    };
    if scale == 0 {
        return Some(s);
    }
    let (sign, mut d) = match s.strip_prefix('-') {
        Some(r) => ("-", r.to_owned()),
        None => ("", s),
    };
    while d.len() <= scale {
        d.insert(0, '0');
    }
    let at = d.len() - scale;
    Some(format!("{sign}{}.{}", d.get(..at)?, d.get(at..)?))
}

impl DebeziumCodec {
    /// Reads `data`'s event.
    fn event(data: &[u8]) -> Result<Record, String> {
        let src = go_lossy(data);
        let root = parse(&src)?;
        let (payload, schema) = unwrap(&root)?;
        let p = GoObj::of(payload, "the payload")?;
        let source = p.object("source")?;
        let (db, sch, table, src_ts, commit_ts) = match source {
            Some(s) => (
                s.string("db")?,
                s.string("schema")?,
                s.string("table")?,
                s.int("ts_ms", &src)?,
                s.uint("commit_ts", &src)?,
            ),
            None => Default::default(),
        };
        let op = p.string("op")?;
        let ts_ms = p.int("ts_ms", &src)?;
        let tx = match p.object("transaction")? {
            Some(t) => Some(t.string("id")?),
            None => None,
        };
        let before_raw = p.raw("before");
        let after_raw = p.raw("after");
        let mut r = Record {
            namespace: if sch.is_empty() {
                format!("{db}.{table}")
            } else {
                format!("{sch}.{table}")
            },
            ..Record::default()
        };
        r.op = Some(match op.as_str() {
            "c" | "r" => Op::Insert,
            "u" => Op::Update,
            "d" => Op::Delete,
            _ => return Err(format!("debezium: an event of op {op:?}")),
        });
        let (mut before, mut after) = (None, None);
        if let Some(s) = &schema {
            for f in &s.fields {
                match f.field.as_str() {
                    "before" => before = Some(f),
                    "after" => after = Some(f),
                    _ => {}
                }
            }
        }
        r.before = typed(before_raw, &src, before);
        r.after = typed(after_raw, &src, after);
        let ts = if src_ts == 0 { ts_ms } else { src_ts };
        if ts > 0 {
            r.commit_time = Some(time_millis(ts));
        }
        if commit_ts > 0 {
            r.tx.id = commit_ts.to_string();
        } else if let Some(id) = tx {
            r.tx.id = id;
        }
        Ok(r)
    }
}

impl Codec for DebeziumCodec {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        emit(DebeziumCodec::event(data)?);
        Ok(())
    }

    fn decode_key(&self, key: &[u8]) -> Option<Result<Value, String>> {
        let src = go_lossy(key);
        Some(parse(&src).and_then(|root| {
            let (payload, schema) = unwrap(&root)?;
            Ok(typed(Some(payload), &src, schema.as_ref()))
        }))
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        let start = b.len();
        let mut s = String::new();
        for r in recs {
            if let Err(e) = append_event(&mut s, r) {
                b.truncate(start);
                return Err(e);
            }
        }
        b.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

/// A row as plain JSON, as fit's `plainJSON` writes it for the event, and as Go's `json.Marshal`
/// then writes it, a raw message: compacted, `<`, `>`, `&`, U+2028 and U+2029 escaped; `None`
/// when that is not JSON (a decimal that is not a JSON number), which leaves the event out.
fn plain_row(v: &Value) -> Result<Option<String>, String> {
    let mut s = String::new();
    append_plain(&mut s, v)?;
    Ok(compact(&s).ok().map(|c| escape_html(&c)))
}

/// Appends `r`'s event without a schema (fit's `encodeMaps`, which its hand-written encoder
/// matches byte for byte): `{"after":...,"before":...,"op":...,"source":{...},"ts_ms":...}`,
/// the members sorted as Go's `json.Marshal` writes a map's. A record whose rows are not JSON
/// appends nothing, as fit's.
fn append_event(out: &mut String, r: &Record) -> Result<(), String> {
    let op = match r.op {
        Some(Op::Insert | Op::Message) => "c",
        Some(Op::Update) => "u",
        Some(Op::Delete) => "d",
        other => {
            return Err(format!(
                "debezium: a {} record has no event",
                other.map_or("", Op::name)
            ));
        }
    };
    let before = plain_row(&r.before)?;
    let after = plain_row(&r.after)?;
    let (Some(before), Some(after)) = (before, after) else {
        return Ok(());
    };
    let (db, table) = split_namespace(&r.namespace);
    let ms = r.commit_time.as_ref().map_or(0, unix_milli);
    out.push_str("{\"after\":");
    out.push_str(&after);
    out.push_str(",\"before\":");
    out.push_str(&before);
    out.push_str(",\"op\":\"");
    out.push_str(op);
    out.push_str("\",\"source\":{\"connector\":");
    append_string(out, DEBEZIUM_CONNECTOR);
    out.push_str(",\"db\":");
    append_string(out, db);
    out.push_str(",\"table\":");
    append_string(out, table);
    out.push_str(",\"ts_ms\":");
    out.push_str(&ms.to_string());
    out.push_str("},\"ts_ms\":");
    out.push_str(&ms.to_string());
    out.push('}');
    Ok(())
}
