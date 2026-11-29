//! The BitTorrent tools (I158, fit's `assistant/tools_bittorrent.go`): they read the
//! `bittorrent.client` and `bittorrent.tracker` roles (I150–I159) through the Admin API in
//! process, as the console's BitTorrent pages do: the torrents in short, one torrent with its
//! files, peers and trackers, the tracker's totals and the client's RSS. Adding, pausing and
//! resuming torrents are propose tools ([`propose`]): steps of the conversation's proposal,
//! applied by a person after a second confirm. Nothing that may hold a secret reaches the model:
//! a torrent's magnet link (its trackers' URLs may carry a private tracker's passkey) is left out,
//! a tracker's URL keeps its scheme, host and last path element only, a web seed's loses its
//! query and user, and a user's passkey is never read.

use std::sync::OnceLock;

use akio_regex::Regex;
use akit_config::assistant::Level;
use akit_config::value::Value;

use crate::apply::query_escape;
use crate::json::compact;
use crate::registry::{Call, Kind, Tool};

pub mod propose;

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;

/// The BitTorrent tools' group.
pub const GROUP: &str = "bittorrent";

/// The bounds of `bt_torrents`' page.
const DEFAULT_TORRENTS: i64 = 50;
const MAX_TORRENTS: i64 = 200;
/// The bounds of `bt_torrent`'s files and peers.
const MAX_FILES: usize = 100;
const MAX_PEERS: usize = 50;
/// The tracker's swarms `bt_tracker_stats` lists.
const MAX_SWARMS: usize = 50;
/// The bounds of `bt_rss`' items.
const DEFAULT_RSS_ITEMS: i64 = 20;
const MAX_RSS_ITEMS: i64 = 100;

/// The members of a torrent's status in `bt_torrents`' short form, beside `ratio` and
/// `eta_seconds`.
const SHORT_KEYS: &[&str] = &[
    "id",
    "name",
    "state",
    "held",
    "error",
    "paused",
    "sequential",
    "temporary",
    "category",
    "complete",
    "progress",
    "size",
    "wanted",
    "completed",
    "download_rate",
    "upload_rate",
    "peers",
    "seeders",
    "queue_position",
];

/// The BitTorrent tools: the read tools here, and the propose tools of [`propose`].
#[must_use]
pub fn tools() -> Vec<Tool> {
    let t = |name, description, parameters, run| Tool {
        name,
        group: GROUP,
        level: Level::Read,
        description,
        parameters,
        max_bytes: 0,
        kind: Kind::Pool,
        enabled: None,
        run: Some(run),
    };
    let mut v = vec![
        t(
            "bt_torrents",
            "The BitTorrent client's torrents (bittorrent.client), in queue order: each one's ID, name, state (metadata, checking, downloading, seeding, queued, paused, stopped, error), why the role holds it (queued past max_active_downloads or max_active_seeds, disk short of space), its error, category, progress, size, bytes wanted and completed, download and upload rates (bytes a second), peers and seeders, ratio (uploaded over size, as seed_ratio counts it) and the seconds left at the present rate; filtered by state (several with commas), category (\"\" for none) and q (in the name), with the total, and the alternative rates' mode and whether they hold.",
            r#"{"type":"object","properties":{"state":{"type":"string","description":"states with commas, as downloading,queued"},"category":{"type":"string","description":"a category's name; \"\" for torrents of none; every torrent when left out"},"q":{"type":"string","description":"in the name, any case"},"offset":{"type":"integer"},"limit":{"type":"integer","description":"the most torrents, 50 when left out, at most 200"}}}"#,
            bt_torrents,
        ),
        t(
            "bt_torrent",
            "One torrent of the client whole, by its ID as bt_torrents lists it: its status (state, held, error, progress, pieces had of all, rates, totals, ratio, category, its own limits and those it goes by, queue position, sequential, directory), its files (the first 100: index, path, length, completed, priority 0 not downloaded, 1 low, 4 normal, 7 high), its peers (the first 50: address, client, direction, uTP, encryption, seed, pieces, rates, choking), its trackers by tier with their announces (last and next, error, refused, fails, interval, seeders, leechers, downloaded; -1 unknown; v2 for a hybrid's second hash), peer sources and web seeds with their state (a tracker's URL as scheme, host and last path element).",
            r#"{"type":"object","properties":{"torrent":{"type":"string","description":"the torrent's ID: 40 hex digits, or its v2 hash"}},"required":["torrent"]}"#,
            bt_torrent,
        ),
        t(
            "bt_tracker_stats",
            "The BitTorrent tracker's totals (bittorrent.tracker): torrents and peers in its store against its bounds, announces and scrapes served, refusals by reason (unregistered, passkey, access), whether it is private, the allow-list's size and the UDP address; and the swarms (the allow-list's torrents, or a public tracker's by info hash; the first 50: seeders, leechers, completed). Never a passkey.",
            r#"{"type":"object","properties":{}}"#,
            bt_tracker_stats,
        ),
        t(
            "bt_rss",
            "The BitTorrent client's RSS auto-download (bittorrent.client.rss): each feed's name, title, whether it is polled (and whether the Admin API set that), interval, last poll, its result (ok, not_modified, error) and error, next poll, items seen, torrents added and items failed since akit started; each rule's feeds, category, episodes remembered and torrents added; and the latest items seen (title, feed, outcome: added, exists, duplicate episode, unmatched, no_source, failed; the rule, the torrent's ID, the error). A feed's URL as scheme, host and last path element only.",
            r#"{"type":"object","properties":{"feed":{"type":"string","description":"only this feed's items"},"outcome":{"type":"string","description":"only items of this outcome"},"items":{"type":"integer","description":"the most items, 20 when left out, at most 100; 0 for none"}}}"#,
            bt_rss,
        ),
    ];
    v.extend(propose::tools());
    v
}

/// A query of `pairs` as Go's `url.Values.Encode` writes it: by name, each escaped.
fn encode(mut pairs: Vec<(&str, String)>) -> String {
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", query_escape(k), query_escape(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Member `k` of the object `v`.
fn member<'v>(v: &'v Value, k: &str) -> Option<&'v Value> {
    match v {
        Value::Object(ms) => ms.iter().find(|(n, _)| n == k).map(|(_, x)| x),
        _ => None,
    }
}

/// Sets member `k` of the object `v`, adding it when it has none.
fn set(v: &mut Value, k: &str, x: Value) {
    if let Value::Object(ms) = v {
        match ms.iter_mut().find(|(n, _)| n == k) {
            Some(m) => m.1 = x,
            None => ms.push((k.to_owned(), x)),
        }
    }
}

/// Takes member `k` out of the object `v`.
fn take(v: &mut Value, k: &str) -> Option<Value> {
    let Value::Object(ms) = v else { return None };
    let i = ms.iter().position(|(n, _)| n == k)?;
    Some(ms.remove(i).1)
}

/// `v`'s members by name, as Go writes a map, all the way down.
fn sorted(v: Value) -> Value {
    match v {
        Value::Object(mut ms) => {
            ms.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(ms.into_iter().map(|(k, x)| (k, sorted(x))).collect())
        }
        Value::Array(xs) => Value::Array(xs.into_iter().map(sorted).collect()),
        other => other,
    }
}

fn obj(members: Vec<(&str, Value)>) -> Value {
    Value::Object(
        members
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    )
}

fn number(n: impl std::fmt::Display) -> Value {
    Value::Number(n.to_string())
}

fn f64_of(v: &Value, k: &str) -> f64 {
    match member(v, k) {
        Some(Value::Number(n)) => n.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn str_member(v: &Value, k: &str) -> String {
    match member(v, k) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// The list `k` of `v`, empty when it has none.
fn list(v: &Value, k: &str) -> Vec<Value> {
    match member(v, k) {
        Some(Value::Array(xs)) => xs.clone(),
        _ => Vec::new(),
    }
}

/// The ID of the torrent `id` names, checked, in lower case: 40 hex digits, or a v2 hash's 64,
/// cut to 40, as the Admin API takes either.
pub(crate) fn torrent_id(id: &str) -> Result<String, String> {
    let id = id.trim().to_ascii_lowercase();
    if !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(
            "torrent is a torrent's ID, 40 hex digits (or its v2 hash, 64), as bt_torrents lists \
             them"
                .to_owned(),
        );
    }
    Ok(id.chars().take(40).collect())
}

/// Adds `ratio` and `eta_seconds` to `s`, a torrent's status: the ratio is uploaded over size, as
/// `seed_ratio` counts it, and the time left the seconds of what it wants at its present rate,
/// while it downloads.
fn derived(s: &mut Value) {
    let size = f64_of(s, "size");
    if size > 0.0 {
        let r = (f64_of(s, "uploaded") / size * 1000.0).round() / 1000.0;
        set(s, "ratio", number(r));
    }
    let left = f64_of(s, "wanted") - f64_of(s, "completed");
    let rate = f64_of(s, "download_rate");
    if str_member(s, "state") == "downloading" && left > 0.0 && rate >= 1.0 {
        set(s, "eta_seconds", number((left / rate).ceil()));
    }
}

/// Integer argument `k`, `None` when left out.
fn int_arg(c: &Call<'_>, k: &str) -> Result<Option<i64>, String> {
    match c.args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.parse::<i64>().map(Some).map_err(|_| {
            format!("the arguments are not what the tool takes: {k} is not a whole number")
        }),
        Some(_) => Err(format!(
            "the arguments are not what the tool takes: {k} is not a number"
        )),
    }
}

fn bt_torrents(c: &Call<'_>) -> Result<String, String> {
    let state = c.str("state")?;
    let category = match c.args.get("category") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            return Err(
                "the arguments are not what the tool takes: category is not a string".to_owned(),
            );
        }
    };
    let q = c.str("q")?;
    let offset = int_arg(c, "offset")?.unwrap_or(0);
    let limit = int_arg(c, "limit")?.unwrap_or(0);
    if offset < 0 {
        return Err("offset is 0 or more".to_owned());
    }
    if !(0..=MAX_TORRENTS).contains(&limit) {
        return Err(format!("limit is 1 to {MAX_TORRENTS}"));
    }
    let limit = if limit == 0 { DEFAULT_TORRENTS } else { limit };
    let mut pairs = vec![("offset", offset.to_string()), ("limit", limit.to_string())];
    if !state.is_empty() {
        pairs.push(("state", state));
    }
    if let Some(cat) = category {
        pairs.push(("category", cat));
    }
    if !q.is_empty() {
        pairs.push(("q", q));
    }
    let v =
        c.a.api_value(&format!("/bittorrent/torrents?{}", encode(pairs)))?;
    let short: Vec<Value> = list(&v, "torrents")
        .iter()
        .map(|t| {
            let mut s = Value::Object(Vec::new());
            for k in SHORT_KEYS {
                if let Some(x) = member(t, k) {
                    set(&mut s, k, x.clone());
                }
            }
            // The ratio needs uploaded, which the short form leaves out.
            set(
                &mut s,
                "uploaded",
                member(t, "uploaded").cloned().unwrap_or(Value::Null),
            );
            derived(&mut s);
            take(&mut s, "uploaded");
            s
        })
        .collect();
    let mut out = vec![
        ("torrents", Value::Array(short)),
        ("total", member(&v, "total").cloned().unwrap_or(number(0))),
        ("offset", member(&v, "offset").cloned().unwrap_or(number(0))),
    ];
    // The alternative rates, for "why is it slow": the role answers them while its client runs.
    if let Ok(alt) = c.a.api_value("/bittorrent/alt_speed") {
        out.push(("alt_speed", alt));
    }
    Ok(compact(&sorted(obj(out))))
}

fn bt_torrent(c: &Call<'_>) -> Result<String, String> {
    let id = torrent_id(&c.str("torrent")?)?;
    let base = format!("/bittorrent/torrents/{id}");
    let mut st = c.a.api_value(&base)?;
    take(&mut st, "magnet");
    derived(&mut st);
    let mut files = match take(&mut st, "files") {
        Some(Value::Array(fs)) => fs,
        _ => Vec::new(),
    };
    let mut out = vec![("status", st)];
    if files.len() > MAX_FILES {
        out.push(("files_total", number(files.len())));
        files.truncate(MAX_FILES);
    }
    out.push(("files", Value::Array(files)));
    let peers_v = c.a.api_value(&format!("{base}/peers"))?;
    let mut peers = list(&peers_v, "peers");
    if peers.len() > MAX_PEERS {
        out.push(("peers_total", number(peers.len())));
        peers.truncate(MAX_PEERS);
    }
    for p in &mut peers {
        take(p, "id");
    }
    out.push(("peers", Value::Array(peers)));
    // Each tracker's state passes as it is, but for its URL and any URL or secret of it in its
    // error or warning; a member running an earlier akit answers web seeds as bare URLs.
    let tr = c.a.api_value(&format!("{base}/trackers"))?;
    let trackers: Vec<Value> = list(&tr, "trackers")
        .into_iter()
        .map(|mut t| {
            let raw = str_member(&t, "url");
            set(&mut t, "url", Value::String(tracker_url(&raw)));
            redact_members(&mut t, &raw);
            if let Some(mut v2) = take(&mut t, "v2") {
                if matches!(v2, Value::Object(_)) {
                    redact_members(&mut v2, &raw);
                }
                set(&mut t, "v2", v2);
            }
            t
        })
        .collect();
    let seeds: Vec<Value> = list(&tr, "web_seeds")
        .into_iter()
        .filter_map(|w| match w {
            Value::String(u) => Some(Value::String(web_seed_url(&u))),
            mut ws @ Value::Object(_) => {
                let raw = str_member(&ws, "url");
                set(&mut ws, "url", Value::String(web_seed_url(&raw)));
                redact_members(&mut ws, &raw);
                Some(ws)
            }
            _ => None,
        })
        .collect();
    out.push(("trackers", Value::Array(trackers)));
    out.push(("web_seeds", Value::Array(seeds)));
    if let Some(src) = member(&tr, "sources").filter(|s| **s != Value::Null) {
        out.push(("sources", src.clone()));
    }
    Ok(compact(&sorted(obj(out))))
}

fn bt_tracker_stats(c: &Call<'_>) -> Result<String, String> {
    let stats = c.a.api_value("/bittorrent/tracker/stats")?;
    let swarms =
        c.a.api_value(&format!("/bittorrent/tracker/torrents?limit={MAX_SWARMS}"))?;
    Ok(compact(&sorted(obj(vec![
        ("stats", stats),
        ("swarms", Value::Array(list(&swarms, "torrents"))),
        (
            "swarms_total",
            member(&swarms, "total").cloned().unwrap_or(number(0)),
        ),
    ]))))
}

fn bt_rss(c: &Call<'_>) -> Result<String, String> {
    let feed = c.str("feed")?;
    let outcome = c.str("outcome")?;
    let n = int_arg(c, "items")?.unwrap_or(DEFAULT_RSS_ITEMS);
    if !(0..=MAX_RSS_ITEMS).contains(&n) {
        return Err(format!("items is 0 to {MAX_RSS_ITEMS}"));
    }
    let st = c.a.api_value("/bittorrent/rss")?;
    let configured = matches!(member(&st, "configured"), Some(Value::Bool(true)));
    let feeds: Vec<Value> = list(&st, "feeds")
        .into_iter()
        .map(|mut f| {
            let u = str_member(&f, "url");
            set(&mut f, "url", Value::String(tracker_url(&u)));
            f
        })
        .collect();
    let mut out = vec![
        ("configured", Value::Bool(configured)),
        ("feeds", Value::Array(feeds)),
        ("rules", Value::Array(list(&st, "rules"))),
    ];
    let err = str_member(&st, "error");
    if !err.is_empty() {
        out.push(("save_error", Value::String(err)));
    }
    if n > 0 && configured {
        let mut pairs = vec![("limit", n.to_string())];
        if !feed.is_empty() {
            pairs.push(("feed", feed));
        }
        if !outcome.is_empty() {
            pairs.push(("outcome", outcome));
        }
        let v =
            c.a.api_value(&format!("/bittorrent/rss/items?{}", encode(pairs)))?;
        let items: Vec<Value> = list(&v, "items")
            .into_iter()
            .map(|mut it| {
                // A link, which may hold a passkey.
                take(&mut it, "key");
                it
            })
            .collect();
        out.push(("items", Value::Array(items)));
        out.push((
            "items_total",
            member(&v, "total").cloned().unwrap_or(number(0)),
        ));
    }
    Ok(compact(&sorted(obj(out))))
}

/// A URL's parts, as Go's `url.Parse` reads an absolute one; `None` for one without a scheme.
struct Url<'a> {
    scheme: &'a str,
    user: &'a str,
    host: &'a str,
    /// The path as written, and decoded.
    raw_path: &'a str,
    path: String,
    query: &'a str,
}

impl Url<'_> {
    fn parse(raw: &str) -> Option<Url<'_>> {
        let raw = raw.split_once('#').map_or(raw, |(u, _)| u);
        let (scheme, rest) = raw.split_once(':')?;
        let mut sb = scheme.bytes();
        if !sb.next().is_some_and(|b| b.is_ascii_alphabetic())
            || !sb.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            return None;
        }
        let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (auth, raw_path) = match rest.strip_prefix("//") {
            Some(r) => r.find('/').map_or((r, ""), |i| r.split_at(i)),
            None => ("", rest),
        };
        let (user, host) = auth.rsplit_once('@').unwrap_or(("", auth));
        let path = akio_http::message::percent_decode(raw_path).unwrap_or_else(|| raw_path.into());
        Some(Url {
            scheme,
            user,
            host,
            raw_path,
            path,
            query,
        })
    }

    /// The query's values, decoded.
    fn values(&self) -> Vec<String> {
        self.query
            .split('&')
            .filter(|kv| !kv.is_empty())
            .map(|kv| {
                let v = kv.split_once('=').map_or("", |(_, v)| v).replace('+', " ");
                akio_http::message::percent_decode(&v).unwrap_or(v)
            })
            .collect()
    }
}

/// A tracker's URL as the model is shown it: its scheme, host and last path element, the
/// elements before it, where a private tracker puts its passkey, as `[redacted]`, and no query
/// or user.
pub(crate) fn tracker_url(raw: &str) -> String {
    let Some(u) = Url::parse(raw).filter(|u| !u.host.is_empty()) else {
        return "[redacted]".to_owned();
    };
    let mut out = format!("{}://{}", u.scheme, u.host);
    let path = u.path.trim_matches('/');
    if path.is_empty() {
        return out;
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() > 1 {
        out.push_str("/[redacted]");
    }
    out.push('/');
    out.push_str(parts.last().copied().unwrap_or_default());
    out
}

/// A web seed's URL without its user or query.
pub(crate) fn web_seed_url(raw: &str) -> String {
    match Url::parse(raw).filter(|u| !u.host.is_empty()) {
        Some(u) => format!("{}://{}{}", u.scheme, u.host, u.raw_path),
        None => "[redacted]".to_owned(),
    }
}

/// The URLs in an error's or a warning's text.
fn url_in_text() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"[A-Za-z][A-Za-z0-9+.-]*://[^\s"'<>]+"#).ok())
        .as_ref()
}

/// An error's or a warning's text of the tracker or web seed of URL `raw` as the model is shown
/// it: every URL in it as [`tracker_url`] gives it, and the parts of `raw` that may be secret
/// (its user, the path elements before the last, its query's values) as `[redacted]` wherever
/// they still appear.
pub(crate) fn redact_text(text: &str, raw: &str) -> String {
    let mut out = String::with_capacity(text.len());
    match url_in_text() {
        Some(re) => {
            let mut at = 0;
            for r in re.find_iter(text) {
                let (Some(before), Some(u)) = (text.get(at..r.start), text.get(r.clone())) else {
                    continue;
                };
                out.push_str(before);
                let t = u.trim_end_matches(['.', ',', ';', ':', ')', ']']);
                out.push_str(&tracker_url(t));
                out.push_str(u.get(t.len()..).unwrap_or_default());
                at = r.end;
            }
            out.push_str(text.get(at..).unwrap_or_default());
        }
        // The pattern is fixed and compiles; were it not to, the text goes whole to the
        // replacements below and the redaction of the tool's result.
        None => out.push_str(text),
    }
    let Some(u) = Url::parse(raw) else {
        return out;
    };
    let mut secrets: Vec<String> = Vec::new();
    if !u.user.is_empty() {
        secrets.push(u.user.to_owned());
    }
    let parts: Vec<&str> = u.path.trim_matches('/').split('/').collect();
    if let Some((_, before)) = parts.split_last() {
        secrets.extend(before.iter().map(|s| (*s).to_owned()));
    }
    secrets.extend(u.values());
    for s in secrets {
        // Short ones would cut ordinary words.
        if s.len() >= 6 {
            out = out.replace(&s, "[redacted]");
        }
    }
    out
}

/// Redacts the error and warning of `m`, a tracker's or a web seed's state, of URL `raw`.
fn redact_members(m: &mut Value, raw: &str) {
    for k in ["error", "warning"] {
        let s = str_member(m, k);
        if !s.is_empty() {
            set(m, k, Value::String(redact_text(&s, raw)));
        }
    }
}
