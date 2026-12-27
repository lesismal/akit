//! The `admin_exec` write tool (I229, fit's I261, `assistant/admin_exec.go`): calls the Admin API
//! in process with one request (`GET`, `POST`, `PUT`, `PATCH`, `DELETE`), or on a cluster member
//! through the manager's `MemberExec`.
//!
//! - A `GET` changes nothing and runs at once so the model can inspect state after a change.
//! - Any other method stages a pending write and waits for the person's confirmation in the panel.
//! - Protected paths (`/tokens`, `/api-tokens`, `/admin-api`, `/config/import`, `/config/export`,
//!   `/node/managed`, and the console's `/api`) are always refused after percent-decoding and path
//!   normalization.
//! - JSON responses are redacted with the same hidden-member and secret-name rules as `config_get`,
//!   including `/config/<pointer>` subtrees.

use std::time::Duration;

use akit_config::assistant::Level;
use akit_config::value::Value;

use crate::json::{self, Obj};
use crate::prompt::cut_text;
use crate::redact::{HIDDEN, REDACTED, Redactor, secret_path, selector_value};
use crate::registry::{Call, Kind, Tool};
use crate::write::{ExecError, WRITE_PENDING, Write, Written, api_change_sync};

/// The `admin_exec` tool name.
pub const TOOL_ADMIN_EXEC: &str = "admin_exec";
/// The Admin tools' group.
pub const GROUP_ADMIN: &str = "admin";

/// Timeout for forwarding `admin_exec` to a cluster member.
const MEMBER_EXEC_WAIT: Duration = Duration::from_secs(30);

const BODY_JSON: &str = "json";
const BODY_TEXT: &str = "text";

const METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE"];

const REFUSED: &[(&str, &str)] = &[
    (
        "/tokens",
        "it issues or revokes a role's link tokens, and a token is shown once, to the person who asks for it",
    ),
    (
        "/api-tokens",
        "it issues or revokes the Admin API's own tokens, and a token is shown once, to the person who asks for it",
    ),
    (
        "/admin-api",
        "it changes the Admin API's own listener or its tunnel, which can lock the person out of the API",
    ),
    (
        "/config/import",
        "it imports a whole config over the running one",
    ),
    (
        "/config/export",
        "it exports a whole config, its secrets with it",
    ),
    (
        "/node/managed",
        "it changes a manager's record of what it owns in a node's config",
    ),
];

const EXEC_HIDDEN_RESULT: &str = "[hidden: this part of the config is never handed to a model]";

/// Returns the `admin_exec` tool.
#[must_use]
pub fn tool() -> Tool {
    Tool {
        name: TOOL_ADMIN_EXEC,
        group: GROUP_ADMIN,
        level: Level::Write,
        description: "Call this akit's Admin API in process, as a program with its token would: one request, with its method (GET, POST, PUT, PATCH or DELETE), path (as /status, /config, /config/text, /reload or /cache/purge), query, and its body as JSON or text, with If-Match when the change names the config's ETag. Its answer comes back: the status the API answered, the body redacted and cut to the result's bound, and its ETag when it sent one. A change waits for the person to confirm it in the panel, which shows the method, the path, the query and the body; a GET changes nothing, and runs at once, to read a state after a change. It is refused, and says why, for the paths that issue or revoke tokens, change the Admin API's own listener or tunnel, import or export a whole config, or change a manager's records, and for the console's own API. Read with the read tools what one of them reads; call admin_exec for what none of them does, and report the status, and the config version or warnings the answer has.",
        parameters: r#"{"type":"object","properties":{"summary":{"type":"string","description":"what this request does, in one short sentence the person reads before it runs"},"method":{"type":"string","enum":["GET","POST","PUT","PATCH","DELETE"],"description":"the Admin API's method: a GET reads a state and runs at once; every other method is a change the person confirms"},"path":{"type":"string","description":"the Admin API's path, from /, as /status or /config/text; not a URL, and the query is not part of it"},"query":{"type":"string","description":"the query string, as dry_run=1, without ?"},"body":{"type":"string","description":"the request's body; a GET has none"},"body_format":{"type":"string","enum":["json","text"],"description":"how the body is sent: json as application/json (the default), or text as text/plain"},"if_match":{"type":"string","description":"the ETag of the config a change is made on, as the read tools give it, when the API takes one"}},"required":["summary","method","path"]}"#,
        max_bytes: 0,
        kind: Kind::Write,
        enabled: None,
        run: None,
    }
}

/// Whether `w` is an `admin_exec` `GET` (changes nothing, runs immediately).
#[must_use]
pub fn is_read(w: &Write) -> bool {
    w.tool == TOOL_ADMIN_EXEC && w.method == "GET"
}

fn has_control(s: &str) -> bool {
    s.chars().any(|c| (c as u32) < 0x20 || c == '\x7f')
}

fn under_path(p: &str, prefix: &str) -> bool {
    p == prefix || p.starts_with(&format!("{prefix}/"))
}

/// Percent-decodes `s`, refusing malformed escapes or NUL/control bytes.
fn percent_decode(s: &str) -> Result<String, String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let Some(&b) = bytes.get(i) else { break };
        if b == b'%' {
            let (Some(&h1), Some(&h2)) = (
                bytes.get(i.saturating_add(1)),
                bytes.get(i.saturating_add(2)),
            ) else {
                return Err(format!(
                    "the path is not a plain path of the Admin API: {s:?}"
                ));
            };
            let hex = |c: u8| -> Option<u8> {
                match c {
                    b'0'..=b'9' => Some(c.wrapping_sub(b'0')),
                    b'a'..=b'f' => Some(c.wrapping_sub(b'a').wrapping_add(10)),
                    b'A'..=b'F' => Some(c.wrapping_sub(b'A').wrapping_add(10)),
                    _ => None,
                }
            };
            let (Some(a), Some(b)) = (hex(h1), hex(h2)) else {
                return Err(format!(
                    "the path is not a plain path of the Admin API: {s:?}"
                ));
            };
            out.push((a << 4) | b);
            i = i.saturating_add(3);
        } else {
            out.push(b);
            i = i.saturating_add(1);
        }
    }
    String::from_utf8(out)
        .map_err(|_| format!("the path is not a plain path of the Admin API: {s:?}"))
}

/// Normalizes a Unix-style URL path like Go's `path.Clean`.
fn clean_path(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        "/".to_owned()
    } else {
        format!("/{}", parts.join("/"))
    }
}

/// Validates and cleans an `admin_exec` path, refusing protected and console API paths.
pub(crate) fn check_path(p: &str) -> Result<String, String> {
    if !p.starts_with('/') {
        return Err(
            "the path must start with /, as /status or /config/text: it is the Admin API's path, not a URL"
                .to_owned(),
        );
    }
    if p.starts_with("//") {
        return Err("the path must be a path, not //host".to_owned());
    }
    if p.contains('?') || p.contains('#') {
        return Err("the path holds ? or #: the query is its own argument, as query".to_owned());
    }
    if has_control(p) {
        return Err("the path holds a control character".to_owned());
    }
    let decoded = percent_decode(p)?;
    if has_control(&decoded) {
        return Err("the path holds a control character".to_owned());
    }
    let clean = clean_path(&decoded);
    for (prefix, why) in REFUSED {
        if under_path(&clean, prefix) {
            return Err(format!("{prefix} is refused: {why}"));
        }
    }
    if under_path(&clean, "/api") {
        return Err(
            "the console's own API is not the Admin API's, and admin_exec never reaches it: call the Admin API's paths, as /status, /config or /reload"
                .to_owned(),
        );
    }
    Ok(clean)
}

fn check_query(q: &str) -> Result<String, String> {
    let q = q.trim().trim_start_matches('?');
    if q.is_empty() {
        return Ok(String::new());
    }
    if has_control(q) || q.contains('#') {
        return Err("the query holds a control character or #".to_owned());
    }
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let dk = percent_decode(k).map_err(|_| "the query does not parse".to_owned())?;
        let dv = percent_decode(v).map_err(|_| "the query does not parse".to_owned())?;
        if has_control(&dk) || has_control(&dv) {
            return Err("the query holds a control character".to_owned());
        }
    }
    Ok(q.to_owned())
}

fn parse_write(args: &Value) -> Result<Write, String> {
    let str_arg = |k: &str| -> Result<String, String> {
        match args.get(k) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(s)) => Ok(s.clone()),
            Some(_) => Err(format!(
                "the arguments are not what the tool takes: {k} is not a string"
            )),
        }
    };
    let summary = str_arg("summary")?.trim().to_owned();
    if summary.is_empty() {
        return Err(
            "summary says what the request does, in a few words, for the person who confirms it"
                .to_owned(),
        );
    }
    if summary.len() > crate::proposal::MAX_SUMMARY_BYTES {
        return Err(format!(
            "summary is at most {} bytes",
            crate::proposal::MAX_SUMMARY_BYTES
        ));
    }
    let raw_method = str_arg("method")?;
    let method = raw_method.trim().to_ascii_uppercase();
    if !METHODS.contains(&method.as_str()) {
        return Err(format!(
            "method is one of {}, not {raw_method:?}",
            METHODS.join(", ")
        ));
    }
    let path = check_path(&str_arg("path")?)?;
    let query = check_query(&str_arg("query")?)?;
    let body = str_arg("body")?;
    let raw_fmt = str_arg("body_format")?;
    let body_format = match raw_fmt.trim().to_ascii_lowercase().as_str() {
        "" => {
            if body.is_empty() {
                String::new()
            } else {
                BODY_JSON.to_owned()
            }
        }
        BODY_JSON => BODY_JSON.to_owned(),
        BODY_TEXT => BODY_TEXT.to_owned(),
        _ => {
            return Err(format!(
                "body_format is \"json\" or \"text\", not {raw_fmt:?}"
            ));
        }
    };
    if method == "GET" && !body.is_empty() {
        return Err("a GET has no body: read a state with its path and query".to_owned());
    }
    let if_match = str_arg("if_match")?;
    if has_control(&if_match) {
        return Err("if_match holds a control character".to_owned());
    }
    let member = str_arg("member")?.trim().to_owned();
    if has_control(&member) {
        return Err("member holds a control character".to_owned());
    }
    Ok(Write {
        tool: TOOL_ADMIN_EXEC.to_owned(),
        summary,
        args: json::compact(args),
        method,
        path,
        query,
        body,
        body_format,
        if_match,
        member,
        valid: true,
        status: WRITE_PENDING.to_owned(),
        ..Write::default()
    })
}

/// Validates and prepares an `admin_exec` write without executing it.
pub(crate) fn prepare(c: &Call<'_>) -> Result<Write, String> {
    let w = parse_write(&c.args)?;
    if !w.member.is_empty() {
        if c.a.0.cluster.is_none() {
            return Err(format!(
                "this akit manages no other akits (admin.cluster), so the member {:?} is not one admin_exec can run a request on",
                w.member
            ));
        }
    } else if c.a.0.o.api.is_none() {
        return Err(crate::NO_API.to_owned());
    }
    Ok(w)
}

/// Executes an `admin_exec` request (either immediately for `GET`, or after confirmation).
pub(crate) fn execute(c: &Call<'_>, w: &Write) -> Result<Written, ExecError> {
    let args = akit_config::value::parse(&w.args)
        .map_err(|e| ExecError::Failed(format!("the write's arguments do not load: {e}")))?;
    let checked = parse_write(&args).map_err(ExecError::Failed)?;
    let full = if checked.query.is_empty() {
        checked.path.clone()
    } else {
        format!("{}?{}", checked.path, checked.query)
    };
    let ctype = match checked.body_format.as_str() {
        BODY_JSON => "application/json",
        BODY_TEXT => "text/plain",
        _ => "",
    };
    let body = checked.body.as_bytes().to_vec();
    let ans = if !checked.member.is_empty() {
        let Some(hub) = &c.a.0.cluster else {
            return Err(ExecError::Failed(format!(
                "this akit manages no other akits (admin.cluster), so it cannot run a request on the member {:?}",
                checked.member
            )));
        };
        hub.api
            .member_exec(
                c.user,
                &checked.member,
                &checked.method,
                &full,
                ctype,
                &checked.if_match,
                body,
                MEMBER_EXEC_WAIT,
            )
            .map_err(ExecError::Failed)?
    } else if checked.method == "GET" {
        c.a.api_call("GET", &full, Vec::new())
            .map_err(ExecError::Failed)?
    } else {
        api_change_sync(c.a, &checked.method, &full, &checked.if_match, body)
            .map_err(ExecError::Failed)?
    };
    let limit = usize::try_from(c.settings.limits.tool_result_bytes()).unwrap_or(32 << 10);
    let red = c.a.redactor(c.settings);
    let body_redacted = exec_redacted(&red, &checked.method, &checked.path, &ans.body);
    let etag = ans.header("ETag").unwrap_or("");
    let result_json = exec_result_text(ans.status, &body_redacted, etag, &checked.member);
    let (text, _) = cut_text(&result_json, limit);
    if !(200..300).contains(&ans.status) {
        return Err(ExecError::ExecFailed {
            status: ans.status,
            result: text.clone(),
            msg: format!("the Admin API answered {}: {text}", ans.status),
        });
    }
    Ok(Written {
        version: 0,
        text,
        status: ans.status,
    })
}

fn config_pointer(path: &str) -> Option<Vec<String>> {
    if path.is_empty()
        || path == "/config"
        || path == "/config/effective"
        || path == "/config/check"
    {
        return None;
    }
    let rest = path.strip_prefix("/config/")?;
    if rest.is_empty() {
        return None;
    }
    let mut tokens = Vec::new();
    for seg in rest.split('/') {
        let dec = percent_decode(seg).ok()?;
        if dec.is_empty() {
            return None;
        }
        tokens.push(dec.replace("~1", "/").replace("~0", "~"));
    }
    Some(tokens)
}

fn exec_config_hide(ptr: &[String]) -> (Vec<String>, bool) {
    let at = ptr.join(".");
    let mut hide = Vec::new();
    for m in HIDDEN {
        if at == *m || at.starts_with(&format!("{m}.")) {
            return (Vec::new(), true);
        }
        if let Some(sub) = m.strip_prefix(&format!("{at}.")) {
            hide.push(sub.to_owned());
        }
    }
    (hide, false)
}

fn exec_redacted(red: &Redactor, method: &str, path: &str, body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    if method == "GET" {
        if let Some(ptr) = config_pointer(path) {
            let (hide, whole) = exec_config_hide(&ptr);
            if whole {
                return EXEC_HIDDEN_RESULT.to_owned();
            }
            if secret_path(&ptr) {
                if let Ok(Value::String(s)) = akit_config::value::parse(&text) {
                    if ptr.last().is_some_and(|k| selector_value(k, &s)) {
                        return s;
                    }
                }
                return REDACTED.to_owned();
            }
            if let Ok(v) = akit_config::value::parse(&text) {
                let hide_refs: Vec<&str> = hide.iter().map(String::as_str).collect();
                return red.json(&v, &hide_refs);
            }
            return red.text(&text);
        }
    }
    if let Ok(v) = akit_config::value::parse(&text) {
        let mut hide: Vec<String> = HIDDEN.iter().map(|s| (*s).to_owned()).collect();
        for m in HIDDEN {
            hide.push(format!("config.{m}"));
        }
        let hide_refs: Vec<&str> = hide.iter().map(String::as_str).collect();
        return red.json(&v, &hide_refs);
    }
    red.text(&text)
}

fn exec_result_text(status: u16, body: &str, etag: &str, member: &str) -> String {
    let mut o = Obj::new().num("status", status);
    if !body.is_empty() && akit_config::value::parse(body).is_ok() {
        o = o.raw("body", body);
    } else {
        o = o.str("body", body);
    }
    o.str_omit("etag", etag).str_omit("member", member).end()
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use std::sync::{Arc, Mutex};

    use akit_config::assistant::{Assistant as Settings, Level, User};
    use akit_config::value::parse;

    use super::*;
    use crate::audit::Filter;
    use crate::cluster::{Cluster, LogQuery, MemberAnswer};
    use crate::conv::Conversation;
    use crate::{Api, ApiAnswer, Assistant, Options};

    struct ExecApi {
        reloads: Mutex<usize>,
    }

    impl Api for ExecApi {
        fn call(&self, method: &str, target: &str, _body: Vec<u8>) -> ApiAnswer {
            match (method, target) {
                ("GET", "/status") => ApiAnswer {
                    status: 200,
                    headers: vec![("etag".into(), "\"v3\"".into())],
                    body: br#"{"version":3,"uptime":"1m"}"#.to_vec(),
                },
                ("GET", "/config") => ApiAnswer {
                    status: 200,
                    headers: Vec::new(),
                    body: br#"{"admin":{"assistant":{"default_level":"write"},"token_file":"t"},"acme":{"external_account_binding":{"kid":"k","hmac_key":"top-secret-key"}}}"#.to_vec(),
                },
                ("GET", "/config/admin/assistant") => ApiAnswer {
                    status: 200,
                    headers: Vec::new(),
                    body: br#"{"default_level":"write"}"#.to_vec(),
                },
                ("GET", "/config/acme/external_account_binding/hmac_key") => ApiAnswer {
                    status: 200,
                    headers: Vec::new(),
                    body: br#""top-secret-key""#.to_vec(),
                },
                _ => ApiAnswer {
                    status: 404,
                    headers: Vec::new(),
                    body: br#"{"error":"not found"}"#.to_vec(),
                },
            }
        }

        fn change(
            &self,
            method: &str,
            target: &str,
            _if_match: &str,
            _body: Vec<u8>,
            done: Box<dyn FnOnce(ApiAnswer) + Send>,
        ) {
            if method == "POST" && target == "/reload" {
                let mut n = self.reloads.lock().unwrap();
                *n = n.saturating_add(1);
                done(ApiAnswer {
                    status: 200,
                    headers: Vec::new(),
                    body: br#"{"reloaded":true}"#.to_vec(),
                });
                return;
            }
            done(ApiAnswer {
                status: 409,
                headers: Vec::new(),
                body: br#"{"error":"conflict"}"#.to_vec(),
            });
        }
    }

    struct ExecCluster {
        seen: Mutex<Vec<(String, String, String)>>,
    }

    impl Cluster for ExecCluster {
        fn members(&self, _: &str, _: &str, _: &str, _: &str) -> Result<String, String> {
            Ok("{}".into())
        }
        fn templates(&self, _: &str, _: &str) -> Result<String, String> {
            Ok("{}".into())
        }
        fn rollouts(&self, _: &str, _: &str) -> Result<String, String> {
            Ok("{}".into())
        }
        fn metrics(&self, _: &str, _: &str, _: &[String], _: Duration) -> Result<String, String> {
            Ok("{}".into())
        }
        fn certs(
            &self,
            _: &str,
            _: &str,
            _: &[String],
            _: u64,
            _: Duration,
        ) -> Result<String, String> {
            Ok("{}".into())
        }
        fn logs(&self, _: &str, _: &LogQuery, _: Duration) -> Result<String, String> {
            Ok("{}".into())
        }
        fn plan_rollout(&self, _: &str, _: &str, _: Duration) -> Result<String, String> {
            Ok("{}".into())
        }
        fn check_op(&self, _: &str, _: &str) -> Result<String, String> {
            Ok("{}".into())
        }
        fn fix_drift(&self, _: &str, _: &[String], _: Duration) -> Result<String, String> {
            Ok("{}".into())
        }
        fn member_call(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: Vec<u8>,
            _: Duration,
        ) -> MemberAnswer {
            MemberAnswer {
                answer: Err("unused".into()),
                note: String::new(),
            }
        }
        fn member_exec(
            &self,
            _user: &str,
            member: &str,
            method: &str,
            path: &str,
            _ctype: &str,
            _if_match: &str,
            _body: Vec<u8>,
            _wait: Duration,
        ) -> Result<ApiAnswer, String> {
            self.seen
                .lock()
                .unwrap()
                .push((member.to_owned(), method.to_owned(), path.to_owned()));
            Ok(ApiAnswer {
                status: 200,
                headers: Vec::new(),
                body: br#"{"ok":true}"#.to_vec(),
            })
        }
    }

    fn make_assistant(api: Arc<ExecApi>, cluster: Option<Arc<dyn Cluster>>) -> Assistant {
        let a = Assistant::new(Options {
            settings: Some(Settings {
                default_level: Some(Level::Write),
                users: vec![User {
                    username: "ada".into(),
                    level: Level::Write,
                }],
                ..Settings::default()
            }),
            console: None,
            store: None,
            running: None,
            log: Arc::new(|_| {}),
            engine: None,
            roots: None,
            limits: crate::model::Limits::default(),
            proxy_addr: None,
            api: Some(api),
            cluster,
            level_cap: None,
        });
        {
            let mut chats = a.chats();
            chats
                .users
                .entry("ada".into())
                .or_default()
                .convs
                .push(Conversation {
                    id: "c1".into(),
                    title: "test".into(),
                    ..Conversation::default()
                });
        }
        a
    }

    #[test]
    fn refuses_protected_and_console_paths_even_encoded() {
        for bad in [
            "status",
            "//evil/status",
            "/status?a=1",
            "/tokens",
            "/tokens/abc",
            "/%74okens",
            "/status/../api-tokens",
            "/admin-api/tunnel",
            "/config/import",
            "/config/export",
            "/node/managed",
            "/api/settings",
        ] {
            assert!(check_path(bad).is_err(), "{bad} should be refused");
        }
        assert_eq!(check_path("/status").unwrap(), "/status");
        assert_eq!(check_path("/config/routes/0").unwrap(), "/config/routes/0");
    }

    #[test]
    fn get_redacts_secrets_and_hidden_subtrees() {
        let api = Arc::new(ExecApi {
            reloads: Mutex::new(0),
        });
        let a = make_assistant(api, None);
        let settings = a.settings();

        let run = |path: &str| {
            let args = parse(&format!(
                r#"{{"summary":"read","method":"GET","path":{}}}"#,
                json::quoted(path)
            ))
            .unwrap();
            let call = Call {
                a: &a,
                args,
                user: "ada",
                settings: &settings,
                conv: "c1",
                expired: None,
                chat: None,
                on_proposal: None,
            };
            let w = crate::write::prepare(TOOL_ADMIN_EXEC, &call).unwrap();
            assert!(is_read(&w));
            crate::write::execute(&call, &w).unwrap()
        };

        let st = run("/status");
        assert_eq!(st.status, 200);
        assert!(st.text.contains("\"etag\":\"\\\"v3\\\"\""), "{}", st.text);

        let cfg = run("/config");
        assert!(!cfg.text.contains("top-secret-key"), "{}", cfg.text);
        assert!(cfg.text.contains("[redacted]"), "{}", cfg.text);
        assert!(!cfg.text.contains("default_level"), "{}", cfg.text);

        let hidden = run("/config/admin/assistant");
        assert!(hidden.text.contains(EXEC_HIDDEN_RESULT), "{}", hidden.text);

        let secret = run("/config/acme/external_account_binding/hmac_key");
        assert!(!secret.text.contains("top-secret-key"), "{}", secret.text);
        assert!(secret.text.contains("[redacted]"), "{}", secret.text);
    }

    #[test]
    fn post_requires_confirm_audits_exec_and_forwards_to_cluster_member() {
        let api = Arc::new(ExecApi {
            reloads: Mutex::new(0),
        });
        let cl = Arc::new(ExecCluster {
            seen: Mutex::new(Vec::new()),
        });
        let a = make_assistant(Arc::clone(&api), Some(Arc::clone(&cl) as Arc<dyn Cluster>));
        let settings = a.settings();

        // Local POST /reload -> confirm -> audits KIND_EXEC.
        let args =
            parse(r#"{"summary":"reload config","method":"POST","path":"/reload"}"#).unwrap();
        let call = Call {
            a: &a,
            args,
            user: "ada",
            settings: &settings,
            conv: "c1",
            expired: None,
            chat: None,
            on_proposal: None,
        };
        let w = crate::write::prepare(TOOL_ADMIN_EXEC, &call).unwrap();
        assert!(!is_read(&w));
        a.stage_write("ada", "c1", w.clone()).unwrap();
        let (st, body) = a.confirm_write("ada", &w.id, "c1", w.revision, "");
        assert_eq!(st, 200, "{body}");
        assert_eq!(*api.reloads.lock().unwrap(), 1);
        let (entries, _) = a.audit_entries(&Filter::default());
        assert!(
            entries.iter().any(|e| e.kind == crate::audit::KIND_EXEC
                && e.method == "POST"
                && e.path == "/reload"
                && e.status == 200),
            "{entries:?}"
        );

        // Cluster member forwarding.
        let m_args = parse(
            r#"{"summary":"reload edge-1","method":"POST","path":"/reload","member":"edge-1"}"#,
        )
        .unwrap();
        let m_call = Call {
            a: &a,
            args: m_args,
            user: "ada",
            settings: &settings,
            conv: "c1",
            expired: None,
            chat: None,
            on_proposal: None,
        };
        let mw = crate::write::prepare(TOOL_ADMIN_EXEC, &m_call).unwrap();
        assert_eq!(mw.member, "edge-1");
        a.stage_write("ada", "c1", mw.clone()).unwrap();
        let (mst, mbody) = a.confirm_write("ada", &mw.id, "c1", mw.revision, "");
        assert_eq!(mst, 200, "{mbody}");
        assert_eq!(
            *cl.seen.lock().unwrap(),
            vec![("edge-1".into(), "POST".into(), "/reload".into())]
        );
    }
}
