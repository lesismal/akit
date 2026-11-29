//! The BitTorrent pages (I158), fit's `app/workbench/bittorrent_test.go`: they word everything
//! they show in English and Chinese, each key they look up is in their words with both, or one of
//! the core's; each word is used; the placeholders of both match. They call the Admin API's
//! endpoints they show, and the client's event stream. The assistant's BitTorrent tools are
//! worded on the Functions page and in the proposals' cards.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::collections::BTreeMap;

const PAGE: &str = include_str!("../console/web/bittorrent/bittorrent.js");
const CORE: &str = include_str!("../console/web/core/ui.js");
const FUNCTIONS: &str = include_str!("../console/web/ai/functions.js");
const PROPOSALS: &str = include_str!("../console/web/ai/proposals.js");

/// A single-quoted JavaScript string at the start of `s`: its text and what follows it.
fn quoted(s: &str) -> Option<(String, &str)> {
    let mut it = s.strip_prefix('\'')?.char_indices();
    let mut out = String::new();
    while let Some((i, c)) = it.next() {
        match c {
            '\\' => out.push(it.next()?.1),
            '\'' => return Some((out, s.get(i + 2..)?)),
            c => out.push(c),
        }
    }
    None
}

/// The page's words: each `['key', 'English', 'Chinese']`.
fn words(src: &str) -> BTreeMap<String, [String; 2]> {
    let mut out = BTreeMap::new();
    let mut rest = src;
    while let Some(i) = rest.find("['") {
        rest = &rest[i + 1..];
        let entry = (|| {
            let (k, r) = quoted(rest)?;
            let (en, r) = quoted(r.trim_start().strip_prefix(',')?.trim_start())?;
            let (zh, r) = quoted(r.trim_start().strip_prefix(',')?.trim_start())?;
            r.trim_start().starts_with(']').then_some((k, en, zh))
        })();
        if let Some((k, en, zh)) = entry {
            let key_like = k
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
            if key_like {
                out.insert(k, [en, zh]);
            }
        }
    }
    out
}

/// The `{name}` placeholders of `s`, sorted.
fn placeholders(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        rest = &rest[i + 1..];
        if let Some(j) = rest.find('}') {
            let name = &rest[..j];
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase()) {
                out.push(name.to_owned());
            }
        }
    }
    out.sort();
    out
}

/// The keys the page looks up with `t('key'`.
fn looked_up(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(i) = rest.find("t('") {
        let before = src.len() - rest.len() + i;
        rest = &rest[i + 2..];
        // `t(` itself, not the end of another name.
        let prev = src[..before].chars().next_back();
        if prev.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
            continue;
        }
        if let Some((k, _)) = quoted(rest) {
            let ok = k.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
                && !k.ends_with('.');
            if ok {
                out.push(k);
            }
        }
    }
    out
}

#[test]
fn bittorrent_words() {
    let words = words(PAGE);
    assert!(words.len() >= 150, "{} words", words.len());
    // Keys built at run time: a state's, a hold's, an event's, a priority's, a refusal's, the
    // alternative rates' mode, a tab's.
    let dynamic = [
        "s.", "held.", "ev.", "prio.", "k.ref.", "alt.", "o.", "res.", "src.",
    ];
    for (k, [en, zh]) in &words {
        assert!(!en.is_empty() && !zh.is_empty(), "{k}: {en:?} {zh:?}");
        assert_eq!(
            placeholders(en),
            placeholders(zh),
            "{k}: the placeholders differ"
        );
        let used = PAGE.matches(&format!("'{k}'")).count() > 1
            || k.strip_prefix("n.")
                .is_some_and(|tab| PAGE.contains(&format!("'{tab}'")))
            || dynamic.iter().any(|p| k.starts_with(p));
        assert!(used, "{k} is never shown");
    }
    for k in looked_up(PAGE) {
        assert!(
            words.contains_key(&k) || CORE.contains(&format!("'{k}':")),
            "t('{k}') has no words"
        );
    }
    // Every state a torrent can be in, every hold, every event and every priority the role
    // knows has its words.
    let mut need: Vec<String> = Vec::new();
    let mut add = |prefix: &str, names: &[&str]| {
        need.extend(names.iter().map(|n| format!("{prefix}{n}")));
    };
    add(
        "s.",
        &[
            "metadata",
            "checking",
            "downloading",
            "seeding",
            "queued",
            "paused",
            "stopped",
            "error",
        ],
    );
    add("held.", &["starting", "queued", "disk"]);
    add(
        "ev.",
        &[
            "added",
            "removed",
            "state",
            "completed",
            "error",
            "peer_banned",
            "seed_limit",
            "alt_speed",
            "events_dropped",
            "reset",
            "rss_added",
        ],
    );
    add(
        "o.",
        &[
            "added",
            "exists",
            "duplicate",
            "unmatched",
            "no_source",
            "failed",
        ],
    );
    add("res.", &["ok", "not_modified", "error"]);
    add("src.", &["tracker", "dht", "pex", "lsd", "manual", "other"]);
    add("prio.", &["0", "1", "4", "7"]);
    add("alt.", &["auto", "on", "off"]);
    add("k.ref.", &["unregistered", "passkey", "access"]);
    for k in &need {
        assert!(words.contains_key(k), "{k} has no words");
    }
    // The pages call the endpoints they show.
    for ep in [
        "'/bittorrent/torrents?'",
        "'/bittorrent/torrents/'",
        "'/bittorrent/torrents'",
        "'/peers'",
        "'/trackers'",
        "'/bittorrent/alt_speed'",
        "'/bittorrent/publish'",
        "'/torrents/'",
        "'/bittorrent/tracker/stats'",
        "'/bittorrent/tracker/torrents?offset='",
        "'/bittorrent/tracker/passkey?user='",
        "'/bittorrent/events'",
        "'Last-Event-ID'",
        "action: 'recheck'",
        "'?delete_data=1'",
        "{ action: action }",
        "'application/x-bittorrent'",
        "priorities:",
        "queue_position:",
        "sequential:",
        "limits: null",
        "category:",
        "members: ['bittorrent']",
        "C.section('bittorrent')",
        "r.sources",
        "r.web_seeds",
        "x.v2",
        "a.last_announce",
        "a.next_announce",
        "a.refused",
        "a.warning",
        "a.fails",
        "a.interval",
        "a.seeders",
        "a.leechers",
        "a.downloaded",
        "x.candidates",
        "x.connected",
        "x.next_try",
        "x.dropped",
        "'/bittorrent/rss'",
        "'/bittorrent/rss/items?'",
        "'/bittorrent/rss/feeds/'",
        "'/poll'",
        "'/bittorrent/rss/' + kind",
        "{ enabled: v }",
    ] {
        assert!(
            PAGE.contains(ep),
            "bittorrent/bittorrent.js does not use {ep}"
        );
    }
}

#[test]
fn bittorrent_assistant_words() {
    assert!(
        FUNCTIONS.contains("'g.bittorrent'"),
        "functions.js has no words for the group bittorrent"
    );
    for n in [
        "bt_torrents",
        "bt_torrent",
        "bt_tracker_stats",
        "bt_rss",
        "bt_add_propose",
        "bt_pause_propose",
        "bt_resume_propose",
    ] {
        assert!(
            FUNCTIONS.contains(&format!("'t.{n}'")),
            "functions.js has no words for {n}"
        );
    }
    for s in [
        "'tool.bt_add_propose'",
        "'tool.bt_pause_propose'",
        "'tool.bt_resume_propose'",
        "case 'bt_add'",
        "case 'bt_pause'",
        "case 'bt_resume'",
        "'pr.m.btAdd'",
        "'pr.m.btPause'",
        "'pr.m.btResume'",
    ] {
        assert!(PROPOSALS.contains(s), "proposals.js lacks {s}");
    }
}
