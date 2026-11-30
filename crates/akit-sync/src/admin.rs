//! The Admin API's endpoints for the sync role's pipelines (I195, fit's I188 and its
//! `admin/sync.go`), which `akit sync` and the console call, served through akit-admin's
//! `Endpoint` below `/sync`:
//!
//! ```text
//! GET    /sync/pipelines                    every pipeline's state: {"pipelines": [...]}
//! GET    /sync/pipelines/{name}             one pipeline's: its state, checkpoint, queue,
//!                                           counts, throughput, lag and errors
//! POST   /sync/pipelines/{name}             an action: {"action": "pause"}, {"action":
//!                                           "resume"}, or {"action": "snapshot", "confirm":
//!                                           true}, the source read again from its start
//! GET    /sync/pipelines/{name}/checkpoint  the checkpoint file: {"checkpoint": ...}
//! PUT    /sync/pipelines/{name}/checkpoint  set it: {"position", "confirm"}
//! DELETE /sync/pipelines/{name}/checkpoint  reset it: ?confirm=1
//! POST   /sync/pipelines/{name}/test        test its connectors' connections
//! POST   /sync/pipelines/{name}/dry-run     read its first records through its transforms:
//!                                           {"limit", "timeout", "from": "checkpoint" |
//!                                           "start"}
//! POST   /sync/test                         the same for a pipeline's config not applied:
//! POST   /sync/dry-run                      {"pipeline": {...}, ...}
//! GET    /sync/pipelines/{name}/dead-letters
//!                                           the dead letters a dead_letters sink keeps,
//!                                           oldest first: ?after=ID&limit=N (I196)
//! POST   /sync/pipelines/{name}/dead-letters/replay
//!                                           write them to the sinks again: {"ids": [...]}
//!                                           or {"all": true}
//! DELETE /sync/pipelines/{name}/dead-letters
//!                                           drop them: ?id=ID&id=... or ?all=1
//! ```
//!
//! A change of the checkpoint that would skip or replay records (setting another position, a
//! reset or a snapshot while there is a checkpoint) is answered 409 unless it says confirm. An
//! action is not kept in the config: a pipeline paused stays paused across reloads that keep it,
//! and runs again when akit starts again. A dry run writes nothing and saves no position.
//!
//! Every answer is made on akio's logical pool, the request detached meanwhile: the controls
//! block while a pipeline writes what it holds, a test while the connectors answer, a dry run
//! while the source reads. The bodies are the Admin API's, buffered under its bound.

use std::sync::Arc;
#[cfg(test)]
use std::time::Duration;

use akio_http::{Context, Method, Response};
use akit_roles::host::{Apis, api_in};
use akit_roles::pages::{fail, json as json_response};

use crate::connector::{Ctx, Registry};
use crate::deadletters::{DeadLetterError, MAX_DEAD_LETTER_PAGE};
use crate::json::{self, Kind, Node};
use crate::runtime::{
    CtlError, DryRun, DryRunOptions, MAX_DRY_RUN_RECORDS, MAX_DRY_RUN_TIMEOUT, Runtime, Status,
    TestResult, dry_run_pipeline, parse_pipeline, passed, test_pipeline,
};

/// The paths the endpoints serve: this one and those below it.
pub const PREFIX: &str = "/sync";

/// The ID of the sync role, whose handle ([`Role::api`](akit_roles::host::Role::api)) is its
/// [`Runtime`].
const ROLE: &str = "sync";

/// An endpoint of the Admin API's, as akit-admin's `Endpoint` is.
pub type Endpoint = Arc<dyn Fn(&mut Context) -> bool + Send + Sync>;

/// A request refused: its status and why.
#[derive(Debug)]
struct Bad(u16, String);

impl Bad {
    fn new(status: u16, msg: &str) -> Bad {
        Bad(status, msg.to_owned())
    }
}

impl From<Bad> for Response {
    fn from(b: Bad) -> Response {
        fail(b.0, &b.1)
    }
}

/// The endpoints, each path's pattern (`{name}` one segment) and its methods; GET serves HEAD
/// too.
pub const ROUTES: &[(&str, &[&str])] = &[
    ("/sync/pipelines", &["GET"]),
    ("/sync/pipelines/{name}", &["GET", "POST"]),
    (
        "/sync/pipelines/{name}/checkpoint",
        &["GET", "PUT", "DELETE"],
    ),
    ("/sync/pipelines/{name}/test", &["POST"]),
    ("/sync/pipelines/{name}/dry-run", &["POST"]),
    ("/sync/pipelines/{name}/dead-letters", &["GET", "DELETE"]),
    ("/sync/pipelines/{name}/dead-letters/replay", &["POST"]),
    ("/sync/test", &["POST"]),
    ("/sync/dry-run", &["POST"]),
];

/// The endpoint, at [`PREFIX`]: it finds the sync role's runtime among the running roles in
/// `apis`, and loads a pipeline's config posted to `/sync/test` and `/sync/dry-run` with the
/// runtime's registry, or `registry` when the role does not run.
#[must_use]
pub fn endpoint(apis: Apis, registry: Registry) -> (&'static str, Endpoint) {
    let registry = Arc::new(registry);
    (
        PREFIX,
        Arc::new(move |ctx: &mut Context| {
            serve(&apis, &registry, ctx);
            true
        }),
    )
}

/// The route `path` is, and the name its placeholder matched, percent-decoded.
fn route_of(path: &str) -> Option<(&'static str, &'static [&'static str], String)> {
    'routes: for (pattern, methods) in ROUTES {
        let mut p = pattern.split('/');
        let mut c = path.split('/');
        let mut name = String::new();
        loop {
            match (p.next(), c.next()) {
                (None, None) => return Some((pattern, methods, name)),
                (Some("{name}"), Some(seg)) if !seg.is_empty() => {
                    match akio_http::message::percent_decode(seg) {
                        Some(d) => name = d,
                        None => continue 'routes,
                    }
                }
                (Some(a), Some(b)) if a == b => {}
                _ => continue 'routes,
            }
        }
    }
    None
}

fn not_allowed(methods: &[&str]) -> Response {
    let mut allow: Vec<&str> = methods.to_vec();
    if allow.contains(&"GET") {
        allow.insert(1, "HEAD");
    }
    let mut r = fail(405, "method not allowed");
    r.headers.set("Allow", allow.join(", "));
    r
}

/// The sync role's runtime, when it runs.
fn runtime(apis: &Apis) -> Option<Arc<Runtime>> {
    api_in(apis, ROLE).and_then(|a| a.downcast::<Runtime>().ok())
}

fn no_role() -> Response {
    fail(404, "the sync role does not run here")
}

/// A control's error, as fit's `syncError` answers it.
fn ctl_error(e: &CtlError) -> Response {
    let status = match e {
        CtlError::NoPipeline(_) => 404,
        CtlError::Confirm(_) => 409,
        CtlError::Invalid(_) => 400,
        CtlError::Failed(_) => 500,
    };
    fail(status, &e.to_string())
}

/// A dead letters' control's error, as fit's `syncError` answers it.
fn dl_error(e: &DeadLetterError) -> Response {
    let status = match e {
        DeadLetterError::NoPipeline(_) | DeadLetterError::NoDeadLetters(_) => 404,
        DeadLetterError::Failed(_) => 500,
    };
    fail(status, &e.to_string())
}

/// The values of the query's parameter `key`, each percent-decoded (Go's `URL.Query()[key]`).
fn query_all(query: Option<&str>, key: &str) -> Vec<String> {
    query
        .unwrap_or("")
        .split('&')
        .filter_map(|kv| kv.split_once('=').or(Some((kv, ""))))
        .filter(|(k, _)| *k == key)
        .map(|(_, v)| akio_http::message::percent_decode(v).unwrap_or_else(|| v.to_owned()))
        .collect()
}

fn status_body(st: &Status) -> Response {
    let mut b = String::new();
    st.append_json(&mut b);
    b.push('\n');
    json_response(200, b)
}

fn test_body(res: &[TestResult]) -> Response {
    let mut b = String::from("{\"ok\":");
    b.push_str(if passed(res) { "true" } else { "false" });
    b.push_str(",\"results\":[");
    for (i, t) in res.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        t.append_json(&mut b);
    }
    b.push_str("]}\n");
    json_response(200, b)
}

fn dry_run_body(d: &DryRun) -> Response {
    let mut b = String::new();
    d.append_json(&mut b);
    b.push('\n');
    json_response(200, b)
}

fn checkpoint_body(c: Option<&str>) -> Response {
    let mut b = String::from("{\"checkpoint\":");
    b.push_str(c.unwrap_or("null"));
    b.push_str("}\n");
    json_response(200, b)
}

/// A request's JSON body, as Go's `encoding/json` reads it into a struct of fit's: an empty
/// body is `{}`; names in any case, the last given winning.
struct Body {
    src: String,
    members: Vec<(String, Node)>,
}

impl Body {
    /// Reads `data`, a body sent as `content_type`.
    fn read(data: &[u8], content_type: Option<&str>) -> Result<Body, Bad> {
        if data.is_empty() {
            return Ok(Body {
                src: String::new(),
                members: Vec::new(),
            });
        }
        let mt = content_type
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if mt != "application/json" {
            return Err(Bad::new(415, "the body must be sent as application/json"));
        }
        let src = String::from_utf8(data.to_vec())
            .map_err(|_| Bad::new(400, "the body: it is not UTF-8"))?;
        let n = json::parse(&src).map_err(|e| Bad::new(400, &format!("the body: {e}")))?;
        let members = match n.kind {
            Kind::Obj(m) => m,
            Kind::Null => Vec::new(),
            _ => return Err(Bad::new(400, "the body: it is not a JSON object")),
        };
        Ok(Body { src, members })
    }

    fn get(&self, name: &str) -> Option<&Node> {
        self.members
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
            .filter(|v| !matches!(v.kind, Kind::Null))
    }

    fn string(&self, name: &str) -> Result<String, Bad> {
        match self.get(name).map(|v| &v.kind) {
            None => Ok(String::new()),
            Some(Kind::Str(s)) => Ok(s.clone()),
            Some(_) => Err(Bad::new(400, &format!("the body: {name} is a string"))),
        }
    }

    fn bool(&self, name: &str) -> Result<bool, Bad> {
        match self.get(name).map(|v| &v.kind) {
            None => Ok(false),
            Some(Kind::Bool(b)) => Ok(*b),
            Some(_) => Err(Bad::new(400, &format!("the body: {name} is true or false"))),
        }
    }

    fn int(&self, name: &str) -> Result<i64, Bad> {
        match self.get(name) {
            None => Ok(0),
            Some(v) if matches!(v.kind, Kind::Num) => v
                .raw(&self.src)
                .parse()
                .map_err(|_| Bad::new(400, &format!("the body: {name} is an integer"))),
            Some(_) => Err(Bad::new(400, &format!("the body: {name} is an integer"))),
        }
    }

    /// An array of dead letters' ids; none when left out.
    fn ids(&self, name: &str) -> Result<Vec<u64>, Bad> {
        let bad = || Bad::new(400, &format!("the body: {name} is an array of ids"));
        match self.get(name).map(|v| &v.kind) {
            None => Ok(Vec::new()),
            Some(Kind::Arr(items)) => items
                .iter()
                .map(|v| match v.kind {
                    Kind::Num => v.raw(&self.src).parse().map_err(|_| bad()),
                    _ => Err(bad()),
                })
                .collect(),
            Some(_) => Err(bad()),
        }
    }

    /// The member's JSON as it was sent; `None` for none or null.
    fn raw(&self, name: &str) -> Option<&str> {
        self.get(name).map(|v| v.raw(&self.src))
    }
}

/// Go's `strconv.ParseBool`, false for what it refuses (fit reads `?confirm=` so).
fn parse_bool(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "t" | "T" | "TRUE" | "true" | "True"))
}

/// Runs `f` on the logical pool, the request detached meanwhile, and answers what it returns.
fn on_pool(ctx: &mut Context, f: impl FnOnce() -> Response + Send + 'static) {
    ctx.detach_to_pool(move |d| d.respond(f()));
}

fn serve(apis: &Apis, registry: &Arc<Registry>, ctx: &mut Context) {
    let path = ctx.path().to_owned();
    let Some((pattern, methods, name)) = route_of(&path) else {
        return ctx.respond(fail(404, "there is no such endpoint"));
    };
    let method = match ctx.method() {
        Method::Head => "GET",
        m => m.as_str(),
    }
    .to_owned();
    if !methods.contains(&method.as_str()) {
        return ctx.respond(not_allowed(methods));
    }
    let body = if method == "GET" || method == "DELETE" {
        Body {
            src: String::new(),
            members: Vec::new(),
        }
    } else {
        match Body::read(&ctx.req().body, ctx.header("Content-Type")) {
            Ok(b) => b,
            Err(r) => return ctx.respond(r.into()),
        }
    };
    let confirm_q = parse_bool(ctx.req().query_param("confirm"));
    // A pipeline's config posted needs no running role.
    if pattern == "/sync/test" || pattern == "/sync/dry-run" {
        let reg =
            runtime(apis).map_or_else(|| Registry::clone(registry), |rt| rt.registry().clone());
        let dry = pattern == "/sync/dry-run";
        let opts = match dry_run_options(&body, dry) {
            Ok(o) => o,
            Err(r) => return ctx.respond(r.into()),
        };
        let Some(raw) = body.raw("pipeline").map(str::to_owned) else {
            return ctx.respond(fail(
                400,
                "name the pipeline's config: {\"pipeline\": {...}}",
            ));
        };
        return on_pool(ctx, move || {
            let p = match parse_pipeline(&raw) {
                Ok(p) => p,
                Err(e) => return fail(400, &e),
            };
            if dry {
                match dry_run_pipeline(&p, None, &reg, &opts) {
                    Ok(d) => dry_run_body(&d),
                    Err(e) => fail(400, &e.to_string()),
                }
            } else {
                match test_pipeline(&p, &reg, &Ctx::new()) {
                    Ok(res) => test_body(&res),
                    Err(e) => fail(400, &e.to_string()),
                }
            }
        });
    }
    let Some(rt) = runtime(apis) else {
        return ctx.respond(no_role());
    };
    match (pattern, method.as_str()) {
        ("/sync/pipelines", _) => on_pool(ctx, move || {
            let mut b = String::from("{\"pipelines\":[");
            for (i, st) in rt.status().iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                st.append_json(&mut b);
            }
            b.push_str("]}\n");
            json_response(200, b)
        }),
        ("/sync/pipelines/{name}", "GET") => on_pool(ctx, move || match rt.pipeline(&name) {
            Some(st) => status_body(&st),
            None => ctl_error(&CtlError::NoPipeline(name)),
        }),
        ("/sync/pipelines/{name}", _) => {
            let (action, confirm) = match (body.string("action"), body.bool("confirm")) {
                (Ok(a), Ok(c)) => (a, c),
                (Err(r), _) | (_, Err(r)) => return ctx.respond(r.into()),
            };
            if !matches!(action.as_str(), "pause" | "resume" | "snapshot") {
                return ctx.respond(fail(
                    400,
                    &format!("the action is pause, resume or snapshot, not {action:?}"),
                ));
            }
            on_pool(ctx, move || {
                let res = match action.as_str() {
                    "pause" => rt.pause(&name),
                    "resume" => rt.resume(&name),
                    _ => rt.snapshot(&name, confirm),
                };
                match res {
                    Ok(st) => status_body(&st),
                    Err(e) => ctl_error(&e),
                }
            });
        }
        ("/sync/pipelines/{name}/checkpoint", "GET") => {
            on_pool(ctx, move || match rt.checkpoint(&name) {
                Ok(c) => checkpoint_body(c.as_deref()),
                Err(e) => ctl_error(&e),
            });
        }
        ("/sync/pipelines/{name}/checkpoint", "PUT") => {
            let confirm = match body.bool("confirm") {
                Ok(c) => c,
                Err(r) => return ctx.respond(r.into()),
            };
            let pos = body.raw("position").unwrap_or("").to_owned();
            on_pool(ctx, move || match rt.set_checkpoint(&name, &pos, confirm) {
                Ok(c) => checkpoint_body(c.as_deref()),
                Err(e) => ctl_error(&e),
            });
        }
        ("/sync/pipelines/{name}/checkpoint", _) => {
            on_pool(ctx, move || match rt.reset_checkpoint(&name, confirm_q) {
                Ok(st) => status_body(&st),
                Err(e) => ctl_error(&e),
            });
        }
        ("/sync/pipelines/{name}/dead-letters", "GET") => {
            let q = ctx.req().query().map(str::to_owned);
            let after = query_all(q.as_deref(), "after").pop().unwrap_or_default();
            let limit = query_all(q.as_deref(), "limit").pop().unwrap_or_default();
            let after = if after.is_empty() {
                0
            } else {
                match after.parse::<u64>() {
                    Ok(n) => n,
                    Err(_) => {
                        return ctx.respond(fail(
                            400,
                            &format!("after is a dead letter's id, not {after:?}"),
                        ));
                    }
                }
            };
            let limit = if limit.is_empty() {
                0
            } else {
                match limit.parse::<usize>() {
                    Ok(n) if (1..=MAX_DEAD_LETTER_PAGE).contains(&n) => n,
                    _ => {
                        return ctx.respond(fail(
                            400,
                            &format!("limit is from 1 to {MAX_DEAD_LETTER_PAGE}"),
                        ));
                    }
                }
            };
            on_pool(ctx, move || match rt.dead_letters(&name, after, limit) {
                Ok(p) => {
                    let mut b = String::new();
                    p.append_json(&mut b);
                    b.push('\n');
                    json_response(200, b)
                }
                Err(e) => dl_error(&e),
            });
        }
        ("/sync/pipelines/{name}/dead-letters", _) => {
            let q = ctx.req().query().map(str::to_owned);
            let all = parse_bool(query_all(q.as_deref(), "all").first().map(String::as_str));
            let mut ids = Vec::new();
            for v in query_all(q.as_deref(), "id") {
                match v.parse::<u64>() {
                    Ok(n) => ids.push(n),
                    Err(_) => {
                        return ctx
                            .respond(fail(400, &format!("id is a dead letter's id, not {v:?}")));
                    }
                }
            }
            match (all, ids.is_empty()) {
                (true, false) => return ctx.respond(fail(400, "give id or all, not both")),
                (false, true) => {
                    return ctx.respond(fail(
                        400,
                        "name the dead letters to drop: ?id=ID, or ?all=1",
                    ));
                }
                _ => {}
            }
            on_pool(ctx, move || {
                let ids = (!all).then_some(ids);
                match rt.drop_dead_letters(&name, ids.as_deref()) {
                    Ok(n) => json_response(200, format!("{{\"dropped\":{n}}}\n")),
                    Err(e) => dl_error(&e),
                }
            });
        }
        ("/sync/pipelines/{name}/dead-letters/replay", _) => {
            let all = match body.bool("all") {
                Ok(a) => a,
                Err(r) => return ctx.respond(r.into()),
            };
            let ids = match body.ids("ids") {
                Ok(v) => v,
                Err(r) => return ctx.respond(r.into()),
            };
            match (all, ids.is_empty()) {
                (true, false) => return ctx.respond(fail(400, "give ids or all, not both")),
                (false, true) => {
                    return ctx.respond(fail(
                        400,
                        "name the dead letters to replay: {\"ids\": [...]}, or {\"all\": true}",
                    ));
                }
                _ => {}
            }
            on_pool(ctx, move || {
                let ids = (!all).then_some(ids);
                match rt.replay_dead_letters(&Ctx::new(), &name, ids.as_deref()) {
                    Ok(r) => {
                        let mut b = String::new();
                        r.append_json(&mut b);
                        b.push('\n');
                        json_response(200, b)
                    }
                    Err(e) => dl_error(&e),
                }
            });
        }
        ("/sync/pipelines/{name}/test", _) => {
            on_pool(ctx, move || match rt.test(&name, &Ctx::new()) {
                Ok(res) => test_body(&res),
                Err(e) => ctl_error(&e),
            });
        }
        (_, _) => {
            let opts = match dry_run_options(&body, false) {
                Ok(o) => o,
                Err(r) => return ctx.respond(r.into()),
            };
            on_pool(ctx, move || match rt.dry_run(&name, &opts) {
                Ok(d) => dry_run_body(&d),
                Err(e) => ctl_error(&e),
            });
        }
    }
}

/// A dry run's options from its body (fit's `dryRunBody.options`); `config` for a pipeline's
/// config posted, which has no checkpoint and is read from its start.
fn dry_run_options(b: &Body, config: bool) -> Result<DryRunOptions, Bad> {
    let limit = b.int("limit")?;
    let timeout = b.string("timeout")?;
    let from = b.string("from")?;
    let mut o = DryRunOptions::default();
    if !timeout.is_empty() {
        match akit_config::duration::parse(&timeout) {
            Some(Ok(d)) if !d.is_zero() && d <= MAX_DRY_RUN_TIMEOUT => o.timeout = d,
            _ => {
                return Err(Bad::new(
                    400,
                    &format!(
                        "timeout is a duration up to {}, as 5s, not {timeout:?}",
                        akit_config::duration::format(MAX_DRY_RUN_TIMEOUT)
                    ),
                ));
            }
        }
    }
    match from.as_str() {
        "checkpoint" if config => {
            return Err(Bad::new(
                400,
                "a pipeline's config has no checkpoint: it is read from its start",
            ));
        }
        "" | "checkpoint" => o.from_start = config,
        "start" => o.from_start = true,
        _ => {
            return Err(Bad::new(
                400,
                &format!("from is checkpoint or start, not {from:?}"),
            ));
        }
    }
    match usize::try_from(limit) {
        Ok(n) if n <= MAX_DRY_RUN_RECORDS => o.limit = n,
        _ => {
            return Err(Bad::new(
                400,
                &format!("limit is from 1 to {MAX_DRY_RUN_RECORDS}"),
            ));
        }
    }
    Ok(o)
}

#[cfg(test)]
mod tests;
