//! fit's `assistant/bt_test.go`, ported: the BitTorrent tools on a stand-in of the Admin API's
//! `/bittorrent` endpoints ([`super::fixture`]) and a scripted stand-in of a model.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines
)]

use std::sync::Arc;

use akit_config::assistant::Level;
use akit_config::value::{Value, parse};

use super::fixture::{self, BBB, FakeBt, NEW, PASSKEY, SINTEL};
use super::propose::{ADD, ADD_PROPOSE, PAUSE_PROPOSE, RESUME_PROPOSE, source_id};
use super::{redact_text, tracker_url, web_seed_url};
use crate::external::{External, ExternalResult, SOURCE_MCP};
use crate::proposal::CONFIG_PROPOSE;
use crate::standin::Turn;
use crate::testkit::*;

/// An assistant on the Admin API's stand-in over [`fixture::BASE`] and its BitTorrent
/// endpoints, with settings `extra`, whose model answers `turns`.
fn start_bt(extra: &str, turns: Vec<Turn>) -> (Fx, Arc<FakeBt>) {
    let cfgs = Fake::new(fixture::BASE);
    let bt = Arc::new(FakeBt::new());
    cfgs.with(|c| c.bt = Some(Arc::clone(&bt)));
    let f = start_on(cfgs, extra, turns, |_| {});
    (f, bt)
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

/// A read tool's result, which must not fail.
fn must_run(f: &Fx, name: &str, args: &str) -> String {
    let r = tool(f, "", name, args);
    assert!(!r.error, "{name} {args}: {r:?}");
    r.text
}

/// A tool's call that must fail, saying `want`.
fn want_err(f: &Fx, name: &str, args: &str, want: &str) {
    let r = tool(f, "", name, args);
    assert!(
        r.error && r.text.contains(want),
        "{name} {args}: {r:?}, want {want:?}"
    );
}

fn obj(text: &str) -> Value {
    parse(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn num(v: &Value, k: &str) -> f64 {
    match v.get(k) {
        Some(Value::Number(x)) => x.parse().unwrap(),
        _ => f64::NAN,
    }
}

/// fit's `TestBTToolsRead`: the read tools read the torrents, one torrent whole and the tracker
/// through the Admin API, computing the ratio and the time left, bounding files and peers, and
/// never handing over a passkey: no magnet link, trackers by scheme, host and last element, web
/// seeds without user or query, no peer IDs.
#[test]
fn bt_tools_read() {
    let (f, bt) = start_bt("", vec![]);
    let out = must_run(
        &f,
        "bt_torrents",
        r#"{"state": "downloading,paused", "category": "", "q": "s", "limit": 10}"#,
    );
    let list = obj(&out);
    let ts = arr(&list, "torrents");
    assert!(
        n(&list, "total") == 2
            && ts.len() == 2
            && s(list.get("alt_speed").unwrap(), "mode") == "auto",
        "{out}"
    );
    let t0 = &ts[0];
    assert!(
        num(t0, "ratio") == 1.5
            && num(t0, "eta_seconds") == 6.0
            && t0.get("magnet").is_none()
            && t0.get("uploaded").is_none()
            && t0.get("dir").is_none()
            && s(t0, "name") == "Sintel",
        "{out}"
    );
    assert!(
        ts[1].get("eta_seconds").is_none(),
        "a paused torrent has a time left: {out}"
    );
    assert_eq!(
        bt.req(0),
        "GET /bittorrent/torrents?category=&limit=10&offset=0&q=s&state=downloading%2Cpaused"
    );
    must_run(&f, "bt_torrents", "{}");
    assert_eq!(bt.req(2), "GET /bittorrent/torrents?limit=50&offset=0");
    want_err(&f, "bt_torrents", r#"{"limit": 201}"#, "limit is 1 to 200");
    want_err(&f, "bt_torrents", "[", "not");

    let out = must_run(
        &f,
        "bt_torrent",
        &format!(r#"{{"torrent": "{}"}}"#, SINTEL.to_uppercase()),
    );
    let one = obj(&out);
    let st = one.get("status").unwrap();
    let peers = arr(&one, "peers");
    assert!(
        num(st, "ratio") == 1.5
            && st.get("files").is_none()
            && arr(&one, "files").len() == 100
            && n(&one, "files_total") == 120
            && peers.len() == 50
            && n(&one, "peers_total") == 60
            && peers[0].get("id").is_none()
            && s(&peers[0], "client") == "Transmission 4.0",
        "{out}"
    );
    let trs = arr(&one, "trackers");
    let seeds = arr(&one, "web_seeds");
    assert!(
        s(&trs[0], "url") == "https://tracker.example/[redacted]/announce"
            && s(&trs[1], "url") == "udp://open.example:1337"
            && s(&trs[2], "url") == "[redacted]"
            && s(&seeds[0], "url") == "https://seed.example/files/sintel.mkv",
        "{out}"
    );
    // The trackers' state passes, their errors without the passkey.
    let (tr0, tr1) = (&trs[0], &trs[1]);
    let v2 = tr0.get("v2").unwrap();
    assert!(
        n(tr0, "fails") == 3
            && num(tr0, "seeders") == -1.0
            && s(tr0, "error").contains("https://tracker.example/[redacted]/announce")
            && s(tr0, "error").contains("connection refused")
            && b(v2, "refused")
            && s(v2, "error").contains("unregistered torrent [redacted]"),
        "{out}"
    );
    assert!(
        n(tr1, "interval") == 1800 && n(tr1, "seeders") == 40 && s(tr1, "warning") == "be nice",
        "{out}"
    );
    assert!(
        n(&seeds[0], "fails") == 2
            && s(&seeds[0], "error")
                == "GET https://seed.example/[redacted]/sintel.mkv: 404 Not Found",
        "{out}"
    );
    let src = arr(&one, "sources");
    assert!(
        src.len() == 2 && s(&src[0], "source") == "tracker" && n(&src[0], "connected") == 3,
        "{out}"
    );
    assert!(
        !out.contains(PASSKEY) && !out.contains("magnet:") && !out.contains("u:p@"),
        "a passkey reaches the model: {out}"
    );
    // A member running an earlier akit: web seeds as bare URLs.
    bt.with(|s| s.old_trackers = true);
    let out = must_run(&f, "bt_torrent", &format!(r#"{{"torrent": "{SINTEL}"}}"#));
    assert!(
        out.contains(r#""web_seeds":["https://seed.example/files/sintel.mkv"]"#)
            && out.contains(r#""url":"https://tracker.example/[redacted]/announce""#)
            && !out.contains(PASSKEY),
        "an earlier member's trackers: {out}"
    );
    bt.with(|s| s.old_trackers = false);
    want_err(
        &f,
        "bt_torrent",
        r#"{"torrent": "xyz"}"#,
        "torrent is a torrent's ID",
    );
    want_err(
        &f,
        "bt_torrent",
        &format!(r#"{{"torrent": "{NEW}"}}"#),
        "no such torrent",
    );
    want_err(&f, "bt_torrent", "[", "not");
    let out = must_run(
        &f,
        "bt_torrent",
        &format!(r#"{{"torrent": "{SINTEL}{}"}}"#, "0".repeat(24)),
    );
    assert!(out.contains(&format!(r#""id":"{SINTEL}""#)), "{out}");

    let out = must_run(&f, "bt_tracker_stats", "{}");
    assert!(
        out.contains(r#""announces":40"#)
            && out.contains(&format!(
                r#""swarms":[{{"completed":7,"info_hash":"{SINTEL}""#
            ))
            && out.contains(r#""swarms_total":2"#),
        "{out}"
    );
    assert_eq!(bt.last(), "GET /bittorrent/tracker/torrents?limit=50");

    let out = must_run(
        &f,
        "bt_rss",
        r#"{"feed": "shows", "outcome": "added", "items": 5}"#,
    );
    assert!(
        out.contains(r#""url":"https://rss.example/[redacted]/shows.xml""#)
            && out.contains(r#""title":"Show S01E01""#)
            && out.contains(r#""items_total":3"#)
            && out.contains(r#""rules":[{"added":1,"category":"films""#)
            && !out.contains(PASSKEY),
        "{out}"
    );
    assert_eq!(
        bt.last(),
        "GET /bittorrent/rss/items?feed=shows&limit=5&outcome=added"
    );
    let out = must_run(&f, "bt_rss", r#"{"items": 0}"#);
    assert!(
        !out.contains(r#""items""#) && bt.last() == "GET /bittorrent/rss",
        "{out} {}",
        bt.last()
    );
    want_err(&f, "bt_rss", r#"{"items": 101}"#, "items is 0 to 100");

    bt.with(|s| s.down = true);
    for (name, args) in [
        ("bt_torrents", "{}".to_owned()),
        ("bt_torrent", format!(r#"{{"torrent": "{SINTEL}"}}"#)),
        ("bt_tracker_stats", "{}".to_owned()),
        ("bt_rss", "{}".to_owned()),
    ] {
        want_err(&f, name, &args, "does not run here");
    }
    assert!(
        bt.changed().is_empty(),
        "reading changed {:?}",
        bt.changed()
    );
}

fn media_of(v: &Value) -> &[Value] {
    arr(v, "media")
}

fn torrents_of(m: &Value) -> &[Value] {
    arr(m, "torrents")
}

/// fit's `TestBTProposal`: adding, pausing and resuming torrents are proposed in a chat, change
/// nothing until applied, and are applied in order on the confirm, as the person who applies
/// them, after the config change of the same proposal; one that fails leaves the others done.
#[test]
fn bt_proposal() {
    let (f, bt) = start_bt(
        r#", "default_level": "apply""#,
        vec![
            calls(&[
                (
                    ADD_PROPOSE,
                    &format!(
                        r#"{{"summary": "Add the new film", "magnet": "magnet:?xt=urn:btih:{NEW}&dn=New", "category": "films", "sequential": true}}"#
                    ),
                ),
                (
                    PAUSE_PROPOSE,
                    &format!(
                        r#"{{"summary": "Pause Sintel and BBB", "torrents": ["{SINTEL}", "{BBB}"]}}"#
                    ),
                ),
                (
                    RESUME_PROPOSE,
                    &format!(r#"{{"summary": "Resume BBB", "torrents": ["{BBB}"]}}"#),
                ),
            ]),
            text("Proposed: add New in films, pause Sintel, resume BBB."),
        ],
    );
    let c = f.chat(r#"{"message": "add this film and pause sintel"}"#);
    assert!(c.end().is_some(), "{:?}", c.err());
    let res = c.of("tool_result");
    assert!(
        res.len() == 3
            && res.iter().all(|r| !b(r, "error"))
            && s(res[1], "content").contains("Big Buck Bunny")
            && s(res[1], "content").contains("paused already"),
        "{res:?}"
    );
    assert!(
        bt.changed().is_empty(),
        "proposing changed {:?}",
        bt.changed()
    );
    let conv = c.conv();
    let (_, v, body) = f.view(&conv);
    let v = v.unwrap();
    let md = media_of(&v);
    assert!(
        b(&v, "valid")
            && s(&v, "kind").is_empty()
            && md.len() == 3
            && s(&md[0], "op") == ADD
            && s(&torrents_of(&md[0])[0], "id") == NEW
            && torrents_of(&md[1]).len() == 1
            && s(&torrents_of(&md[1])[0], "name") == "Sintel"
            && s(&torrents_of(&md[2])[0], "id") == BBB,
        "{body}"
    );
    let (st, out) = f.apply_it(&conv, &v);
    let mr = arr(&out, "media");
    let result = |i: usize| crate::json::compact(mr[i].get("result").unwrap());
    assert!(
        st == 200
            && s(&out, "outcome") == "applied"
            && mr.len() == 3
            && result(0).contains(&format!(r#""id":"{NEW}""#))
            && result(1).contains(r#""paused":1"#)
            && result(2).contains(r#""resumed":1"#),
        "{st} {out:?}"
    );
    assert_eq!(
        bt.changed(),
        vec![
            format!(
                r#"POST /bittorrent/torrents ada {{"category":"films","magnet":"magnet:?xt=urn:btih:{NEW}&dn=New","paused":false,"sequential":true}}"#
            ),
            format!(r#"POST /bittorrent/torrents/{SINTEL} ada {{"action":"pause"}}"#),
            format!(r#"POST /bittorrent/torrents/{BBB} ada {{"action":"resume"}}"#),
        ]
    );
    let e = f.audit("");
    assert!(
        s(&e[0], "kind") == "apply" && s(&e[0], "outcome") == "applied",
        "{e:?}"
    );

    // With a config change, a URL, a torrent gone and a failure: the config first, then the
    // steps, the outcome partial.
    let r = tool(
        &f,
        "",
        CONFIG_PROPOSE,
        r#"{"summary": "Another listener", "members": {"listeners": [{"name": "web", "address": "127.0.0.1:0"}, {"name": "b", "address": "127.0.0.1:0"}]}}"#,
    );
    assert!(!r.error, "{r:?}");
    let conv = r.conversation;
    for (t, args) in [
        (
            ADD_PROPOSE,
            r#"{"summary": "Add by URL", "url": "https://example.com/x.torrent", "paused": true}"#
                .to_owned(),
        ),
        (
            RESUME_PROPOSE,
            format!(r#"{{"summary": "Resume Sintel", "torrents": ["{SINTEL}"]}}"#),
        ),
    ] {
        let r = tool(&f, &conv, t, &args);
        assert!(!r.error, "{t}: {r:?}");
    }
    bt.with(|s| {
        s.fail.insert("POST /bittorrent/torrents".into(), 502);
        s.held.remove(SINTEL);
    });
    let (_, v, body) = f.view(&conv);
    // Sintel is gone: the step no longer checks.
    assert!(
        !b(&v.unwrap(), "valid"),
        "a step on a torrent gone checks: {body}"
    );
    bt.with(|s| s.held.insert(SINTEL.into()));
    let (_, v, body) = f.view(&conv);
    let v = v.unwrap();
    assert!(b(&v, "valid") && s(&v, "kind") == "patch", "{body}");
    bt.with(|s| s.held.remove(SINTEL));
    // Gone between the view and the apply: the check refuses it again.
    let (st, out) = f.apply_it(&conv, &v);
    assert_eq!(st, 422, "{out:?}");
    bt.with(|s| s.held.insert(SINTEL.into()));
    let (st, out) = f.apply_it(&conv, &v);
    let mr = arr(&out, "media");
    assert!(
        st == 200
            && s(&out, "outcome") == "partial"
            && n(&out, "version") == 2
            && s(&mr[0], "error") == "scripted failure"
            && s(&mr[1], "error").is_empty(),
        "{st} {out:?}"
    );
    assert_eq!(f.cfgs.changed().len(), 1, "{:?}", f.cfgs.changed());
    let got = bt.changed();
    let add = &got[got.len() - 2];
    assert!(
        add.contains(r#""url":"https://example.com/x.torrent""#)
            && add.contains(r#""paused":true"#),
        "{got:?}"
    );
}

/// fit's `TestBTProposeChecks`: each BitTorrent step is checked on what runs now, and one that
/// is wrong is refused, saying why, and not added.
#[test]
fn bt_propose_checks() {
    let (f, bt) = start_bt(r#", "default_level": "apply""#, vec![]);
    let sum = r#""summary": "x", "#;
    let long = "a".repeat(9000);
    let up = SINTEL.to_uppercase();
    for (t, args, want) in [
        (
            ADD_PROPOSE,
            r#"{"summary": "x"}"#.to_owned(),
            "by magnet or by url, one of them",
        ),
        (
            ADD_PROPOSE,
            format!(
                r#"{{{sum}"magnet": "magnet:?xt=urn:btih:{NEW}", "url": "https://x/y.torrent"}}"#
            ),
            "one of them",
        ),
        (
            ADD_PROPOSE,
            format!(r#"{{{sum}"magnet": "magnet:?dn=x"}}"#),
            "a magnet link that names its torrent",
        ),
        (
            ADD_PROPOSE,
            format!(r#"{{{sum}"url": "ftp://x/y.torrent"}}"#),
            "http or https URL",
        ),
        (
            ADD_PROPOSE,
            format!(r#"{{{sum}"url": "https://x/{long}"}}"#),
            "at most 8192 bytes",
        ),
        (
            ADD_PROPOSE,
            format!(r#"{{{sum}"magnet": "magnet:?xt=urn:btih:{SINTEL}"}}"#),
            r#"holds this torrent already, as "Sintel""#,
        ),
        (
            ADD_PROPOSE,
            format!(r#"{{{sum}"magnet": "magnet:?xt=urn:btih:{NEW}", "category": "music"}}"#),
            r#"no category "music"; it has films"#,
        ),
        (
            PAUSE_PROPOSE,
            format!(r#"{{{sum}"torrents": []}}"#),
            "torrents are 1 to 100",
        ),
        (
            PAUSE_PROPOSE,
            format!(r#"{{{sum}"torrents": ["nothex"]}}"#),
            "torrent is a torrent's ID",
        ),
        (
            PAUSE_PROPOSE,
            format!(r#"{{{sum}"torrents": ["{SINTEL}", "{up}"]}}"#),
            "named twice",
        ),
        (
            PAUSE_PROPOSE,
            format!(r#"{{{sum}"torrents": ["{NEW}"]}}"#),
            "no such torrent",
        ),
        (
            PAUSE_PROPOSE,
            format!(r#"{{{sum}"torrents": ["{BBB}"]}}"#),
            "every torrent named is paused already",
        ),
        (
            RESUME_PROPOSE,
            format!(r#"{{{sum}"torrents": ["{SINTEL}"]}}"#),
            "every torrent named is not paused already",
        ),
        (
            ADD_PROPOSE,
            format!(r#"{{"summary": "", "magnet": "magnet:?xt=urn:btih:{NEW}"}}"#),
            "summary is 1 to",
        ),
    ] {
        let r = tool(&f, "", t, &args);
        assert!(
            r.error && r.text.contains(want),
            "{t} {args}: {r:?}, want {want:?}"
        );
    }
    // One step per torrent and operation; one add per source.
    let r = tool(
        &f,
        "",
        PAUSE_PROPOSE,
        &format!(r#"{{"summary": "Pause", "torrents": ["{SINTEL}"]}}"#),
    );
    assert!(!r.error, "{r:?}");
    let r2 = tool(
        &f,
        &r.conversation,
        PAUSE_PROPOSE,
        &format!(r#"{{"summary": "Pause again", "torrents": ["{SINTEL}"]}}"#),
    );
    assert!(
        r2.error && r2.text.contains(&format!("names {SINTEL} already")),
        "{r2:?}"
    );
    let r = tool(
        &f,
        "",
        ADD_PROPOSE,
        r#"{"summary": "Add", "url": "https://x/y.torrent"}"#,
    );
    let r2 = tool(
        &f,
        &r.conversation,
        ADD_PROPOSE,
        r#"{"summary": "Add again", "url": "https://x/y.torrent"}"#,
    );
    assert!(
        r2.error && r2.text.contains("adds this torrent already"),
        "{r2:?}"
    );
    // A torrent bt_stream added on the fly is kept, with a warning.
    bt.with(|s| {
        s.held.insert(NEW.into());
        s.temp.insert(NEW.into());
    });
    let r = tool(
        &f,
        "",
        ADD_PROPOSE,
        &format!(r#"{{"summary": "Keep it", "magnet": "magnet:?xt=urn:btih:{NEW}"}}"#),
    );
    assert!(!r.error && r.text.contains("on the fly"), "{r:?}");
    // A client without categories, and without the role.
    f.cfgs.with(|c| {
        c.versions
            .push(r#"{"bittorrent": {"client": {"listen": ":1", "data_dir": "/x"}}}"#.into());
    });
    let r = tool(
        &f,
        "",
        ADD_PROPOSE,
        r#"{"summary": "x", "url": "https://x/z.torrent", "category": "films"}"#,
    );
    assert!(r.error && r.text.contains("has no categories"), "{r:?}");
    bt.with(|s| s.down = true);
    let r = tool(
        &f,
        "",
        ADD_PROPOSE,
        r#"{"summary": "x", "url": "https://x/z.torrent"}"#,
    );
    assert!(r.error && r.text.contains("does not run here"), "{r:?}");
    assert!(
        bt.changed().is_empty(),
        "proposing changed {:?}",
        bt.changed()
    );
}

/// fit's `TestBTToolsServed`: the read tools go to a read token, the propose ones to a propose
/// token only, in their own group, and a manager reads a member's torrents.
#[test]
fn bt_tools_served() {
    let (f, _) = start_bt("", vec![]);
    let names =
        |l: Level| -> Vec<&'static str> { f.a.external_tools(l).iter().map(|t| t.name).collect() };
    let (read, propose) = (names(Level::Read), names(Level::Propose));
    for n in ["bt_torrents", "bt_torrent", "bt_tracker_stats", "bt_rss"] {
        assert!(
            read.contains(&n) && crate::cluster::MEMBER_TOOLS.contains(&n),
            "read lacks {n}"
        );
    }
    let tools = f.a.registry().tools();
    for n in [ADD_PROPOSE, PAUSE_PROPOSE, RESUME_PROPOSE] {
        assert!(
            !read.contains(&n) && propose.contains(&n),
            "{n}: {read:?} {propose:?}"
        );
        assert_eq!(
            tools.iter().find(|t| t.name == n).map(|t| t.group),
            Some(super::GROUP),
            "{n}"
        );
    }
}

/// fit's `TestBTHelpers`.
#[test]
fn bt_helpers() {
    for (input, want) in [
        ("https://t.example/announce", "https://t.example/announce"),
        (
            "https://t.example/k/announce?x=1",
            "https://t.example/[redacted]/announce",
        ),
        ("udp://t.example:80", "udp://t.example:80"),
        ("/announce", "[redacted]"),
        (
            "http://u:p@t.example/a/b/c",
            "http://t.example/[redacted]/c",
        ),
    ] {
        assert_eq!(tracker_url(input), want, "{input}");
    }
    assert_eq!(web_seed_url("x"), "[redacted]");
    // An error's or a warning's text: its URLs as tracker_url gives them, the secret parts of
    // the tracker's URL wherever they are.
    for (text, raw, want) in [
        (
            r#"Get "http://t.example/abcdef123/announce?x=1": EOF"#,
            "http://t.example/abcdef123/announce",
            r#"Get "http://t.example/[redacted]/announce": EOF"#,
        ),
        (
            "passkey abcdef123 unknown",
            "http://t.example/abcdef123/announce",
            "passkey [redacted] unknown",
        ),
        (
            "bad token qwerty99.",
            "http://t.example/a?token=qwerty99",
            "bad token [redacted].",
        ),
        (
            "user alice:secret1 refused",
            "http://alice:secret1@t.example/a",
            "user [redacted] refused",
        ),
        (
            "see udp://t.example:80/x, then",
            "::bad",
            "see udp://t.example:80/x, then",
        ),
        (
            "short ab refused",
            "http://t.example/ab/announce",
            "short ab refused",
        ),
    ] {
        assert_eq!(redact_text(text, raw), want, "{text}");
    }
    let v2 = format!("magnet:?xt=urn:btmh:1220{}", "ab".repeat(32));
    assert_eq!(source_id(&v2).unwrap(), "ab".repeat(20));
}
