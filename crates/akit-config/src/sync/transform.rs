//! The built-in transforms' params (I171, fit's I164: `sync/transform*.go`): `filter`, `route`,
//! `fields`, `key`, `cast`, `mask` and `envelope`, modules of `sync.transforms`, read with fit's
//! fields and checks (their `Provision`), and the chain's check (fit's `checkChain`): a `key`
//! built from a field a transform before it removes is refused.
//!
//! What only a running pipeline can know is left to `akit-sync`, which loads the transforms:
//! `mask`'s key, read from its environment variable, and `fields`' `set` values, in the
//! canonical JSON form of a record's values.

use std::collections::BTreeMap;

use super::Module;
use crate::decode::{Decoder, Obj};
use crate::error::{join_field, join_index, join_key};
use crate::json::{Kind, Node};
use crate::medialib::path_match;
use crate::roles::{bool_opt, text_at};
use crate::value::Value;

/// A record's operations, as `filter`'s `ops` names them.
pub const OP_NAMES: [&str; 5] = ["insert", "update", "delete", "ddl", "message"];
/// The types `cast` casts to.
pub const CAST_TYPES: [&str; 10] = [
    "string", "int", "uint", "float", "decimal", "bool", "bytes", "time", "date", "json",
];
/// The metadata fields `envelope`'s `meta` adds, in the order a document has them.
pub const META_NAMES: [&str; 6] = [
    "op",
    "namespace",
    "source",
    "commit_time",
    "tx_id",
    "deleted",
];

const SYNC_FILTER_FIELDS: &[&str] = &["namespaces", "exclude_namespaces", "ops", "where", "action"];
const SYNC_FILTER_CONDITION_FIELDS: &[&str] = &["field", "equals", "in", "present"];
const SYNC_ROUTE_FIELDS: &[&str] = &["map", "rules", "unmatched"];
const SYNC_ROUTE_RULE_FIELDS: &[&str] = &["match", "to"];
const SYNC_FIELDS_FIELDS: &[&str] = &["unnest", "nest", "rename", "drop", "keep", "set"];
const SYNC_FIELDS_NEST_FIELDS: &[&str] = &["into", "fields"];
const SYNC_KEY_FIELDS: &[&str] = &["fields", "format", "separator"];
const SYNC_CAST_FIELDS: &[&str] = &["fields"];
const SYNC_MASK_FIELDS: &[&str] = &["fields", "with", "key_env"];
const SYNC_ENVELOPE_FIELDS: &[&str] = &["shape", "meta", "deletes"];

/// One of a pipeline's `transforms`: a built-in one with its params, or another module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transform {
    /// `filter`.
    Filter(Filter),
    /// `route`.
    Route(Route),
    /// `fields`.
    Fields(Fields),
    /// `key`.
    Key(Key),
    /// `cast`.
    Cast(Cast),
    /// `mask`.
    Mask(Mask),
    /// `envelope`.
    Envelope(Envelope),
    /// `wasm` (I172): a WebAssembly plugin.
    Wasm(super::WasmTransform),
    /// `embed` (fit's I221): a vector of text fields from an embeddings API.
    Embed(super::Embed),
    /// Another module, for the sync runtime's registry to find.
    Module(Module),
}

impl Transform {
    /// The module's name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Transform::Filter(_) => "filter",
            Transform::Route(_) => "route",
            Transform::Fields(_) => "fields",
            Transform::Key(_) => "key",
            Transform::Cast(_) => "cast",
            Transform::Mask(_) => "mask",
            Transform::Envelope(_) => "envelope",
            Transform::Wasm(_) => "wasm",
            Transform::Embed(_) => "embed",
            Transform::Module(m) => &m.name,
        }
    }

    /// Whether the row has no field `name`, or has it null, once the transform is done (fit's
    /// `remover`): what a `key` after it must not be built from.
    #[must_use]
    pub fn removes(&self, name: &str) -> bool {
        match self {
            Transform::Fields(f) => f.removes(name),
            Transform::Mask(m) => m.with == MaskWith::Null && m.fields.iter().any(|f| f == name),
            Transform::Envelope(e) => e.shape != Shape::Flat,
            _ => false,
        }
    }
}

/// `filter`'s params (fit's `fitsync.Filter`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Filter {
    /// `namespaces`: globs a record's namespace must match one of; any when empty.
    pub namespaces: Vec<String>,
    /// `exclude_namespaces`: globs it must match none of.
    pub exclude_namespaces: Vec<String>,
    /// `ops`: the operations it must be one of, of [`OP_NAMES`]; any when empty.
    pub ops: Vec<String>,
    /// `where`: conditions on the row's fields, all of which it must meet.
    pub conditions: Vec<Condition>,
    /// `action` `drop`: the records that match are dropped, not kept.
    pub drop: bool,
}

/// One of `filter`'s `where`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    /// `field`: the field's name, at the row's top level.
    pub field: String,
    /// What the field must be.
    pub test: Test,
}

/// What a [`Condition`] asks of its field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Test {
    /// `equals`: the value's text.
    Equals(String),
    /// `in`: texts the value's text is one of.
    In(Vec<String>),
    /// `present`: whether the field is there and not null.
    Present(bool),
}

/// `route`'s params (fit's `fitsync.Route`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Route {
    /// `map`: namespaces renamed exactly, the old to the new.
    pub map: BTreeMap<String, String>,
    /// `rules`: tried in order for a namespace `map` does not name.
    pub rules: Vec<RouteRule>,
    /// `unmatched` `drop`: a record neither names is dropped, not passed on.
    pub drop_unmatched: bool,
}

/// One of `route`'s `rules`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteRule {
    /// `match`: the glob a namespace must match.
    pub pattern: String,
    /// `to`, as written.
    pub to: String,
    /// `to`, parsed.
    pub template: Vec<TplPart>,
}

/// A piece of a `route` rule's `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TplPart {
    /// Text as it is.
    Text(String),
    /// `{namespace}`: the namespace.
    Namespace,
    /// `{first}`: its part before the first '.'.
    First,
    /// `{rest}`: its part after the first '.'.
    Rest,
    /// `{last}`: its part after the last '.'.
    Last,
}

/// Parses a `route` rule's `to` (fit's `parseTemplate`).
///
/// # Errors
///
/// A `{` that starts no placeholder, or an empty template.
pub fn parse_template(s: &str) -> Result<Vec<TplPart>, String> {
    let mut parts = Vec::new();
    let mut s = s;
    while !s.is_empty() {
        let Some(i) = s.find('{') else {
            parts.push(TplPart::Text(s.to_owned()));
            break;
        };
        if i > 0 {
            parts.push(TplPart::Text(s.get(..i).unwrap_or_default().to_owned()));
        }
        let tail = s.get(i..).unwrap_or_default();
        let part = tail.find('}').and_then(|j| {
            let p = match tail.get(..=j)? {
                "{namespace}" => TplPart::Namespace,
                "{first}" => TplPart::First,
                "{rest}" => TplPart::Rest,
                "{last}" => TplPart::Last,
                _ => return None,
            };
            Some((p, j))
        });
        let Some((p, j)) = part else {
            return Err(format!(
                "{s:?} has a '{{' that starts none of {{namespace}}, {{first}}, {{rest}} and {{last}}"
            ));
        };
        parts.push(p);
        s = tail.get(j.saturating_add(1)..).unwrap_or_default();
    }
    if parts.is_empty() {
        return Err("an empty template".to_owned());
    }
    Ok(parts)
}

/// `fields`' params (fit's `fitsync.Fields`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Fields {
    /// `unnest`: maps whose fields are lifted to the row's top level.
    pub unnest: Vec<String>,
    /// `nest`: fields moved into nested maps.
    pub nest: Vec<Nest>,
    /// `rename`: the old name to the new.
    pub rename: BTreeMap<String, String>,
    /// `drop`: fields removed, by their new names.
    pub drop: Vec<String>,
    /// `keep`: the only fields kept, by their new names.
    pub keep: Vec<String>,
    /// `set`: fields set to a constant, by name in order, each value as written, in the
    /// canonical JSON form the sync runtime reads.
    pub set: Vec<(String, Value)>,
}

impl Fields {
    /// Whether the row has no field `name` once the transform is done (fit's `Fields.removes`).
    #[must_use]
    pub fn removes(&self, name: &str) -> bool {
        if self.rename.contains_key(name) && !self.rename.values().any(|v| v == name) {
            return true;
        }
        if self.nest.iter().any(|n| n.fields.iter().any(|f| f == name)) {
            return true;
        }
        let set = self.set.iter().any(|(n, _)| n == name);
        !set && (self.drop.iter().any(|f| f == name)
            || (!self.keep.is_empty() && !self.keep.iter().any(|f| f == name))
            || self.unnest.iter().any(|f| f == name))
    }
}

/// One of `fields`' `nest`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Nest {
    /// `into`: the nested map's name.
    pub into: String,
    /// `fields`: the fields moved.
    pub fields: Vec<String>,
}

/// `key`'s `format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyFormat {
    /// `map`, the default: a map of the fields, in the order given.
    #[default]
    Map,
    /// `value`: the one field's value.
    Value,
    /// `join`: the fields' texts joined by the separator.
    Join,
}

/// `key`'s params (fit's `fitsync.Key`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Key {
    /// `fields`: the fields the key is built from.
    pub fields: Vec<String>,
    /// `format`.
    pub format: KeyFormat,
    /// `separator`: `:` when left out or empty.
    pub separator: String,
}

/// `cast`'s params (fit's `fitsync.Cast`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cast {
    /// `fields`: each field to its type, one of [`CAST_TYPES`].
    pub fields: BTreeMap<String, String>,
}

/// `mask`'s `with`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaskWith {
    /// `hmac_sha256`, the default, keyed by `key_env`'s variable.
    #[default]
    HmacSha256,
    /// `sha256`.
    Sha256,
    /// `null`.
    Null,
}

/// `mask`'s params (fit's `fitsync.Mask`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mask {
    /// `fields`: the fields masked.
    pub fields: Vec<String>,
    /// `with`.
    pub with: MaskWith,
    /// `key_env`: the environment variable holding the HMAC key, read when the pipeline loads.
    pub key_env: String,
}

/// `envelope`'s `shape`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    /// `flat`, the default: the row with the meta fields.
    #[default]
    Flat,
    /// `pair`: `{"before": ..., "after": ...}` with the meta fields.
    Pair,
    /// `debezium`: Debezium's envelope.
    Debezium,
}

/// `envelope`'s `deletes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Deletes {
    /// `keep`, the default: a delete stays a delete.
    #[default]
    Keep,
    /// `drop`: deletes are dropped.
    Drop,
    /// `rewrite`: a delete becomes an update.
    Rewrite,
}

/// `envelope`'s params (fit's `fitsync.Envelope`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Envelope {
    /// `shape`.
    pub shape: Shape,
    /// `meta`: each metadata field, one of [`META_NAMES`], with the name it is added as, in
    /// [`META_NAMES`]' order.
    pub meta: Vec<(String, String)>,
    /// `deletes`.
    pub deletes: Deletes,
}

/// Reads a transform `name`, its params `params` at `pp`; `off` is where its module is.
pub(super) fn read(
    d: &mut Decoder<'_>,
    name: String,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> (Transform, usize) {
    let empty = Node {
        off,
        kind: Kind::Object(Vec::new()),
    };
    let node = match params {
        Some(n) if !matches!(n.kind, Kind::Null) => n,
        _ => &empty,
    };
    let Some(mut o) = d.object(node, pp) else {
        return (Transform::Module(Module { name, params: None }), off);
    };
    let fields_off = o.key_off("fields").unwrap_or(o.off);
    let t = match name.as_str() {
        "filter" => Transform::Filter(filter(d, &mut o)),
        "route" => Transform::Route(route(d, &mut o)),
        "fields" => Transform::Fields(fields(d, &mut o)),
        "key" => Transform::Key(key(d, &mut o)),
        "cast" => Transform::Cast(cast(d, &mut o)),
        "mask" => Transform::Mask(mask(d, &mut o)),
        "envelope" => Transform::Envelope(envelope(d, &mut o)),
        "embed" => Transform::Embed(super::embed::read(d, &mut o)),
        _ => {
            return (
                Transform::Module(Module {
                    name,
                    params: params.cloned().map(Value::from_node),
                }),
                off,
            );
        }
    };
    let known = match &t {
        Transform::Filter(_) => SYNC_FILTER_FIELDS,
        Transform::Route(_) => SYNC_ROUTE_FIELDS,
        Transform::Fields(_) => SYNC_FIELDS_FIELDS,
        Transform::Key(_) => SYNC_KEY_FIELDS,
        Transform::Cast(_) => SYNC_CAST_FIELDS,
        Transform::Mask(_) => SYNC_MASK_FIELDS,
        Transform::Envelope(_) => SYNC_ENVELOPE_FIELDS,
        Transform::Embed(_) => super::embed::SYNC_EMBED_FIELDS,
        Transform::Wasm(_) | Transform::Module(_) => &[],
    };
    o.finish(d, known, &[]);
    (t, fields_off)
}

/// fit's `checkChain`: a `key` built from a field a transform before it removes is refused; `at`
/// holds each transform's path and where its `fields` is.
pub(super) fn check_chain(d: &mut Decoder<'_>, ts: &[Transform], at: &[(String, usize)]) {
    for (i, t) in ts.iter().enumerate() {
        let Transform::Key(k) = t else { continue };
        let Some((path, off)) = at.get(i) else {
            continue;
        };
        for (j, before) in ts.iter().take(i).enumerate() {
            for f in &k.fields {
                if before.removes(f) {
                    d.error(
                        *off,
                        &join_field(&join_field(path, "params"), "fields"),
                        format!(
                            "the key's field {f:?} is gone after transform {j} ({}), so records, deletes too, would have no key; build the key before it",
                            before.name()
                        ),
                    );
                }
            }
        }
    }
}

/// An enum member: one of `values`, or `None` when left out.
pub(super) fn one_of(
    d: &mut Decoder<'_>,
    o: &mut Obj<'_>,
    key: &str,
    values: &[&str],
) -> Option<usize> {
    let (s, off) = text_at(d, o, key)?;
    let i = values.iter().position(|v| *v == s);
    if i.is_none() {
        let list = values
            .iter()
            .map(|v| format!("{v:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        d.error(off, &o.at(key), format!("{s:?} is not one of {list}"));
    }
    i
}

/// An array of strings, or none when left out.
fn strings(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> Vec<(usize, String)> {
    match o.take(key) {
        Some(n) => d.strings(n, &o.at(key)),
        None => Vec::new(),
    }
}

/// Checks each of `patterns`, the array at `path`, is a glob as `path.Match` takes it.
fn globs(d: &mut Decoder<'_>, path: &str, patterns: &[(usize, String)]) {
    for (i, (off, p)) in patterns.iter().enumerate() {
        glob(d, *off, &join_index(path, i), p);
    }
}

fn glob(d: &mut Decoder<'_>, off: usize, path: &str, p: &str) {
    if p.is_empty() || path_match(p, "").is_err() {
        d.error(off, path, format!("{p:?} is not a glob"));
    }
}

/// How many elements or members the member `key` has as written; 0 when left out.
fn written(o: &Obj<'_>, key: &str) -> usize {
    match o.peek(key).map(|n| &n.kind) {
        Some(Kind::Array(a)) => a.len(),
        Some(Kind::Object(m)) => m.len(),
        _ => 0,
    }
}

fn names(v: Vec<(usize, String)>) -> Vec<String> {
    v.into_iter().map(|(_, s)| s).collect()
}

fn filter(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Filter {
    let mut f = Filter::default();
    let given = ["namespaces", "exclude_namespaces", "ops", "where"]
        .iter()
        .map(|k| written(o, k))
        .sum::<usize>();
    let ns = strings(d, o, "namespaces");
    globs(d, &o.at("namespaces"), &ns);
    let ex = strings(d, o, "exclude_namespaces");
    globs(d, &o.at("exclude_namespaces"), &ex);
    let ops_at = o.at("ops");
    for (i, (off, op)) in strings(d, o, "ops").into_iter().enumerate() {
        if OP_NAMES.contains(&op.as_str()) {
            f.ops.push(op);
        } else {
            let list = OP_NAMES
                .iter()
                .map(|v| format!("{v:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            d.error(
                off,
                &join_index(&ops_at, i),
                format!("{op:?} is not one of {list}"),
            );
        }
    }
    if let Some(v) = o.take("where") {
        let got = d.array(v, &o.at("where"), |d, n, at| {
            let mut c = d.object(n, at)?;
            let field = c
                .require(d, "field")
                .and_then(|v| d.string(v, &c.at("field")));
            let mut tests = Vec::new();
            if let Some((s, _)) = text_at(d, &mut c, "equals") {
                tests.push(Test::Equals(s));
            }
            if let Some(v) = c.take("in") {
                tests.push(Test::In(names(d.strings(v, &c.at("in")))));
            }
            if let Some(b) = bool_opt(d, &mut c, "present") {
                tests.push(Test::Present(b));
            }
            let off = c.off;
            c.finish(d, SYNC_FILTER_CONDITION_FIELDS, &[]);
            if tests.len() != 1 {
                d.error(
                    off,
                    at,
                    "a condition needs exactly one of equals, in and present",
                );
            }
            Some((field, tests))
        });
        for (field, mut tests) in got {
            if let (Some(field), Some(test)) = (field, tests.pop()) {
                f.conditions.push(Condition { field, test });
            }
        }
    }
    f.drop = one_of(d, o, "action", &["keep", "drop"]) == Some(1);
    if given == 0 {
        d.error(
            o.off,
            &o.path,
            "a filter needs namespaces, exclude_namespaces, ops or where",
        );
    }
    f.namespaces = names(ns);
    f.exclude_namespaces = names(ex);
    f
}

fn route(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Route {
    let mut r = Route::default();
    let given = written(o, "map").saturating_add(written(o, "rules"));
    if let Some(v) = o.take("map") {
        let at = o.at("map");
        for (off, from, to) in d.string_map(v, &at) {
            if to.is_empty() {
                d.error(off, &join_key(&at, &from), "an empty namespace");
            }
            r.map.insert(from, to);
        }
    }
    if let Some(v) = o.take("rules") {
        r.rules = d.array(v, &o.at("rules"), |d, n, at| {
            let mut c = d.object(n, at)?;
            let pattern = c.require(d, "match").and_then(|v| {
                let s = d.string(v, &c.at("match"))?;
                glob(d, v.off, &c.at("match"), &s);
                Some(s)
            });
            let to = c.require(d, "to").and_then(|v| {
                let s = d.string(v, &c.at("to"))?;
                match parse_template(&s) {
                    Ok(t) => Some((s, t)),
                    Err(e) => {
                        d.error(v.off, &c.at("to"), e);
                        None
                    }
                }
            });
            c.finish(d, SYNC_ROUTE_RULE_FIELDS, &[]);
            let (to, template) = to?;
            Some(RouteRule {
                pattern: pattern?,
                to,
                template,
            })
        });
    }
    r.drop_unmatched = one_of(d, o, "unmatched", &["keep", "drop"]) == Some(1);
    if given == 0 {
        d.error(o.off, &o.path, "a route needs map or rules");
    }
    r
}

fn fields(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Fields {
    let given = ["unnest", "nest", "rename", "drop", "keep", "set"]
        .iter()
        .map(|k| written(o, k))
        .sum::<usize>();
    let mut f = Fields {
        unnest: names(strings(d, o, "unnest")),
        ..Fields::default()
    };
    if let Some(v) = o.take("nest") {
        f.nest = d.array(v, &o.at("nest"), |d, n, at| {
            let mut c = d.object(n, at)?;
            let into = c
                .require(d, "into")
                .map(|v| (v.off, d.string(v, &c.at("into"))));
            let fields = c
                .require(d, "fields")
                .map(|v| names(d.strings(v, &c.at("fields"))))
                .unwrap_or_default();
            let into_at = c.at("into");
            c.finish(d, SYNC_FIELDS_NEST_FIELDS, &[]);
            let (off, into) = into?;
            let into = into?;
            if into.is_empty() || fields.contains(&into) {
                d.error(
                    off,
                    &into_at,
                    format!("{into:?} cannot be moved into itself, nor be empty"),
                );
            }
            Some(Nest { into, fields })
        });
    }
    if let Some(v) = o.take("rename") {
        let at = o.at("rename");
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        for (off, from, to) in d.string_map(v, &at) {
            if to.is_empty() {
                d.error(off, &join_key(&at, &from), "an empty name");
            } else if let Some(other) = seen.get(&to) {
                let (a, b) = if *other < from {
                    (other.as_str(), from.as_str())
                } else {
                    (from.as_str(), other.as_str())
                };
                d.error(
                    off,
                    &join_key(&at, &from),
                    format!("{a} and {b} are both renamed to {to}"),
                );
            }
            seen.insert(to.clone(), from.clone());
            f.rename.insert(from, to);
        }
    }
    f.drop = names(strings(d, o, "drop"));
    f.keep = names(strings(d, o, "keep"));
    if !f.drop.is_empty() && !f.keep.is_empty() {
        d.error(o.off, &o.path, "set drop or keep, not both");
    }
    if let Some(v) = o.take("set") {
        if let Kind::Object(members) = &v.kind {
            for m in members {
                f.set
                    .push((m.key.clone(), Value::from_node(m.value.clone())));
            }
            f.set.sort_by(|a, b| a.0.cmp(&b.0));
        } else {
            d.error(
                v.off,
                &o.at("set"),
                format!("expected an object, got {}", v.kind.name()),
            );
        }
    }
    if given == 0 {
        d.error(
            o.off,
            &o.path,
            "fields needs unnest, nest, rename, drop, keep or set",
        );
    }
    f
}

fn key(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Key {
    let mut k = Key::default();
    let at = o.at("fields");
    if let Some(v) = o.require(d, "fields") {
        let got = d.strings(v, &at);
        if got.is_empty() && matches!(v.kind, Kind::Array(_)) {
            d.error(v.off, &at, "no fields");
        }
        for (i, (off, n)) in got.iter().enumerate() {
            if n.is_empty() || got.iter().take(i).any(|(_, m)| m == n) {
                d.error(
                    *off,
                    &join_index(&at, i),
                    format!("{n:?} is empty or named twice"),
                );
            }
        }
        k.fields = names(got);
    }
    let format_at = o.key_off("format").unwrap_or(o.off);
    k.format = match one_of(d, o, "format", &["map", "value", "join"]) {
        Some(1) => KeyFormat::Value,
        Some(2) => KeyFormat::Join,
        _ => KeyFormat::Map,
    };
    if k.format == KeyFormat::Value && k.fields.len() != 1 {
        d.error(
            format_at,
            &o.at("format"),
            format!("value takes a single field, not {}", k.fields.len()),
        );
    }
    k.separator = text_at(d, o, "separator")
        .map(|(s, _)| s)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ":".to_owned());
    k
}

fn cast(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Cast {
    let mut c = Cast::default();
    let at = o.at("fields");
    if let Some(v) = o.require(d, "fields") {
        let got = d.string_map(v, &at);
        if got.is_empty() && matches!(v.kind, Kind::Object(_)) {
            d.error(v.off, &at, "no fields");
        }
        for (off, name, to) in got {
            if !CAST_TYPES.contains(&to.as_str()) {
                d.error(
                    off,
                    &join_key(&at, &name),
                    format!(
                        "{to:?} is not one of string, int, uint, float, decimal, bool, bytes, time, date and json"
                    ),
                );
            }
            c.fields.insert(name, to);
        }
    }
    c
}

/// Whether `s` is an environment variable's name: `[A-Za-z_][A-Za-z0-9_]*`.
pub(super) fn env_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn mask(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Mask {
    let mut m = Mask::default();
    let at = o.at("fields");
    if let Some(v) = o.require(d, "fields") {
        let got = d.strings(v, &at);
        if got.is_empty() && matches!(v.kind, Kind::Array(_)) {
            d.error(v.off, &at, "no fields");
        }
        m.fields = names(got);
    }
    m.with = match one_of(d, o, "with", &["hmac_sha256", "sha256", "null"]) {
        Some(1) => MaskWith::Sha256,
        Some(2) => MaskWith::Null,
        _ => MaskWith::HmacSha256,
    };
    let key_at = o.at("key_env");
    let (key_env, off) = text_at(d, o, "key_env").unwrap_or((String::new(), o.off));
    if m.with == MaskWith::HmacSha256 {
        if key_env.is_empty() {
            d.error(
                off,
                &key_at,
                "hmac_sha256 needs key_env, the environment variable holding its key",
            );
        } else if !env_name(&key_env) {
            d.error(
                off,
                &key_at,
                format!("{key_env:?} is not an environment variable's name"),
            );
        }
    } else if !key_env.is_empty() {
        d.error(off, &key_at, "key_env is for hmac_sha256");
    }
    m.key_env = key_env;
    m
}

fn envelope(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Envelope {
    let mut e = Envelope {
        shape: match one_of(d, o, "shape", &["flat", "pair", "debezium"]) {
            Some(1) => Shape::Pair,
            Some(2) => Shape::Debezium,
            _ => Shape::Flat,
        },
        ..Envelope::default()
    };
    let meta_off = o.key_off("meta").unwrap_or(o.off);
    if let Some(v) = o.take("meta") {
        let at = o.at("meta");
        for (off, from, name) in d.string_map(v, &at) {
            if !META_NAMES.contains(&from.as_str()) {
                d.error(
                    off,
                    &join_key(&at, &from),
                    format!("{from:?} is not one of {}", META_NAMES.join(", ")),
                );
            }
            if name.is_empty() {
                d.error(off, &join_key(&at, &from), "an empty name");
            }
            e.meta.push((from, name));
        }
        e.meta.sort_by_key(|(from, _)| {
            META_NAMES
                .iter()
                .position(|m| m == from)
                .unwrap_or(META_NAMES.len())
        });
    }
    let deletes_off = o.key_off("deletes").unwrap_or(o.off);
    e.deletes = match one_of(d, o, "deletes", &["keep", "drop", "rewrite"]) {
        Some(1) => Deletes::Drop,
        Some(2) => Deletes::Rewrite,
        _ => Deletes::Keep,
    };
    if e.shape == Shape::Debezium && !e.meta.is_empty() {
        d.error(
            meta_off,
            &o.at("meta"),
            "meta is for flat and pair; debezium has its own",
        );
    }
    if e.deletes == Deletes::Rewrite
        && e.shape == Shape::Flat
        && !e.meta.iter().any(|(f, n)| f == "deleted" && !n.is_empty())
    {
        d.error(
            deletes_off,
            &o.at("deletes"),
            "rewrite with flat needs meta's deleted, or the document would not say the row was removed",
        );
    }
    e
}
