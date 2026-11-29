//! A connector's `codec` (I173, fit's I166 and its `sync/codec.go`): a module of `sync.codecs`
//! that turns bytes into records and records into bytes, named in the params of the sources and
//! sinks that read and write bytes (`file` now; Kafka, HTTP and S3 later), `line` when left out.
//!
//! The built-in codecs `line`, `json` and `csv` and the `wasm` codec (I172) have their params
//! read here; fit's other codecs are refused as not supported yet; any other name is kept with
//! its params for the sync runtime's registry to find.

use super::{Module, module_ref, params};
use crate::decode::Decoder;
use crate::json::Node;
use crate::roles::text_at;
use crate::value::Value;

use super::wasm::{self, WasmCodec};

/// fit's codecs (`sync.codecs`) akit does not have yet.
pub(crate) const FIT_SYNC_CODECS: &[&str] = &["canal_json", "debezium", "ticdc_simple"];
pub(crate) const SYNC_LINE_CODEC_FIELDS: &[&str] = &["field"];
pub(crate) const SYNC_RAW_CODEC_FIELDS: &[&str] = &["field"];
pub(crate) const SYNC_JSON_CODEC_FIELDS: &[&str] = &["form"];
pub(crate) const SYNC_CSV_CODEC_FIELDS: &[&str] = &["columns", "comma"];

/// A connector's `codec`: a module of `sync.codecs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Codec {
    /// `line`.
    Line(LineCodec),
    /// `json`.
    Json(JsonCodec),
    /// `csv`.
    Csv(CsvCodec),
    /// `raw` (I192): a message's value as it is.
    Raw(RawCodec),
    /// `wasm` (I172).
    Wasm(WasmCodec),
    /// Another module, for the sync runtime's registry to find.
    Module(Module),
}

impl Default for Codec {
    fn default() -> Codec {
        Codec::Line(LineCodec::default())
    }
}

impl Codec {
    /// The module's name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Codec::Line(_) => "line",
            Codec::Json(_) => "json",
            Codec::Csv(_) => "csv",
            Codec::Raw(_) => "raw",
            Codec::Wasm(_) => "wasm",
            Codec::Module(m) => &m.name,
        }
    }
}

/// The codec `raw`'s params (fit's `synckafka.Raw`, I192): a message's value is a message record
/// whose `after` holds it as bytes in `field`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawCodec {
    /// `field`: `value` when empty.
    pub field: String,
}

impl RawCodec {
    /// `field`, or `value`.
    #[must_use]
    pub fn field(&self) -> &str {
        if self.field.is_empty() {
            "value"
        } else {
            &self.field
        }
    }
}

/// The codec `line`'s params (fit's `LineCodec`): a line is a message record whose `after`
/// holds it as a string in `field`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineCodec {
    /// `field`: `line` when empty.
    pub field: String,
}

impl LineCodec {
    /// `field`, or `line`.
    #[must_use]
    pub fn field(&self) -> &str {
        if self.field.is_empty() {
            "line"
        } else {
            &self.field
        }
    }
}

/// The codec `json`'s `form`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JsonForm {
    /// `plain`, the default: a row as a plain JSON object.
    #[default]
    Plain,
    /// `record`: whole records in their canonical JSON.
    Record,
}

/// The codec `json`'s params (fit's `JSONCodec`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JsonCodec {
    /// `form`.
    pub form: JsonForm,
}

/// The codec `csv`'s params (fit's `CSVCodec`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvCodec {
    /// `columns`: the columns' names, in order.
    pub columns: Vec<String>,
    /// `comma`: the separator, one character other than a quote or a line break; `,` when left
    /// out.
    pub comma: char,
}

impl Default for CsvCodec {
    fn default() -> CsvCodec {
        CsvCodec {
            columns: Vec::new(),
            comma: ',',
        }
    }
}

/// Reads a connector's `codec` at `path`: `None` when it is refused.
pub(crate) fn read(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Codec> {
    let (name, p, off, pp) = module_ref(d, n, path, "codec", FIT_SYNC_CODECS)?;
    match name.as_str() {
        "wasm" => Some(Codec::Wasm(wasm::codec(d, p, off, &pp))),
        "raw" => {
            let mut c = RawCodec::default();
            if let Some(mut o) = params(d, p, &pp) {
                if let Some((s, _)) = text_at(d, &mut o, "field") {
                    c.field = s;
                }
                o.finish(d, SYNC_RAW_CODEC_FIELDS, &[]);
            }
            Some(Codec::Raw(c))
        }
        "line" => {
            let mut c = LineCodec::default();
            if let Some(mut o) = params(d, p, &pp) {
                if let Some((s, _)) = text_at(d, &mut o, "field") {
                    c.field = s;
                }
                o.finish(d, SYNC_LINE_CODEC_FIELDS, &[]);
            }
            Some(Codec::Line(c))
        }
        "json" => {
            let mut c = JsonCodec::default();
            if let Some(mut o) = params(d, p, &pp) {
                if let Some((s, at)) = text_at(d, &mut o, "form") {
                    match s.as_str() {
                        "" | "plain" => c.form = JsonForm::Plain,
                        "record" => c.form = JsonForm::Record,
                        _ => d.error(
                            at,
                            &o.at("form"),
                            format!("{s:?} is not one of \"plain\", \"record\""),
                        ),
                    }
                }
                o.finish(d, SYNC_JSON_CODEC_FIELDS, &[]);
            }
            Some(Codec::Json(c))
        }
        "csv" => {
            let mut c = CsvCodec::default();
            if let Some(mut o) = params(d, p, &pp) {
                if let Some(v) = o.take("columns") {
                    let at = o.at("columns");
                    c.columns = d.strings(v, &at).into_iter().map(|(_, s)| s).collect();
                }
                if let Some((s, at)) = text_at(d, &mut o, "comma") {
                    let mut chars = s.chars();
                    match (chars.next(), chars.next()) {
                        (None, _) => {}
                        (Some(ch), None) if !matches!(ch, '"' | '\r' | '\n' | '\u{fffd}') => {
                            c.comma = ch;
                        }
                        _ => d.error(
                            at,
                            &o.at("comma"),
                            format!(
                                "{s:?} is not one character other than a quote or a line break"
                            ),
                        ),
                    }
                }
                o.finish(d, SYNC_CSV_CODEC_FIELDS, &[]);
            }
            Some(Codec::Csv(c))
        }
        _ => Some(Codec::Module(Module {
            name,
            params: p.cloned().map(Value::from_node),
        })),
    }
}

/// Reads a connector's optional `codec` member of `o`.
pub(crate) fn member(d: &mut Decoder<'_>, o: &mut crate::decode::Obj<'_>) -> Option<Codec> {
    let v = o.take("codec")?;
    read(d, v, &o.at("codec"))
}
