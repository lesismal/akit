//! The `embed` transform's params (fit's I221: `sync/embed`), read with fit's fields, defaults,
//! bounds and checks, and the API it calls when given no `url`: this config's `llm.proxy`'s, on
//! loopback ([`link`], when the config's files are merged), as fit's `module.Env.LLMProxy` hands
//! it. The transform is `akit-sync-embed`'s, which reads the key from its environment variable
//! and the TLS files when it loads (`akit validate` loads it), as fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::time::Duration;

use super::Transform;
use super::qdrant::{base_url, env_field};
use crate::decode::{Decoder, Obj};
use crate::json::Kind;
use crate::roles::{LlmProxyApi, bytes, count, duration, required, text_at};

/// fit's `DefaultInto`: the field the vector is set in.
pub const DEFAULT_EMBED_INTO: &str = "embedding";
/// fit's `DefaultBatchRecords`: the most texts one request carries.
pub const DEFAULT_EMBED_BATCH_RECORDS: usize = 64;
/// The most `batch_records` takes (fit's `max:"2048"`).
pub const MAX_EMBED_BATCH_RECORDS: usize = 2048;
/// fit's `DefaultMaxParallel`: the most requests a batch sends at once.
pub const DEFAULT_EMBED_MAX_PARALLEL: usize = 4;
/// The most `max_parallel` takes (fit's `max:"16"`).
pub const MAX_EMBED_MAX_PARALLEL: usize = 16;
/// fit's `DefaultMaxTextBytes`: the longest text embedded, 32 KiB.
pub const DEFAULT_EMBED_MAX_TEXT_BYTES: u64 = 32 << 10;
/// fit's `DefaultCacheBytes`: the most bytes of vectors cached, 32 MiB.
pub const DEFAULT_EMBED_CACHE_BYTES: u64 = 32 << 20;
/// fit's `DefaultTimeout`: one request, from connecting to the end of its answer.
pub const DEFAULT_EMBED_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's `DefaultAttempts`: how many times a request is sent while it fails.
pub const DEFAULT_EMBED_ATTEMPTS: usize = 3;
/// The most `attempts` takes (fit's `max:"10"`).
pub const MAX_EMBED_ATTEMPTS: usize = 10;
/// The most `dimensions` takes, and the longest vector an answer may hold: akit's bound (fit has
/// none), well past any model's (3,072 for OpenAI's text-embedding-3-large).
pub const MAX_EMBED_DIMENSIONS: usize = 65536;

/// The fields of the transform `embed`'s params.
pub(super) const SYNC_EMBED_FIELDS: &[&str] = &[
    "url",
    "model",
    "api_key_env",
    "fields",
    "separator",
    "into",
    "dimensions",
    "batch_records",
    "max_parallel",
    "max_text_bytes",
    "cache_bytes",
    "timeout",
    "attempts",
    "ca_file",
    "server_name",
];

/// `llm.proxy`'s API as the transform calls it when given no `url` (fit's `ProxyURL`): its
/// address as the config writes it and its certificate, which the transform pins.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EmbedProxy {
    /// `llm.proxy.api.address`; the transform calls it on loopback when it is a wildcard.
    pub address: String,
    /// `llm.proxy.api.cert_file`: its API is HTTPS, this certificate pinned; HTTP when empty.
    pub cert_file: String,
}

/// Where `url` is in its file, for [`link`]'s errors: not part of what the params say, so that
/// two configs differing only in layout are equal.
#[derive(Debug, Clone, Copy, Default)]
pub struct At(pub(crate) usize);

impl PartialEq for At {
    fn eq(&self, _: &At) -> bool {
        true
    }
}

impl Eq for At {}

/// The transform `embed`'s params (fit's `syncembed.Embed`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Embed {
    /// `url`: the API's base URL, to which `/embeddings` is added; this config's `llm.proxy`'s
    /// API ([`proxy`](Embed::proxy)) when empty.
    pub url: String,
    /// `model` (required).
    pub model: String,
    /// `api_key_env`: the variable holding the key, sent as `Authorization: Bearer`; none when
    /// empty.
    pub api_key_env: String,
    /// `fields` (required, at least one): the row's fields whose text is embedded.
    pub fields: Vec<String>,
    /// `separator`: what joins the fields' texts; a line break when empty.
    pub separator: String,
    /// `into`: empty for [`DEFAULT_EMBED_INTO`].
    pub into: String,
    /// `dimensions`: asked of a model that can shorten its vectors; the model's own when 0.
    pub dimensions: usize,
    /// `batch_records`: 0 for [`DEFAULT_EMBED_BATCH_RECORDS`].
    pub batch_records: usize,
    /// `max_parallel`: 0 for [`DEFAULT_EMBED_MAX_PARALLEL`].
    pub max_parallel: usize,
    /// `max_text_bytes`: 0 for [`DEFAULT_EMBED_MAX_TEXT_BYTES`].
    pub max_text_bytes: u64,
    /// `cache_bytes`: 0 for [`DEFAULT_EMBED_CACHE_BYTES`].
    pub cache_bytes: u64,
    /// `timeout`: zero for [`DEFAULT_EMBED_TIMEOUT`].
    pub timeout: Duration,
    /// `attempts`: 0 for [`DEFAULT_EMBED_ATTEMPTS`].
    pub attempts: usize,
    /// `ca_file`: PEM certificates the API's is checked against, in place of the system's.
    pub ca_file: String,
    /// `server_name`: the name the API's certificate must have, and the SNI sent.
    pub server_name: String,
    /// The API of this config's `llm.proxy`, which the transform calls when `url` is empty; set
    /// when the config's files are merged ([`link`]), `None` with a `url`.
    pub proxy: Option<EmbedProxy>,
    /// Where `url` (or the params) is, for [`link`]'s error.
    pub at: At,
}

impl Embed {
    /// `separator`, or a line break.
    #[must_use]
    pub fn separator(&self) -> &str {
        if self.separator.is_empty() {
            "\n"
        } else {
            &self.separator
        }
    }

    /// `into`, or its default.
    #[must_use]
    pub fn into_field(&self) -> &str {
        if self.into.is_empty() {
            DEFAULT_EMBED_INTO
        } else {
            &self.into
        }
    }

    /// `batch_records`, or its default.
    #[must_use]
    pub fn batch_records(&self) -> usize {
        or(self.batch_records, DEFAULT_EMBED_BATCH_RECORDS)
    }

    /// `max_parallel`, or its default.
    #[must_use]
    pub fn max_parallel(&self) -> usize {
        or(self.max_parallel, DEFAULT_EMBED_MAX_PARALLEL)
    }

    /// `max_text_bytes`, or its default.
    #[must_use]
    pub fn max_text_bytes(&self) -> u64 {
        if self.max_text_bytes == 0 {
            DEFAULT_EMBED_MAX_TEXT_BYTES
        } else {
            self.max_text_bytes
        }
    }

    /// `cache_bytes`, or its default.
    #[must_use]
    pub fn cache_bytes(&self) -> u64 {
        if self.cache_bytes == 0 {
            DEFAULT_EMBED_CACHE_BYTES
        } else {
            self.cache_bytes
        }
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_EMBED_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// `attempts`, or its default.
    #[must_use]
    pub fn attempts(&self) -> usize {
        or(self.attempts, DEFAULT_EMBED_ATTEMPTS)
    }
}

fn or(n: usize, default: usize) -> usize {
    if n == 0 { default } else { n }
}

/// Reads the transform `embed`'s params of `o`.
pub(super) fn read(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Embed {
    let mut e = Embed {
        at: At(o.off),
        ..Embed::default()
    };
    if let Some((u, at)) = text_at(d, o, "url") {
        e.at = At(at);
        if !u.is_empty() {
            match base_url(&u) {
                Some(b) => e.url = b,
                None => d.error(
                    at,
                    &o.at("url"),
                    format!(
                        "{u:?} is not an http or https URL of a host, with no query, fragment or user"
                    ),
                ),
            }
        }
    }
    e.model = required(d, o, "model").0;
    e.api_key_env = env_field(d, o, "api_key_env");
    let at = o.at("fields");
    if let Some(v) = o.require(d, "fields") {
        let got = d.strings(v, &at);
        if got.is_empty() && matches!(v.kind, Kind::Array(_)) {
            d.error(v.off, &at, "no fields");
        }
        e.fields = got.into_iter().map(|(_, s)| s).collect();
    }
    for (key, field) in [
        ("separator", &mut e.separator),
        ("into", &mut e.into),
        ("ca_file", &mut e.ca_file),
        ("server_name", &mut e.server_name),
    ] {
        if let Some((v, _)) = text_at(d, o, key) {
            *field = v;
        }
    }
    e.dimensions = count(d, o, "dimensions", MAX_EMBED_DIMENSIONS as i64);
    e.batch_records = count(d, o, "batch_records", MAX_EMBED_BATCH_RECORDS as i64);
    e.max_parallel = count(d, o, "max_parallel", MAX_EMBED_MAX_PARALLEL as i64);
    e.max_text_bytes = bytes(d, o, "max_text_bytes");
    e.cache_bytes = bytes(d, o, "cache_bytes");
    e.timeout = duration(d, o, "timeout");
    e.attempts = count(d, o, "attempts", MAX_EMBED_ATTEMPTS as i64);
    e
}

/// What the API's address must be for the transform to call it on loopback: a port, and a
/// host or a wildcard.
fn proxy_problem(api: &LlmProxyApi) -> Option<String> {
    let Some((_, port)) = api.address.rsplit_once(':') else {
        return Some(format!("llm.proxy's api: {:?} has no port", api.address));
    };
    match port.parse::<u16>() {
        Ok(0) => Some(
            "llm.proxy's api listens on port 0, which embed cannot know: give the api a port, or embed a url"
                .to_owned(),
        ),
        Ok(_) => None,
        Err(_) => Some(format!("llm.proxy's api: {:?} has no port", api.address)),
    }
}

/// Hands each `embed` transform of `pipelines` given no `url` this config's `llm.proxy`'s API,
/// `api`, refusing one when the config runs none (fit's `Provision`: "no url, and this config
/// runs no llm.proxy with an api to call"); the errors go to `d`, at each one's path.
pub(crate) fn link(
    d: Option<&mut Decoder<'_>>,
    pipelines: &mut [super::Pipeline],
    api: Option<&LlmProxyApi>,
) {
    let mut errs: Vec<(usize, String, String)> = Vec::new();
    for (i, p) in pipelines.iter_mut().enumerate() {
        for (j, t) in p.transforms.iter_mut().enumerate() {
            let Transform::Embed(e) = t else { continue };
            if !e.url.is_empty() {
                continue;
            }
            let path = format!("sync.pipelines[{i}].transforms[{j}].params.url");
            match api {
                None => errs.push((
                    e.at.0,
                    path,
                    "no url, and this config runs no llm.proxy with an api to call".to_owned(),
                )),
                Some(a) => match proxy_problem(a) {
                    Some(why) => errs.push((e.at.0, path, why)),
                    None => {
                        e.proxy = Some(EmbedProxy {
                            address: a.address.clone(),
                            cert_file: a.cert_file.clone(),
                        });
                    }
                },
            }
        }
    }
    if let Some(d) = d {
        for (off, path, msg) in errs {
            d.error(off, &path, msg);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn conf(params: &str, llm: &str) -> Result<crate::model::Config, String> {
        crate::from_json(
            &format!(
                r#"{{{llm}"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "transforms": [{{"module": "embed", "params": {params}}}], "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#
            ),
            None,
        )
        .map_err(|e| e.to_string())
    }

    fn embed(params: &str, llm: &str) -> Embed {
        let c = conf(params, llm).unwrap();
        let s = c.sync.unwrap();
        let Transform::Embed(e) = &s.pipelines[0].transforms[0] else {
            panic!("{:?}", s.pipelines[0].transforms[0])
        };
        e.clone()
    }

    const PROXY: &str = r#""llm": {"proxy": {"id": "proxy-0000000000000001", "name": "p", "peers": [{"address": "127.0.0.1:1", "password": "x", "role": "hub"}], "api": {"address": "0.0.0.0:8080", "cert_file": "c.pem", "key_file": "k.pem"}}}, "#;

    #[test]
    fn params() {
        let e = embed(
            r#"{"url": "https://api.openai.com/v1/", "model": "m", "api_key_env": "K", "fields": ["title", "body"], "separator": " | ", "into": "v", "dimensions": 2, "batch_records": 2, "max_parallel": 3, "max_text_bytes": 10, "cache_bytes": 100, "timeout": "5s", "attempts": 2, "ca_file": "ca.pem", "server_name": "s"}"#,
            "",
        );
        assert_eq!(e.url, "https://api.openai.com/v1");
        assert_eq!((e.model.as_str(), e.api_key_env.as_str()), ("m", "K"));
        assert_eq!(e.fields, ["title", "body"]);
        assert_eq!((e.separator(), e.into_field()), (" | ", "v"));
        assert_eq!(
            (
                e.dimensions,
                e.batch_records(),
                e.max_parallel(),
                e.attempts()
            ),
            (2, 2, 3, 2)
        );
        assert_eq!((e.max_text_bytes(), e.cache_bytes()), (10, 100));
        assert_eq!(e.timeout(), Duration::from_secs(5));
        assert_eq!(
            (e.ca_file.as_str(), e.server_name.as_str()),
            ("ca.pem", "s")
        );
        assert_eq!(e.proxy, None);
        let d = embed(r#"{"url": "http://x", "model": "m", "fields": ["t"]}"#, "");
        assert_eq!((d.separator(), d.into_field()), ("\n", DEFAULT_EMBED_INTO));
        assert_eq!(
            (d.batch_records(), d.max_parallel(), d.attempts()),
            (
                DEFAULT_EMBED_BATCH_RECORDS,
                DEFAULT_EMBED_MAX_PARALLEL,
                DEFAULT_EMBED_ATTEMPTS
            )
        );
        assert_eq!(
            (d.max_text_bytes(), d.cache_bytes(), d.timeout()),
            (
                DEFAULT_EMBED_MAX_TEXT_BYTES,
                DEFAULT_EMBED_CACHE_BYTES,
                DEFAULT_EMBED_TIMEOUT
            )
        );
    }

    /// fit's TestLLMProxy, the part the config decides: no url calls llm.proxy's API, refused
    /// without one.
    #[test]
    fn llm_proxy() {
        let e = embed(r#"{"model": "m", "fields": ["t"]}"#, PROXY);
        assert_eq!(
            e.proxy,
            Some(EmbedProxy {
                address: "0.0.0.0:8080".into(),
                cert_file: "c.pem".into()
            })
        );
        // A url of its own: llm.proxy is not called.
        let e = embed(
            r#"{"url": "http://x", "model": "m", "fields": ["t"]}"#,
            PROXY,
        );
        assert_eq!(e.proxy, None);
        let err = conf(r#"{"model": "m", "fields": ["t"]}"#, "").unwrap_err();
        assert!(
            err.contains("transforms[0].params.url") && err.contains("no llm.proxy"),
            "{err}"
        );
        let zero = PROXY.replace("0.0.0.0:8080", "127.0.0.1:0");
        let err = conf(r#"{"model": "m", "fields": ["t"]}"#, &zero).unwrap_err();
        assert!(err.contains("port 0"), "{err}");
        // Equal configs whatever their layout.
        let a = conf(r#"{"url": "http://x", "model": "m", "fields": ["t"]}"#, "").unwrap();
        let b = conf(
            r#"{"model": "m",    "url": "http://x", "fields": ["t"]}"#,
            "",
        )
        .unwrap();
        assert_eq!(a.sync, b.sync);
    }

    /// fit's TestProvisionErrors, the checks that need no environment.
    #[test]
    fn refused() {
        for (p, want) in [
            (
                r#"{"url": "http://x", "model": "m", "fields": []}"#,
                "no fields",
            ),
            (r#"{"url": "http://x", "model": "m"}"#, "fields"),
            (r#"{"url": "http://x", "fields": ["t"]}"#, "model"),
            (
                r#"{"url": "ftp://x", "model": "m", "fields": ["t"]}"#,
                "not an http",
            ),
            (
                r#"{"url": "http://x", "model": "m", "fields": ["t"], "api_key_env": "1x"}"#,
                "environment variable",
            ),
            (
                r#"{"url": "http://x", "model": "m", "fields": ["t"], "batch_records": 2049}"#,
                "batch_records",
            ),
            (
                r#"{"url": "http://x", "model": "m", "fields": ["t"], "max_parallel": 17}"#,
                "max_parallel",
            ),
            (
                r#"{"url": "http://x", "model": "m", "fields": ["t"], "attempts": 11}"#,
                "attempts",
            ),
            (
                r#"{"url": "http://x", "model": "m", "fields": ["t"], "dimensions": -1}"#,
                "dimensions",
            ),
            (
                r#"{"url": "http://x", "model": "m", "fields": ["t"], "nope": 1}"#,
                "nope",
            ),
        ] {
            let e = conf(p, "").unwrap_err();
            assert!(e.contains(want), "{p}: {e}");
        }
    }
}
