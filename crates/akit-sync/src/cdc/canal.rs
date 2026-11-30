//! The codec `canal_json` (fit's `synckafka.CanalJSON`, `canal.go`).

use std::collections::BTreeMap;
use std::sync::Arc;

use akit_observe::Zone;

use super::{
    GoObj, MysqlType, format_datetime, go_lossy, key_of, latin1, load_zone, mysql_text,
    split_namespace, time_millis, to_latin1, tso_time, unix_milli,
};
use crate::codec::plain_node;
use crate::connector::Codec;
use crate::json::{Kind, Node, append_string, parse};
use crate::record::{Op, Record};
use crate::transform::{append_plain, text_of};
use crate::value::{Field, Value};

/// The codec `canal_json`: Canal's JSON, as Canal and TiCDC (protocol `canal-json`) write it.
/// Each row of a message is a record of the table `db.table`: an `INSERT` an insert, an `UPDATE`
/// an update whose `before` is the row with `old`'s values, a `DELETE` a delete, keyed by
/// `pkNames`, values typed by `mysqlType`; a DDL a `ddl` record holding its `sql`; TiCDC's
/// watermarks nothing. With TiCDC's `enable-tidb-extension`, `_tidb.commitTs` is the records'
/// transaction and commit time. Encoded, a record is a message of one row in the same form.
#[derive(Debug, Clone)]
pub struct CanalJsonCodec {
    zone: Zone,
}

impl Default for CanalJsonCodec {
    fn default() -> CanalJsonCodec {
        CanalJsonCodec { zone: Zone::utc() }
    }
}

impl CanalJsonCodec {
    /// The codec of `DATETIME` and `TIMESTAMP` values written in `zone` (`time_zone`: TiCDC's
    /// changefeed's, the server's for Canal).
    #[must_use]
    pub fn new(zone: Zone) -> CanalJsonCodec {
        CanalJsonCodec { zone }
    }

    /// The codec of the zone named `time_zone`, UTC when empty.
    ///
    /// # Errors
    ///
    /// A name that is not a zone.
    pub fn named(time_zone: &str) -> Result<CanalJsonCodec, String> {
        load_zone(time_zone)
            .map(CanalJsonCodec::new)
            .map_err(|e| format!("time_zone: {e}"))
    }

    /// An array of rows, each column's text typed by `types`.
    fn rows(
        &self,
        raw: Option<&Node>,
        src: &str,
        types: &BTreeMap<String, String>,
    ) -> Result<Vec<Value>, String> {
        let Some(n) = raw else {
            return Ok(Vec::new());
        };
        let Kind::Arr(items) = &n.kind else {
            return Err("canal_json: rows that are not an array".to_owned());
        };
        let mut out = Vec::with_capacity(items.len());
        for row in items {
            let Value::Map(fields) = plain_node(row, src) else {
                return Err("canal_json: a row that is not an object".to_owned());
            };
            let fields = fields
                .into_iter()
                .map(|f| match f.value {
                    Value::String(s) => {
                        let t = MysqlType::parse(types.get(&f.name).map_or("", String::as_str));
                        let v = mysql_text(&t, &s, &latin1(&s), &self.zone);
                        Field::new(f.name, v)
                    }
                    v => Field::new(f.name, v),
                })
                .collect();
            out.push(Value::Map(fields));
        }
        Ok(out)
    }
}

/// `row` with `old`'s fields in place of its own.
fn overlay(row: &Value, old: &Value) -> Value {
    Value::Map(
        row.fields()
            .iter()
            .map(|f| match old.get(&f.name) {
                Some(v) => Field::new(f.name.clone(), v.clone()),
                None => f.clone(),
            })
            .collect(),
    )
}

impl Codec for CanalJsonCodec {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        let src = go_lossy(data);
        let root = parse(&src)?;
        let m = GoObj::of(&root, "the message")?;
        let database = m.string("database")?;
        let table = m.string("table")?;
        let pk_names = m.strings("pkNames")?.unwrap_or_default();
        let is_ddl = m.boolean("isDdl")?;
        let typ = m.string("type")?;
        let es = m.int("es", &src)?;
        let sql = m.string("sql")?;
        let types = m.string_map("mysqlType")?;
        let data_raw = m.raw("data");
        let old_raw = m.raw("old");
        let tidb = match m.object("_tidb")? {
            Some(t) => t.uint("commitTs", &src)?,
            None => 0,
        };
        let mut base = Record {
            namespace: format!("{database}.{table}"),
            ..Record::default()
        };
        if es > 0 {
            base.commit_time = Some(time_millis(es));
        }
        if tidb > 0 {
            base.commit_time = Some(tso_time(tidb));
            base.tx.id = tidb.to_string();
        }
        if is_ddl {
            let mut r = base;
            r.op = Some(Op::Ddl);
            r.after = Value::Map(vec![
                Field::new("sql", Value::String(sql)),
                Field::new("type", Value::String(typ)),
            ]);
            emit(r);
            return Ok(());
        }
        let op = match typ.as_str() {
            "INSERT" => Op::Insert,
            "UPDATE" => Op::Update,
            "DELETE" => Op::Delete,
            "TIDB_WATERMARK" => return Ok(()),
            _ => return Err(format!("canal_json: a message of type {typ:?}")),
        };
        let rows = self.rows(data_raw, &src, &types)?;
        let olds = self.rows(old_raw, &src, &types)?;
        if rows.is_empty() {
            return Err("canal_json: a row change without data".to_owned());
        }
        for (i, row) in rows.into_iter().enumerate() {
            let mut r = base.clone();
            r.op = Some(op);
            r.key = key_of(&row, &pk_names);
            match op {
                Op::Delete => r.before = row,
                Op::Update => {
                    if let Some(old) = olds.get(i) {
                        r.before = overlay(&row, old);
                    }
                    r.after = row;
                }
                _ => r.after = row,
            }
            emit(r);
        }
        Ok(())
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        let start = b.len();
        let mut s = String::new();
        for r in recs {
            if let Err(e) = self.encode_one(&mut s, r) {
                b.truncate(start);
                return Err(e);
            }
        }
        b.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

impl CanalJsonCodec {
    /// Appends `r` as a Canal JSON message of one row, its members in the order Go's
    /// `json.Marshal` writes a map's: sorted.
    fn encode_one(&self, out: &mut String, r: &Record) -> Result<(), String> {
        let (db, table) = split_namespace(&r.namespace);
        let ms = r.commit_time.as_ref().map_or(0, unix_milli);
        let mut m: BTreeMap<&str, String> = BTreeMap::new();
        let put_str = |m: &mut BTreeMap<&str, String>, k: &'static str, v: &str| {
            let mut s = String::new();
            append_string(&mut s, v);
            m.insert(k, s);
        };
        m.insert("id", "0".to_owned());
        put_str(&mut m, "database", db);
        put_str(&mut m, "table", table);
        m.insert("es", ms.to_string());
        m.insert("ts", ms.to_string());
        put_str(&mut m, "sql", "");
        for k in ["old", "sqlType", "pkNames"] {
            m.insert(k, "null".to_owned());
        }
        if r.op == Some(Op::Ddl) {
            let sql = r.after.get("sql").map(text_of).unwrap_or_default();
            m.insert("isDdl", "true".to_owned());
            put_str(&mut m, "type", "QUERY");
            put_str(&mut m, "sql", &go_lossy(&sql));
            m.insert("data", "null".to_owned());
            m.insert("mysqlType", "null".to_owned());
            write_object(out, &m);
            return Ok(());
        }
        m.insert("isDdl", "false".to_owned());
        let (typ, mut row) = match r.op {
            Some(Op::Delete) => ("DELETE", &r.before),
            Some(Op::Update) => ("UPDATE", &r.after),
            _ => ("INSERT", &r.after),
        };
        if r.op == Some(Op::Delete) && row.is_null() {
            row = &r.key;
        }
        put_str(&mut m, "type", typ);
        if !matches!(row, Value::Map(_)) {
            let op = r.op.map_or("", Op::name);
            return Err(format!("canal_json: a {op} record without a row"));
        }
        let mut types: BTreeMap<String, &'static str> = BTreeMap::new();
        let mut data = String::from("[");
        canal_row(&mut data, row, &mut types, &self.zone);
        data.push(']');
        m.insert("data", data);
        if r.op == Some(Op::Update) && matches!(r.before, Value::Map(_)) {
            let mut old = String::from("[");
            canal_row(&mut old, &r.before, &mut types, &self.zone);
            old.push(']');
            m.insert("old", old);
        }
        let mut t = String::from("{");
        for (i, (k, v)) in types.iter().enumerate() {
            if i > 0 {
                t.push(',');
            }
            append_string(&mut t, k);
            t.push(':');
            append_string(&mut t, v);
        }
        t.push('}');
        m.insert("mysqlType", t);
        let pk: Vec<&str> = r.key.fields().iter().map(|f| f.name.as_str()).collect();
        if !pk.is_empty() {
            let mut s = String::from("[");
            for (i, k) in pk.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                append_string(&mut s, k);
            }
            s.push(']');
            m.insert("pkNames", s);
        }
        write_object(out, &m);
        Ok(())
    }
}

fn write_object(out: &mut String, m: &BTreeMap<&str, String>) {
    out.push('{');
    for (i, (k, v)) in m.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        append_string(out, k);
        out.push(':');
        out.push_str(v);
    }
    out.push('}');
}

/// Appends a row's values as Canal's text, in the row's order, noting each column's type in
/// `types` (fit's `canalRow`).
fn canal_row(
    out: &mut String,
    row: &Value,
    types: &mut BTreeMap<String, &'static str>,
    zone: &Zone,
) {
    out.push('{');
    for (i, f) in row.fields().iter().enumerate() {
        let v = &f.value;
        let mut text = Some(String::from_utf8_lossy(&text_of(v)).into_owned());
        let t = match v {
            Value::Null => {
                text = None;
                ""
            }
            Value::Bool(b) => {
                text = Some(if *b { "1" } else { "0" }.to_owned());
                "tinyint"
            }
            Value::Int(_) => "bigint",
            Value::Uint(_) => "bigint unsigned",
            Value::Float(_) => "double",
            Value::Decimal(_) => "decimal",
            Value::Bytes(b) => {
                text = Some(to_latin1(b));
                "blob"
            }
            Value::Time(t) => {
                text = Some(format_datetime(t, zone));
                "datetime"
            }
            Value::Date(_) => "date",
            Value::Json(_) => "json",
            Value::Array(_) | Value::Map(_) => {
                let mut j = String::new();
                if append_plain(&mut j, v).is_err() {
                    j.clear();
                }
                text = Some(j);
                "json"
            }
            Value::String(_) => "varchar",
        };
        if !t.is_empty() {
            types.insert(f.name.clone(), t);
        }
        if i > 0 {
            out.push(',');
        }
        append_string(out, &f.name);
        out.push(':');
        match text {
            Some(s) => append_string(out, &s),
            None => out.push_str("null"),
        }
    }
    out.push('}');
}
