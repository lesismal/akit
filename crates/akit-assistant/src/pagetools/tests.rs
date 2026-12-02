//! fit's `pagetools_test.go`: the page tools offered by level and page, a draft checked in akit
//! and answered by the page over the chat's stream, the bounded wait, and the answers refused.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines
)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use akit_config::assistant::Level;
use akit_config::value::{Value, parse};

use super::{
    MAX_FILL, MAX_FILL_VALUE, PAGE_EDIT, PAGE_FILL, PAGE_GET, PAGE_REVERT, check_page_edit,
    check_page_fill, editable_of,
};
use crate::json::{self, compact};
use crate::proposal::CONFIG_PROPOSE;
use crate::testkit::{Fx, SECRET, arr, b, calls, has_tool, s, start, system, text};

/// The page context of a page that edits routes, as the panel sends it.
const ROUTES_PAGE: &str = r#"{"module": "gw.http", "page": "routes", "title": "Routes", "editable": {"members": ["routes"], "formats": ["conf", "yaml", "json"], "tab": "ui"}}"#;

/// The page context of a page that shows a form, not the config: the fields `page_fill` may
/// set (I214, fit's I243).
const FORM_PAGE: &str = r#"{"module": "llm.node", "page": "settings", "title": "Settings", "editable": {"members": [], "form": "page", "fields": [{"field": "f1", "type": "text", "label": "Name", "value": "mac"}, {"field": "f2", "type": "checkbox", "label": "Enabled", "checked": false}, {"field": "f3", "type": "password", "label": "Key", "secret": true}]}}"#;

/// A chat's events, as [`stream`] read them: each message's data.
struct Events(Vec<Value>);

impl Events {
    fn of(&self, typ: &str) -> Vec<&Value> {
        self.0.iter().filter(|d| s(d, "type") == typ).collect()
    }

    /// The end's reason, when the chat ended with an answer or a limit.
    fn end(&self) -> Option<String> {
        self.of("done").first().map(|d| s(d, "reason").to_owned())
    }

    fn conv(&self) -> String {
        s(self.of("start")[0], "conversation").to_owned()
    }
}

/// Sends `body` to `POST /api/chat` as `f`'s user and reads its stream as it comes: each event's
/// data is handed to `on`, which answers the page's calls as the open page does; `on` returning
/// false drops the connection, as a browser that leaves.
fn stream(f: &Fx, body: &str, mut on: impl FnMut(&Value) -> bool) -> Events {
    let mut st = TcpStream::connect(f.addr).unwrap();
    st.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(
        st,
        "POST /api/m/ai/api/chat HTTP/1.1\r\nHost: x\r\nConnection: close\r\nX-Test-User: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        f.user,
        body.len()
    )
    .unwrap();
    let mut raw: Vec<u8> = Vec::new();
    let mut head_done = false;
    let mut chunked = false;
    let mut pos = 0usize;
    let mut text = String::new();
    let mut events = Vec::new();
    let mut buf = [0u8; 16 << 10];
    loop {
        let n = st.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if !head_done {
            let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&raw[..i]).to_ascii_lowercase();
            assert!(head.starts_with("http/1.1 200"), "{head}");
            chunked = head.contains("transfer-encoding: chunked");
            head_done = true;
            pos = i + 4;
        }
        // What came of the body: whole chunks, or all of it.
        if chunked {
            loop {
                let rest = &raw[pos..];
                let Some(i) = rest.windows(2).position(|w| w == b"\r\n") else {
                    break;
                };
                let size =
                    usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap();
                if rest.len() < i + 2 + size + 2 {
                    break;
                }
                text.push_str(&String::from_utf8_lossy(&rest[i + 2..i + 2 + size]));
                pos += i + 2 + size + 2;
            }
        } else {
            text.push_str(&String::from_utf8_lossy(&raw[pos..]));
            pos = raw.len();
        }
        while let Some(i) = text.find("\n\n") {
            let msg: String = text.drain(..i + 2).collect();
            for l in msg.lines() {
                if let Some(d) = l.strip_prefix("data: ") {
                    let v = parse(d).unwrap();
                    let go = on(&v);
                    events.push(v);
                    if !go {
                        return Events(events);
                    }
                }
            }
        }
    }
    Events(events)
}

/// Answers the page's call `e` of the conversation `conv` with `answer`, the body's `result` or
/// `error` as members.
fn answer(f: &Fx, conv: &str, e: &Value, answer: &str) -> (u16, String) {
    f.post(
        "/api/chat/page",
        &format!(
            r#"{{"conversation": "{conv}", "id": "{}", {answer}}}"#,
            s(e, "id")
        ),
    )
}

/// fit's `TestPageEditDraft`: asked on a page to change a value, the assistant reads the page and
/// drafts the change into it through the page tools; the page's answers are the calls' results,
/// redacted; no config request is made, and the audit log has the calls as tool calls, never as
/// a change.
#[test]
fn page_edit_draft() {
    let edit = r#"{"summary": "Send /api to app2", "ops": [{"op": "replace", "path": "/routes/0/handler/params/upstream", "value": "app2"}]}"#;
    let f = start(
        r#", "default_level": "edit""#,
        vec![
            calls(&[(PAGE_GET, "{}"), (PAGE_EDIT, edit)]),
            text("I drafted it on the page: review it and click Save and apply."),
        ],
    );
    let mut conv = String::new();
    let mut seen = Vec::new();
    let ev = stream(
        &f,
        &format!(r#"{{"message": "send /api to app2", "page": {ROUTES_PAGE}}}"#),
        |e| {
            match s(e, "type") {
                "start" => s(e, "conversation").clone_into(&mut conv),
                "page_call" => {
                    seen.push(e.clone());
                    let body = if s(e, "name") == PAGE_GET {
                        format!(
                            r#""result": {{"members": ["routes"], "tab": "ui", "unsaved": false, "draft": {{"routes": [{{"name": "api", "middleware": [{{"module": "headers", "params": {{"secret": "{SECRET}"}}}}]}}]}}}}"#
                        )
                    } else {
                        r#""result": {"drafted": true, "changed": ["routes[0].handler.params.upstream"], "note": "Authorization: Bearer abcdefghijklmnop1234"}"#.to_owned()
                    };
                    let (status, out) = answer(&f, &conv, e, &body);
                    assert_eq!(status, 200, "{out}");
                }
                _ => {}
            }
            true
        },
    );
    assert_eq!(ev.end().as_deref(), Some("answer"), "{:?}", ev.0);
    assert!(
        seen.len() == 2
            && s(&seen[0], "name") == PAGE_GET
            && s(&seen[1], "name") == PAGE_EDIT
            && compact(seen[1].get("arguments").unwrap()) == compact(&parse(edit).unwrap()),
        "{seen:?}"
    );
    let res = ev.of("tool_result");
    assert_eq!(res.len(), 2, "{res:?}");
    let (r0, r1) = (s(res[0], "content"), s(res[1], "content"));
    assert!(
        !b(res[0], "error")
            && !b(res[1], "error")
            && !r0.contains(SECRET)
            && r0.contains(r#""secret":"[redacted]""#)
            && r1.contains(r#""drafted":true"#)
            && !r1.contains("abcdefghijklmnop1234"),
        "{res:?}"
    );
    // Nothing was asked of the config.
    assert!(f.cfgs.changed().is_empty(), "{:?}", f.cfgs.changed());
    assert_eq!(f.cfgs.current().0, 1);
    let reqs = f.model_calls();
    let sys = system(&reqs[0]);
    assert!(
        sys.contains("Page drafts:")
            && sys.contains(r#""editable":{"members":["routes"]"#)
            && sys.contains("describe it, and the page"),
        "{sys}"
    );
    assert!(has_tool(&reqs[0], PAGE_EDIT) && has_tool(&reqs[0], PAGE_REVERT));
    assert!(!has_tool(&reqs[0], CONFIG_PROPOSE));
    f.no_secrets();
    let entries = f.audit("");
    assert!(
        entries.len() == 1
            && s(&entries[0], "kind") == "chat"
            && entries[0].get("proposal").is_none_or(|p| *p == Value::Null)
            && arr(&entries[0], "calls").len() == 2
            && s(&arr(&entries[0], "calls")[1], "tool") == PAGE_EDIT
            && !b(&arr(&entries[0], "calls")[1], "error"),
        "{entries:?}"
    );
    // The call answered is not waited for any more.
    let (status, _) = answer(&f, &conv, &seen[1], r#""result": {}"#);
    assert_eq!(status, 409);
}

/// fit's `TestPageToolsOffered`: a read user gets `page_get` only, an edit user all three, and
/// nobody gets them without a page that edits the config; a skill naming them offers them on such
/// a page, and is told why without one.
#[test]
fn page_tools_offered() {
    let f = start(
        r#", "default_level": "edit", "users": [{"username": "bob", "level": "read"}]"#,
        vec![text("ok")],
    );
    let bob = f.as_user("bob");
    for (who, page, get, edits, prompt) in [
        (&f, ROUTES_PAGE, true, true, "Page drafts:"),
        (
            &bob,
            ROUTES_PAGE,
            true,
            false,
            "page_get reads what the open page holds",
        ),
        (
            &f,
            r#"{"module": "gw.overview", "page": "overview", "title": "Overview"}"#,
            false,
            false,
            "",
        ),
        (
            &f,
            r#"{"module": "x", "editable": {"members": ["admin"]}}"#,
            false,
            false,
            "",
        ),
        (
            &f,
            r#"{"module": "x", "editable": "nonsense"}"#,
            false,
            false,
            "",
        ),
        (&f, FORM_PAGE, true, false, "Page forms:"),
        (
            &bob,
            FORM_PAGE,
            true,
            false,
            "page_get reads what the open page holds",
        ),
    ] {
        let c = who.chat(&format!(r#"{{"message": "hi", "page": {page}}}"#));
        assert!(c.end().is_some(), "{:?}", c.err());
        let reqs = f.model_calls();
        let r = reqs.last().unwrap();
        // An edit user on a form page fills it, and may take the fills back (I214).
        let fills = page == FORM_PAGE && std::ptr::eq(who, &f);
        assert!(
            has_tool(r, PAGE_GET) == get
                && has_tool(r, PAGE_EDIT) == edits
                && has_tool(r, PAGE_REVERT) == (edits || fills)
                && has_tool(r, PAGE_FILL) == fills,
            "{page}"
        );
        let sys = system(r);
        if prompt.is_empty() {
            assert!(!sys.contains("page_get"), "{page}: {sys}");
        } else {
            assert!(sys.contains(prompt), "{page}: {sys}");
        }
    }
    // A skill that names the page tools offers them on such a page.
    let c = f.chat(&format!(
        r#"{{"message": "/route-builder answer /x with 200", "page": {ROUTES_PAGE}}}"#
    ));
    assert!(c.end().is_some(), "{:?}", c.err());
    let reqs = f.model_calls();
    let r = reqs.last().unwrap();
    assert!(has_tool(r, PAGE_EDIT) && !has_tool(r, CONFIG_PROPOSE));
    assert!(system(r).contains("draft the change there instead"));
    // Without the page, the page tools go, and the skill is told why.
    let c = f.chat(r#"{"message": "/route-builder answer /x with 200"}"#);
    assert!(c.end().is_some(), "{:?}", c.err());
    let reqs = f.model_calls();
    let r = reqs.last().unwrap();
    assert!(!has_tool(r, PAGE_EDIT));
    assert!(
        system(r).contains("page_edit (no open page edits the config)"),
        "{}",
        system(r)
    );
}

/// fit's `TestPageEditChecked`: what akit refuses of a `page_edit` call before the page gets it,
/// each with why; and the drafts that pass.
#[test]
fn page_edit_checked() {
    let page = r#"{"editable": {"members": ["routes", "routes", "", "admin"], "formats": ["conf", "json"]}}"#;
    let check = |level, args: &str| check_page_edit(args, level, page);
    let conf_bad = format!(
        r#"{{"summary": "s", "text": "{}", "format": "conf"}}"#,
        r"x 1\n".repeat(12)
    );
    for (args, want) in [
        (
            r#"{"summary": "s", "members": {"upstreams": []}}"#,
            "edits routes, not upstreams: a change no open page can hold is proposed instead, with config_propose",
        ),
        (
            r#"{"summary": "s", "ops": [{"op": "add", "path": "/admin/max_conns", "value": 1}]}"#,
            "admin is out of the assistant's reach",
        ),
        (
            r#"{"summary": "s", "ops": [{"op": "replace", "path": "/routes/0/middleware/0/params/secret", "value": "x"}]}"#,
            "/routes/0/middleware/0/params/secret is a secret field",
        ),
        (
            r#"{"summary": "s", "ops": [{"op": "remove", "path": "/routes/0/basic_auth/password_hash"}]}"#,
            "is a secret field",
        ),
        (
            r#"{"summary": "s", "members": {"routes": [{"name": "a", "middleware": [{"params": {"password": "hunter2"}}]}]}}"#,
            "/routes/0/middleware/0/params/password holds a secret",
        ),
        (
            r#"{"summary": "s", "members": {"routes": [{"name": "a", "token": 5}]}}"#,
            "/routes/0/token holds a secret",
        ),
        (
            r#"{"summary": "s", "ops": [{"op": "move", "path": "/routes/0"}]}"#,
            r#"op is add, replace or remove, not "move""#,
        ),
        (
            r#"{"summary": "s", "ops": [{"op": "add", "path": "routes"}]}"#,
            "is not a JSON pointer",
        ),
        (
            r#"{"summary": "s", "ops": [{"op": "add", "path": ""}]}"#,
            "the path names the whole config",
        ),
        (
            r#"{"summary": "s", "ops": [{"op": "add", "path": "/routes/-"}]}"#,
            "add needs a value",
        ),
        (
            r#"{"summary": "s", "ops": [{"op": "add", "path": "/upstreams/-", "value": 1}]}"#,
            "ops[0]: the open page edits routes, not upstreams",
        ),
        (
            r#"{"summary": "s", "members": [1]}"#,
            "members is not a JSON object",
        ),
        (
            r#"{"summary": "s", "members": {"routes": []}, "text": "x", "format": "json"}"#,
            "give either members and ops, or text",
        ),
        (
            r#"{"summary": "s"}"#,
            "give either members and ops, or text",
        ),
        (
            r#"{"ops": [{"op": "remove", "path": "/routes/0"}]}"#,
            "say in summary",
        ),
        (
            r#"{"summary": "s", "text": "routes: [", "format": "yaml"}"#,
            "the page has no yaml tab",
        ),
        (
            r#"{"summary": "s", "text": "x", "format": "toml"}"#,
            r#"format is conf, yaml or json, not "toml""#,
        ),
        (
            r#"{"summary": "s", "text": "{\"routes\": [", "format": "json"}"#,
            "the text does not parse as json",
        ),
        (
            r#"{"summary": "s", "text": "routes {\n", "format": "conf"}"#,
            "the text does not parse as conf",
        ),
        (
            r#"{"summary": "s", "text": "{\"upstreams\": []}", "format": "json"}"#,
            "edits routes, not upstreams",
        ),
        (
            r#"{"summary": "s", "text": "{\"routes\": [{\"name\": \"a\", \"middleware\": [{\"params\": {\"secret\": \"zz\"}}]}]}", "format": "json"}"#,
            "holds a secret",
        ),
        (
            r#"{"summary": "s", "text": "[1]", "format": "json"}"#,
            "does not parse",
        ),
        (&conf_bad, "does not parse as conf"),
        (
            r#"{"summary": 1}"#,
            "the arguments are not what the tool takes",
        ),
    ] {
        match check(Level::Propose, args) {
            Err(e) => assert!(e.contains(want), "{args}: {e}, want {want:?}"),
            Ok(out) => panic!("{args}: {out}, want {want:?}"),
        }
    }
    let e = check(
        Level::Edit,
        r#"{"summary": "s", "members": {"upstreams": []}}"#,
    )
    .unwrap_err();
    assert!(
        e.contains("describe the change, and the page that edits it"),
        "{e}"
    );
    let e = check_page_edit(r#"{"summary": "s"}"#, Level::Edit, "").unwrap_err();
    assert!(e.contains("no open page edits the config"), "{e}");
    for args in [
        r#"{"summary": "s", "members": {"routes": [{"name": "a", "middleware": [{"params": {"secret": "[redacted]"}}]}]}}"#,
        r#"{"summary": "s", "members": {"routes": null}}"#,
        r#"{"summary": "s", "ops": [{"op": "remove", "path": "/routes/0"}, {"op": "add", "path": "/routes/-", "value": {"name": "b", "match": {"path": ["/b"]}}}]}"#,
        r#"{"summary": "s", "text": "{\"routes\": [{\"name\": \"a\", \"middleware\": [{\"params\": {\"secret\": \"[redacted]\"}}]}]}", "format": "json"}"#,
        r#"{"summary": "s", "text": "routes {\n  name \"a\"\n}\n", "format": "conf"}"#,
    ] {
        assert_eq!(check(Level::Edit, args).as_deref(), Ok(args), "{args}");
    }
    assert_eq!(
        editable_of(r#"{"editable": {"members": ["admin", ""]}}"#),
        None
    );
}

/// fit's `TestPageEditRefusedInChat`: a draft refused by akit's check, or over its bound, never
/// reaches the page; the model is told why, and a change no page can hold becomes a proposal.
#[test]
fn page_edit_refused_in_chat() {
    let big = format!(
        r#"{{"summary": "big", "text": "{}", "format": "json"}}"#,
        "x".repeat(super::MAX_DRAFT_BYTES)
    );
    let f = start(
        r#", "default_level": "propose""#,
        vec![
            calls(&[
                (
                    PAGE_EDIT,
                    r#"{"summary": "an upstream", "members": {"upstreams": [{"name": "app2", "addresses": ["10.0.0.9:80"]}]}}"#,
                ),
                (PAGE_EDIT, &big),
                (
                    PAGE_EDIT,
                    r#"{"summary": "a secret", "ops": [{"op": "replace", "path": "/routes/0/middleware/0/params/secret", "value": "x"}]}"#,
                ),
                (
                    CONFIG_PROPOSE,
                    r#"{"summary": "an upstream", "members": {"upstreams": [{"name": "app", "addresses": ["10.0.0.7:9000"]}, {"name": "app2", "addresses": ["10.0.0.9:80"]}]}}"#,
                ),
            ]),
            text("The routes page cannot hold an upstream, so I proposed it."),
        ],
    );
    let mut reached = 0;
    let ev = stream(
        &f,
        &format!(r#"{{"message": "add an upstream app2", "page": {ROUTES_PAGE}}}"#),
        |e| {
            if s(e, "type") == "page_call" {
                reached += 1;
            }
            true
        },
    );
    assert_eq!(ev.end().as_deref(), Some("answer"), "{:?}", ev.0);
    assert_eq!(reached, 0, "a refused draft reached the page");
    let res = ev.of("tool_result");
    assert_eq!(res.len(), 4, "{res:?}");
    let c = |i: usize| s(res[i], "content").to_owned();
    assert!(
        b(res[0], "error") && c(0).contains("proposed instead, with config_propose"),
        "{}",
        c(0)
    );
    assert!(
        b(res[1], "error") && c(1).contains("over the page's bound of 262144"),
        "{}",
        c(1)
    );
    assert!(
        b(res[2], "error") && c(2).contains("secret field"),
        "{}",
        c(2)
    );
    assert!(!b(res[3], "error"), "{}", c(3));
    assert_eq!(ev.of("proposal").len(), 1);
    let (_, v, body) = f.view(&ev.conv());
    assert!(v.is_some_and(|v| b(&v, "valid")), "{body}");
    assert!(f.cfgs.changed().is_empty());
}

/// fit's `TestPageWait`: the wait for the page is bounded: a page that does not answer fails the
/// call, a page's error is the call's, and a browser that leaves ends the wait with the chat.
#[test]
fn page_wait() {
    let f = start(
        r#", "default_level": "edit""#,
        vec![
            calls(&[(PAGE_REVERT, "{}"), (PAGE_REVERT, "{}")]),
            text("The page did not answer."),
        ],
    );
    f.a.set_page_timeout(Duration::from_millis(200));
    let mut conv = String::new();
    let mut seen = Vec::new();
    let ev = stream(
        &f,
        &format!(r#"{{"message": "undo it", "page": {ROUTES_PAGE}}}"#),
        |e| {
            match s(e, "type") {
                "start" => s(e, "conversation").clone_into(&mut conv),
                "page_call" => {
                    seen.push(e.clone());
                    // The second call is left unanswered.
                    if seen.len() == 1 {
                        let (status, out) = answer(
                            &f,
                            &conv,
                            e,
                            r#""error": "there is no draft of yours on this page""#,
                        );
                        assert_eq!(status, 200, "{out}");
                    }
                }
                _ => {}
            }
            true
        },
    );
    assert_eq!(ev.end().as_deref(), Some("answer"), "{:?}", ev.0);
    let res = ev.of("tool_result");
    assert!(
        seen.len() == 2
            && res.len() == 2
            && b(res[0], "error")
            && s(res[0], "content") == "error: there is no draft of yours on this page"
            && b(res[1], "error")
            && s(res[1], "content").contains("the page did not answer within 200ms"),
        "{res:?}"
    );
    // A late answer finds nothing waiting.
    let (status, _) = answer(&f, &conv, &seen[1], r#""result": {"reverted": true}"#);
    assert_eq!(status, 409);

    // The browser leaves while the chat waits on the page.
    f.sc.set(vec![calls(&[(PAGE_GET, "{}")])]);
    f.a.set_page_timeout(Duration::from_secs(60));
    let before = f.a.chats_ended();
    let mut conv = String::new();
    let ev = stream(
        &f,
        &format!(r#"{{"message": "what is on the page?", "page": {ROUTES_PAGE}}}"#),
        |e| {
            if s(e, "type") == "start" {
                s(e, "conversation").clone_into(&mut conv);
            }
            s(e, "type") != "page_call"
        },
    );
    assert!(ev.end().is_none());
    f.a.wait_chats_ended(before + 1);
    let (status, body) = f.get(&format!("/api/conversations/{conv}"));
    assert_eq!(status, 200, "{body}");
    let v = parse(&body).unwrap();
    let c = v.get("conversation").unwrap_or(&v);
    assert!(!b(c, "busy"), "{body}");
    let msgs = arr(c, "messages");
    let last = msgs.last().unwrap();
    assert!(
        json::str_of(last, "tool_name") == PAGE_GET && b(last, "is_error"),
        "{last:?}"
    );
}

/// fit's `TestPageAnswerRefused`: an answer the chat does not wait for, another user's, or one
/// that is not an answer.
#[test]
fn page_answer_refused() {
    let f = start(
        r#", "default_level": "edit", "users": [{"username": "bob", "level": "edit"}]"#,
        vec![calls(&[(PAGE_GET, "{}")]), text("done")],
    );
    let bob = f.as_user("bob");
    let mut conv = String::new();
    let ev = stream(
        &f,
        &format!(r#"{{"message": "hi", "page": {ROUTES_PAGE}}}"#),
        |e| {
            match s(e, "type") {
                "start" => s(e, "conversation").clone_into(&mut conv),
                "page_call" => {
                    let id = s(e, "id");
                    for (who, body, want) in [
                        (&f, "[]".to_owned(), 400),
                        (
                            &f,
                            format!(r#"{{"conversation": "{conv}", "id": "{id}"}}"#),
                            400,
                        ),
                        (
                            &f,
                            format!(
                                r#"{{"conversation": "{conv}", "id": "{id}", "result": {{}}, "error": "x"}}"#
                            ),
                            400,
                        ),
                        (
                            &f,
                            format!(r#"{{"conversation": "{conv}", "result": {{}}}}"#),
                            400,
                        ),
                        (
                            &f,
                            format!(r#"{{"conversation": "{conv}", "id": "zz", "result": {{}}}}"#),
                            409,
                        ),
                        (
                            &f,
                            format!(r#"{{"conversation": "nope", "id": "{id}", "result": {{}}}}"#),
                            409,
                        ),
                        (
                            &bob,
                            format!(
                                r#"{{"conversation": "{conv}", "id": "{id}", "result": {{}}}}"#
                            ),
                            409,
                        ),
                    ] {
                        let (status, out) = who.post("/api/chat/page", &body);
                        assert_eq!(status, want, "{body}: {out}");
                    }
                    let (status, out) = answer(&f, &conv, e, r#""result": ["routes"]"#);
                    assert_eq!(status, 200, "{out}");
                }
                _ => {}
            }
            true
        },
    );
    assert_eq!(ev.end().as_deref(), Some("answer"), "{:?}", ev.0);
    let res = ev.of("tool_result");
    assert!(
        res.len() == 1 && !b(res[0], "error") && s(res[0], "content") == r#"["routes"]"#,
        "{res:?}"
    );
}

/// fit's `TestPageFillChecked` (I214, fit's I243): what akit refuses of a `page_fill` call before
/// the page gets it, each with why: no form, a field the page does not show, a secret field (by
/// its flag, its type or its label), a value that is not a scalar, too many fields, and no
/// summary; and what passes.
#[test]
fn page_fill_checked() {
    let page = r#"{"editable": {"members": [], "fields": [{"field": "f1", "type": "text", "label": "Name"}, {"field": "f2", "type": "checkbox", "label": "Enabled"}, {"field": "f3", "type": "password", "label": "Key"}, {"field": "f4", "type": "text", "label": "API key"}, {"field": "f5", "type": "text", "secret": true}, {"field": "f1", "type": "text"}, {"field": ""}]}}"#;
    let many = format!(
        r#"{{"summary": "s", "fields": [{}{{"field": "f1", "value": "x"}}]}}"#,
        r#"{"field": "f1", "value": "x"},"#.repeat(MAX_FILL)
    );
    let big = format!(
        r#"{{"summary": "s", "fields": [{{"field": "f1", "value": "{}"}}]}}"#,
        "x".repeat(MAX_FILL_VALUE)
    );
    for (args, want) in [
        (
            r#"{"summary": "s", "fields": [{"field": "f9", "value": "x"}]}"#,
            r#"the page shows no field "f9""#,
        ),
        (
            r#"{"summary": "s", "fields": [{"field": "f3", "value": "x"}]}"#,
            "f3 holds a secret",
        ),
        (
            r#"{"summary": "s", "fields": [{"field": "f4", "value": "x"}]}"#,
            "f4 holds a secret",
        ),
        (
            r#"{"summary": "s", "fields": [{"field": "f5", "value": "x"}]}"#,
            "f5 holds a secret",
        ),
        (
            r#"{"summary": "s", "fields": [{"field": "f1", "value": {"a": 1}}]}"#,
            "value is a string, a number, true or false",
        ),
        (
            r#"{"summary": "s", "fields": [{"field": "f1", "value": null}]}"#,
            "value is a string, a number, true or false",
        ),
        (
            r#"{"summary": "s", "fields": [{"field": "f1"}]}"#,
            "value is not JSON",
        ),
        (r#"{"summary": "s", "fields": []}"#, "fields is empty"),
        (
            r#"{"fields": [{"field": "f1", "value": "x"}]}"#,
            "say in summary",
        ),
        (many.as_str(), "fill at most"),
        (big.as_str(), "over"),
    ] {
        let e = check_page_fill(args, page).unwrap_err();
        assert!(e.contains(want), "{args:.80}: {e}, want {want:?}");
    }
    let ok = r#"{"summary": "Name it and turn it on", "fields": [{"field": "f1", "value": "gpu"}, {"field": "f2", "value": true}, {"field": "f1", "value": 3}]}"#;
    assert_eq!(check_page_fill(ok, page).as_deref(), Ok(ok));
    let e = check_page_fill(ok, r#"{"editable": {"members": ["routes"]}}"#).unwrap_err();
    assert!(e.contains("shows no form"), "{e}");
    // A form page edits no config: page_edit is refused there.
    let e = check_page_edit(
        r#"{"summary": "s", "members": {"routes": []}}"#,
        Level::Edit,
        page,
    )
    .unwrap_err();
    assert!(e.contains("no open page edits the config"), "{e}");
    let e = editable_of(page).unwrap();
    assert!(e.fields.len() == 5 && e.members.is_empty(), "{e:?}");
}
