//! The `elasticsearch` sink's params (I175, fit's I168: `sync/elasticsearch`), read with fit's
//! fields, defaults and checks. The connector itself is `akit-sync-elasticsearch`'s.
//!
//! What is left out is kept zero; the methods give fit's defaults for it. What only the
//! pipeline's load can tell (the secrets' variables set, the TLS files read, `time_zone` a zone)
//! is checked when the module loads (`akit validate` loads it), as fit's `Provision` does.

use std::time::Duration;

use super::transform::{env_name, one_of};
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::Decoder;
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{count, duration, text_at};

/// fit's `DefaultTimeout`: one request, from connecting to the end of its answer.
pub const DEFAULT_ES_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's `DefaultMaxRequestBytes`: 8 MiB.
pub const DEFAULT_ES_MAX_REQUEST_BYTES: usize = 8 << 20;

const SYNC_ES_SINK_FIELDS: &[&str] = &[
    "urls",
    "username",
    "password_env",
    "api_key_env",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "index",
    "time_zone",
    "action",
    "routing",
    "pipeline",
    "max_request_bytes",
];

/// A piece of the sink's `index` template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EsIndexPart {
    /// Text as it is.
    Text(String),
    /// `{namespace}`: the record's namespace.
    Namespace,
    /// A date of the record's commit time, in `time_zone`.
    Date(Vec<EsDate>),
}

/// A piece of an index's date, as Logstash and Beats write them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EsDate {
    /// `yyyy`: the year, at least four digits.
    Year,
    /// `yy`: the year's last two digits.
    Year2,
    /// `MM`: the month, two digits.
    Month,
    /// `dd`: the day, two digits.
    Day,
    /// `HH`: the hour, two digits.
    Hour,
    /// `.`, `-` or `_`.
    Sep(u8),
}

/// How the sink writes inserts and updates (`action`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EsAction {
    /// `index`: replaces the document of the `_id`.
    #[default]
    Index,
    /// `create`: writes it only when there is none, a 409 counted as written.
    Create,
}

/// The sink `elasticsearch`'s params (fit's `syncelastic.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElasticsearchSink {
    /// `urls` (required): the cluster's HTTP endpoints, each `http` or `https` with a host, no
    /// query, fragment or user; a trailing `/` dropped.
    pub urls: Vec<String>,
    /// `username`, for basic authentication with `password_env`.
    pub username: String,
    /// `password_env`: the variable holding `username`'s password, read when the pipeline loads.
    pub password_env: String,
    /// `api_key_env`: the variable holding an Elasticsearch API key, encoded, read when the
    /// pipeline loads; not with `username`.
    pub api_key_env: String,
    /// `ca_file`: PEM certificates the cluster's is checked against, in place of the system's.
    pub ca_file: String,
    /// `cert_file`: a client certificate (PEM), with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s private key (PEM).
    pub key_file: String,
    /// `server_name`: the name the cluster's certificate must have, and the SNI sent.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_ES_TIMEOUT`].
    pub timeout: Duration,
    /// `index`, parsed; `{namespace}` when left out.
    pub index: Vec<EsIndexPart>,
    /// `time_zone`, as written: UTC when empty, `local`, or an IANA name.
    pub time_zone: String,
    /// `action`.
    pub action: EsAction,
    /// `routing`: the field whose value routes a document; none when empty.
    pub routing: String,
    /// `pipeline`: the ingest pipeline; none when empty.
    pub pipeline: String,
    /// `max_request_bytes`: 0 for [`DEFAULT_ES_MAX_REQUEST_BYTES`].
    pub max_request_bytes: usize,
}

impl ElasticsearchSink {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_ES_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// `max_request_bytes`, or its default.
    #[must_use]
    pub fn max_request_bytes(&self) -> usize {
        if self.max_request_bytes == 0 {
            DEFAULT_ES_MAX_REQUEST_BYTES
        } else {
            self.max_request_bytes
        }
    }
}

/// Parses the sink's `index` template (fit's `parseIndex`): `{namespace}`, dates of `yyyy`,
/// `yy`, `MM`, `dd`, `HH` and the separators `.`, `-` and `_`, `{{` a brace.
///
/// # Errors
///
/// A `{` not closed, or a placeholder that names neither.
pub fn parse_es_index(t: &str) -> Result<Vec<EsIndexPart>, String> {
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
        let part = if name == "namespace" {
            EsIndexPart::Namespace
        } else {
            EsIndexPart::Date(date(name)?)
        };
        if !text.is_empty() {
            parts.push(EsIndexPart::Text(std::mem::take(&mut text)));
        }
        parts.push(part);
        i = i.saturating_add(j).saturating_add(1);
    }
    if !text.is_empty() {
        parts.push(EsIndexPart::Text(text));
    }
    Ok(parts)
}

/// A date written with `yyyy`, `yy`, `MM`, `dd`, `HH`, `.`, `-` and `_` (fit's `dateLayout`).
fn date(s: &str) -> Result<Vec<EsDate>, String> {
    const TOKENS: [(&str, EsDate); 5] = [
        ("yyyy", EsDate::Year),
        ("yy", EsDate::Year2),
        ("MM", EsDate::Month),
        ("dd", EsDate::Day),
        ("HH", EsDate::Hour),
    ];
    if s.is_empty() {
        return Err("{} names nothing".into());
    }
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(&c) = rest.as_bytes().first() {
        if matches!(c, b'.' | b'-' | b'_') {
            out.push(EsDate::Sep(c));
            rest = rest.get(1..).unwrap_or_default();
            continue;
        }
        let Some((tok, d)) = TOKENS.iter().find(|(tok, _)| rest.starts_with(tok)) else {
            return Err(format!(
                "{{{s}}} is neither {{namespace}} nor a date of yyyy, yy, MM, dd, HH, '.', '-' and '_'"
            ));
        };
        out.push(*d);
        rest = rest.get(tok.len()..).unwrap_or_default();
    }
    Ok(out)
}

/// Whether `s` is an `http` or `https` URL of a host, with no query, fragment or user (fit's
/// check of `urls`), and it without a trailing `/`.
fn base_url(s: &str) -> Option<String> {
    let (scheme, rest) = s.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    if rest.contains(['?', '#']) || rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let host = rest.split('/').next().unwrap_or_default();
    if host.is_empty() || host.contains('@') || host.starts_with(':') {
        return None;
    }
    Some(s.strip_suffix('/').unwrap_or(s).to_owned())
}

/// The sink `elasticsearch`'s params.
pub(super) fn sink(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> ElasticsearchSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return ElasticsearchSink::default();
    };
    let mut s = ElasticsearchSink::default();
    if let Some(v) = o.require(d, "urls") {
        let at = o.at("urls");
        let got = d.strings(v, &at);
        if got.is_empty() && matches!(v.kind, crate::json::Kind::Array(_)) {
            d.error(v.off, &at, "no URLs");
        }
        for (i, (uoff, u)) in got.into_iter().enumerate() {
            match base_url(&u) {
                Some(b) => s.urls.push(b),
                None => d.error(
                    uoff,
                    &join_index(&at, i),
                    format!("{u:?} is not an http or https URL of a host, with no query or user"),
                ),
            }
        }
    }
    let username = text_at(d, &mut o, "username");
    let password_env = text_at(d, &mut o, "password_env");
    let api_key_env = text_at(d, &mut o, "api_key_env");
    for (key, v) in [
        ("password_env", &password_env),
        ("api_key_env", &api_key_env),
    ] {
        if let Some((name, at)) = v {
            if !name.is_empty() && !env_name(name) {
                d.error(
                    *at,
                    &o.at(key),
                    format!("{name:?} is not an environment variable's name"),
                );
            }
        }
    }
    let (user, user_at) = username.unwrap_or((String::new(), o.off));
    let (pw, _) = password_env.unwrap_or((String::new(), o.off));
    let (key, key_at) = api_key_env.unwrap_or((String::new(), o.off));
    if !key.is_empty() && (!user.is_empty() || !pw.is_empty()) {
        d.error(
            key_at,
            &o.at("api_key_env"),
            "an API key or a username, not both",
        );
    } else if user.is_empty() != pw.is_empty() {
        d.error(
            user_at,
            &o.at("username"),
            "username and password_env go together",
        );
    }
    if user.contains([':', '\r', '\n']) {
        d.error(
            user_at,
            &o.at("username"),
            "a username has no ':' or line breaks",
        );
    }
    (s.username, s.password_env, s.api_key_env) = (user, pw, key);
    for (key, field) in [
        ("ca_file", &mut s.ca_file),
        ("cert_file", &mut s.cert_file),
        ("key_file", &mut s.key_file),
        ("server_name", &mut s.server_name),
        ("routing", &mut s.routing),
        ("pipeline", &mut s.pipeline),
        ("time_zone", &mut s.time_zone),
    ] {
        if let Some((v, _)) = text_at(d, &mut o, key) {
            *field = v;
        }
    }
    if s.cert_file.is_empty() != s.key_file.is_empty() {
        let at = o.key_off("cert_file").or(o.key_off("key_file"));
        d.error(
            at.unwrap_or(o.off),
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    if !s.time_zone.is_empty() && !crate::channels::zone_name_form(&s.time_zone) {
        let at = o.key_off("time_zone").unwrap_or(o.off);
        let tz = s.time_zone.clone();
        d.error(
            at,
            &o.at("time_zone"),
            format!("{tz:?} is not a time zone: an IANA name, as Asia/Shanghai, or Local"),
        );
    }
    s.timeout = duration(d, &mut o, "timeout");
    let index = text_at(d, &mut o, "index");
    let (tmpl, at) = match &index {
        Some((t, at)) if !t.is_empty() => (t.as_str(), *at),
        _ => ("{namespace}", o.off),
    };
    match parse_es_index(tmpl) {
        Ok(parts) => s.index = parts,
        Err(e) => d.error(at, &o.at("index"), e),
    }
    s.action = match one_of(d, &mut o, "action", &["index", "create"]) {
        Some(1) => EsAction::Create,
        _ => EsAction::Index,
    };
    s.max_request_bytes = count(d, &mut o, "max_request_bytes", i64::MAX);
    o.finish(d, SYNC_ES_SINK_FIELDS, &[]);
    s
}
