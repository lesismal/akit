//! The RSS state (I159, fit's `rss_state.go`), `data_dir/rss.json`, fit's file: for each feed
//! its ETag and Last-Modified, its last poll, the API's toggle and the items seen, the oldest
//! first, at most `history_size`; for each rule the API's toggle, the episodes it added, at
//! most [`MAX_EPISODES`], and how many torrents it added. Written as the torrents' state is, to
//! a temporary file renamed into place, after every poll that changed it and when the role
//! stops; read and written on the role's threads and the API's callers, never an I/O thread.

use std::collections::BTreeMap;
use std::path::Path;

use akit_config::value::{self, Value};

use super::RssItem;
use super::parse::{fmt_ms, rfc3339_ms};
use crate::client::state::{read_bounded, write_atomic};

/// fit's `RSSStateVersion`.
pub(crate) const STATE_VERSION: i64 = 1;
/// The file, in `data_dir`.
pub(crate) const STATE_FILE: &str = "rss.json";
/// fit's `MaxRSSStateBytes`: the most `rss.json` may be when read back.
pub(crate) const MAX_STATE_BYTES: u64 = 64 << 20;
/// fit's `MaxRSSEpisodes`: the episodes a rule remembers, the oldest forgotten first.
pub(crate) const MAX_EPISODES: usize = 10_000;

/// A feed in `rss.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct FeedDoc {
    pub(crate) etag: String,
    pub(crate) last_modified: String,
    pub(crate) enabled: Option<bool>,
    pub(crate) title: String,
    /// In milliseconds since 1970.
    pub(crate) last_poll: Option<i64>,
    pub(crate) last_result: String,
    pub(crate) last_error: String,
    pub(crate) items: Vec<RssItem>,
}

/// A rule in `rss.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RuleDoc {
    pub(crate) enabled: Option<bool>,
    pub(crate) episodes: Vec<String>,
    pub(crate) added: i64,
    /// In milliseconds since 1970.
    pub(crate) last_added: Option<i64>,
}

/// `rss.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Doc {
    pub(crate) feeds: BTreeMap<String, FeedDoc>,
    pub(crate) rules: BTreeMap<String, RuleDoc>,
}

fn string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn int(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn time(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::String(s)) => rfc3339_ms(s).filter(|t| *t > -62_135_596_800_000),
        _ => None,
    }
}

fn bool_opt(v: Option<&Value>) -> Option<bool> {
    match v {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    }
}

fn item(v: &Value) -> Option<RssItem> {
    let Value::Object(_) = v else { return None };
    Some(RssItem {
        feed: String::new(),
        key: string(v.get("key")),
        title: string(v.get("title")),
        seen: time(v.get("seen")).unwrap_or(0),
        outcome: string(v.get("outcome")),
        rule: string(v.get("rule")),
        torrent: string(v.get("torrent")),
        size: int(v.get("size")),
        source: string(v.get("source")),
        error: string(v.get("error")),
        attempts: u32::try_from(int(v.get("attempts")).max(0)).unwrap_or(u32::MAX),
    })
}

/// Reads `dir`'s `rss.json`; none is an empty state. One that does not read is moved aside, as
/// `rss.json.bad`, and an empty state begins, with the error saying so: what it remembered is
/// only which items were seen, and a torrent added again is refused as held already.
pub(crate) fn load(dir: &Path) -> (Doc, Option<String>) {
    let p = dir.join(STATE_FILE);
    let data = match read_bounded(&p, MAX_STATE_BYTES) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Doc::default(), None),
        Err(e) => return aside(&p, &e.to_string()),
    };
    match decode(&data) {
        Ok(doc) => (doc, None),
        Err(why) => aside(&p, &why),
    }
}

fn aside(p: &Path, why: &str) -> (Doc, Option<String>) {
    let mut bad = p.as_os_str().to_owned();
    bad.push(".bad");
    let bad = std::path::PathBuf::from(bad);
    let msg = match std::fs::rename(p, &bad) {
        Ok(()) => format!(
            "{} does not read, moved to {}; starting with no items seen: {why}",
            p.display(),
            bad.display()
        ),
        Err(e) => format!(
            "{} does not read ({why}), nor can it be moved aside: {e}",
            p.display()
        ),
    };
    (Doc::default(), Some(msg))
}

/// `rss.json`'s bytes read.
pub(crate) fn decode(data: &[u8]) -> Result<Doc, String> {
    let text = std::str::from_utf8(data).map_err(|_| "not UTF-8".to_owned())?;
    let v = value::parse(text).map_err(|e| {
        e.as_slice()
            .first()
            .map_or_else(|| "not JSON".to_owned(), |e| e.msg.clone())
    })?;
    let Value::Object(_) = &v else {
        return Err("not an object".to_owned());
    };
    let version = int(v.get("version"));
    if version > STATE_VERSION {
        return Err(format!("version {version}, later than {STATE_VERSION}"));
    }
    let mut doc = Doc::default();
    if let Some(Value::Object(feeds)) = v.get("feeds") {
        for (name, f) in feeds {
            let Value::Object(_) = f else { continue };
            let items = match f.get("items") {
                Some(Value::Array(a)) => a.iter().filter_map(item).collect(),
                _ => Vec::new(),
            };
            doc.feeds.insert(
                name.clone(),
                FeedDoc {
                    etag: string(f.get("etag")),
                    last_modified: string(f.get("last_modified")),
                    enabled: bool_opt(f.get("enabled")),
                    title: string(f.get("title")),
                    last_poll: time(f.get("last_poll")),
                    last_result: string(f.get("last_result")),
                    last_error: string(f.get("last_error")),
                    items,
                },
            );
        }
    }
    if let Some(Value::Object(rules)) = v.get("rules") {
        for (name, r) in rules {
            let Value::Object(_) = r else { continue };
            let mut episodes: Vec<String> = match r.get("episodes") {
                Some(Value::Array(a)) => a
                    .iter()
                    .filter_map(|e| match e {
                        Value::String(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            if episodes.len() > MAX_EPISODES {
                episodes.drain(..episodes.len().saturating_sub(MAX_EPISODES));
            }
            doc.rules.insert(
                name.clone(),
                RuleDoc {
                    enabled: bool_opt(r.get("enabled")),
                    episodes,
                    added: int(r.get("added")),
                    last_added: time(r.get("last_added")),
                },
            );
        }
    }
    Ok(doc)
}

/// An item as `rss.json` and the API write it.
fn item_value(it: &RssItem) -> Value {
    let s = |x: &str| Value::String(x.to_owned());
    let mut m = Vec::with_capacity(11);
    if !it.feed.is_empty() {
        m.push(("feed".to_owned(), s(&it.feed)));
    }
    m.push(("key".to_owned(), s(&it.key)));
    m.push(("title".to_owned(), s(&it.title)));
    m.push(("seen".to_owned(), s(&fmt_ms(it.seen))));
    m.push(("outcome".to_owned(), s(&it.outcome)));
    for (k, v) in [("rule", &it.rule), ("torrent", &it.torrent)] {
        if !v.is_empty() {
            m.push((k.to_owned(), s(v)));
        }
    }
    if it.size != 0 {
        m.push(("size".to_owned(), Value::Number(it.size.to_string())));
    }
    for (k, v) in [("source", &it.source), ("error", &it.error)] {
        if !v.is_empty() {
            m.push((k.to_owned(), s(v)));
        }
    }
    if it.attempts != 0 {
        m.push((
            "attempts".to_owned(),
            Value::Number(it.attempts.to_string()),
        ));
    }
    Value::Object(m)
}

/// The document as fit writes `rss.json`, saved at `saved` (milliseconds since 1970).
pub(crate) fn encode(doc: &Doc, saved: i64) -> String {
    let s = |x: &str| Value::String(x.to_owned());
    let mut top = vec![
        (
            "version".to_owned(),
            Value::Number(STATE_VERSION.to_string()),
        ),
        ("saved".to_owned(), s(&fmt_ms(saved))),
    ];
    if !doc.feeds.is_empty() {
        let feeds = doc
            .feeds
            .iter()
            .map(|(name, f)| {
                let mut m = Vec::new();
                for (k, v) in [("etag", &f.etag), ("last_modified", &f.last_modified)] {
                    if !v.is_empty() {
                        m.push((k.to_owned(), s(v)));
                    }
                }
                if let Some(e) = f.enabled {
                    m.push(("enabled".to_owned(), Value::Bool(e)));
                }
                if !f.title.is_empty() {
                    m.push(("title".to_owned(), s(&f.title)));
                }
                if let Some(t) = f.last_poll {
                    m.push(("last_poll".to_owned(), s(&fmt_ms(t))));
                }
                for (k, v) in [
                    ("last_result", &f.last_result),
                    ("last_error", &f.last_error),
                ] {
                    if !v.is_empty() {
                        m.push((k.to_owned(), s(v)));
                    }
                }
                if !f.items.is_empty() {
                    m.push((
                        "items".to_owned(),
                        Value::Array(f.items.iter().map(item_value).collect()),
                    ));
                }
                (name.clone(), Value::Object(m))
            })
            .collect();
        top.push(("feeds".to_owned(), Value::Object(feeds)));
    }
    if !doc.rules.is_empty() {
        let rules = doc
            .rules
            .iter()
            .map(|(name, r)| {
                let mut m = Vec::new();
                if let Some(e) = r.enabled {
                    m.push(("enabled".to_owned(), Value::Bool(e)));
                }
                if !r.episodes.is_empty() {
                    m.push((
                        "episodes".to_owned(),
                        Value::Array(r.episodes.iter().map(|e| s(e)).collect()),
                    ));
                }
                if r.added != 0 {
                    m.push(("added".to_owned(), Value::Number(r.added.to_string())));
                }
                if let Some(t) = r.last_added {
                    m.push(("last_added".to_owned(), s(&fmt_ms(t))));
                }
                (name.clone(), Value::Object(m))
            })
            .collect();
        top.push(("rules".to_owned(), Value::Object(rules)));
    }
    let mut out = Value::Object(top).to_json();
    out.push('\n');
    out
}

/// Writes `doc` as `dir`'s `rss.json`.
pub(crate) fn save(dir: &Path, doc: &Doc, saved: i64) -> Result<(), String> {
    let p = dir.join(STATE_FILE);
    write_atomic(&p, encode(doc, saved).as_bytes()).map_err(|e| e.to_string())
}
