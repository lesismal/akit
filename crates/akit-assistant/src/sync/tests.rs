//! fit's `assistant/sync_test.go`, ported: the sync tools on a stand-in of the Admin API's
//! `/sync` endpoints; the records' values reach the model as kinds only, unless
//! `data.send_records` is set.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::{Arc, Mutex};

use akit_config::assistant::Level;
use akit_config::value::{Value, parse};

use super::hide_values;
use crate::external::{External, ExternalResult, SOURCE_MCP};
use crate::testkit::*;

/// A row of the person's data, which the model is shown only as kinds unless
/// `data.send_records` is set.
const SECRET_ROW: &str = "alice@example.com";

fn record() -> String {
    format!(
        r#"{{"source":"mysql","namespace":"shop.orders","op":"update","key":{{"map":{{"id":{{"int":7}}}}}},"before":null,"after":{{"map":{{"id":{{"int":7}},"email":"{SECRET_ROW}","paid":true,"total":{{"decimal":"12.30"}},"tags":["a",{{"int":1}}],"doc":{{"json":{{"x":1}}}},"at":{{"time":"2026-11-08T10:00:00Z"}}}}}},"tx":{{"id":"t1","last":true}},"position":{{"gtid":"g:5"}}}}"#
    )
}

/// The config the tools read the running pipeline's from.
const BASE: &str = r#"{"sync": {"state_dir": "/var/lib/akit/sync", "pipelines": [{"name": "logs"}, {"name": "orders", "on_error": "dead_letter", "source": {"module": "mysql", "params": {"password_env": "MYSQL_PASSWORD"}}}]}}"#;

/// The Admin API's `/sync` endpoints, as akit-sync's `admin` answers them, with the requests
/// they got.
#[derive(Default)]
struct FakeSync {
    reqs: Mutex<Vec<String>>,
    /// Answers that are not JSON.
    bad: Mutex<bool>,
}

impl FakeSync {
    fn answer(&self, method: &str, path: &str, q: &str, body: &str) -> Option<crate::ApiAnswer> {
        let rest = path.strip_prefix("/sync/")?;
        let target = if q.is_empty() {
            path.to_owned()
        } else {
            format!("{path}?{q}")
        };
        self.reqs
            .lock()
            .unwrap()
            .push(format!("{method} {target} {body}"));
        let rec = record();
        let out = match (method, rest) {
            ("GET", "pipelines") => r#"{"pipelines": [{"name": "orders", "state": "stopped", "error": "sink es: 403", "errors": 3, "read": 10, "acknowledged": 7,
                "failed": 1, "throughput": 0.5, "lag_seconds": 1.5, "queue": {"records": 3, "bytes": 90, "max_records": 10, "max_bytes": 1000},
                "checkpoint": {"gtid": "g:4"}, "dead_letters": {"written": 2, "not_written": 0, "replayed": 0, "store": {"path": "/x", "kept": 2}}},
                {"name": "logs", "state": "running", "errors": 0, "read": 1, "acknowledged": 1, "failed": 0, "throughput": 0, "queue": {}}]}"#.to_owned(),
            ("GET", "pipelines/orders") => r#"{"name": "orders", "state": "stopped", "checkpoint": {"gtid": "g:4"}, "queue": {"records": 3}, "sinks": [{"name": "es", "errors": 3}]}"#.to_owned(),
            ("GET", p) if p.starts_with("pipelines/") && !p.contains("/dead-letters") => {
                let name = p.trim_start_matches("pipelines/");
                return Some(answer(404, &format!(r#"{{"error": "no such pipeline \"{name}\""}}"#)));
            }
            ("POST", "pipelines/orders/test") => r#"{"ok": false, "results": [{"part": "source", "module": "mysql", "tested": true, "ok": true, "took_ms": 3},
                {"part": "sink es", "module": "elasticsearch", "tested": true, "ok": false, "error": "403 Forbidden", "took_ms": 5}]}"#.to_owned(),
            ("POST", "pipelines/orders/dry-run") => format!(
                r#"{{"from": {{"gtid": "g:4"}}, "records": [{{"in": {rec}, "out": [{rec}]}}, {{"in": {rec}, "out": [], "error": "transform 1 (cast): total is not a number"}}], "timed_out": true}}"#
            ),
            ("GET", "pipelines/orders/dead-letters") => format!(
                r#"{{"letters": [{{"id": 4, "saved": "2026-11-08T10:00:00Z", "error": "403", "at": "sink es", "attempts": 3, "record": {rec}}},
                {{"id": 5, "saved": "2026-11-08T10:00:01Z", "record": {{"line": "{SECRET_ROW}", "n": 2}}}}], "store": {{"path": "/x", "kept": 2}}, "more": true}}"#
            ),
            _ => return Some(answer(404, r#"{"error": "the sync role does not run here"}"#)),
        };
        if *self.bad.lock().unwrap() {
            return Some(answer(200, "not json"));
        }
        Some(answer(200, &out))
    }

    fn last(&self) -> String {
        self.reqs
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
    }
}

/// An assistant over [`FakeSync`] (none: the role does not run), its config running the
/// pipeline orders.
fn start_sync(send_records: bool, with_role: bool) -> (Fx, Arc<FakeSync>) {
    let cfgs = Fake::new(BASE);
    let fs = Arc::new(FakeSync::default());
    let routes = Arc::clone(&fs);
    cfgs.with(|c| {
        c.routes = Some(Arc::new(move |m: &str, p: &str, q: &str, b: &str| {
            if !with_role && p.starts_with("/sync/") {
                return Some(answer(
                    404,
                    r#"{"error": "the sync role does not run here"}"#,
                ));
            }
            routes.answer(m, p, q, b)
        }));
    });
    let extra = if send_records {
        r#", "data": {"send_records": true}"#
    } else {
        ""
    };
    (start_on(cfgs, extra, Vec::new(), |_| {}), fs)
}

fn tool(f: &Fx, name: &str, args: &str) -> ExternalResult {
    let x = External {
        user: "ada".into(),
        level: Level::Read,
        source: SOURCE_MCP.into(),
        token: "t".into(),
        conversation: String::new(),
        title: String::new(),
    };
    f.a.call_tool(&x, name, args, None)
}

fn must_run(f: &Fx, name: &str, args: &str) -> String {
    let r = tool(f, name, args);
    assert!(!r.error, "{name} {args}: {r:?}");
    r.text
}

fn want_err(f: &Fx, name: &str, args: &str, want: &str) {
    let r = tool(f, name, args);
    assert!(
        r.error && r.text.contains(want),
        "{name} {args}: {r:?}, want {want:?}"
    );
}

/// fit's `TestSyncTools`.
#[test]
fn sync_tools() {
    let (f, fs) = start_sync(false, true);
    let out = must_run(&f, "sync_pipelines", "{}");
    let v = parse(&out).unwrap();
    let Some(Value::Array(ps)) = v.get("pipelines") else {
        panic!("{out}")
    };
    assert_eq!(ps.len(), 2, "{out}");
    assert_eq!(
        ps[0].get("dead_letters_kept"),
        Some(&Value::Number("2".into())),
        "{out}"
    );
    assert_eq!(
        ps[0].get("error"),
        Some(&Value::String("sink es: 403".into())),
        "{out}"
    );
    assert!(
        ps[0].get("queue").is_none() && ps[0].get("checkpoint").is_none(),
        "{out}"
    );
    assert!(ps[1].get("dead_letters_kept").is_none(), "{out}");
    let out = must_run(&f, "sync_pipelines", r#"{"pipeline": "orders"}"#);
    assert!(
        out.contains(r#""status":{"name":"orders""#)
            && out.contains(r#""config":{"name":"orders""#)
            && out.contains(r#""on_error":"dead_letter""#),
        "{out}"
    );
    want_err(
        &f,
        "sync_pipelines",
        r#"{"pipeline": "nope"}"#,
        "no such pipeline",
    );
    want_err(&f, "sync_pipelines", "[", "not a JSON object");

    let out = must_run(&f, "sync_test", r#"{"pipeline": "orders"}"#);
    assert!(out.contains(r#""error":"403 Forbidden""#), "{out}");
    assert_eq!(fs.last(), "POST /sync/pipelines/orders/test ");
    want_err(&f, "sync_test", "{}", "pipeline is a pipeline's name");
    want_err(&f, "sync_test", "[", "not a JSON object");

    let out = must_run(
        &f,
        "sync_dry_run",
        r#"{"pipeline": "orders", "from": "start", "limit": 2}"#,
    );
    for want in [
        r#""email":"(string)""#,
        r#""total":"(decimal)""#,
        r#""paid":"(bool)""#,
        r#""tags":["(string)","(int)"]"#,
        r#""doc":"(json)""#,
        r#""namespace":"shop.orders""#,
        r#""position":{"gtid":"g:5"}"#,
        r#""values":"each value is shown as its kind only"#,
        "total is not a number",
        r#""timed_out":true"#,
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
    assert!(!out.contains(SECRET_ROW) && !out.contains("12.30"), "{out}");
    assert_eq!(
        fs.last(),
        r#"POST /sync/pipelines/orders/dry-run {"from":"start","limit":2,"timeout":"5s"}"#
    );
    must_run(&f, "sync_dry_run", r#"{"pipeline": "orders"}"#);
    assert!(fs.last().contains(r#""limit":5"#), "{}", fs.last());
    want_err(
        &f,
        "sync_dry_run",
        r#"{"pipeline": "orders", "from": "later"}"#,
        "from is checkpoint or start",
    );
    want_err(
        &f,
        "sync_dry_run",
        r#"{"pipeline": "orders", "limit": 21}"#,
        "limit is 1 to 20",
    );
    want_err(&f, "sync_dry_run", "{}", "pipeline is a pipeline's name");
    want_err(&f, "sync_dry_run", "[", "not a JSON object");

    let out = must_run(
        &f,
        "sync_dead_letters",
        r#"{"pipeline": "orders", "after": 3, "limit": 2}"#,
    );
    assert!(
        !out.contains(SECRET_ROW)
            && out.contains(r#""at":"sink es""#)
            && out.contains(r#""record":{"line":"(string)","n":"(number)"}"#)
            && out.contains(r#""more":true"#)
            && out.contains(r#""values""#),
        "{out}"
    );
    assert_eq!(
        fs.last(),
        "GET /sync/pipelines/orders/dead-letters?after=3&limit=2 "
    );
    must_run(&f, "sync_dead_letters", r#"{"pipeline": "orders"}"#);
    assert_eq!(
        fs.last(),
        "GET /sync/pipelines/orders/dead-letters?limit=20 "
    );
    want_err(
        &f,
        "sync_dead_letters",
        r#"{"pipeline": "orders", "limit": 101}"#,
        "limit is 1 to 100",
    );
    want_err(
        &f,
        "sync_dead_letters",
        "{}",
        "pipeline is a pipeline's name",
    );
    want_err(&f, "sync_dead_letters", "[", "not a JSON object");

    // Answers that are not JSON.
    *fs.bad.lock().unwrap() = true;
    want_err(&f, "sync_pipelines", "{}", "not what it should be");
    want_err(
        &f,
        "sync_dry_run",
        r#"{"pipeline": "orders"}"#,
        "the dry run's answer",
    );
    want_err(
        &f,
        "sync_dead_letters",
        r#"{"pipeline": "orders"}"#,
        "the dead letters' answer",
    );
    assert_eq!(
        must_run(&f, "sync_test", r#"{"pipeline": "orders"}"#),
        "not json"
    );
}

/// fit's `TestSyncToolsSendRecords`: with `data.send_records`, the records go as they are;
/// without the sync role, the Admin API answers 404.
#[test]
fn sync_tools_send_records() {
    let (f, _) = start_sync(true, true);
    let out = must_run(&f, "sync_dry_run", r#"{"pipeline": "orders"}"#);
    assert!(
        out.contains(SECRET_ROW) && !out.contains(r#""values""#),
        "{out}"
    );
    let out = must_run(&f, "sync_dead_letters", r#"{"pipeline": "orders"}"#);
    assert!(
        out.contains(SECRET_ROW) && !out.contains(r#""values""#),
        "{out}"
    );
    let (none, _) = start_sync(false, false);
    for (name, args) in [
        ("sync_pipelines", "{}"),
        ("sync_pipelines", r#"{"pipeline": "x"}"#),
        ("sync_test", r#"{"pipeline": "x"}"#),
        ("sync_dry_run", r#"{"pipeline": "x"}"#),
        ("sync_dead_letters", r#"{"pipeline": "x"}"#),
    ] {
        want_err(&none, name, args, "answered 404");
    }
}

/// fit's `TestHideValues`.
#[test]
fn hiding_values() {
    for (input, want) in [
        (r#""text""#, r#""(string)""#),
        (
            r#"{"line": "x", "op": "insert"}"#,
            r#"{"line":"(string)","op":"(string)"}"#,
        ),
        (
            r#"{"op": "delete", "key": {"int": 1}, "before": {"map": {"a": null, "b": {"map": {"c": {"bytes": "AA=="}}}}}}"#,
            r#"{"before":{"map":{"a":null,"b":{"map":{"c":"(bytes)"}}}},"key":"(int)","op":"delete"}"#,
        ),
        (
            r#"{"after": {"map": {"x": {"uint": 1}, "y": {"a": 1, "b": 2}}}}"#,
            r#"{"after":{"map":{"x":"(uint)","y":{"a":"(number)","b":"(number)"}}}}"#,
        ),
        (
            r#"{"after": {"map": "odd"}}"#,
            r#"{"after":{"map":"(string)"}}"#,
        ),
    ] {
        let got = crate::json::compact(&hide_values(Some(&parse(input).unwrap())));
        assert_eq!(got, want, "{input}");
    }
    assert_eq!(crate::json::compact(&hide_values(None)), r#""(not JSON)""#);
}
