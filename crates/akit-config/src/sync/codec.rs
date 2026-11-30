//! A connector's `codec` (I173, fit's I166 and its `sync/codec.go`): a module of `sync.codecs`
//! that turns bytes into records and records into bytes, named in the params of the sources and
//! sinks that read and write bytes (`file` now; Kafka, HTTP and S3 later), `line` when left out.
//!
//! The built-in codecs `line`, `json` and `csv`, the `wasm` codec (I172), `raw` (I192) and the
//! change formats `canal_json`, `debezium` and `ticdc_simple` (I192b) have their params read
//! here; any other name is kept with its params for the sync runtime's registry to find.

use super::{Module, module_ref, params};
use crate::decode::Decoder;
use crate::json::Node;
use crate::roles::text_at;
use crate::value::Value;

use super::wasm::{self, WasmCodec};

/// fit's codecs (`sync.codecs`) akit does not have yet: none since I192b.
pub(crate) const FIT_SYNC_CODECS: &[&str] = &[];
pub(crate) const SYNC_CANAL_JSON_CODEC_FIELDS: &[&str] = &["time_zone"];
pub(crate) const SYNC_DEBEZIUM_CODEC_FIELDS: &[&str] = &[];
pub(crate) const SYNC_TICDC_SIMPLE_CODEC_FIELDS: &[&str] = &["time_zone"];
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
    /// `canal_json` (I192b): Canal's JSON, as Canal and TiCDC write it.
    CanalJson(ZoneCodec),
    /// `debezium` (I192b): Debezium's JSON change events.
    Debezium,
    /// `ticdc_simple` (I192b): TiCDC's simple protocol, in JSON; it only decodes.
    TicdcSimple(ZoneCodec),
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
            Codec::CanalJson(_) => "canal_json",
            Codec::Debezium => "debezium",
            Codec::TicdcSimple(_) => "ticdc_simple",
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

/// The params of the codecs `canal_json` and `ticdc_simple` (fit's `CanalJSON` and
/// `TiCDCSimple`, I192b): the zone their `DATETIME` values are written in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZoneCodec {
    /// `time_zone`: an IANA name, `UTC` or `Local`; UTC when empty. Its form is checked here,
    /// the zone loaded when the codec is made.
    pub time_zone: String,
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
        "canal_json" | "ticdc_simple" => {
            let mut c = ZoneCodec::default();
            if let Some(mut o) = params(d, p, &pp) {
                if let Some((tz, at)) = text_at(d, &mut o, "time_zone") {
                    if !tz.is_empty() && !crate::channels::zone_name_form(&tz) {
                        d.error(
                            at,
                            &o.at("time_zone"),
                            format!("{tz:?} is not a time zone: an IANA name, as Asia/Shanghai, UTC or Local"),
                        );
                    }
                    c.time_zone = tz;
                }
                let known = if name == "canal_json" {
                    SYNC_CANAL_JSON_CODEC_FIELDS
                } else {
                    SYNC_TICDC_SIMPLE_CODEC_FIELDS
                };
                o.finish(d, known, &[]);
            }
            if name == "canal_json" {
                Some(Codec::CanalJson(c))
            } else {
                Some(Codec::TicdcSimple(c))
            }
        }
        "debezium" => {
            if let Some(o) = params(d, p, &pp) {
                o.finish(d, SYNC_DEBEZIUM_CODEC_FIELDS, &[]);
            }
            Some(Codec::Debezium)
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
