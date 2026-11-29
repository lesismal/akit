//! The `file` source's and sink's params (I173, fit's I166: `sync/file`), read with fit's
//! fields, defaults, bounds and checks. The connector itself is `akit-sync-file`'s.
//!
//! What is left out is kept zero; the methods give fit's defaults for it. Whether the sink's
//! `time_zone` names a zone is checked when the module loads (`akit validate` loads it), as the
//! logs' zones are.

use std::time::Duration;

use akio_regex::RegexBuilder;

use super::codec::{self, Codec};
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::Decoder;
use crate::error::join_index;
use crate::json::Node;
use crate::log::Rotate;
use crate::medialib::path_match;
use crate::roles::{count, duration, text_at};

/// fit's `DefaultScanInterval`.
pub const DEFAULT_FILE_SCAN_INTERVAL: Duration = Duration::from_secs(10);
/// fit's `DefaultPollInterval`.
pub const DEFAULT_FILE_POLL_INTERVAL: Duration = Duration::from_millis(250);
/// fit's `DefaultCloseAfter`.
pub const DEFAULT_FILE_CLOSE_AFTER: Duration = Duration::from_secs(60);
/// fit's `DefaultMaxLineBytes`: 1 MiB.
pub const DEFAULT_FILE_MAX_LINE_BYTES: usize = 1 << 20;
/// The most `max_line_bytes` may be (fit's schema): 64 MiB.
pub const MAX_FILE_LINE_BYTES: usize = 64 << 20;
/// fit's `DefaultMaxOpenFiles`.
pub const DEFAULT_FILE_MAX_OPEN_FILES: usize = 256;
/// The most `max_open_files` may be (fit's schema).
pub const MAX_FILE_OPEN_FILES: usize = 65_536;
/// fit's `DefaultMaxFiles`.
pub const DEFAULT_FILE_MAX_FILES: usize = 100_000;
/// The most `max_files` may be (fit's schema).
pub const MAX_FILE_FILES: usize = 10_000_000;
/// fit's `DefaultFingerprintBytes`.
pub const DEFAULT_FILE_FINGERPRINT_BYTES: usize = 1024;
/// The most `fingerprint_bytes` may be (fit's schema).
pub const MAX_FILE_FINGERPRINT_BYTES: usize = 65_536;
/// fit's `DefaultMultilineLines`.
pub const DEFAULT_FILE_MULTILINE_LINES: usize = 500;
/// The most `multiline.max_lines` may be (fit's schema).
pub const MAX_FILE_MULTILINE_LINES: usize = 100_000;

pub(crate) const SYNC_FILE_SOURCE_FIELDS: &[&str] = &[
    "paths",
    "scan_interval",
    "poll_interval",
    "close_after",
    "max_line_bytes",
    "multiline",
    "max_open_files",
    "max_files",
    "fingerprint_bytes",
    "codec",
];
pub(crate) const SYNC_FILE_MULTILINE_FIELDS: &[&str] = &["start", "max_lines"];
const SYNC_FILE_SINK_FIELDS: &[&str] = &["path", "codec", "template", "rotate", "time_zone"];

fn or<T: PartialEq + Default>(v: T, def: T) -> T {
    if v == T::default() { def } else { v }
}

/// The source `file`'s params (fit's `syncfile.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileSource {
    /// `paths` (required): paths or globs (`*`, `?` and `[...]` within one path element).
    pub paths: Vec<String>,
    /// `scan_interval`: zero for [`DEFAULT_FILE_SCAN_INTERVAL`].
    pub scan_interval: Duration,
    /// `poll_interval`: zero for [`DEFAULT_FILE_POLL_INTERVAL`].
    pub poll_interval: Duration,
    /// `close_after`: zero for [`DEFAULT_FILE_CLOSE_AFTER`].
    pub close_after: Duration,
    /// `max_line_bytes`: 0 for [`DEFAULT_FILE_MAX_LINE_BYTES`].
    pub max_line_bytes: usize,
    /// `multiline`: each line a record of its own when `None`.
    pub multiline: Option<Multiline>,
    /// `max_open_files`: 0 for [`DEFAULT_FILE_MAX_OPEN_FILES`].
    pub max_open_files: usize,
    /// `max_files`: 0 for [`DEFAULT_FILE_MAX_FILES`].
    pub max_files: usize,
    /// `fingerprint_bytes`: 0 for [`DEFAULT_FILE_FINGERPRINT_BYTES`].
    pub fingerprint_bytes: usize,
    /// `codec`: `line` when `None`.
    pub codec: Option<Codec>,
}

impl FileSource {
    /// `scan_interval`, or its default.
    #[must_use]
    pub fn scan_interval(&self) -> Duration {
        or(self.scan_interval, DEFAULT_FILE_SCAN_INTERVAL)
    }

    /// `poll_interval`, or its default.
    #[must_use]
    pub fn poll_interval(&self) -> Duration {
        or(self.poll_interval, DEFAULT_FILE_POLL_INTERVAL)
    }

    /// `close_after`, or its default.
    #[must_use]
    pub fn close_after(&self) -> Duration {
        or(self.close_after, DEFAULT_FILE_CLOSE_AFTER)
    }

    /// `max_line_bytes`, or its default.
    #[must_use]
    pub fn max_line_bytes(&self) -> usize {
        or(self.max_line_bytes, DEFAULT_FILE_MAX_LINE_BYTES)
    }

    /// `max_open_files`, or its default.
    #[must_use]
    pub fn max_open_files(&self) -> usize {
        or(self.max_open_files, DEFAULT_FILE_MAX_OPEN_FILES)
    }

    /// `max_files`, or its default.
    #[must_use]
    pub fn max_files(&self) -> usize {
        or(self.max_files, DEFAULT_FILE_MAX_FILES)
    }

    /// `fingerprint_bytes`, or its default.
    #[must_use]
    pub fn fingerprint_bytes(&self) -> usize {
        or(self.fingerprint_bytes, DEFAULT_FILE_FINGERPRINT_BYTES)
    }
}

/// The source `file`'s `multiline` (fit's `syncfile.Multiline`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Multiline {
    /// `start` (required): a regular expression (RE2, ASCII classes) a line beginning an event
    /// matches; it compiles.
    pub start: String,
    /// `max_lines`: 0 for [`DEFAULT_FILE_MULTILINE_LINES`].
    pub max_lines: usize,
}

impl Multiline {
    /// `max_lines`, or its default.
    #[must_use]
    pub fn max_lines(&self) -> usize {
        or(self.max_lines, DEFAULT_FILE_MULTILINE_LINES)
    }
}

/// A piece of the sink `file`'s `template`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilePart {
    /// Text as it is.
    Text(String),
    /// `{name}`: the row's field `name` as text.
    Field(String),
    /// `{$namespace}`.
    Namespace,
    /// `{$op}`.
    Op,
    /// `{$key}`: the key as text.
    Key,
    /// `{$commit_time}`: RFC 3339 with nanoseconds, empty when unknown.
    CommitTime,
    /// `{$record}`: the record's canonical JSON.
    Record,
}

/// The sink `file`'s params (fit's `syncfile.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileSink {
    /// `path` (required): the file the lines are written to.
    pub path: String,
    /// `codec`: `line` when `None` and there is no template.
    pub codec: Option<Codec>,
    /// `template`, parsed: a line made of text and placeholders, in place of a codec; empty
    /// when left out.
    pub template: Vec<FilePart>,
    /// `rotate`: how the file is rotated and kept, as a log file's; one file that grows when
    /// `None`.
    pub rotate: Option<Rotate>,
    /// `time_zone`, as written: `local` (or empty), `utc`, or an IANA name.
    pub time_zone: String,
}

/// Parses the sink `file`'s `template` (fit's `parseTemplate`): `{name}` a field, `{$namespace}`,
/// `{$op}`, `{$key}`, `{$commit_time}` and `{$record}` the record's parts, `{{` a brace.
///
/// # Errors
///
/// A `{` not closed, or a placeholder that names nothing.
pub fn parse_file_template(t: &str) -> Result<Vec<FilePart>, String> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    while let Some(rest) = t.get(i..).filter(|r| !r.is_empty()) {
        if rest.starts_with("{{") {
            text.push('{');
            i = i.saturating_add(2);
            continue;
        }
        if !rest.starts_with('{') {
            let ch = rest.chars().next().unwrap_or('\u{fffd}');
            text.push(ch);
            i = i.saturating_add(ch.len_utf8());
            continue;
        }
        let Some(j) = rest.find('}') else {
            return Err(format!("a {{ at {i} is not closed"));
        };
        let name = rest.get(1..j).unwrap_or_default();
        let part = match name {
            "$namespace" => FilePart::Namespace,
            "$op" => FilePart::Op,
            "$key" => FilePart::Key,
            "$commit_time" => FilePart::CommitTime,
            "$record" => FilePart::Record,
            n if n.is_empty() || n.starts_with('$') => {
                return Err(format!(
                    "{{{n}}} names nothing: a field, or one of $namespace, $op, $key, $commit_time and $record"
                ));
            }
            n => FilePart::Field(n.to_owned()),
        };
        if !text.is_empty() {
            parts.push(FilePart::Text(std::mem::take(&mut text)));
        }
        parts.push(part);
        i = i.saturating_add(j).saturating_add(1);
    }
    if !text.is_empty() {
        parts.push(FilePart::Text(text));
    }
    Ok(parts)
}

/// The source `file`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> FileSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return FileSource::default();
    };
    let mut s = FileSource::default();
    if let Some(v) = o.require(d, "paths") {
        let at = o.at("paths");
        for (i, (poff, p)) in d.strings(v, &at).into_iter().enumerate() {
            if p.is_empty() || path_match(&p, "").is_err() {
                d.error(
                    poff,
                    &join_index(&at, i),
                    format!("{p:?} is not a path or a glob"),
                );
            } else {
                s.paths.push(p);
            }
        }
        if s.paths.is_empty() && matches!(v.kind, crate::json::Kind::Array(ref a) if a.is_empty()) {
            d.error(v.off, &at, "paths names no file");
        }
    }
    s.scan_interval = duration(d, &mut o, "scan_interval");
    s.poll_interval = duration(d, &mut o, "poll_interval");
    s.close_after = duration(d, &mut o, "close_after");
    s.max_line_bytes = count(d, &mut o, "max_line_bytes", as_i64(MAX_FILE_LINE_BYTES));
    if let Some(v) = o.take("multiline") {
        let at = o.at("multiline");
        if let Some(mut m) = d.object(v, &at) {
            let mut ml = Multiline::default();
            if let Some(sv) = m.require(d, "start") {
                let sat = m.at("start");
                if let Some(re) = d.string(sv, &sat) {
                    match RegexBuilder::new(&re).ascii_classes(true).build() {
                        Ok(_) => ml.start = re,
                        Err(e) => d.error(sv.off, &sat, e.to_string()),
                    }
                }
            }
            ml.max_lines = count(d, &mut m, "max_lines", as_i64(MAX_FILE_MULTILINE_LINES));
            m.finish(d, SYNC_FILE_MULTILINE_FIELDS, &[]);
            s.multiline = Some(ml);
        }
    }
    s.max_open_files = count(d, &mut o, "max_open_files", as_i64(MAX_FILE_OPEN_FILES));
    s.max_files = count(d, &mut o, "max_files", as_i64(MAX_FILE_FILES));
    s.fingerprint_bytes = count(
        d,
        &mut o,
        "fingerprint_bytes",
        as_i64(MAX_FILE_FINGERPRINT_BYTES),
    );
    s.codec = codec::member(d, &mut o);
    o.finish(d, SYNC_FILE_SOURCE_FIELDS, &[]);
    s
}

fn as_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The sink `file`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> FileSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return FileSink::default();
    };
    let mut s = FileSink::default();
    if let Some(v) = o.require(d, "path") {
        let at = o.at("path");
        if let Some(p) = d.string(v, &at) {
            if p.trim().is_empty() {
                d.error(v.off, &at, "the path is empty");
            }
            s.path = p;
        }
    }
    s.codec = codec::member(d, &mut o);
    if let Some((t, at)) = text_at(d, &mut o, "template") {
        if !t.is_empty() {
            if s.codec.is_some() {
                d.error(
                    at,
                    &o.at("template"),
                    "a template and a codec cannot both make the lines",
                );
            }
            match parse_file_template(&t) {
                Ok(parts) => s.template = parts,
                Err(e) => d.error(at, &o.at("template"), e),
            }
        }
    }
    if let Some(v) = o.take("rotate") {
        s.rotate = crate::log::rotate(d, v, &o.at("rotate"));
    }
    if let Some((tz, _)) = text_at(d, &mut o, "time_zone") {
        s.time_zone = tz;
    }
    o.finish(d, SYNC_FILE_SINK_FIELDS, &[]);
    s
}
