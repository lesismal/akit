//! The codec `ticdc_simple` (fit's `synckafka.TiCDCSimple`, `simple.go`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use akit_observe::Zone;

use super::{
    GoObj, MysqlType, go_location, go_lossy, go_parse_int, go_parse_uint, key_of, load_zone,
    mysql_text, parse_datetime, tso_time, unbase64,
};
use crate::codec::plain_node;
use crate::connector::{Codec, lock};
use crate::json::{Kind, Node, parse};
use crate::record::{Op, Record};
use crate::value::{Field, Value};

/// The most tables' schemas the codec keeps (fit keeps every one): a bootstrap or a DDL of a
/// table past them leaves its rows untyped, as before its first bootstrap.
pub const MAX_SIMPLE_TABLES: usize = 65_536;
/// The most zones a message's `TIMESTAMP` values name that the codec keeps loaded.
const MAX_ZONES: usize = 64;

/// A table's schema, as the simple protocol's bootstrap messages give it, or as a source reads it
/// from the database (fit's `SimpleTable`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SimpleTable {
    /// The columns, in the table's order.
    pub columns: Vec<SimpleColumn>,
    /// The primary key's columns, or a unique key's of columns that are not null; `None` (fit's
    /// nil) when the table has neither.
    pub key: Option<Vec<String>>,
}

/// A column of a [`SimpleTable`] (fit's `SimpleColumn`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SimpleColumn {
    /// The column's name.
    pub name: String,
    /// Its type.
    pub typ: MysqlType,
    /// An `ENUM`'s or a `SET`'s elements.
    pub elements: Vec<String>,
}

/// The codec `ticdc_simple`: TiCDC's simple protocol, in JSON. A table's schema from its
/// `BOOTSTRAP` and DDL messages, kept, types each row's values (binary columns from base64,
/// `ENUM` and `SET` as their labels, `TIMESTAMP` in its zone) and names its key, the primary
/// key; `INSERT`, `UPDATE` and `DELETE` become records of `db.table` whose transaction and commit
/// time are the `commitTs`; a DDL a `ddl` record of its `sql`; watermarks nothing. A row of a
/// table whose schema has not come yet (a source started after its bootstrap) keeps its values
/// as text and has no key, until the next bootstrap, unless the `tidb` source gave the schema
/// ([`set_table`](TicdcSimpleCodec::set_table)). It only decodes.
#[derive(Debug)]
pub struct TicdcSimpleCodec {
    zone: Zone,
    tables: Mutex<BTreeMap<String, Arc<SimpleTable>>>,
    zones: Mutex<BTreeMap<String, Option<Zone>>>,
}

impl Default for TicdcSimpleCodec {
    fn default() -> TicdcSimpleCodec {
        TicdcSimpleCodec::new(Zone::utc())
    }
}

impl TicdcSimpleCodec {
    /// The codec of `DATETIME` values written in `zone` (`time_zone`, the changefeed's;
    /// `TIMESTAMP` values carry their own).
    #[must_use]
    pub fn new(zone: Zone) -> TicdcSimpleCodec {
        TicdcSimpleCodec {
            zone,
            tables: Mutex::new(BTreeMap::new()),
            zones: Mutex::new(BTreeMap::new()),
        }
    }

    /// The codec of the zone named `time_zone`, UTC when empty.
    ///
    /// # Errors
    ///
    /// A name that is not a zone.
    pub fn named(time_zone: &str) -> Result<TicdcSimpleCodec, String> {
        load_zone(time_zone)
            .map(TicdcSimpleCodec::new)
            .map_err(|e| format!("time_zone: {e}"))
    }

    /// Gives the schema of the table `namespace` (`db.table`), until a message gives another.
    /// Past [`MAX_SIMPLE_TABLES`] a table not kept yet is not kept.
    pub fn set_table(&self, namespace: &str, t: SimpleTable) {
        let mut tables = lock(&self.tables);
        if tables.len() >= MAX_SIMPLE_TABLES && !tables.contains_key(namespace) {
            return;
        }
        tables.insert(namespace.to_owned(), Arc::new(t));
    }

    /// The schema kept of `namespace`.
    #[must_use]
    pub fn table(&self, namespace: &str) -> Option<Arc<SimpleTable>> {
        lock(&self.tables).get(namespace).cloned()
    }

    /// The zone a `TIMESTAMP` value names, loaded once (as Go's `time.LoadLocation`).
    fn location(&self, name: &str) -> Option<Zone> {
        let mut zones = lock(&self.zones);
        if let Some(z) = zones.get(name) {
            return z.clone();
        }
        let z = go_location(name);
        if zones.len() < MAX_ZONES {
            zones.insert(name.to_owned(), z.clone());
        }
        z
    }

    /// A row, typed and ordered by `t` when there is one.
    fn row(&self, raw: Option<&Node>, src: &str, t: Option<&SimpleTable>) -> Result<Value, String> {
        let Some(n) = raw else {
            return Ok(Value::Null);
        };
        if !matches!(n.kind, Kind::Obj(_)) {
            return Err("ticdc_simple: a row that is not an object".to_owned());
        }
        let v = plain_node(n, src);
        let Some(t) = t else {
            return Ok(Value::Map(
                v.fields()
                    .iter()
                    .map(|f| Field::new(f.name.clone(), self.value(None, f.value.clone())))
                    .collect(),
            ));
        };
        let mut fs: Vec<Field> = Vec::with_capacity(t.columns.len());
        for col in &t.columns {
            if let Some(x) = v.get(&col.name) {
                fs.push(Field::new(
                    col.name.clone(),
                    self.value(Some(col), x.clone()),
                ));
            }
        }
        if fs.len() < v.fields().len() {
            // Columns the schema does not have yet, untyped.
            for f in v.fields() {
                if !fs.iter().any(|x| x.name == f.name) {
                    fs.push(Field::new(
                        f.name.clone(),
                        self.value(None, f.value.clone()),
                    ));
                }
            }
        }
        Ok(Value::Map(fs))
    }

    /// Types a column's value by its column, `None` when unknown.
    fn value(&self, col: Option<&SimpleColumn>, v: Value) -> Value {
        if let Value::Map(_) = &v {
            // A TIMESTAMP: {"location": ..., "value": ...}.
            let lv = v.get("location").map_or("", Value::text).to_owned();
            let tv = v.get("value").cloned().unwrap_or_default();
            let zone = self.location(&lv).unwrap_or_else(|| self.zone.clone());
            return match parse_datetime(tv.text(), &zone) {
                Some(t) => Value::Time(t),
                None => tv,
            };
        }
        let (Value::String(s), Some(col)) = (&v, col) else {
            return v;
        };
        match col.typ.base.as_str() {
            "enum" => {
                if let Some(n) = go_parse_int(s) {
                    if let Some(e) = usize::try_from(n)
                        .ok()
                        .filter(|&n| n > 0)
                        .and_then(|n| col.elements.get(n.saturating_sub(1)))
                    {
                        return Value::String(e.clone());
                    }
                }
                if s == "0" {
                    return Value::String(String::new());
                }
            }
            "set" => {
                if let Some(n) = go_parse_uint(s) {
                    let labels: Vec<&str> = col
                        .elements
                        .iter()
                        .take(64)
                        .enumerate()
                        .filter(|(i, _)| n & (1u64 << i) != 0)
                        .map(|(_, e)| e.as_str())
                        .collect();
                    return Value::String(labels.join(","));
                }
            }
            _ => {}
        }
        mysql_text(&col.typ, s, &unbase64(s), &self.zone)
    }

    /// Keeps the schema a message's `tableSchema` gives.
    fn keep_schema(ts: GoObj<'_>) -> Result<(String, SimpleTable), String> {
        let mut t = SimpleTable::default();
        for col in ts.objects("columns")? {
            let dt = col.object("dataType")?;
            let (mysql_type, unsigned, elements) = match dt {
                Some(dt) => (
                    dt.string("mysqlType")?,
                    dt.boolean("unsigned")?,
                    dt.strings("elements")?.unwrap_or_default(),
                ),
                None => (String::new(), false, Vec::new()),
            };
            let mut typ = MysqlType::parse(&mysql_type);
            typ.unsigned = typ.unsigned || unsigned;
            t.columns.push(SimpleColumn {
                name: col.string("name")?,
                typ,
                elements,
            });
        }
        for ix in ts.objects("indexes")? {
            let unique = ix.boolean("unique")?;
            let primary = ix.boolean("primary")?;
            let nullable = ix.boolean("nullable")?;
            let cols = ix.strings("columns")?;
            if primary || (unique && !nullable && t.key.is_none()) {
                t.key = cols;
            }
        }
        let ns = format!("{}.{}", ts.string("schema")?, ts.string("table")?);
        Ok((ns, t))
    }
}

impl Codec for TicdcSimpleCodec {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        let src = go_lossy(data);
        let root = parse(&src)?;
        let m = GoObj::of(&root, "the message")?;
        let typ = m.string("type")?;
        let database = m.string("database")?;
        let table = m.string("table")?;
        let commit_ts = m.uint("commitTs", &src)?;
        let sql = m.string("sql")?;
        let data_raw = m.raw("data");
        let old_raw = m.raw("old");
        let mut schema_ns = None;
        if let Some(ts) = m.object("tableSchema")? {
            let (ns, t) = TicdcSimpleCodec::keep_schema(ts)?;
            self.set_table(&ns, t);
            schema_ns = Some(ns);
        }
        let mut r = Record {
            namespace: format!("{database}.{table}"),
            ..Record::default()
        };
        if commit_ts > 0 {
            r.commit_time = Some(tso_time(commit_ts));
            r.tx.id = commit_ts.to_string();
        }
        r.op = Some(match typ.as_str() {
            "BOOTSTRAP" | "WATERMARK" => return Ok(()),
            "INSERT" => Op::Insert,
            "UPDATE" => Op::Update,
            "DELETE" => Op::Delete,
            _ => {
                if sql.is_empty() {
                    return Err(format!("ticdc_simple: a message of type {typ:?}"));
                }
                if let Some(ns) = schema_ns.filter(|_| database.is_empty()) {
                    r.namespace = ns;
                }
                r.op = Some(Op::Ddl);
                r.after = Value::Map(vec![
                    Field::new("sql", Value::String(sql)),
                    Field::new("type", Value::String(typ)),
                ]);
                emit(r);
                return Ok(());
            }
        });
        let t = self.table(&r.namespace);
        r.after = self.row(data_raw, &src, t.as_deref())?;
        r.before = self.row(old_raw, &src, t.as_deref())?;
        let row = if r.op == Some(Op::Delete) {
            &r.before
        } else {
            &r.after
        };
        if row.is_null() {
            return Err(format!("ticdc_simple: a {typ} without its row"));
        }
        if let Some(t) = &t {
            r.key = key_of(row, t.key.as_deref().unwrap_or_default());
        }
        emit(r);
        Ok(())
    }

    fn encode(&self, _b: &mut Vec<u8>, _recs: &[Arc<Record>]) -> Result<(), String> {
        Err("ticdc_simple: the codec only decodes".to_owned())
    }
}
