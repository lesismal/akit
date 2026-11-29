//! The RSS rules (I159, fit's `rss_rules.go`), compiled when the config is applied: an item is
//! picked by the first rule, in the config's order, whose feeds, patterns and size bounds it
//! meets; a rule with `episodes` leaves out an episode of a show it added already. The patterns
//! and the episodes' expressions run on akio-regex, in time linear in the title.

use std::sync::OnceLock;

use akio_regex::{Regex, RegexBuilder};
use akit_config::bittorrent::{BitTorrentRssRule, title_pattern};

use super::parse::FeedItem;

/// A rule compiled.
#[derive(Debug, Clone)]
pub(crate) struct Rule {
    pub(crate) name: String,
    /// The feeds it looks at; every feed when `None`.
    pub(crate) feeds: Option<Vec<String>>,
    include: Vec<Regex>,
    exclude: Vec<Regex>,
    pub(crate) category: String,
    pub(crate) paused: bool,
    min_size: i64,
    max_size: i64,
    pub(crate) episodes: bool,
    pub(crate) per_poll: usize,
    /// The config's `enabled`.
    pub(crate) on: bool,
}

/// Compiles the config's rules, which its check has passed.
pub(crate) fn compile_rules(rules: &[BitTorrentRssRule]) -> Result<Vec<Rule>, String> {
    rules
        .iter()
        .map(|c| {
            let pats = |list: &[String]| {
                list.iter()
                    .map(|p| {
                        title_pattern(p).map_err(|e| format!("rss rule {}: {p:?}: {e}", c.name))
                    })
                    .collect::<Result<Vec<_>, _>>()
            };
            Ok(Rule {
                name: c.name.clone(),
                feeds: (!c.feeds.is_empty()).then(|| c.feeds.clone()),
                include: pats(&c.patterns)?,
                exclude: pats(&c.exclude)?,
                category: c.category.clone(),
                paused: c.paused,
                min_size: i64::try_from(c.min_size).unwrap_or(i64::MAX),
                max_size: i64::try_from(c.max_size).unwrap_or(i64::MAX),
                episodes: c.episodes,
                per_poll: c.per_poll(),
                on: c.on(),
            })
        })
        .collect()
}

impl Rule {
    /// Whether the rule picks `it`, an item of `feed`.
    pub(crate) fn matches(&self, feed: &str, it: &FeedItem) -> bool {
        if self
            .feeds
            .as_ref()
            .is_some_and(|f| !f.iter().any(|n| n == feed))
        {
            return false;
        }
        if !self.include.is_empty() && !self.include.iter().any(|re| re.is_match(&it.title)) {
            return false;
        }
        if self.exclude.iter().any(|re| re.is_match(&it.title)) {
            return false;
        }
        !(it.size > 0
            && ((self.min_size > 0 && it.size < self.min_size)
                || (self.max_size > 0 && it.size > self.max_size)))
    }
}

/// fit's expressions of an episode, compiled once: Go's `\d` and `\b` are ASCII, as
/// `ascii_classes` makes them.
struct Episodes {
    /// S01E02, S01E02E03, S01E02-E03, S01E02-03, S01.E02.
    se: Regex,
    /// 1x02.
    x: Regex,
    /// 2026-11-09, 2026.11.09, 2026 11 09.
    date: Regex,
    /// A release group's tags before the title: [Group], (Group), 【Group】 (Go's `\s` is
    /// `[\t\n\f\r ]`).
    tags: Regex,
}

fn episodes() -> Option<&'static Episodes> {
    static E: OnceLock<Option<Episodes>> = OnceLock::new();
    E.get_or_init(|| {
        let re = |p: &str| RegexBuilder::new(p).ascii_classes(true).build().ok();
        Some(Episodes {
            se: re(r"(?i)\bS(\d{1,4})[ ._-]?E(\d{1,4})(?:(?:-|[ ._]?E)E?(\d{1,4}))?")?,
            x: re(r"(?i)\b(\d{1,2})x(\d{2,3})\b")?,
            date: re(r"\b((?:19|20)\d{2})[-._ /](0[1-9]|1[0-2])[-._ /](0[1-9]|[12]\d|3[01])\b")?,
            tags: re("^(?:[\t\n\x0c\r ]*(?:\\[[^\\]]*\\]|\\([^)]*\\)|【[^】]*】))+")?,
        })
    })
    .as_ref()
}

fn num(title: &str, r: Option<std::ops::Range<usize>>) -> Option<u32> {
    title.get(r?)?.parse().ok()
}

/// The show and episode `title` names, as one key: `<show>|s01e02`, `<show>|s01e02-e03` or
/// `<show>|2026-11-09`, the show being the title before the episode, in lower case, its
/// punctuation made spaces and a release group's leading tags left out (fit's `episodeKey`).
pub(crate) fn episode_key(title: &str) -> Option<String> {
    let e = episodes()?;
    let (ep, start) = if let Some(c) = e.se.captures(title) {
        let s = num(title, c.get(1))?;
        let n = num(title, c.get(2))?;
        let mut ep = format!("s{s:02}e{n:02}");
        if let Some(n2) = num(title, c.get(3)) {
            // A range of episodes, not a resolution after a dash.
            if n2 > n && n2.saturating_sub(n) <= 50 {
                ep.push_str(&format!("-e{n2:02}"));
            }
        }
        (ep, c.range().start)
    } else if let Some(c) = e.x.captures(title) {
        let s = num(title, c.get(1))?;
        let n = num(title, c.get(2))?;
        (format!("s{s:02}e{n:02}"), c.range().start)
    } else {
        let c = e.date.captures(title)?;
        let part = |i| c.get(i).and_then(|r| title.get(r));
        (
            format!("{}-{}-{}", part(1)?, part(2)?, part(3)?),
            c.range().start,
        )
    };
    Some(format!("{}|{ep}", show_name(title.get(..start)?)))
}

/// The part of a title before its episode, normalized: a release group's leading tags left
/// out, in lower case, each run of what is not a letter or a digit one space.
fn show_name(s: &str) -> String {
    let s = match episodes().and_then(|e| e.tags.find(s)) {
        Some(r) if r.start == 0 => s.get(r.end..).unwrap_or(s),
        _ => s,
    };
    let mut b = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_alphabetic() || c.is_numeric() {
            if space && !b.is_empty() {
                b.push(' ');
            }
            b.push(c);
            space = false;
        } else {
            space = true;
        }
    }
    b
}
