//! `bittorrent.client.rss` (I159, fit's `config/bittorrent_rss.go`): the client's RSS
//! auto-download, feeds polled on their intervals and rules that add the torrents of the items
//! they pick, with fit's fields, defaults, bounds and checks.

use std::time::Duration;

use akio_regex::{Regex, RegexBuilder};

use crate::decode::Decoder;
use crate::error::join_field;
use crate::json::Node;
use crate::roles::{bool_opt, boolean, bytes, count, duration, list, text_at};

/// fit's `MaxBTRSSFeeds`: the most feeds.
pub const MAX_BT_RSS_FEEDS: usize = 100;
/// fit's `MaxBTRSSRules`: the most rules.
pub const MAX_BT_RSS_RULES: usize = 200;
/// fit's `DefaultBTRSSInterval`: a feed's interval when left out.
pub const DEFAULT_BT_RSS_INTERVAL: Duration = Duration::from_secs(15 * 60);
/// fit's `MinBTRSSInterval`: the least a feed's interval may be.
pub const MIN_BT_RSS_INTERVAL: Duration = Duration::from_secs(60);
/// fit's `DefaultBTRSSMaxItems`: a feed's `max_items` when left out.
pub const DEFAULT_BT_RSS_MAX_ITEMS: usize = 200;
/// fit's `MaxBTRSSMaxItems`: the most `max_items` may be.
pub const MAX_BT_RSS_MAX_ITEMS: usize = 1000;
/// fit's `DefaultBTRSSHistory`: `history_size` when left out.
pub const DEFAULT_BT_RSS_HISTORY: usize = 1000;
/// fit's `MaxBTRSSHistory`: the most `history_size` may be.
pub const MAX_BT_RSS_HISTORY: usize = 10_000;
/// fit's `DefaultBTRSSMaxFeedBytes`: `max_feed_bytes` when left out.
pub const DEFAULT_BT_RSS_MAX_FEED_BYTES: u64 = 4 << 20;
/// fit's `MaxBTRSSMaxFeedBytes`: the most `max_feed_bytes` may be.
pub const MAX_BT_RSS_MAX_FEED_BYTES: u64 = 32 << 20;
/// fit's `DefaultBTRSSTimeout`: a feed's download in all, when `timeout` is left out.
pub const DEFAULT_BT_RSS_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's `DefaultBTRSSMaxPerPoll`: a rule's `max_per_poll` when left out.
pub const DEFAULT_BT_RSS_MAX_PER_POLL: usize = 5;
/// fit's `MaxBTRSSMaxPerPoll`: the most `max_per_poll` may be.
pub const MAX_BT_RSS_MAX_PER_POLL: usize = 100;
/// fit's `MaxBTRSSPatterns`: the most patterns of a rule's `patterns`, and of its `exclude`.
pub const MAX_BT_RSS_PATTERNS: usize = 32;
/// fit's `MaxBTRSSPatternBytes`: the longest pattern.
pub const MAX_BT_RSS_PATTERN_BYTES: usize = 512;
/// fit's `MaxBTRSSHeaders`: a feed's `headers` and `headers_env` together.
pub const MAX_BT_RSS_HEADERS: usize = 16;
/// The longest feed URL, fit's 8 KiB.
pub const MAX_BT_RSS_URL_BYTES: usize = 8 << 10;

/// `bittorrent.client.rss`: feeds polled on their intervals and rules that add the torrents of
/// their items.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BitTorrentRss {
    /// `feeds`: the feeds polled, at most [`MAX_BT_RSS_FEEDS`].
    pub feeds: Vec<BitTorrentRssFeed>,
    /// `rules`: tried in order, at most [`MAX_BT_RSS_RULES`].
    pub rules: Vec<BitTorrentRssRule>,
    /// `history_size`: [`DEFAULT_BT_RSS_HISTORY`] when left out or 0.
    pub history_size: usize,
    /// `max_feed_bytes`: [`DEFAULT_BT_RSS_MAX_FEED_BYTES`] when left out or 0.
    pub max_feed_bytes: u64,
    /// `timeout`: [`DEFAULT_BT_RSS_TIMEOUT`] when left out or 0.
    pub timeout: Duration,
}

/// `bittorrent.client.rss.feeds[]`: a feed the client polls.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BitTorrentRssFeed {
    /// `name`: letters, digits, `_`, `.` and `-`. Required.
    pub name: String,
    /// `url`: http or https. Required.
    pub url: String,
    /// `interval`: [`DEFAULT_BT_RSS_INTERVAL`] when left out or 0, at least
    /// [`MIN_BT_RSS_INTERVAL`].
    pub interval: Duration,
    /// `enabled`: on when left out ([`BitTorrentRssFeed::on`]).
    pub enabled: Option<bool>,
    /// `max_items`: [`DEFAULT_BT_RSS_MAX_ITEMS`] when left out or 0.
    pub max_items: usize,
    /// `headers`: sent with the feed's requests, in the order written.
    pub headers: Vec<(String, String)>,
    /// `headers_env`: headers whose values are read from environment variables at each poll,
    /// by the header's name.
    pub headers_env: Vec<(String, String)>,
}

/// `bittorrent.client.rss.rules[]`: a rule that adds the torrents of some items.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BitTorrentRssRule {
    /// `name`: letters, digits, `_`, `.` and `-`. Required.
    pub name: String,
    /// `feeds`: the feeds it looks at, by name; every feed when empty.
    pub feeds: Vec<String>,
    /// `patterns`: an item's title matches one of them ([`title_pattern`]); every title when
    /// empty.
    pub patterns: Vec<String>,
    /// `exclude`: titles left out, as `patterns` writes them.
    pub exclude: Vec<String>,
    /// `category`: one of the client's categories; none when empty.
    pub category: String,
    /// `paused`: the torrents added paused.
    pub paused: bool,
    /// `min_size`: the least size of an item's content; no bound when 0.
    pub min_size: u64,
    /// `max_size`: the most; no bound when 0.
    pub max_size: u64,
    /// `episodes`: each episode of a show once.
    pub episodes: bool,
    /// `max_per_poll`: [`DEFAULT_BT_RSS_MAX_PER_POLL`] when left out or 0.
    pub max_per_poll: usize,
    /// `enabled`: on when left out ([`BitTorrentRssRule::on`]).
    pub enabled: Option<bool>,
}

impl BitTorrentRss {
    /// `history_size`, or its default.
    #[must_use]
    pub fn history(&self) -> usize {
        if self.history_size == 0 {
            DEFAULT_BT_RSS_HISTORY
        } else {
            self.history_size
        }
    }

    /// `max_feed_bytes`, or its default.
    #[must_use]
    pub fn feed_bytes(&self) -> u64 {
        if self.max_feed_bytes == 0 {
            DEFAULT_BT_RSS_MAX_FEED_BYTES
        } else {
            self.max_feed_bytes
        }
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn fetch_timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_BT_RSS_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// The feed named `name`.
    #[must_use]
    pub fn feed(&self, name: &str) -> Option<&BitTorrentRssFeed> {
        self.feeds.iter().find(|f| f.name == name)
    }
}

impl BitTorrentRssFeed {
    /// Whether the config polls it.
    #[must_use]
    pub fn on(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    /// `interval`, or its default.
    #[must_use]
    pub fn every(&self) -> Duration {
        if self.interval.is_zero() {
            DEFAULT_BT_RSS_INTERVAL
        } else {
            self.interval
        }
    }

    /// `max_items`, or its default.
    #[must_use]
    pub fn items(&self) -> usize {
        if self.max_items == 0 {
            DEFAULT_BT_RSS_MAX_ITEMS
        } else {
            self.max_items
        }
    }
}

impl BitTorrentRssRule {
    /// Whether the config uses it.
    #[must_use]
    pub fn on(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    /// `max_per_poll`, or its default.
    #[must_use]
    pub fn per_poll(&self) -> usize {
        if self.max_per_poll == 0 {
            DEFAULT_BT_RSS_MAX_PER_POLL
        } else {
            self.max_per_poll
        }
    }
}

/// Compiles a pattern of a rule's `patterns` or `exclude`, fit's `TitlePattern`: a glob
/// matching the whole title, `*` any run and `?` one character, the rest literal; or, after
/// `re:`, a regular expression found anywhere in it (Go's syntax as akio-regex reads it, its
/// classes ASCII as Go's); both in any case.
///
/// # Errors
///
/// Why the regular expression does not compile.
pub fn title_pattern(p: &str) -> Result<Regex, String> {
    let src = match p.strip_prefix("re:") {
        Some(re) => format!("(?i){re}"),
        None => {
            let mut b = String::from("(?is)^");
            for c in p.chars() {
                match c {
                    '*' => b.push_str(".*"),
                    '?' => b.push('.'),
                    // Go's QuoteMeta.
                    '\\' | '.' | '+' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$' => {
                        b.push('\\');
                        b.push(c);
                    }
                    c => b.push(c),
                }
            }
            b.push('$');
            b
        }
    };
    RegexBuilder::new(&src)
        .ascii_classes(true)
        .build()
        .map_err(|e| e.to_string())
}

/// An http or https URL's parts, as Go's `url.Parse` splits it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpUrl<'a> {
    /// `http` or `https`, in lower case.
    pub scheme: &'static str,
    /// The user and password before `@`, if any.
    pub user: Option<&'a str>,
    /// The host and its port, as written.
    pub host: &'a str,
    /// The path, escaped as written.
    pub path: &'a str,
    /// The query after `?`, if any.
    pub query: Option<&'a str>,
    /// The fragment after `#`, if any.
    pub fragment: Option<&'a str>,
}

impl HttpUrl<'_> {
    /// The URL without its user, query and fragment, where a passkey may be (fit's `plainURL`).
    #[must_use]
    pub fn plain(&self) -> String {
        format!("{}://{}{}", self.scheme, self.host, self.path)
    }
}

/// Whether every `%` of `s` begins an escape of two hex digits.
fn escapes_ok(s: &str) -> bool {
    let b = s.as_bytes();
    b.iter().enumerate().all(|(i, &c)| {
        c != b'%'
            || (b.get(i.wrapping_add(1)).is_some_and(u8::is_ascii_hexdigit)
                && b.get(i.wrapping_add(2)).is_some_and(u8::is_ascii_hexdigit))
    })
}

/// `s` as an http or https URL with a host, as Go's `url.Parse` reads one: no control
/// characters, a valid port and escapes; `None` for anything else.
#[must_use]
pub fn parse_http_url(s: &str) -> Option<HttpUrl<'_>> {
    if s.bytes().any(|c| c < b' ' || c == 0x7f) {
        return None;
    }
    let (scheme, rest) = s.split_once(':')?;
    let scheme = if scheme.eq_ignore_ascii_case("http") {
        "http"
    } else if scheme.eq_ignore_ascii_case("https") {
        "https"
    } else {
        return None;
    };
    let rest = rest.strip_prefix("//")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (user, host) = match authority.rfind('@') {
        Some(i) => (authority.get(..i), authority.get(i.wrapping_add(1)..)?),
        None => (None, authority),
    };
    let port = if let Some(h) = host.strip_prefix('[') {
        let (inside, after) = h.split_once(']')?;
        if inside.is_empty() {
            return None;
        }
        if after.is_empty() {
            None
        } else {
            Some(after.strip_prefix(':')?)
        }
    } else {
        match host.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => {
                if h.is_empty() {
                    return None;
                }
                Some(p)
            }
            Some(_) => return None,
            None => None,
        }
    };
    if host.is_empty() || port.is_some_and(|p| !p.bytes().all(|c| c.is_ascii_digit())) {
        return None;
    }
    if !escapes_ok(host) || user.is_some_and(|u| !escapes_ok(u)) {
        return None;
    }
    let (before_frag, fragment) = match tail.split_once('#') {
        Some((a, f)) => (a, Some(f)),
        None => (tail, None),
    };
    let (path, query) = match before_frag.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (before_frag, None),
    };
    if !escapes_ok(path) || fragment.is_some_and(|f| !escapes_ok(f)) {
        return None;
    }
    Some(HttpUrl {
        scheme,
        user,
        host,
        path,
        query,
        fragment,
    })
}

const BT_RSS_FIELDS: &[&str] = &[
    "feeds",
    "rules",
    "history_size",
    "max_feed_bytes",
    "timeout",
];
const BT_RSS_FEED_FIELDS: &[&str] = &[
    "name",
    "url",
    "interval",
    "enabled",
    "max_items",
    "headers",
    "headers_env",
];
const BT_RSS_RULE_FIELDS: &[&str] = &[
    "name",
    "feeds",
    "patterns",
    "exclude",
    "category",
    "paused",
    "min_size",
    "max_size",
    "episodes",
    "max_per_poll",
    "enabled",
];

/// Whether `name`, in lower case, is a header a feed may not set: the request's own (fit's
/// `rssHeadersRefused`).
fn refused_header(name: &str) -> bool {
    matches!(
        name,
        "host"
            | "content-length"
            | "transfer-encoding"
            | "connection"
            | "te"
            | "upgrade"
            | "if-none-match"
            | "if-modified-since"
    )
}

/// Decodes `rss`, its rules' categories checked against `categories`.
pub(crate) fn rss(
    d: &mut Decoder<'_>,
    n: &Node,
    path: &str,
    categories: &[String],
) -> Option<BitTorrentRss> {
    let mut o = d.object(n, path)?;
    let mut s = BitTorrentRss::default();
    // max_items is checked against history_size only when it read well, as fit's.
    let mut history_ok = true;
    if let Some(v) = o.take("history_size") {
        match d.int(v, &o.at("history_size"), 0, MAX_BT_RSS_HISTORY as i64) {
            Some(x) => s.history_size = usize::try_from(x).unwrap_or(0),
            None => history_ok = false,
        }
    }
    if let Some(v) = o.take("max_feed_bytes") {
        if let Some(x) = d.int(
            v,
            &o.at("max_feed_bytes"),
            0,
            MAX_BT_RSS_MAX_FEED_BYTES as i64,
        ) {
            s.max_feed_bytes = u64::try_from(x).unwrap_or(0);
        }
    }
    s.timeout = duration(d, &mut o, "timeout");
    let feeds = list(d, &mut o, "feeds", feed);
    if feeds.len() > MAX_BT_RSS_FEEDS {
        d.error(
            o.key_off("feeds").unwrap_or(o.off),
            &o.at("feeds"),
            format!("{} feeds, more than {MAX_BT_RSS_FEEDS}", feeds.len()),
        );
    }
    for (i, ((f, items_ok), off, p)) in feeds.iter().enumerate() {
        if feeds.iter().take(i).any(|((o, _), _, _)| o.name == f.name) {
            d.error(
                *off,
                &join_field(p, "name"),
                format!("another feed is already named {:?}", f.name),
            );
        }
        if *items_ok && history_ok && f.items() > s.history() {
            d.error(
                *off,
                &join_field(p, "max_items"),
                format!(
                    "max_items ({}) is more than history_size ({}): items read would be forgotten \
                     as seen at once",
                    f.items(),
                    s.history()
                ),
            );
        }
    }
    s.feeds = feeds.into_iter().map(|((f, _), _, _)| f).collect();
    let rules = list(d, &mut o, "rules", rule);
    if rules.len() > MAX_BT_RSS_RULES {
        d.error(
            o.key_off("rules").unwrap_or(o.off),
            &o.at("rules"),
            format!("{} rules, more than {MAX_BT_RSS_RULES}", rules.len()),
        );
    }
    for (i, ((r, feed_offs, cat_off), off, p)) in rules.iter().enumerate() {
        if rules
            .iter()
            .take(i)
            .any(|((o, _, _), _, _)| o.name == r.name)
        {
            d.error(
                *off,
                &join_field(p, "name"),
                format!("another rule is already named {:?}", r.name),
            );
        }
        for (j, (name, foff)) in r.feeds.iter().zip(feed_offs).enumerate() {
            if s.feed(name).is_none() {
                d.error(
                    *foff,
                    &crate::error::join_index(&join_field(p, "feeds"), j),
                    format!("no feed is named {name:?}"),
                );
            }
        }
        if !r.category.is_empty() && !categories.contains(&r.category) {
            d.error(
                *cat_off,
                &join_field(p, "category"),
                format!("no category is named {:?}", r.category),
            );
        }
    }
    s.rules = rules.into_iter().map(|((r, _, _), _, _)| r).collect();
    o.finish(d, BT_RSS_FIELDS, &[]);
    Some(s)
}

/// A feed, and whether its `max_items` read well.
fn feed(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<(BitTorrentRssFeed, bool)> {
    let mut o = d.object(n, path)?;
    let mut f = BitTorrentRssFeed::default();
    if let Some(v) = o.require(d, "name") {
        if let Some(s) = d.string(v, &o.at("name")) {
            if !crate::model::valid_name(&s) {
                d.error(v.off, &o.at("name"), crate::model::bad_name(&s));
            }
            f.name = s;
        }
    }
    if let Some(v) = o.require(d, "url") {
        if let Some(s) = d.string(v, &o.at("url")) {
            if parse_http_url(&s).is_none() || s.len() > MAX_BT_RSS_URL_BYTES {
                d.error(
                    v.off,
                    &o.at("url"),
                    format!("{s:?} is not an http or https URL of at most 8 KiB"),
                );
            }
            f.url = s;
        }
    }
    if let Some(v) = o.take("interval") {
        if let Some(i) = d.duration(v, &o.at("interval")) {
            if !i.is_zero() && i < MIN_BT_RSS_INTERVAL {
                d.error(v.off, &o.at("interval"), "interval is at least 1m0s");
            }
            f.interval = i;
        }
    }
    f.enabled = bool_opt(d, &mut o, "enabled");
    let items_ok = match o.take("max_items") {
        Some(v) => match d.int(v, &o.at("max_items"), 0, MAX_BT_RSS_MAX_ITEMS as i64) {
            Some(x) => {
                f.max_items = usize::try_from(x).unwrap_or(0);
                true
            }
            None => false,
        },
        None => true,
    };
    let mut total = 0usize;
    for key in ["headers", "headers_env"] {
        let Some(v) = o.take(key) else { continue };
        let p = o.at(key);
        let hs = d.string_map(v, &p);
        total = total.saturating_add(hs.len());
        for (off, k, val) in hs {
            let at = join_field(&p, &k);
            if !crate::model::is_token(&k) {
                d.error(off, &at, format!("{k:?} is not a header's name"));
            } else if refused_header(&k.to_ascii_lowercase()) {
                d.error(off, &at, format!("{k} is the request's own"));
            } else if key == "headers_env" && !crate::assistant::env_name(&val) {
                d.error(
                    off,
                    &at,
                    format!("{val:?} is not an environment variable's name"),
                );
            } else if val.chars().any(|c| (c < ' ' && c != '\t') || c == '\u{7f}') {
                d.error(off, &at, "the value holds a control character");
            }
            if key == "headers_env" && f.headers.iter().any(|(h, _)| *h == k) {
                d.error(off, &at, format!("{k} is in headers too"));
            }
            if key == "headers" {
                f.headers.push((k, val));
            } else {
                f.headers_env.push((k, val));
            }
        }
    }
    if total > MAX_BT_RSS_HEADERS {
        d.error(
            o.key_off("headers")
                .or_else(|| o.key_off("headers_env"))
                .unwrap_or(o.off),
            &o.at("headers"),
            format!("{total} headers, more than {MAX_BT_RSS_HEADERS}"),
        );
    }
    o.finish(d, BT_RSS_FEED_FIELDS, &[]);
    Some((f, items_ok))
}

/// A rule, where each of its feeds is written, and where its category is.
fn rule(
    d: &mut Decoder<'_>,
    n: &Node,
    path: &str,
) -> Option<(BitTorrentRssRule, Vec<usize>, usize)> {
    let mut o = d.object(n, path)?;
    let mut r = BitTorrentRssRule::default();
    if let Some(v) = o.require(d, "name") {
        if let Some(s) = d.string(v, &o.at("name")) {
            if !crate::model::valid_name(&s) {
                d.error(v.off, &o.at("name"), crate::model::bad_name(&s));
            }
            r.name = s;
        }
    }
    let feeds = o
        .take("feeds")
        .map(|v| d.strings(v, &o.at("feeds")))
        .unwrap_or_default();
    let feed_offs = feeds.iter().map(|(off, _)| *off).collect();
    r.feeds = feeds.into_iter().map(|(_, s)| s).collect();
    for key in ["patterns", "exclude"] {
        let Some(v) = o.take(key) else { continue };
        let p = o.at(key);
        let pats = d.strings(v, &p);
        if pats.len() > MAX_BT_RSS_PATTERNS {
            d.error(
                v.off,
                &p,
                format!("{} patterns, more than {MAX_BT_RSS_PATTERNS}", pats.len()),
            );
        }
        for (j, (off, s)) in pats.iter().enumerate() {
            let at = crate::error::join_index(&p, j);
            if s.is_empty() || s.len() > MAX_BT_RSS_PATTERN_BYTES {
                d.error(
                    *off,
                    &at,
                    format!("a pattern is 1 to {MAX_BT_RSS_PATTERN_BYTES} bytes"),
                );
            } else if let Err(e) = title_pattern(s) {
                d.error(*off, &at, format!("{s:?} is not a pattern: {e}"));
            }
        }
        let pats = pats.into_iter().map(|(_, s)| s).collect();
        if key == "patterns" {
            r.patterns = pats;
        } else {
            r.exclude = pats;
        }
    }
    let cat_off = match text_at(d, &mut o, "category") {
        Some((c, off)) => {
            r.category = c;
            off
        }
        None => o.off,
    };
    r.paused = boolean(d, &mut o, "paused");
    r.min_size = bytes(d, &mut o, "min_size");
    r.max_size = bytes(d, &mut o, "max_size");
    if r.max_size > 0 && r.min_size > r.max_size {
        d.error(
            o.key_off("min_size").unwrap_or(o.off),
            &o.at("min_size"),
            "min_size is more than max_size",
        );
    }
    r.episodes = boolean(d, &mut o, "episodes");
    r.max_per_poll = count(d, &mut o, "max_per_poll", MAX_BT_RSS_MAX_PER_POLL as i64);
    r.enabled = bool_opt(d, &mut o, "enabled");
    o.finish(d, BT_RSS_RULE_FIELDS, &[]);
    Some((r, feed_offs, cat_off))
}
