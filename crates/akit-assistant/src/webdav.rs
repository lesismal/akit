//! The WebDAV tools (I227, fit's `assistant/tools_webdav.go` and `proposals_webdav.go`):
//! `webdav_shares` and `webdav_locks` read the `webdav` handler's shares and locks through the
//! Admin API in process, and `webdav_unlock_propose` adds a step to the conversation's pending
//! proposal that removes stale locks via `DELETE /webdav/locks/{token}` after the person's
//! confirmation. A lock's token is returned as `id` so secret redaction does not hide it.

use akit_config::assistant::Level;
use akit_config::value::Value;

use crate::Assistant;
use crate::apply::query_escape;
use crate::json::{self, Obj, compact};
use crate::media::path_escape;
use crate::media::propose::{Media, MediaAction, MediaResult, StepArgs};
use crate::registry::{Call, Kind, Tool};

/// The WebDAV tools' group.
pub const GROUP: &str = "webdav";

/// The tool that proposes removing WebDAV locks.
pub const UNLOCK_PROPOSE: &str = "webdav_unlock_propose";
/// The operation of a proposal's WebDAV lock-removal steps.
pub(crate) const UNLOCK: &str = "webdav_unlock";

/// The bounds of `webdav_locks`' page.
const DEFAULT_LOCKS: u64 = 100;
const MAX_LOCKS: u64 = 500;
/// A lock's id (`urn:uuid:...`) length bound.
const MAX_LOCK_ID: usize = 256;
/// The most locks one `webdav_unlock_propose` step removes.
const MAX_UNLOCKS: usize = 100;

/// A lock a step removes: its id as `webdav_locks` lists it, and for the person's view, the
/// share, path and principal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LockRef {
    pub(crate) id: String,
    pub(crate) root: String,
    pub(crate) path: String,
    pub(crate) principal: String,
}

impl LockRef {
    pub(crate) fn json(&self) -> String {
        Obj::new()
            .str("id", &self.id)
            .str_omit("root", &self.root)
            .str_omit("path", &self.path)
            .str_omit("principal", &self.principal)
            .end()
    }
}

/// Whether `name` is the WebDAV propose tool.
pub(crate) fn is_webdav_tool(name: &str) -> bool {
    name == UNLOCK_PROPOSE
}

/// The WebDAV tools: the read tools and `webdav_unlock_propose`.
#[must_use]
pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "webdav_shares",
            group: GROUP,
            level: Level::Read,
            description: "The directories served over WebDAV now (the `webdav` handler): each one's root, how it keeps its locks (memory, or redis with shared_locks), the locks held against their bound, the handlers serving it, its requests by method, bytes uploaded and downloaded, the uploads that replaced their target and those that failed, and the requests refused for the disk (503). A route's settings, its users and its read-only lists, are in the config: config_get with members [\"routes\"] shows the routes whose handler is webdav.",
            parameters: r#"{"type":"object","properties":{"root":{"type":"string","description":"one share's root directory, as the route's webdav params name it; all when left out"}}}"#,
            max_bytes: 0,
            kind: Kind::Pool,
            enabled: None,
            run: Some(webdav_shares),
        },
        Tool {
            name: "webdav_locks",
            group: GROUP,
            level: Level::Read,
            description: "The locks WebDAV clients hold on the shares: each one's root, the path it locks, its id (the token a removal names), its depth and scope (exclusive or shared), the user (principal) whose lock it is, its owner and when it ends unless refreshed. Filters: the share's root, and a page. A lock a client that crashed left behind is removed by the person on the WebDAV page, or by a proposal of webdav_unlock_propose. Locks kept in Redis answer an error while Redis cannot be reached.",
            parameters: r#"{"type":"object","properties":{"root":{"type":"string","description":"one share's root directory, as webdav_shares lists it"},"offset":{"type":"integer"},"limit":{"type":"integer","description":"the most locks, 100 when left out, at most 500"}}}"#,
            max_bytes: 0,
            kind: Kind::Pool,
            enabled: None,
            run: Some(webdav_locks),
        },
        Tool {
            name: UNLOCK_PROPOSE,
            group: GROUP,
            level: Level::Propose,
            description: concat!(
                "Propose removing locks the webdav handler holds, each by its id as webdav_locks lists it (at most 100), for a client that crashed and left one behind. The file becomes writable by other clients at once, and the client that took the lock is refused when it writes with its token. Name only a lock you have read and whose client is gone; say whose lock it was.",
                " The step joins the conversation's one pending proposal, with any config change, and runs after it when the person applies the proposal, in the panel, after a second confirm. You cannot apply it."
            ),
            parameters: r#"{"type":"object","properties":{"summary":{"type":"string","description":"what this step does, in one short sentence the person reads before applying"},"locks":{"type":"array","items":{"type":"string","description":"a lock's id, as webdav_locks lists it"},"minItems":1,"maxItems":100}},"required":["summary","locks"]}"#,
            max_bytes: 0,
            kind: Kind::Pool,
            enabled: None,
            run: Some(run_unlock),
        },
    ]
}

fn run_unlock(c: &Call<'_>) -> Result<String, String> {
    crate::proposal::propose(c, UNLOCK_PROPOSE)
}

/// Reads `path` from the Admin API as JSON, turning 404 into the standard WebDAV-not-served
/// message and an empty/`null` body into `[]`.
fn webdav_json(a: &Assistant, path: &str) -> Result<Value, String> {
    let ans = a.api_call("GET", path, Vec::new())?;
    if ans.status == 404 {
        return Err(
            "this akit serves no WebDAV share: the webdav handler is not in this build, or no route uses it"
                .to_owned(),
        );
    }
    if !(200..300).contains(&ans.status) {
        return Err(ans.message());
    }
    let text = ans.text();
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Value::Array(Vec::new()));
    }
    akit_config::value::parse(trimmed)
        .map_err(|_| format!("GET {path}: the answer is not what it should be: not JSON"))
}

fn webdav_shares(c: &Call<'_>) -> Result<String, String> {
    let root = c.str("root")?;
    let v = webdav_json(c.a, "/webdav")?;
    let mut shares = match v {
        Value::Array(a) => a,
        _ => {
            return Err("GET /webdav: the answer is not a list".to_owned());
        }
    };
    if !root.is_empty() {
        let has = shares.iter().any(|s| json::str_of(s, "root") == root);
        if !has {
            return Err(format!(
                "no WebDAV share serves {root:?}: webdav_shares lists the roots"
            ));
        }
        shares.retain(|s| json::str_of(s, "root") == root);
    }
    shares.sort_by(|a, b| json::str_of(a, "root").cmp(json::str_of(b, "root")));
    let total = shares.len();
    let items: Vec<String> = shares.iter().map(compact).collect();
    let mut o = Obj::new();
    if total == 0 {
        o = o.str(
            "note",
            "no WebDAV share runs here: a route whose handler is webdav serves a directory, as docs/guides/webdav.md says",
        );
    }
    Ok(o.raw("shares", &format!("[{}]", items.join(",")))
        .num("total", total)
        .end())
}

#[derive(Debug, Clone)]
struct LockEntry {
    root: String,
    path: String,
    token: String,
    depth: String,
    scope: String,
    principal: String,
    owner: String,
    expires: String,
}

impl LockEntry {
    fn from_value(v: &Value) -> LockEntry {
        LockEntry {
            root: json::str_of(v, "root").to_owned(),
            path: json::str_of(v, "path").to_owned(),
            token: json::str_of(v, "token").to_owned(),
            depth: json::str_of(v, "depth").to_owned(),
            scope: json::str_of(v, "scope").to_owned(),
            principal: json::str_of(v, "principal").to_owned(),
            owner: json::str_of(v, "owner").to_owned(),
            expires: json::str_of(v, "expires").to_owned(),
        }
    }

    fn view_json(&self) -> String {
        Obj::new()
            .str("root", &self.root)
            .str("path", &self.path)
            .str("id", &self.token)
            .str("depth", &self.depth)
            .str("scope", &self.scope)
            .str_omit("principal", &self.principal)
            .str_omit("owner", &self.owner)
            .str_omit("expires", &self.expires)
            .end()
    }
}

fn webdav_locks_now(a: &Assistant, root: &str) -> Result<Vec<LockEntry>, String> {
    let path = if root.is_empty() {
        "/webdav/locks".to_owned()
    } else {
        format!("/webdav/locks?root={}", query_escape(root))
    };
    let v = webdav_json(a, &path)?;
    let arr = match v {
        Value::Array(a) => a,
        _ => return Err(format!("GET {path}: the answer is not a list")),
    };
    let mut locks: Vec<LockEntry> = arr.iter().map(LockEntry::from_value).collect();
    locks.sort_by(|a, b| a.root.cmp(&b.root).then_with(|| a.path.cmp(&b.path)));
    Ok(locks)
}

fn webdav_locks(c: &Call<'_>) -> Result<String, String> {
    let root = c.str("root")?;
    let limit = match c.args.get("limit") {
        None | Some(Value::Null) => 0u64,
        Some(Value::Number(n)) => match n.parse::<i64>() {
            Ok(v) if v >= 0 && u64::try_from(v).is_ok_and(|u| u <= MAX_LOCKS) => {
                u64::try_from(v).unwrap_or(0)
            }
            Ok(_) => return Err(format!("limit is 1 to {MAX_LOCKS}")),
            Err(_) => {
                return Err(
                    "the arguments are not what the tool takes: limit is not a whole number"
                        .to_owned(),
                );
            }
        },
        Some(_) => {
            return Err("the arguments are not what the tool takes: limit is not a number".into());
        }
    };
    let offset = match c.args.get("offset") {
        None | Some(Value::Null) => 0u64,
        Some(Value::Number(n)) => match n.parse::<i64>() {
            Ok(v) if v >= 0 => u64::try_from(v).unwrap_or(0),
            Ok(_) => return Err("offset is 0 or more".to_owned()),
            Err(_) => {
                return Err(
                    "the arguments are not what the tool takes: offset is not a whole number"
                        .to_owned(),
                );
            }
        },
        Some(_) => {
            return Err("the arguments are not what the tool takes: offset is not a number".into());
        }
    };
    let limit = if limit == 0 { DEFAULT_LOCKS } else { limit };
    let locks = webdav_locks_now(c.a, &root)?;
    if !root.is_empty() && locks.is_empty() {
        return Ok(Obj::new()
            .raw("locks", "[]")
            .str("note", &format!("no lock is held on {root} now"))
            .num("offset", 0usize)
            .num("total", 0usize)
            .end());
    }
    let total = locks.len();
    let off = usize::try_from(offset).unwrap_or(usize::MAX);
    let lim = usize::try_from(limit).unwrap_or(usize::MAX);
    let page: Vec<String> = locks
        .iter()
        .skip(off)
        .take(lim)
        .map(LockEntry::view_json)
        .collect();
    Ok(Obj::new()
        .raw("locks", &format!("[{}]", page.join(",")))
        .num("offset", offset)
        .num("total", total)
        .end())
}

/// Checks a lock's id: `urn:uuid:...`, bounded, with no whitespace, slash or angle bracket.
fn check_lock_id(id: &str) -> Result<String, String> {
    let s = id.trim();
    if s.is_empty() || s.len() > MAX_LOCK_ID {
        return Err(format!(
            "each lock is named by its id, as webdav_locks lists it, 1 to {MAX_LOCK_ID} bytes"
        ));
    }
    if !s.starts_with("urn:uuid:") {
        return Err(
            "each lock is named by its id, as webdav_locks lists it, as urn:uuid:...".to_owned(),
        );
    }
    if s.chars()
        .any(|c| matches!(c, ' ' | '\t' | '\r' | '\n' | '/' | '<' | '>'))
    {
        return Err("a lock's id holds no space, slash or angle bracket".to_owned());
    }
    Ok(s.to_owned())
}

/// Checks the WebDAV unlock step `i` and adds it to `media`.
pub(crate) fn step(
    media: &mut Media,
    a: &Assistant,
    i: usize,
    args: &StepArgs<'_>,
) -> Result<(), String> {
    let raw_locks = match args.v.get("locks") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(xs)) => xs
            .iter()
            .map(|x| match x {
                Value::String(s) => Ok(s.clone()),
                _ => Err(args.bad("locks is a list of strings")),
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(args.bad("locks is a list of strings")),
    };
    if raw_locks.is_empty() || raw_locks.len() > MAX_UNLOCKS {
        return Err(format!(
            "locks are 1 to {MAX_UNLOCKS} locks, each by its id as webdav_locks lists it"
        ));
    }
    let mut ids = Vec::with_capacity(raw_locks.len());
    for id in &raw_locks {
        let s = check_lock_id(id)?;
        if ids.contains(&s) {
            return Err(format!("the lock {s} is named twice"));
        }
        if media
            .steps
            .iter()
            .any(|m| m.op == UNLOCK && m.locks.iter().any(|l| l.id == s))
        {
            return Err(format!("the proposal removes the lock {s} already"));
        }
        ids.push(s);
    }
    let all = webdav_locks_now(a, "")?;
    let mut m = MediaAction {
        step: i.saturating_add(1),
        tool: UNLOCK_PROPOSE,
        op: UNLOCK,
        ..MediaAction::default()
    };
    let mut gone = Vec::new();
    for id in ids {
        match all.iter().find(|l| l.token == id) {
            None => gone.push(id),
            Some(l) => {
                if m.root.is_empty() {
                    m.root.clone_from(&l.root);
                }
                m.locks.push(LockRef {
                    id: l.token.clone(),
                    root: l.root.clone(),
                    path: l.path.clone(),
                    principal: l.principal.clone(),
                });
            }
        }
    }
    if m.locks.is_empty() {
        return Err(
            "none of the locks named is held now: read them again with webdav_locks".to_owned(),
        );
    }
    if !gone.is_empty() {
        m.warning = format!(
            "{} of the locks are not held any more, and are left out: {}",
            gone.len(),
            gone.join(", ")
        );
    }
    media.steps.push(m);
    Ok(())
}

/// The Admin API calls that apply `m`, a WebDAV step; `None` for another step.
pub(crate) fn calls(m: &MediaAction) -> Option<Vec<(&'static str, String, String)>> {
    if m.op != UNLOCK {
        return None;
    }
    Some(
        m.locks
            .iter()
            .map(|l| {
                (
                    "DELETE",
                    format!("/webdav/locks/{}", path_escape(&l.id)),
                    String::new(),
                )
            })
            .collect(),
    )
}

/// What the answers of `m`'s calls make of it, a WebDAV step; `None` for another step.
pub(crate) fn result(m: &MediaAction, answers: &[crate::ApiAnswer]) -> Option<MediaResult> {
    if m.op != UNLOCK {
        return None;
    }
    let ok = |a: &crate::ApiAnswer| (200..300).contains(&a.status);
    let mut res = MediaResult::failed(m, "");
    let (mut removed, mut gone) = (0usize, 0usize);
    for a in answers {
        if ok(a) {
            removed = removed.saturating_add(1);
        } else if a.status == 404 {
            gone = gone.saturating_add(1);
        } else if res.error.is_empty() {
            res.error = a.message();
        }
    }
    res.result = Obj::new().num("gone", gone).num("removed", removed).end();
    Some(res)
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

    use akit_config::assistant::Assistant as Settings;
    use akit_config::value::{Value, parse};

    use super::*;
    use crate::{Api, ApiAnswer, Options};

    struct FakeApi {
        shares_status: u16,
        shares_body: String,
        locks_body: String,
        effective_body: String,
        deleted: Mutex<Vec<String>>,
    }

    fn ans(status: u16, body: &str) -> ApiAnswer {
        ApiAnswer {
            status,
            headers: Vec::new(),
            body: body.as_bytes().to_vec(),
        }
    }

    impl Api for FakeApi {
        fn call(&self, method: &str, target: &str, _body: Vec<u8>) -> ApiAnswer {
            match (method, target) {
                ("GET", "/webdav") => ans(self.shares_status, &self.shares_body),
                ("GET", p) if p.starts_with("/webdav/locks") => {
                    ans(self.shares_status, &self.locks_body)
                }
                ("GET", "/config/effective") => ans(200, &self.effective_body),
                ("DELETE", p) if p.starts_with("/webdav/locks/") => {
                    self.deleted.lock().unwrap().push(p.to_owned());
                    ans(204, "")
                }
                _ => ans(404, r#"{"error":"not found"}"#),
            }
        }
    }

    fn assistant_with(api: Arc<FakeApi>) -> Assistant {
        Assistant::new(Options {
            settings: Some(Settings::default()),
            console: None,
            store: None,
            running: None,
            log: Arc::new(|_| {}),
            engine: None,
            roots: None,
            limits: crate::model::Limits::default(),
            proxy_addr: None,
            api: Some(api),
            cluster: None,
            level_cap: None,
        })
    }

    fn call_tool(a: &Assistant, name: &str, args: &str) -> Result<String, String> {
        let t = a.registry().get(name).unwrap();
        let settings = Settings::default();
        let c = Call {
            a,
            args: parse(args).unwrap(),
            user: "alice",
            settings: &settings,
            conv: "c1",
            expired: None,
            chat: None,
            on_proposal: None,
        };
        (t.run.unwrap())(&c)
    }

    #[test]
    fn webdav_shares_and_locks_read_and_redact_safely() {
        let api = Arc::new(FakeApi {
            shares_status: 200,
            shares_body: r#"[{"root":"/srv/b","locks_in":"memory","handlers":1,"locks":0,"max_locks":100},{"root":"/srv/a","locks_in":"redis","handlers":2,"locks":1,"max_locks":100}]"#.into(),
            locks_body: r#"[{"root":"/srv/b","path":"/doc.txt","token":"urn:uuid:1111","depth":"0","scope":"exclusive","principal":"alice","owner":"Finder","expires":"2026-12-27T00:00:00Z"},{"root":"/srv/a","path":"/a.txt","token":"urn:uuid:2222","depth":"infinity","scope":"shared","principal":"bob"}]"#.into(),
            effective_body: "{}".into(),
            deleted: Mutex::new(Vec::new()),
        });
        let a = assistant_with(api);

        let shares = parse(&call_tool(&a, "webdav_shares", "{}").unwrap()).unwrap();
        assert_eq!(shares.get("total"), Some(&Value::Number("2".into())));
        let list = match shares.get("shares") {
            Some(Value::Array(xs)) => xs,
            other => panic!("{other:?}"),
        };
        assert_eq!(json::str_of(&list[0], "root"), "/srv/a");
        assert_eq!(json::str_of(&list[1], "root"), "/srv/b");

        let filtered =
            parse(&call_tool(&a, "webdav_shares", r#"{"root":"/srv/a"}"#).unwrap()).unwrap();
        assert_eq!(filtered.get("total"), Some(&Value::Number("1".into())));
        assert!(
            call_tool(&a, "webdav_shares", r#"{"root":"/srv/missing"}"#)
                .unwrap_err()
                .contains("no WebDAV share serves")
        );

        // Lock token is exposed as `id` (not `token`) so secret redaction does not hide it.
        let locks = parse(&call_tool(&a, "webdav_locks", "{}").unwrap()).unwrap();
        assert_eq!(locks.get("total"), Some(&Value::Number("2".into())));
        let arr = match locks.get("locks") {
            Some(Value::Array(xs)) => xs,
            other => panic!("{other:?}"),
        };
        assert_eq!(json::str_of(&arr[0], "root"), "/srv/a");
        assert_eq!(json::str_of(&arr[0], "id"), "urn:uuid:2222");
        assert!(arr[0].get("token").is_none());
        assert_eq!(json::str_of(&arr[1], "id"), "urn:uuid:1111");

        // Pagination.
        let page =
            parse(&call_tool(&a, "webdav_locks", r#"{"offset":1,"limit":1}"#).unwrap()).unwrap();
        assert_eq!(page.get("total"), Some(&Value::Number("2".into())));
        let p_arr = match page.get("locks") {
            Some(Value::Array(xs)) => xs,
            other => panic!("{other:?}"),
        };
        assert_eq!(p_arr.len(), 1);
        assert_eq!(json::str_of(&p_arr[0], "id"), "urn:uuid:1111");
    }

    #[test]
    fn webdav_not_served_404_message() {
        let api = Arc::new(FakeApi {
            shares_status: 404,
            shares_body: String::new(),
            locks_body: String::new(),
            effective_body: "{}".into(),
            deleted: Mutex::new(Vec::new()),
        });
        let a = assistant_with(api);
        let err = call_tool(&a, "webdav_shares", "{}").unwrap_err();
        assert!(err.contains("serves no WebDAV share"), "{err}");
    }

    #[test]
    fn webdav_unlock_step_and_apply_calls() {
        let api = Arc::new(FakeApi {
            shares_status: 200,
            shares_body: "[]".into(),
            locks_body: r#"[{"root":"/srv/dav","path":"/notes.md","token":"urn:uuid:aaa-1","depth":"0","scope":"exclusive","principal":"alice"}]"#.into(),
            effective_body: "{}".into(),
            deleted: Mutex::new(Vec::new()),
        });
        let a = assistant_with(api);
        let base = Value::Object(Vec::new());
        let mut media = Media::default();

        // Invalid lock id format is refused.
        let bad = parse(r#"{"summary":"x","locks":["not-a-urn"]}"#).unwrap();
        assert!(
            step(
                &mut media,
                &a,
                0,
                &StepArgs {
                    tool: UNLOCK_PROPOSE,
                    v: &bad,
                    base: &base
                }
            )
            .unwrap_err()
            .contains("urn:uuid:")
        );

        // One held lock + one already gone -> succeeds with warning.
        let ok_args =
            parse(r#"{"summary":"clear stale lock","locks":["urn:uuid:aaa-1","urn:uuid:gone-2"]}"#)
                .unwrap();
        step(
            &mut media,
            &a,
            0,
            &StepArgs {
                tool: UNLOCK_PROPOSE,
                v: &ok_args,
                base: &base,
            },
        )
        .unwrap();
        assert_eq!(media.steps.len(), 1);
        let m = &media.steps[0];
        assert_eq!(m.op, UNLOCK);
        assert_eq!(m.root, "/srv/dav");
        assert_eq!(m.locks.len(), 1);
        assert_eq!(m.locks[0].id, "urn:uuid:aaa-1");
        assert!(m.warning.contains("urn:uuid:gone-2"));

        // Duplicate lock in a second step is refused.
        let dup = parse(r#"{"summary":"again","locks":["urn:uuid:aaa-1"]}"#).unwrap();
        assert!(
            step(
                &mut media,
                &a,
                1,
                &StepArgs {
                    tool: UNLOCK_PROPOSE,
                    v: &dup,
                    base: &base
                }
            )
            .unwrap_err()
            .contains("removes the lock urn:uuid:aaa-1 already")
        );

        // Apply calls and result aggregation.
        let m = &media.steps[0];
        let cs = calls(m).unwrap();
        assert_eq!(cs.len(), 1);
        assert_eq!(cs[0].0, "DELETE");
        assert!(cs[0].1.starts_with("/webdav/locks/"));
        let res = result(m, &[ans(204, ""), ans(404, "")]).unwrap();
        assert!(res.error.is_empty());
        assert_eq!(res.result, r#"{"gone":1,"removed":1}"#);
    }

    #[test]
    fn config_sources_reads_precedence_and_shadowed() {
        let api = Arc::new(FakeApi {
            shares_status: 200,
            shares_body: "[]".into(),
            locks_body: "[]".into(),
            effective_body: r#"{"version":7,"precedence":["base","docker"],"sources":[{"path":"/routes/0","source":"base"},{"path":"/routes/1","source":"docker","from":"/routes/0"}],"shadowed":[{"source":"docker","from":"/routes/1","name":"dup","by":"base"}]}"#.into(),
            deleted: Mutex::new(Vec::new()),
        });
        let a = assistant_with(api);
        let out = parse(&call_tool(&a, "config_sources", "{}").unwrap()).unwrap();
        assert_eq!(out.get("version"), Some(&Value::Number("7".into())));
        assert_eq!(out.get("total"), Some(&Value::Number("2".into())));
        assert!(out.get("shadowed").is_some());
        assert!(out.get("note").is_none());

        // Single precedence emits the no-provider note.
        let api2 = Arc::new(FakeApi {
            shares_status: 200,
            shares_body: "[]".into(),
            locks_body: "[]".into(),
            effective_body: r#"{"version":1,"precedence":["base"],"sources":[]}"#.into(),
            deleted: Mutex::new(Vec::new()),
        });
        let a2 = assistant_with(api2);
        let out2 = parse(&call_tool(&a2, "config_sources", "{}").unwrap()).unwrap();
        assert!(json::str_of(&out2, "note").contains("no provider is configured"));
    }
}
