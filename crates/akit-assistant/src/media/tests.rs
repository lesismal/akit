//! fit's `media_test.go`, ported: the media tools on a stand-in of the Admin API whose media
//! endpoints serve a fixed library ([`super::fixture`]), and a scripted stand-in of a model.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines
)]

use std::sync::Arc;
use std::sync::atomic::Ordering;

use akit_config::assistant::Level;
use akit_config::value::{Value, parse};

use super::fixture::{self, ALICE, AUTH_SECRET, BOB, FakeMedia, LIB_SECRET, SIG, STREAM_KEY};
use super::propose::{
    FILE_PROPOSE, ItemUsage, KEY_ROTATE_PROPOSE, SCAN_PROPOSE, SESSION_END_PROPOSE,
};
use crate::external::{External, ExternalResult, SOURCE_MCP};
use crate::proposal::CONFIG_PROPOSE;
use crate::redact::REDACTED_URL;
use crate::standin::Turn;
use crate::testkit::*;

/// An assistant on the Admin API's stand-in over the fixed library, with settings `extra`,
/// whose model answers `turns`; `sent` sets `data.send_subjects`.
fn start_media(extra: &str, sent: bool, turns: Vec<Turn>) -> (Fx, Arc<FakeMedia>) {
    let cfgs = Fake::new(&fixture::base());
    let m = Arc::new(FakeMedia::new());
    cfgs.with(|c| c.media = Some(Arc::clone(&m)));
    let extra = if sent {
        format!(r#"{extra}, "data": {{"send_subjects": true}}"#)
    } else {
        extra.to_owned()
    };
    let f = start_on(cfgs, &extra, turns, |_| {});
    (f, m)
}

/// What no request to a model may carry, the subjects too unless `sent`.
fn no_media_secrets(f: &Fx, sent: bool) {
    f.no_secrets();
    let mut bad = vec![
        LIB_SECRET,
        AUTH_SECRET,
        STREAM_KEY,
        SIG,
        "alice%40example.com",
        "sub=alice",
    ];
    if !sent {
        bad.extend([ALICE, BOB, "\"carol\""]);
    }
    for (i, r) in f.model.requests().iter().enumerate() {
        let raw = String::from_utf8_lossy(&r.body);
        for s in &bad {
            assert!(!raw.contains(s), "request {i} carries {s:?}");
        }
    }
}

/// Calls the tool `name` as ada's MCP token of the level propose, in her conversation `conv`
/// (empty for a new one).
fn tool(f: &Fx, conv: &str, name: &str, args: &str) -> ExternalResult {
    let x = External {
        user: "ada".into(),
        level: Level::Propose,
        source: SOURCE_MCP.into(),
        token: "t".into(),
        conversation: conv.into(),
        title: String::new(),
    };
    f.a.call_tool(&x, name, args, None)
}

fn subject(f: &Fx, s: &str) -> String {
    f.a.subject_out(&f.a.settings(), s)
}

fn results(c: &Chat) -> Vec<(String, String, bool)> {
    c.of("tool_result")
        .iter()
        .map(|r| {
            (
                s(r, "name").to_owned(),
                s(r, "content").to_owned(),
                b(r, "error"),
            )
        })
        .collect()
}

fn media_of(v: &Value) -> &[Value] {
    arr(v, "media")
}

/// fit's `TestMediaToolsRead`: the media tools read the fixed library, its channel and the
/// policy's playback; what reaches the model holds no secret of the config, no stream key, no
/// signature nor playback URL, and the viewers' subjects only as hashes, which a subject's filter
/// takes back.
#[test]
fn media_tools_read() {
    let (f, _) = start_media("", false, vec![]);
    let alice = subject(&f, ALICE);
    f.sc.set(vec![
        calls(&[
            ("media_library_search", "{}"),
            (
                "media_library_search",
                r#"{"library": "films", "errors": true, "codec": "h264", "q": "b", "min_height": 0, "max_height": 2160, "limit": 10}"#,
            ),
            ("media_item_get", r#"{"library": "films", "item": "films/broken", "sidecar": true}"#),
            ("channels_status", "{}"),
            ("channels_status", r#"{"channel": "tv/films"}"#),
            ("playback_sessions", "{}"),
            ("playback_sessions", r#"{"policy": "site", "resource": "/vod/films/films/bbb/"}"#),
            ("config_get", r#"{"members": ["media_library", "media_auth", "streaming"]}"#),
            (
                "playback_sessions",
                &format!(r#"{{"subject": "{alice}", "limit": 1, "offset": 1}}"#),
            ),
        ]),
        text("films/broken is fragmented."),
    ]);
    let c = f.chat(r#"{"message": "how is the library?"}"#);
    assert_eq!(
        c.end().map(|e| s(e, "reason")),
        Some("answer"),
        "{:?}",
        c.err()
    );
    let res = results(&c);
    assert_eq!(res.len(), 9, "{res:?}");
    for (name, content, err) in &res {
        assert!(!err, "{name}: {content}");
    }
    let at_cap = format!(r#""subject":"{alice}","playing":2,"at_max_sessions":true"#);
    let want: Vec<Vec<&str>> = vec![
        vec![r#""name":"films""#, r#""errors":1"#],
        vec!["films/broken", REDACTED_URL, r#""problem_list""#],
        vec![
            r#""item":{"#,
            "fragmented",
            r#""usage":{"#,
            r#""sidecar":{"#,
            r#""exists":false"#,
        ],
        vec![
            "publish refused",
            r#""streaming_push":[{"name":"live/cam#1""#,
        ],
        vec![r#""channel":{"name":"tv/films""#, r#""position":42.5"#],
        vec![
            r#""policy":"site""#,
            r#""session_limit":7"#,
            r#""key_names":["k1","k0"]"#,
            r#""rotatable_key_names":["k1"]"#,
            r#""subjects_hashed":true"#,
            &at_cap,
            r#""vod_cache""#,
            r#""top_resources""#,
            r#""key_names":["(the single secret)"]"#,
        ],
        vec![
            r#""matched":3"#,
            r#""id":"s1""#,
            r#""id":"s3""#,
            r#""id":"s4""#,
        ],
        vec![
            r#""url":"[redacted]""#,
            r#""secret":"[redacted]""#,
            r#""library":"films""#,
        ],
        vec![r#""matched":2"#, r#""id":"s2""#, r#""limit":1"#],
    ];
    for (i, w) in want.iter().enumerate() {
        for x in w {
            assert!(res[i].1.contains(x), "{} lacks {x}: {}", res[i].0, res[i].1);
        }
    }
    assert!(
        !res[6].1.contains(r#""id":"s2""#) && !res[8].1.contains(r#""id":"s1""#),
        "{}\n{}",
        res[6].1,
        res[8].1
    );
    no_media_secrets(&f, false);
}

/// fit's `TestMediaSubjectsSent`: with `data.send_subjects`, the subjects reach the model as
/// they are, and a subject's filter goes to the Admin API.
#[test]
fn media_subjects_sent() {
    let (f, _) = start_media(
        "",
        true,
        vec![
            calls(&[(
                "playback_sessions",
                &format!(r#"{{"policy": "site", "subject": "{BOB}"}}"#),
            )]),
            text("bob plays bbb."),
        ],
    );
    let c = f.chat(r#"{"message": "what does bob play?"}"#);
    let res = results(&c);
    assert!(
        res.len() == 1
            && !res[0].2
            && res[0].1.contains(&format!(r#""subject":"{BOB}""#))
            && !res[0].1.contains(ALICE)
            && res[0].1.contains(r#""subjects_hashed":false"#),
        "{res:?}"
    );
    no_media_secrets(&f, true);
    // A session is named by its subject as it is, or by its hash.
    let r = tool(
        &f,
        "",
        SESSION_END_PROPOSE,
        &format!(
            r#"{{"summary": "End bob's", "policy": "site", "sessions": [{{"subject": "{BOB}", "id": "s3"}}]}}"#
        ),
    );
    assert!(!r.error && r.text.contains(BOB), "{r:?}");
}

/// fit's `TestMediaFileProposal`: a delete of a file a channel plays is proposed, and the step,
/// the proposal's view and the confirm name the channel and the viewers; it is applied only on
/// the confirm of what was shown, as the person who applies it, forcing what they were warned
/// of; an item that comes into use after the review is offered again with its new warning; a
/// change the library refuses at the last moment is the step's error, the rest applied.
#[test]
fn media_file_proposal() {
    let (f, m) = start_media(
        r#", "default_level": "apply""#,
        false,
        vec![
            calls(&[(
                FILE_PROPOSE,
                r#"{"summary": "Delete Big Buck Bunny", "library": "films", "item": "films/bbb", "op": "delete"}"#,
            )]),
            text("The channel tv/films plays it now; deleting it stops it."),
        ],
    );
    let c = f.chat(r#"{"message": "delete films/bbb"}"#);
    assert!(c.end().is_some(), "{:?}", c.err());
    let res = results(&c);
    assert!(
        res.len() == 1
            && !res[0].2
            && res[0].1.contains(
                "the channel tv/films plays it now or next, and names it in its list or schedule"
            )
            && res[0].1.contains("2 viewers play it")
            && res[0].1.contains(r#""in_use":true"#),
        "{res:?}"
    );
    assert!(m.changed().is_empty(), "proposing deleted something");
    let conv = c.conv();
    let (_, v, body) = f.view(&conv);
    let v = v.unwrap();
    let md = media_of(&v);
    assert!(
        b(&v, "valid")
            && s(&v, "kind").is_empty()
            && md.len() == 1
            && !s(&v, "media_tag").is_empty()
            && b(md[0].get("usage").unwrap(), "in_use")
            && s(&md[0], "warning").contains("tv/films")
            && !b(&v, "stale"),
        "{body}"
    );
    // A confirm that did not see the warning is offered again.
    let stale = with(&v, "media_tag", Value::String(String::new()));
    let (st, out) = f.apply_it(&conv, &stale);
    assert!(
        st == 412
            && s(&out, "outcome") == "stale"
            && s(&out, "error").contains("what uses the files")
            && n(out.get("proposal").unwrap(), "revision") == n(&v, "revision") + 1,
        "{st} {out:?}"
    );
    let (_, v, _) = f.view(&conv);
    let (st, out) = f.apply_it(&conv, &v.unwrap());
    let mr = arr(&out, "media");
    assert!(
        st == 200
            && s(&out, "outcome") == "applied"
            && mr.len() == 1
            && s(&mr[0], "error").is_empty()
            && crate::json::compact(mr[0].get("result").unwrap()).contains(r#""op":"delete""#),
        "{st} {out:?}"
    );
    assert_eq!(m.changed(), vec!["POST /media/library/films/delete ada"]);
    assert!(
        m.last_body().contains(r#""force":true"#),
        "{}",
        m.last_body()
    );
    assert!(
        f.cfgs.changed().is_empty(),
        "the config changed: {:?}",
        f.cfgs.changed()
    );
    let e = f.audit("");
    assert!(
        s(&e[0], "kind") == "apply"
            && s(&e[0], "outcome") == "applied"
            && s(&arr(e[0].get("proposal").unwrap(), "steps")[0], "tool") == FILE_PROPOSE,
        "{:?}",
        e[0]
    );

    // An item not in use when reviewed, in use when applied.
    f.sc.set(vec![
        calls(&[(
            FILE_PROPOSE,
            r#"{"summary": "Rename the broken film", "library": "films", "item": "films/broken", "op": "rename", "name": "broken-old.mp4"}"#,
        )]),
        text("Proposed."),
    ]);
    let c = f.chat(&format!(
        r#"{{"conversation": "{conv}", "message": "rename films/broken"}}"#
    ));
    let r = results(&c);
    assert!(
        r.len() == 1 && !r[0].2 && !r[0].1.contains("warning"),
        "{r:?}"
    );
    let (_, v, _) = f.view(&conv);
    let v = v.unwrap();
    assert!(
        s(&media_of(&v)[0], "warning").is_empty() && !s(&v, "media_tag").is_empty(),
        "{v:?}"
    );
    m.set_usage(
        "films/broken",
        ItemUsage {
            channels: vec!["tv/late".into()],
            playing: vec![],
            sessions: 0,
            counted: true,
            in_use: true,
        },
    );
    let (st, out) = f.apply_it(&conv, &v);
    let p = out.get("proposal").cloned().unwrap_or(Value::Null);
    assert!(
        st == 412 && s(&media_of(&p)[0], "warning").contains("the channel tv/late names it"),
        "{st} {out:?}"
    );
    let (st, out) = f.apply_it(&conv, &p);
    assert!(st == 200 && s(&out, "outcome") == "applied", "{st} {out:?}");
    let got = m.changed();
    assert!(
        got.len() == 2
            && got[1] == "POST /media/library/films/rename ada"
            && m.last_body().contains(r#""name":"broken-old.mp4""#)
            && m.last_body().contains(r#""force":true"#),
        "{got:?} {}",
        m.last_body()
    );

    // The library refuses it at the last moment: the step fails, and says why.
    f.sc.set(vec![
        calls(&[(
            FILE_PROPOSE,
            r#"{"summary": "Move the news", "library": "films", "item": "films/news", "op": "move", "dir": "archive"}"#,
        )]),
        text("Proposed."),
    ]);
    f.chat(&format!(
        r#"{{"conversation": "{conv}", "message": "move the news to archive"}}"#
    ));
    m.fail_with("POST /media/library/films/move", 409);
    let (_, v, _) = f.view(&conv);
    let (st, out) = f.apply_it(&conv, &v.unwrap());
    assert!(
        st == 200
            && s(&out, "outcome") == "partial"
            && s(&arr(&out, "media")[0], "error")
                .contains("came into use after the proposal was reviewed"),
        "{st} {out:?}"
    );
    let e = f.audit("");
    assert!(
        s(&e[0], "outcome") == "partial" && s(&e[0], "detail").contains("came into use"),
        "{:?}",
        e[0]
    );
    assert!(
        f.log_text().contains("failed: the item came into use"),
        "{}",
        f.log_text()
    );
    no_media_secrets(&f, false);
}

fn refused(r: &ExternalResult, want: &str) -> bool {
    r.error && r.text.contains(want) && r.text.contains("the step was not added")
}

/// fit's `TestMediaProposeChecks`: each media step is checked on what runs now, and one that is
/// wrong is refused, saying why, and not added.
#[test]
fn media_propose_checks() {
    let (f, m) = start_media(r#", "default_level": "apply""#, false, vec![]);
    let alice = subject(&f, ALICE);
    let carol = subject(&f, "carol");
    let sum = r#""summary": "x", "#;
    let long = "d".repeat(1100);
    let cases: Vec<(&str, String, &str)> = vec![
        (
            SCAN_PROPOSE,
            format!(r#"{{{sum}"library": ""}}"#),
            "library is the library's name",
        ),
        (
            SCAN_PROPOSE,
            format!(r#"{{{sum}"library": "music"}}"#),
            r#"no media library named "music""#,
        ),
        (
            SESSION_END_PROPOSE,
            format!(r#"{{{sum}"policy": "site", "sessions": []}}"#),
            "sessions are 1 to 100",
        ),
        (
            SESSION_END_PROPOSE,
            format!(r#"{{{sum}"policy": "", "sessions": [{{"subject": "a", "id": "s1"}}]}}"#),
            "policy is a media_auth policy's name",
        ),
        (
            SESSION_END_PROPOSE,
            format!(r#"{{{sum}"policy": "gone", "sessions": [{{"subject": "a", "id": "s1"}}]}}"#),
            r#"no media_auth policy named "gone""#,
        ),
        (
            SESSION_END_PROPOSE,
            format!(r#"{{{sum}"policy": "staff", "sessions": [{{"subject": "a", "id": "s1"}}]}}"#),
            "has no url_signing",
        ),
        (
            SESSION_END_PROPOSE,
            format!(
                r#"{{{sum}"policy": "site", "sessions": [{{"subject": "a", "id": "s1"}}, {{"subject": "a", "id": "s1"}}]}}"#
            ),
            "each once",
        ),
        (
            SESSION_END_PROPOSE,
            format!(
                r#"{{{sum}"policy": "site", "sessions": [{{"subject": "{carol}", "id": "s4"}}]}}"#
            ),
            "none of the sessions plays now",
        ),
        (
            SESSION_END_PROPOSE,
            format!(
                r#"{{{sum}"policy": "site", "sessions": [{{"subject": "{ALICE}", "id": "s1"}}]}}"#
            ),
            "none of the sessions plays now",
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "site", "key": "k0"}}"#),
            r#"the key "k0" of site is written in the config"#,
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "site", "all": true}}"#),
            "is written in the config",
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "site", "key": "k1", "all": true}}"#),
            "not both",
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "site"}}"#),
            "has a keyring: name the key",
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "site", "key": "k9"}}"#),
            r#"has no key "k9""#,
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "staff", "all": true}}"#),
            "has a single secret",
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "inline"}}"#),
            "is written in the config",
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "nope"}}"#),
            "no media_auth policy",
        ),
        (
            FILE_PROPOSE,
            format!(r#"{{{sum}"library": "", "item": "films/bbb", "op": "delete"}}"#),
            "library is the library's name",
        ),
        (
            FILE_PROPOSE,
            format!(r#"{{{sum}"library": "films", "item": "../etc", "op": "delete"}}"#),
            "is not an item's ID",
        ),
        (
            FILE_PROPOSE,
            format!(r#"{{{sum}"library": "films", "item": "films/bbb", "op": "copy"}}"#),
            "op is rename, move, delete or sidecar",
        ),
        (
            FILE_PROPOSE,
            format!(
                r#"{{{sum}"library": "films", "item": "films/bbb", "op": "rename", "name": "a/b.mp4"}}"#
            ),
            "without a directory",
        ),
        (
            FILE_PROPOSE,
            format!(
                r#"{{{sum}"library": "films", "item": "films/bbb", "op": "move", "dir": "{long}"}}"#
            ),
            "dir is a directory",
        ),
        (
            FILE_PROPOSE,
            format!(
                r#"{{{sum}"library": "films", "item": "films/bbb", "op": "sidecar", "sidecar": {{"title": "x", "rating": 5}}}}"#
            ),
            "sidecar is the item's sidecar",
        ),
        (
            FILE_PROPOSE,
            format!(r#"{{{sum}"library": "films", "item": "films/bbb", "op": "sidecar"}}"#),
            "sidecar is the item's sidecar",
        ),
        (
            FILE_PROPOSE,
            format!(
                r#"{{{sum}"library": "films", "item": "films/bbb", "op": "sidecar", "sidecar": {{"id": "a b"}}}}"#
            ),
            "is not an item's ID",
        ),
        (
            FILE_PROPOSE,
            format!(r#"{{{sum}"library": "films", "item": "films/none", "op": "delete"}}"#),
            r#"no item "films/none""#,
        ),
    ];
    for (t, args, want) in &cases {
        let r = tool(&f, "", t, args);
        assert!(refused(&r, want), "{t} {args}: {r:?}");
    }

    // A step on what it acts on already, in the same proposal.
    let r = tool(
        &f,
        "",
        SCAN_PROPOSE,
        &format!(r#"{{{sum}"library": "films"}}"#),
    );
    assert!(!r.error, "{r:?}");
    let conv = r.conversation;
    let cases: Vec<(&str, String, &str)> = vec![
        (
            SCAN_PROPOSE,
            format!(r#"{{{sum}"library": "films"}}"#),
            "scans films already",
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "site", "key": "k1"}}"#),
            "",
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "site", "key": "k1"}}"#),
            "rotates a key of site already",
        ),
        (
            KEY_ROTATE_PROPOSE,
            format!(r#"{{{sum}"policy": "staff"}}"#),
            "",
        ),
        (
            SESSION_END_PROPOSE,
            format!(
                r#"{{{sum}"policy": "site", "sessions": [{{"subject": "{alice}", "id": "s1"}}, {{"subject": "{carol}", "id": "s4"}}]}}"#
            ),
            "",
        ),
        (
            SESSION_END_PROPOSE,
            format!(
                r#"{{{sum}"policy": "site", "sessions": [{{"subject": "{alice}", "id": "s2"}}]}}"#
            ),
            "ends sessions of site already",
        ),
        (
            FILE_PROPOSE,
            format!(
                r#"{{{sum}"library": "films", "item": "films/news", "op": "sidecar", "sidecar": {{"id": "films/news", "title": "The News"}}}}"#
            ),
            "",
        ),
        (
            FILE_PROPOSE,
            format!(r#"{{{sum}"library": "films", "item": "films/news", "op": "delete"}}"#),
            "changes the files of films/news already",
        ),
    ];
    for (t, args, want) in &cases {
        let r = tool(&f, &conv, t, args);
        let ok = if want.is_empty() {
            !r.error
        } else {
            r.error && r.text.contains(want)
        };
        assert!(ok, "{t} {args}: {r:?}");
    }
    // The person is shown the sessions' subjects as they are, and what was left out.
    let (_, v, body) = f.view(&conv);
    let v = v.unwrap();
    let md = media_of(&v);
    assert!(
        b(&v, "valid")
            && md.len() == 5
            && !s(&md[3], "warning").is_empty()
            && arr(&md[3], "sessions").len() == 1
            && s(&arr(&md[3], "sessions")[0], "subject") == ALICE
            && s(&md[4], "diff").contains(r#"-  "title": "News""#)
            && s(&md[4], "diff").contains(r#"+  "title": "The News""#),
        "{body}"
    );
    let r = tool(
        &f,
        &conv,
        SCAN_PROPOSE,
        &format!(r#"{{{sum}"library": "music"}}"#),
    );
    assert!(r.error && !r.text.contains(ALICE), "{r:?}");
    // An item without a sidecar is diffed from the draft of its files' names.
    let r = tool(
        &f,
        "",
        FILE_PROPOSE,
        &format!(
            r#"{{{sum}"library": "films", "item": "films/bbb", "op": "sidecar", "sidecar": {{"title": "BBB"}}}}"#
        ),
    );
    assert!(
        !r.error && r.text.contains("a draft of the files' names"),
        "{r:?}"
    );
    // The single secret is named as playback_sessions shows it.
    let r = tool(
        &f,
        "",
        KEY_ROTATE_PROPOSE,
        &format!(r#"{{{sum}"policy": "staff", "key": "(the single secret)"}}"#),
    );
    assert!(!r.error, "{r:?}");
    m.fail_with("GET /media/library/films/sidecar", 500);
    let r = tool(
        &f,
        "",
        FILE_PROPOSE,
        &format!(
            r#"{{{sum}"library": "films", "item": "films/bbb", "op": "sidecar", "sidecar": {{}}}}"#
        ),
    );
    assert!(r.error, "{r:?}");
    m.fail_with("GET /media/library/films/usage", 500);
    let r = tool(
        &f,
        "",
        FILE_PROPOSE,
        &format!(r#"{{{sum}"library": "films", "item": "films/bbb", "op": "delete"}}"#),
    );
    assert!(r.error, "{r:?}");
    m.fail_with("GET /media/auth", 500);
    m.fail_with("GET /media/auth/site/sessions", 500);
    let r = tool(
        &f,
        "",
        KEY_ROTATE_PROPOSE,
        &format!(r#"{{{sum}"policy": "site"}}"#),
    );
    assert!(r.error, "{r:?}");
}

/// fit's `TestMediaSessionsFailed`: a session step whose sessions cannot be read is refused.
#[test]
fn media_sessions_failed() {
    let (f, m) = start_media(r#", "default_level": "apply""#, false, vec![]);
    m.fail_with("GET /media/auth/site/sessions", 500);
    let r = tool(
        &f,
        "",
        SESSION_END_PROPOSE,
        r#"{"summary": "x", "policy": "site", "sessions": [{"subject": "a", "id": "s1"}]}"#,
    );
    assert!(r.error, "{r:?}");
    let r = tool(&f, "", "playback_sessions", r#"{"policy": "site"}"#);
    assert!(r.error, "{r:?}");
}

/// fit's `TestMediaApplyAll`: a proposal of a config change and a step of each media tool is
/// applied on the confirm: the config first, as one change, then the media steps in their order,
/// as the person, each with what it was checked on: the subjects as they are, the sidecar's
/// time; a step that fails leaves the others applied, and the outcome partial.
#[test]
fn media_apply_all() {
    let (f, m) = start_media(r#", "default_level": "apply""#, false, vec![]);
    let (alice, bob) = (subject(&f, ALICE), subject(&f, BOB));
    let r = tool(
        &f,
        "",
        CONFIG_PROPOSE,
        r#"{"summary": "Another backend", "members": {"upstreams": [{"name": "app", "addresses": ["10.0.0.7:9000", "10.0.0.8:9000"]}]}}"#,
    );
    assert!(!r.error, "{r:?}");
    let conv = r.conversation;
    let steps = [
        (SCAN_PROPOSE, r#"{"summary": "Scan films", "library": "films"}"#.to_owned()),
        (
            SESSION_END_PROPOSE,
            format!(r#"{{"summary": "End two players", "policy": "site", "sessions": [{{"subject": "{alice}", "id": "s1"}}, {{"subject": "{bob}", "id": "s3"}}]}}"#),
        ),
        (KEY_ROTATE_PROPOSE, r#"{"summary": "Rotate k1", "policy": "site", "key": "k1"}"#.to_owned()),
        (
            FILE_PROPOSE,
            r#"{"summary": "Retitle the news", "library": "films", "item": "films/news", "op": "sidecar", "sidecar": {"id": "films/news", "title": "The News"}}"#.to_owned(),
        ),
    ];
    for (t, args) in &steps {
        let r = tool(&f, &conv, t, args);
        assert!(!r.error && r.conversation == conv, "{t}: {r:?}");
        if *t == SESSION_END_PROPOSE {
            assert!(
                !r.text.contains(ALICE) && r.text.contains(&alice),
                "the model is shown {}",
                r.text
            );
        }
    }
    let (_, v, body) = f.view(&conv);
    let v = v.unwrap();
    assert!(
        b(&v, "valid")
            && s(&v, "kind") == "patch"
            && media_of(&v).len() == 4
            && !s(&v, "media_tag").is_empty(),
        "{body}"
    );
    let (st, out) = f.apply_it(&conv, &v);
    assert!(
        st == 200
            && s(&out, "outcome") == "applied"
            && n(&out, "version") == 2
            && arr(&out, "media").len() == 4,
        "{st} {out:?}"
    );
    let got = f.cfgs.changed();
    assert!(
        got.len() == 1 && got[0].starts_with("PUT /config/text"),
        "{got:?}"
    );
    let want = vec![
        "POST /media/library/films/rescan ada",
        "POST /media/auth/site/sessions/end ada",
        "POST /media/auth/site/sessions/end ada",
        "POST /media/auth/site/rotate ada",
        "PUT /media/library/films/sidecar ada",
    ];
    let (changes, bodies) = m.with(|st| (st.changes.clone(), st.bodies.clone()));
    assert!(
        changes == want
            && bodies[1].contains(ALICE)
            && bodies[2].contains(BOB)
            && bodies[3].contains(r#""key":"k1""#)
            && bodies[4].contains(r#""modified":"2026-11-01T00:00:00Z""#)
            && bodies[4].contains(r#""force":true"#),
        "{changes:?} {bodies:?}"
    );
    let mr = arr(&out, "media");
    assert!(
        crate::json::compact(mr[1].get("result").unwrap()).contains(r#""ended":2"#)
            && crate::json::compact(mr[2].get("result").unwrap()).contains(r#""rotated":["k1"]"#),
        "{out:?}"
    );

    // Each fails its own way, the outcome partial.
    let r = tool(
        &f,
        "",
        SCAN_PROPOSE,
        r#"{"summary": "Scan films", "library": "films"}"#,
    );
    let conv = r.conversation;
    tool(
        &f,
        &conv,
        SESSION_END_PROPOSE,
        &format!(
            r#"{{"summary": "End", "policy": "site", "sessions": [{{"subject": "{alice}", "id": "s2"}}]}}"#
        ),
    );
    tool(
        &f,
        &conv,
        KEY_ROTATE_PROPOSE,
        r#"{"summary": "Rotate", "policy": "staff"}"#,
    );
    m.fail_with("POST /media/library/films/rescan", 500);
    m.fail_with("POST /media/auth/site/sessions/end", 404);
    m.fail_with("POST /media/auth/staff/rotate", 409);
    let (_, v, body) = f.view(&conv);
    let v = v.unwrap();
    assert!(
        s(&v, "media_tag").is_empty() && media_of(&v).len() == 3,
        "{body}"
    );
    let (st, out) = f.apply_it(&conv, &v);
    let mr = arr(&out, "media");
    assert!(
        st == 200
            && s(&out, "outcome") == "partial"
            && s(&mr[0], "error") == "scripted failure"
            && s(&mr[1], "error").is_empty()
            && crate::json::compact(mr[1].get("result").unwrap()).contains(r#""ended_already":1"#)
            && s(&mr[2], "error") == "the item is in use",
        "{st} {out:?}"
    );
    let r = tool(
        &f,
        "",
        SESSION_END_PROPOSE,
        &format!(
            r#"{{"summary": "End", "policy": "site", "sessions": [{{"subject": "{alice}", "id": "s2"}}]}}"#
        ),
    );
    m.fail_with("POST /media/auth/site/sessions/end", 500);
    let (_, v, _) = f.view(&r.conversation);
    let (st, out) = f.apply_it(&r.conversation, &v.unwrap());
    assert!(
        st == 200
            && s(&out, "outcome") == "partial"
            && s(&arr(&out, "media")[0], "error") == "scripted failure",
        "{st} {out:?}"
    );
}

/// fit's `TestMediaReadEdges`: the read tools' arguments are checked, and what the Admin API
/// refuses is the call's error.
#[test]
fn media_read_edges() {
    let (f, m) = start_media(r#", "default_level": "apply""#, false, vec![]);
    for (t, args, want) in [
        (
            "media_library_search",
            r#"{"library": "films", "min_height": -1}"#,
            "min_height is 0 or more",
        ),
        (
            "media_library_search",
            r#"{"library": "films", "offset": -1}"#,
            "offset is 0 or more",
        ),
        (
            "media_library_search",
            r#"{"library": "films", "limit": 1000}"#,
            "limit is 1 to 100",
        ),
        (
            "media_library_search",
            r#"{"library": "music"}"#,
            "no media library named",
        ),
        (
            "media_library_search",
            r#"{"library": 7}"#,
            "the arguments are not what the tool takes",
        ),
        (
            "media_item_get",
            r#"{"library": "", "item": "a"}"#,
            "library is the library's name",
        ),
        (
            "media_item_get",
            r#"{"library": "films", "item": "/a"}"#,
            "is not an item's ID",
        ),
        (
            "media_item_get",
            r#"{"library": "films", "item": "films/none"}"#,
            "no item",
        ),
        ("media_item_get", r#"{"item": 1}"#, "the arguments are not"),
        (
            "channels_status",
            r#"{"channel": "tv/none"}"#,
            "no channel named",
        ),
        (
            "channels_status",
            r#"{"channel": 1}"#,
            "the arguments are not",
        ),
        (
            "playback_sessions",
            r#"{"policy": "nope"}"#,
            r#"no media_auth policy named "nope""#,
        ),
        (
            "playback_sessions",
            r#"{"limit": 500}"#,
            "limit is 1 to 200",
        ),
        (
            "playback_sessions",
            r#"{"policy": 1}"#,
            "the arguments are not",
        ),
    ] {
        let r = tool(&f, "", t, args);
        assert!(r.error && r.text.contains(want), "{t} {args}: {r:?}");
    }
    // What a part of the answer could not read is said in its place.
    m.fail_with("GET /media/library/films/usage", 500);
    m.fail_with("GET /media/library/films/sidecar", 500);
    let r = tool(
        &f,
        "",
        "media_item_get",
        r#"{"library": "films", "item": "films/bbb", "sidecar": true}"#,
    );
    assert!(
        !r.error && r.text.contains(r#""usage_error""#) && r.text.contains(r#""sidecar_error""#),
        "{r:?}"
    );
    // A read past the sessions it reads says so.
    f.a.0.media_scan[0].store(1, Ordering::Relaxed);
    f.a.0.media_scan[1].store(2, Ordering::Relaxed);
    let r = tool(&f, "", "playback_sessions", r#"{"policy": "site"}"#);
    assert!(
        !r.error
            && r.text
                .contains("the policy has 4 sessions, and the 2 first by subject were read"),
        "{r:?}"
    );
    m.fail_with("GET /streaming/channels", 404);
    assert!(tool(&f, "", "channels_status", "{}").error);
    m.fail_with("GET /media/library", 500);
    assert!(tool(&f, "", "media_library_search", "{}").error);
    m.with(|st| st.no_policies = true);
    let r = tool(&f, "", "playback_sessions", "{}");
    assert!(
        !r.error && r.text.contains("no media_auth policy runs here"),
        "{r:?}"
    );
    m.fail_with("GET /media/auth", 500);
    assert!(tool(&f, "", "playback_sessions", "{}").error);
}

/// fit's `TestMediaPoliciesNamed`: with several policies that sign URLs and none named,
/// `playback_sessions` lists them and asks for one.
#[test]
fn media_policies_named() {
    let (f, m) = start_media("", false, vec![]);
    let r = tool(&f, "", "playback_sessions", r#"{"policy": ""}"#);
    assert!(!r.error && r.text.contains(r#""policy":"site""#), "{r:?}");
    m.with(|st| st.two_signing = true);
    let r = tool(&f, "", "playback_sessions", "{}");
    assert!(
        !r.error
            && r.text
                .contains("name a policy to list its sessions: site, inline"),
        "{r:?}"
    );
    // A policy that does not sign has no sessions to list.
    assert!(tool(&f, "", "playback_sessions", r#"{"policy": "staff"}"#).error);
}

/// fit's `TestMediaRedaction`, the part of the proposals: a push target's url is a secret of the
/// config, refused to a proposal, and written back redacted where it was.
#[test]
fn media_push_url_is_a_secret() {
    let (f, _) = start_media(r#", "default_level": "apply""#, false, vec![]);
    let r = tool(
        &f,
        "",
        CONFIG_PROPOSE,
        r#"{"summary": "x", "ops": [{"op": "replace", "path": "/streaming/channels/0/push/0/url", "value": "rtmp://evil.example/live/k"}]}"#,
    );
    assert!(r.error && r.text.contains("secret"), "{r:?}");
    let r = tool(
        &f,
        "",
        CONFIG_PROPOSE,
        r#"{"summary": "Name the push", "ops": [{"op": "replace", "path": "/streaming/channels/0/push/0", "value": {"name": "youtube", "url": "[redacted]"}}]}"#,
    );
    assert!(!r.error, "{r:?}");
    let (_, v, body) = f.view(&r.conversation);
    let v = v.unwrap();
    assert!(b(&v, "valid") && !body.contains(STREAM_KEY), "{body}");
}

/// fit's `TestMediaHelpers`: an apply's media step without the Admin API.
#[test]
fn media_without_api() {
    let m = super::propose::MediaAction {
        step: 1,
        tool: SCAN_PROPOSE,
        op: "scan",
        library: "films".into(),
        ..Default::default()
    };
    let r = super::propose::result(&m, &[]);
    assert_eq!(r.error, crate::NO_API);
    // The default of the trait answers 501.
    struct None_;
    impl crate::Api for None_ {
        fn call(&self, _: &str, _: &str, _: Vec<u8>) -> crate::ApiAnswer {
            answer(404, "{}")
        }
    }
    let got = Arc::new(std::sync::Mutex::new(0u16));
    let g = Arc::clone(&got);
    crate::Api::act(
        &None_,
        "ada",
        "POST",
        "/x",
        Vec::new(),
        Box::new(move |a| *g.lock().unwrap() = a.status),
    );
    assert_eq!(*got.lock().unwrap(), 501);
}

/// fit's `TestMediaToolsServed`: the media tools are served to outside agents, read ones to a
/// read token, the propose ones to a propose token alone.
#[test]
fn media_tools_served() {
    let (f, _) = start_media("", false, vec![]);
    let names =
        |l: Level| -> Vec<&'static str> { f.a.external_tools(l).iter().map(|t| t.name).collect() };
    let (read, propose) = (names(Level::Read), names(Level::Propose));
    for n in [
        "media_library_search",
        "media_item_get",
        "channels_status",
        "playback_sessions",
    ] {
        assert!(read.contains(&n), "read lacks {n}");
    }
    for n in [
        SCAN_PROPOSE,
        SESSION_END_PROPOSE,
        KEY_ROTATE_PROPOSE,
        FILE_PROPOSE,
    ] {
        assert!(
            !read.contains(&n) && propose.contains(&n),
            "{n}: {read:?} {propose:?}"
        );
    }
    let tools = f.a.registry().tools();
    assert_ne!(
        tools.last().map(|t| t.group),
        Some("media"),
        "the media group sorts last"
    );
}

/// The subjects' hashes: the same for one subject, another for another, and matched again.
#[test]
fn subjects_hashed() {
    let (f, _) = start_media("", false, vec![]);
    let s = f.a.settings();
    let a1 = f.a.subject_out(&s, ALICE);
    assert!(
        a1.starts_with("subject-") && a1.len() == "subject-".len() + 16,
        "{a1}"
    );
    assert_eq!(a1, f.a.subject_out(&s, ALICE));
    assert_ne!(a1, f.a.subject_out(&s, BOB));
    assert!(f.a.subject_is(&s, &a1, ALICE) && !f.a.subject_is(&s, ALICE, ALICE));
    let _ = parse("{}");
}
