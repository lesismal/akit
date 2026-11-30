//! The Sync pages (I197), fit's `app/workbench/sync_test.go` (its I190): they word everything
//! they show in English and Chinese, each key they look up is in their words with both, or one of
//! the core's; each word is used; the placeholders of both match; every state a pipeline can be
//! in is worded; they call the Admin API's sync endpoints they show (I195). The assistant's sync
//! tools are worded on the Functions page.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::collections::BTreeMap;

const PAGE: &str = include_str!("../console/web/sync/sync.js");
const CORE: &str = include_str!("../console/web/core/ui.js");
const FUNCTIONS: &str = include_str!("../console/web/ai/functions.js");
const SETTINGS: &str = include_str!("../console/web/ai/settings.js");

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
fn sync_words() {
    let words = words(PAGE);
    assert!(words.len() >= 100, "{} words", words.len());
    for (k, [en, zh]) in &words {
        assert!(!en.is_empty() && !zh.is_empty(), "{k}: {en:?} {zh:?}");
        assert_eq!(
            placeholders(en),
            placeholders(zh),
            "{k}: the placeholders differ"
        );
        // A key used, as t('k'), passed to t as 'k', or built as 's.' + state and 'n.' + tab.
        let used = PAGE.matches(&format!("'{k}'")).count() > 1
            || k.starts_with("s.")
            || k.strip_prefix("n.")
                .is_some_and(|tab| PAGE.contains(&format!("'{tab}'")));
        assert!(used, "{k} is never shown");
    }
    for k in looked_up(PAGE) {
        assert!(
            words.contains_key(&k) || CORE.contains(&format!("'{k}':")),
            "t('{k}') has no words"
        );
    }
    // Every state a pipeline can be in (akit-sync's `Status::state`) has its words.
    for s in [
        "starting",
        "running",
        "paused",
        "retrying",
        "finished",
        "stopped",
        "scheduled",
        "killed",
    ] {
        assert!(
            words.contains_key(&format!("s.{s}")),
            "the state {s} has no words"
        );
    }
    // The pages call the Admin API's sync endpoints they show.
    for ep in [
        "'/sync/pipelines'",
        "'/checkpoint'",
        "'/test'",
        "'/dry-run'",
        "'/dead-letters/replay'",
        "'/sync/test'",
        "'/sync/dry-run'",
        "action: 'pause'",
        "action: 'resume'",
        "action: 'snapshot', confirm: true",
        "'/checkpoint?confirm=1'",
        "members: ['sync']",
    ] {
        assert!(PAGE.contains(ep), "sync/sync.js does not use {ep}");
    }
}

/// The assistant's sync tools (akit-assistant's `sync`) and their setting are worded.
#[test]
fn sync_assistant_words() {
    for tool in [
        "sync_pipelines",
        "sync_test",
        "sync_dry_run",
        "sync_dead_letters",
    ] {
        assert!(
            FUNCTIONS.contains(&format!("['t.{tool}', ")),
            "{tool} is not worded"
        );
    }
    assert!(FUNCTIONS.contains("['g.sync', "));
    assert!(SETTINGS.contains("send_records") || SETTINGS.contains("a.records"));
}
