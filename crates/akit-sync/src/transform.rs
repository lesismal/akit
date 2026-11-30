//! The built-in transforms (I171, fit's I164: `sync/transform*.go`): `filter`, `route`,
//! `fields`, `key`, `cast`, `mask` and `envelope`, made of the params akit-config reads.
//!
//! Each reads a record's fields from its maps' top level, by name, and changes a record only
//! through [`own`], which copies the record when anything else holds it (the source's record, as
//! read, which a dead letter keeps) and changes it in place otherwise: a chain of them copies a
//! record once, however many of them change it.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use akio_crypto::base64::STANDARD;
use akit_config::medialib::path_match;
use akit_config::sync::{
    Deletes, Envelope as EnvelopeConf, Fields as FieldsConf, Filter as FilterConf, Key as KeyConf,
    KeyFormat, OP_NAMES, Route as RouteConf, Shape, Test, TplPart, Transform as Conf,
};

use crate::connector::Transform;
use crate::json::{append_float, append_string, append_time, compact};
use crate::record::{Op, Record};
use crate::value::{Field, Kind, Value};

mod cast;

pub(crate) use cast::{Cast, Mask};

/// The record `r` for a transform to change: itself when nothing else holds it, a copy
/// otherwise, in the same `Arc` from then on (fit's `Record.Own`).
pub(crate) fn own(r: &mut Arc<Record>) -> &mut Record {
    Arc::make_mut(r)
}

/// Makes the built-in transform `t`; `None` for another module, which the registry makes.
///
/// # Errors
///
/// What makes the transform not load, and where in its params: `mask`'s key not set, `fields`'
/// `set` not in the canonical JSON form.
pub(crate) fn build(t: &Conf) -> Option<Result<Box<dyn Transform>, (String, String)>> {
    Some(match t {
        Conf::Filter(f) => Ok(Box::new(Filter::new(f))),
        Conf::Route(r) => Ok(Box::new(Route(r.clone()))),
        Conf::Fields(f) => Fields::new(f).map(|f| Box::new(f) as Box<dyn Transform>),
        Conf::Key(k) => Ok(Box::new(Key(k.clone()))),
        Conf::Cast(c) => Cast::new(c).map(|c| Box::new(c) as Box<dyn Transform>),
        Conf::Mask(m) => Mask::new(m).map(|m| Box::new(m) as Box<dyn Transform>),
        Conf::Envelope(e) => Ok(Box::new(Envelope(e.clone()))),
        Conf::Wasm(_) | Conf::Embed(_) | Conf::Module(_) => return None,
    })
}

// ---- What the transforms share.

/// The row a record's fields are read from: after, or before when after is null, as for a
/// delete.
pub fn row_of(r: &Record) -> &Value {
    if r.after.is_null() {
        &r.before
    } else {
        &r.after
    }
}

/// The field `name` of `row`, unless it is missing or null.
fn present<'v>(row: &'v Value, name: &str) -> Option<&'v Value> {
    row.get(name).filter(|v| !v.is_null())
}

fn index_field(fs: &[Field], name: &str) -> Option<usize> {
    fs.iter().position(|f| f.name == name)
}

/// `v` as text (fit's `textOf`): a string, decimal, bytes or JSON as it is held, a number in
/// decimal, a bool as true or false, a time in RFC 3339 with nanoseconds, a date as 2006-01-02,
/// an array or a map as its canonical JSON, and null as "". Bytes, which need not be UTF-8, are
/// why it is bytes.
pub fn text_of(v: &Value) -> Cow<'_, [u8]> {
    match v {
        Value::Decimal(s) | Value::String(s) | Value::Json(s) => Cow::Borrowed(s.as_bytes()),
        Value::Bytes(b) => Cow::Borrowed(b),
        _ => Cow::Owned(text_string(v).into_bytes()),
    }
}

/// [`text_of`] of a value that is not a string, decimal, JSON or bytes.
fn text_string(v: &Value) -> String {
    let mut b = String::new();
    match v {
        Value::Bool(x) => b.push_str(if *x { "true" } else { "false" }),
        Value::Int(i) => b.push_str(&i.to_string()),
        Value::Uint(u) => b.push_str(&u.to_string()),
        Value::Float(f) => {
            if f.is_nan() {
                b.push_str("NaN");
            } else if f.is_infinite() {
                b.push_str(if *f > 0.0 { "+Inf" } else { "-Inf" });
            } else {
                append_float(&mut b, *f);
            }
        }
        Value::Time(t) => append_time(&mut b, t),
        Value::Date(d) => b.push_str(&format!("{:04}-{:02}-{:02}", d.year, d.month, d.day)),
        // Only a json value that is not JSON fails, which is written as far as it goes.
        Value::Array(_) | Value::Map(_) => {
            let _ = v.append_json(&mut b);
        }
        Value::Decimal(s) | Value::String(s) | Value::Json(s) => b.push_str(s),
        Value::Bytes(x) => b.push_str(&String::from_utf8_lossy(x)),
        Value::Null => {}
    }
    b
}

/// Appends `v` as plain JSON, as a JSON column holds it (fit's `appendPlain`): numbers bare,
/// decimals as numbers, bytes in base64, times and dates as strings, maps as objects.
///
/// # Errors
///
/// A float that is NaN or infinite; a json value that is not JSON.
pub fn append_plain(b: &mut String, v: &Value) -> Result<(), String> {
    match v {
        Value::Null => b.push_str("null"),
        Value::Bool(_) | Value::Int(_) | Value::Uint(_) => b.push_str(&text_string(v)),
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(format!("{} is not a JSON number", text_string(v)));
            }
            append_float(b, *f);
        }
        Value::Decimal(s) => b.push_str(s),
        Value::String(s) => append_string(b, s),
        Value::Bytes(x) => {
            let mut e = String::new();
            STANDARD.encode_to(x, &mut e);
            append_string(b, &e);
        }
        Value::Time(_) | Value::Date(_) => append_string(b, &text_string(v)),
        Value::Json(doc) => b.push_str(&compact(doc)?),
        Value::Array(elems) => {
            b.push('[');
            for (i, e) in elems.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                append_plain(b, e)?;
            }
            b.push(']');
        }
        Value::Map(fields) => {
            b.push('{');
            for (i, f) in fields.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                append_string(b, &f.name);
                b.push(':');
                append_plain(b, &f.value)?;
            }
            b.push('}');
        }
    }
    Ok(())
}

fn any_glob(patterns: &[String], s: &str) -> bool {
    patterns.iter().any(|p| path_match(p, s).unwrap_or(false))
}

// ---- filter.

/// `filter`: keeps, or with action drop drops, the records that match all of its conditions.
struct Filter {
    c: FilterConf,
    /// The operations, a bit each; none for any.
    ops: u8,
}

fn op_bit(op: Option<Op>) -> u8 {
    op.and_then(|o| OP_NAMES.iter().position(|n| *n == o.name()))
        .and_then(|i| 1u8.checked_shl(u32::try_from(i).unwrap_or(8)))
        .unwrap_or(0)
}

impl Filter {
    fn new(c: &FilterConf) -> Filter {
        let ops = c.ops.iter().fold(0u8, |acc, o| acc | op_bit(Op::parse(o)));
        Filter { c: c.clone(), ops }
    }

    fn matches(&self, r: &Record) -> bool {
        if (self.ops != 0 && self.ops & op_bit(r.op) == 0)
            || (!self.c.namespaces.is_empty() && !any_glob(&self.c.namespaces, &r.namespace))
            || any_glob(&self.c.exclude_namespaces, &r.namespace)
        {
            return false;
        }
        let row = row_of(r);
        self.c.conditions.iter().all(|c| {
            let v = present(row, &c.field);
            match (&c.test, v) {
                (Test::Present(want), v) => v.is_some() == *want,
                (_, None) => false,
                (Test::Equals(s), Some(v)) => *text_of(v) == *s.as_bytes(),
                (Test::In(list), Some(v)) => {
                    let t = text_of(v);
                    list.iter().any(|s| *t == *s.as_bytes())
                }
            }
        })
    }
}

impl Transform for Filter {
    fn apply(&mut self, r: Arc<Record>, emit: &mut dyn FnMut(Arc<Record>)) -> Result<(), String> {
        if self.matches(&r) != self.c.drop {
            emit(r);
        }
        Ok(())
    }
}

// ---- route.

/// `route`: renames records' namespaces.
struct Route(RouteConf);

fn render(parts: &[TplPart], ns: &str) -> String {
    if let [TplPart::Namespace] = parts {
        return ns.to_owned();
    }
    let (first, rest) = ns.split_once('.').unwrap_or((ns, ""));
    let last = ns.rsplit_once('.').map_or(ns, |(_, l)| l);
    let mut b = String::new();
    for p in parts {
        match p {
            TplPart::Text(t) => b.push_str(t),
            TplPart::Namespace => b.push_str(ns),
            TplPart::First => b.push_str(first),
            TplPart::Rest => b.push_str(rest),
            TplPart::Last => b.push_str(last),
        }
    }
    b
}

impl Transform for Route {
    fn apply(
        &mut self,
        mut r: Arc<Record>,
        emit: &mut dyn FnMut(Arc<Record>),
    ) -> Result<(), String> {
        let mut ns = self.0.map.get(&r.namespace).cloned();
        if ns.is_none() {
            for (i, rule) in self.0.rules.iter().enumerate() {
                if path_match(&rule.pattern, &r.namespace).unwrap_or(false) {
                    let to = render(&rule.template, &r.namespace);
                    if to.is_empty() {
                        return Err(format!(
                            "rule {i} makes {:?} an empty namespace",
                            r.namespace
                        ));
                    }
                    ns = Some(to);
                    break;
                }
            }
        }
        match ns {
            None if self.0.drop_unmatched => {}
            None => emit(r),
            Some(ns) if ns == r.namespace => emit(r),
            Some(ns) => {
                own(&mut r).namespace = ns;
                emit(r);
            }
        }
        Ok(())
    }
}

// ---- fields.

/// `fields`: changes the fields of the rows before and after, and renames the key's.
struct Fields {
    c: FieldsConf,
    set: Vec<Field>,
}

impl Fields {
    fn new(c: &FieldsConf) -> Result<Fields, (String, String)> {
        let mut set = Vec::with_capacity(c.set.len());
        for (name, v) in &c.set {
            let doc = v.to_json();
            match Value::from_json(&doc) {
                Ok(v) => set.push(Field::new(name.clone(), v)),
                Err(e) => {
                    return Err((
                        format!("params.set.{name}"),
                        format!("not a value in the canonical JSON form: {e}"),
                    ));
                }
            }
        }
        Ok(Fields { c: c.clone(), set })
    }

    fn rename(&self, fs: &mut [Field]) -> Result<(), String> {
        if self.c.rename.is_empty() {
            return Ok(());
        }
        for i in 0..fs.len() {
            let Some(name) = fs.get(i).map(|f| f.name.clone()) else {
                continue;
            };
            let Some(to) = self.c.rename.get(&name) else {
                continue;
            };
            if let Some(j) = index_field(fs, to) {
                if j != i && !self.c.rename.contains_key(to) {
                    return Err(format!(
                        "field {name} is renamed to {to}, which the row has already"
                    ));
                }
            }
            if let Some(f) = fs.get_mut(i) {
                f.name.clone_from(to);
            }
        }
        Ok(())
    }

    /// `v` changed, when it is a map.
    fn row(&self, v: &Value) -> Result<Value, String> {
        let Value::Map(fields) = v else {
            return Ok(v.clone());
        };
        let mut fs = fields.clone();
        for name in &self.c.unnest {
            let Some(i) = index_field(&fs, name) else {
                continue;
            };
            let inner = fs.remove(i).value;
            let inner = match inner {
                Value::Map(g) => g,
                Value::Null => Vec::new(),
                other => {
                    return Err(format!(
                        "field {name} is a {}, not a map to unnest",
                        other.kind()
                    ));
                }
            };
            for g in &inner {
                if index_field(&fs, &g.name).is_some() {
                    return Err(format!("field {} of {name} is in the row already", g.name));
                }
            }
            let at = i.min(fs.len());
            fs.splice(at..at, inner);
        }
        for n in &self.c.nest {
            let mut moved = Vec::new();
            fs.retain(|g| {
                if n.fields.contains(&g.name) {
                    moved.push(g.clone());
                    false
                } else {
                    true
                }
            });
            if moved.is_empty() {
                continue;
            }
            match index_field(&fs, &n.into).and_then(|i| fs.get_mut(i)) {
                None => fs.push(Field::new(n.into.clone(), Value::Map(moved))),
                Some(f) => match &mut f.value {
                    Value::Map(inner) => {
                        for g in &moved {
                            if index_field(inner, &g.name).is_some() {
                                return Err(format!("field {} is in {} already", g.name, n.into));
                            }
                        }
                        inner.extend(moved);
                    }
                    other => {
                        return Err(format!(
                            "field {} is a {}, not a map to nest into",
                            n.into,
                            other.kind()
                        ));
                    }
                },
            }
        }
        self.rename(&mut fs)?;
        if !self.c.drop.is_empty() || !self.c.keep.is_empty() {
            fs.retain(|g| {
                !(self.c.drop.contains(&g.name)
                    || (!self.c.keep.is_empty() && !self.c.keep.contains(&g.name)))
            });
        }
        for s in &self.set {
            match index_field(&fs, &s.name).and_then(|i| fs.get_mut(i)) {
                Some(f) => f.value = s.value.clone(),
                None => fs.push(s.clone()),
            }
        }
        Ok(Value::Map(fs))
    }
}

impl Transform for Fields {
    fn apply(
        &mut self,
        mut r: Arc<Record>,
        emit: &mut dyn FnMut(Arc<Record>),
    ) -> Result<(), String> {
        let before = self.row(&r.before).map_err(|e| format!("before: {e}"))?;
        let after = self.row(&r.after).map_err(|e| format!("after: {e}"))?;
        let key = match &r.key {
            Value::Map(fs)
                if !self.c.rename.is_empty()
                    && fs.iter().any(|g| self.c.rename.contains_key(&g.name)) =>
            {
                let mut fs = fs.clone();
                self.rename(&mut fs).map_err(|e| format!("key: {e}"))?;
                Some(Value::Map(fs))
            }
            _ => None,
        };
        let o = own(&mut r);
        o.before = before;
        o.after = after;
        if let Some(k) = key {
            o.key = k;
        }
        emit(r);
        Ok(())
    }
}

// ---- key.

/// `key`: builds records' keys from fields of the row.
struct Key(KeyConf);

impl Transform for Key {
    fn apply(
        &mut self,
        mut r: Arc<Record>,
        emit: &mut dyn FnMut(Arc<Record>),
    ) -> Result<(), String> {
        if r.op == Some(Op::Ddl) {
            emit(r);
            return Ok(());
        }
        let row = if r.op == Some(Op::Delete) {
            &r.before
        } else {
            &r.after
        };
        let mut vals = Vec::with_capacity(self.0.fields.len());
        for n in &self.0.fields {
            match present(row, n) {
                Some(v) => vals.push(Field::new(n.clone(), v.clone())),
                None if r.op == Some(Op::Delete) && !r.key.is_null() => {
                    emit(r);
                    return Ok(());
                }
                None => return Err(format!("the key's field {n} is missing or null")),
            }
        }
        let key = match self.0.format {
            KeyFormat::Value => vals.pop().map(|f| f.value).unwrap_or_default(),
            KeyFormat::Join => {
                let texts: Vec<String> = vals
                    .iter()
                    .map(|f| String::from_utf8_lossy(&text_of(&f.value)).into_owned())
                    .collect();
                Value::String(texts.join(&self.0.separator))
            }
            KeyFormat::Map => Value::Map(vals),
        };
        own(&mut r).key = key;
        emit(r);
        Ok(())
    }
}

// ---- envelope.

/// `envelope`: turns inserts, updates and deletes into one document in after.
struct Envelope(EnvelopeConf);

impl Envelope {
    fn meta_value(r: &Record, from: &str) -> Value {
        match from {
            "op" => Value::String(r.op.map(Op::name).unwrap_or_default().to_owned()),
            "namespace" => Value::String(r.namespace.clone()),
            "source" => Value::String(r.source.clone()),
            "commit_time" => r.commit_time.map_or(Value::Null, Value::Time),
            "tx_id" if r.tx.id.is_empty() => Value::Null,
            "tx_id" => Value::String(r.tx.id.clone()),
            _ => Value::Bool(r.op == Some(Op::Delete)),
        }
    }
}

/// The milliseconds since the epoch of `t` (Go's `UnixMilli`).
fn unix_milli(t: &crate::value::Time) -> i64 {
    t.secs
        .saturating_mul(1000)
        .saturating_add(i64::from(t.nanos / 1_000_000))
}

impl Transform for Envelope {
    fn apply(
        &mut self,
        mut r: Arc<Record>,
        emit: &mut dyn FnMut(Arc<Record>),
    ) -> Result<(), String> {
        let op = match r.op {
            Some(op @ (Op::Insert | Op::Update | Op::Delete)) => op,
            _ => {
                emit(r);
                return Ok(());
            }
        };
        if op == Op::Delete && self.0.deletes == Deletes::Drop {
            return Ok(());
        }
        let mut fs: Vec<Field> = match self.0.shape {
            Shape::Pair => {
                let mut fs = Vec::with_capacity(self.0.meta.len().saturating_add(2));
                fs.push(Field::new("before", r.before.clone()));
                fs.push(Field::new("after", r.after.clone()));
                fs
            }
            Shape::Debezium => {
                let (db, table) = r.namespace.split_once('.').unwrap_or(("", &r.namespace));
                let ts = r
                    .commit_time
                    .as_ref()
                    .map_or(Value::Null, |t| Value::Int(unix_milli(t)));
                let tx = if r.tx.id.is_empty() {
                    Value::Null
                } else {
                    Value::Map(vec![Field::new("id", Value::String(r.tx.id.clone()))])
                };
                let code = match op {
                    Op::Insert => "c",
                    Op::Update => "u",
                    _ => "d",
                };
                vec![
                    Field::new("before", r.before.clone()),
                    Field::new("after", r.after.clone()),
                    Field::new(
                        "source",
                        Value::Map(vec![
                            Field::new("name", Value::String(r.source.clone())),
                            Field::new("namespace", Value::String(r.namespace.clone())),
                            Field::new("db", Value::String(db.to_owned())),
                            Field::new("table", Value::String(table.to_owned())),
                            Field::new("ts_ms", ts.clone()),
                        ]),
                    ),
                    Field::new("op", Value::String(code.to_owned())),
                    Field::new("ts_ms", ts),
                    Field::new("transaction", tx),
                ]
            }
            Shape::Flat => {
                let mut row = &r.after;
                if op == Op::Delete {
                    row = &r.before;
                    if row.is_null() {
                        row = &r.key;
                    }
                }
                let Value::Map(fields) = row else {
                    return Err(format!(
                        "a {op}'s row is a {}, not a map to make a flat document of",
                        row.kind()
                    ));
                };
                let mut fs = Vec::with_capacity(fields.len().saturating_add(self.0.meta.len()));
                fs.extend_from_slice(fields);
                fs
            }
        };
        for (from, name) in &self.0.meta {
            let v = Envelope::meta_value(&r, from);
            match index_field(&fs, name).and_then(|i| fs.get_mut(i)) {
                Some(f) => f.value = v,
                None => fs.push(Field::new(name.clone(), v)),
            }
        }
        let o = own(&mut r);
        o.before = Value::Null;
        o.after = Value::Map(fs);
        if op == Op::Delete && self.0.deletes == Deletes::Rewrite {
            o.op = Some(Op::Update);
        }
        emit(r);
        Ok(())
    }
}

/// Edits the fields named in `names` of `m`'s top level: `None` when it has none of them, or is
/// not a map (fit's `editFields`).
fn edit_fields<T>(
    m: &Value,
    names: &BTreeMap<String, T>,
    edit: &mut dyn FnMut(&T, &Value) -> Result<Value, String>,
) -> Result<Option<Value>, String> {
    let Value::Map(fields) = m else {
        return Ok(None);
    };
    let mut out: Option<Vec<Field>> = None;
    for (i, f) in fields.iter().enumerate() {
        let Some(how) = names.get(&f.name) else {
            continue;
        };
        let v = edit(how, &f.value).map_err(|e| format!("field {}: {e}", f.name))?;
        let fs = out.get_or_insert_with(|| fields.clone());
        if let Some(g) = fs.get_mut(i) {
            g.value = v;
        }
    }
    Ok(out.map(Value::Map))
}

/// Edits the fields named of `r`'s rows, and of its key with `key`, and emits `r`, or its change
/// when one changed (fit's `editRecord`).
fn edit_record<T>(
    mut r: Arc<Record>,
    names: &BTreeMap<String, T>,
    key: bool,
    edit: &mut dyn FnMut(&T, &Value) -> Result<Value, String>,
    emit: &mut dyn FnMut(Arc<Record>),
) -> Result<(), String> {
    let before = edit_fields(&r.before, names, edit).map_err(|e| format!("before: {e}"))?;
    let after = edit_fields(&r.after, names, edit).map_err(|e| format!("after: {e}"))?;
    let k = if key {
        edit_fields(&r.key, names, edit).map_err(|e| format!("key: {e}"))?
    } else {
        None
    };
    if before.is_none() && after.is_none() && k.is_none() {
        emit(r);
        return Ok(());
    }
    let o = own(&mut r);
    if let Some(v) = before {
        o.before = v;
    }
    if let Some(v) = after {
        o.after = v;
    }
    if let Some(v) = k {
        o.key = v;
    }
    emit(r);
    Ok(())
}

/// The kind cast's type name `name` is.
fn kind_named(name: &str) -> Option<Kind> {
    [
        Kind::String,
        Kind::Int,
        Kind::Uint,
        Kind::Float,
        Kind::Decimal,
        Kind::Bool,
        Kind::Bytes,
        Kind::Time,
        Kind::Date,
        Kind::Json,
    ]
    .into_iter()
    .find(|k| k.name() == name)
}

#[cfg(test)]
mod tests;
