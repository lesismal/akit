//! What the console's assistant reaches of a manager (I169, fit's `cluster/assistant.go`, its
//! I153): the reads and plans of its cluster tools, and its read tools' `member` argument,
//! through [`AssistantApi`]. Every method acts as the user who asks, whose roles it checks as the
//! module's endpoints do, so that the assistant never does more than the user may; the
//! assistant's level is checked on its side, and the narrower of the two wins
//! ([`Manager::assistant_cap`]). Nothing answered holds a member's credential: the states hold
//! none, a member's errors are redacted of its own as the calls redact them, and secrets in
//! templates, rollouts and members' answers are masked or left to the assistant's redaction.
//!
//! A propose tool's plan is a rollout plan ([`AssistantApi::plan_rollout`]) or a checked
//! operation ([`AssistantApi::check_op`]) that a person starts on the Cluster pages with their
//! own confirm: nothing here applies anything. Reads across members are bounded: at most
//! `max_concurrency` calls at once, each by the calls' timeout, all of them by the caller's wait;
//! a member not answered by then is said to be so.
//!
//! The methods block for their wait at most, and are called on the assistant's tools' pool, never
//! on an I/O thread (rule 1): the calls to members go out on akio's asynchronous client, and
//! their answers come back over channels.

use std::collections::BTreeMap;
use std::sync::PoisonError;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use akit_config::value::Value;

use crate::groups::{self, Selector};
use crate::json::{self, Obj, quoted};
use crate::node::{STATUS_DOWN, STATUS_ERROR, STATUS_UNKNOWN, STATUS_UP};
use crate::roles::{Need, VIEWER};
use crate::rollouts::{PLAN_SOURCE, PLANNED, PLANNING, Request, Rollout, Strategy};
use crate::transport::{KIND_TIMEOUT, Problem};
use crate::{Manager, Refusal};

/// The rollouts and the operations a read lists.
pub const ROLLOUTS: usize = 20;
/// See [`ROLLOUTS`].
pub const OPS: usize = 10;
/// A change's values, each side, in a plan as the assistant reads it; past it, cut.
pub const CHANGE_BYTES: usize = 2048;
/// The members whose changes a plan lists.
pub const PLAN_MEMBERS: usize = 64;
/// The certificates of the inventory a read lists.
pub const CERTS: usize = 500;
/// The points of each series `cluster_metrics` gives.
pub const SERIES: usize = 12;
/// The lines a member gives a tail, when not told.
pub const TAIL: usize = 50;

/// What a plan still planning when the wait ends says.
const PLAN_WAIT_NOTE: &str = "still planning when the tool stopped waiting: the Rollouts page \
                              shows each member as it is read";

/// The manager as the assistant's cluster tools reach it: fit's `AssistantAPI`.
#[derive(Debug, Clone)]
pub struct AssistantApi(Manager);

impl Manager {
    /// The manager as the assistant reaches it.
    #[must_use]
    pub fn assistant(&self) -> AssistantApi {
        AssistantApi(self.clone())
    }
}

/// A refusal in words, as the assistant's tools answer it.
fn text(r: Refusal) -> String {
    match r {
        Refusal::Field(f) => f.to_string(),
        Refusal::Forbidden(f) => f.message(),
        Refusal::NotFound(m)
        | Refusal::Conflict(m)
        | Refusal::Busy(m)
        | Refusal::Failed(m)
        | Refusal::Unavailable(m) => m,
    }
}

fn field(f: &str, msg: impl Into<String>) -> String {
    format!("{f}: {}", msg.into())
}

/// A member's problem, as the assistant reads it.
fn problem_out(p: &Problem) -> String {
    let mut o = Obj::new().str("kind", p.kind).str("message", &p.message);
    if p.status != 0 {
        o = o.num("status", p.status);
    }
    o.raw("at", &json::time(p.at)).end()
}

/// The whole days from `now` to `t`.
fn days_left(now: SystemTime, t: SystemTime) -> i64 {
    let secs = match t.duration_since(now) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => 0i64.saturating_sub(i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX)),
    };
    secs / 86_400
}

/// `s` escaped for a path's segment, as Go's `url.PathEscape`.
fn path_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.bytes() {
        match c {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(c));
            }
            _ => out.push_str(&format!("%{c:02X}")),
        }
    }
    out
}

/// Whether `v` holds only the members `keys` names, or the first it does not.
fn unknown(v: &Value, keys: &[&str]) -> Option<String> {
    match v {
        Value::Object(ms) => ms
            .iter()
            .find(|(k, _)| !keys.contains(&k.as_str()))
            .map(|(k, _)| k.clone()),
        _ => Some(String::new()),
    }
}

/// The Admin API's paths a read tool's `member` argument reaches with GET: what the read tools
/// read, never tokens, logs' files or anything that writes. fit's `memberPaths`.
fn member_path(p: &str) -> bool {
    let Some(p) = p.strip_prefix('/') else {
        return false;
    };
    let hex = |s: &str| (40..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit());
    let rest_ok = |rest: &str| rest.is_empty() || rest.starts_with('/');
    if matches!(
        p,
        "config"
            | "config/effective"
            | "config/check"
            | "versions"
            | "status"
            | "metrics"
            | "cache"
            | "node"
            | "schema"
    ) {
        return true;
    }
    if let Some(n) = p.strip_prefix("versions/") {
        return !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    }
    for base in [
        "media/library",
        "media/auth",
        "media/stats",
        "streaming/channels",
        "streaming/push",
    ] {
        if let Some(rest) = p.strip_prefix(base) {
            return rest_ok(rest);
        }
    }
    let Some(bt) = p.strip_prefix("bittorrent/") else {
        return false;
    };
    match bt {
        "summary" | "alt_speed" | "torrents" | "publish" | "tracker/stats" | "tracker/torrents" => {
            true
        }
        _ => {
            if let Some(t) = bt.strip_prefix("torrents/") {
                let (h, sub) = t.split_once('/').unwrap_or((t, ""));
                return hex(h) && matches!(sub, "" | "files" | "peers" | "trackers");
            }
            if let Some(name) = bt.strip_prefix("publish/") {
                return !name.is_empty() && !name.contains('/');
            }
            bt.strip_prefix("tracker/torrents/").is_some_and(hex)
        }
    }
}

/// The POSTs that only convert, which `config_get` makes.
const MEMBER_POSTS: &[&str] = &["/config/render", "/config/parse"];

/// A member's GET /status, as a read across members got it, or why not.
struct Read {
    name: String,
    /// Its answer, or its problem as the assistant reads it.
    status: Result<Value, String>,
}

impl AssistantApi {
    fn m(&self) -> &Manager {
        &self.0
    }

    /// `cluster_members`: every member's state as the poller last read it, filtered by group,
    /// label selector and status, with the counts by status and the alerts firing on each. Any
    /// role reads it.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    pub fn members(
        &self,
        user: &str,
        group: &str,
        selector: &str,
        status: &str,
    ) -> Result<String, String> {
        let m = self.m();
        m.allow(user, &Need::any(VIEWER)).map_err(text)?;
        let sel = if selector.is_empty() {
            None
        } else {
            Some(Selector::parse(selector).map_err(|e| field("selector", e))?)
        };
        if !status.is_empty()
            && ![STATUS_UP, STATUS_DOWN, STATUS_ERROR, STATUS_UNKNOWN].contains(&status)
        {
            return Err(field(
                "status",
                format!(
                    "{} is not a status: up, down, error or unknown",
                    quoted(status)
                ),
            ));
        }
        let d = m.doc();
        if !group.is_empty() && !d.groups.iter().any(|g| g.name == group) {
            return Err(format!("no group is named {}", quoted(group)));
        }
        let syncs = crate::lock(&m.0.tpl).last.clone();
        let (firing, alerts) = {
            let al = crate::lock(&m.0.al);
            let mut f: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for a in al.active.values().filter(|a| !a.node.is_empty()) {
                f.entry(a.node.clone())
                    .or_default()
                    .push(format!("{} ({})", a.rule, a.severity));
            }
            (f, al.counts(SystemTime::now()))
        };
        let now = SystemTime::now();
        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        let mut rows = Vec::new();
        let members = m.members();
        for mem in &members {
            let groups = groups::groups_of(&d, &mem.name, &mem.labels);
            let st = m.node(&mem.name).map(|n| n.state());
            let st_status = st.as_ref().map_or(STATUS_ERROR, |s| s.status);
            let c = counts.entry(st_status).or_default();
            *c = c.saturating_add(1);
            if (!group.is_empty() && !groups.iter().any(|g| g == group))
                || sel.as_ref().is_some_and(|s| !s.matches(&mem.labels))
                || (!status.is_empty() && st_status != status)
            {
                continue;
            }
            let mut labels = Obj::new();
            for (k, v) in &mem.labels {
                labels = labels.str(k, v);
            }
            let mut o = Obj::new()
                .str("name", &mem.name)
                .raw("labels", &labels.end())
                .raw("groups", &json::string_list(&groups))
                .str("status", st_status);
            if let Some(s) = &st {
                o = o.raw("since", &json::time(s.since));
                if let Some(e) = &s.error {
                    o = o.raw("error", &problem_out(e));
                }
                if s.latency_ms > 0 {
                    o = o.num("latency_ms", s.latency_ms);
                }
                if let Some(t) = s.seen {
                    o = o.raw("seen", &json::time(t));
                }
                if s.failures > 0 {
                    o = o.num("failures", s.failures);
                }
                if let Some(n) = s.node.as_deref().and_then(|n| json::parse(n.as_bytes())) {
                    o = o
                        .str_omit("akit_version", json::str_of(&n, "akit_version"))
                        .str_omit("fib_version", json::str_of(&n, "fib_version"));
                    let up = json::int_of(&n, "uptime_seconds");
                    if up > 0 {
                        o = o.num("uptime_seconds", up);
                    }
                    let roles = json::strings_of(&n, "roles");
                    if !roles.is_empty() {
                        o = o.raw("roles", &json::string_list(&roles));
                    }
                }
                o = o
                    .opt("config", s.config.as_deref())
                    .opt("consistency_drift", s.drift.as_deref());
                if let Some(sync) = syncs.get(&mem.name).and_then(|x| json::parse(x.as_bytes())) {
                    let mut t = Obj::new().str("state", json::str_of(&sync, "state"));
                    let tpls = json::strings_of(&sync, "templates");
                    if !tpls.is_empty() {
                        t = t.raw("templates", &json::string_list(&tpls));
                    }
                    t = t.raw(
                        "counts",
                        &sync
                            .get("counts")
                            .map_or_else(|| "{}".to_owned(), json::compact),
                    );
                    if let Some(c) = sync.get("checked") {
                        t = t.raw("checked", &json::compact(c));
                    }
                    o = o.raw("templates", &t.end());
                }
                if let Some(c) = s
                    .certificates
                    .as_deref()
                    .and_then(|c| json::parse(c.as_bytes()))
                {
                    let mut x = Obj::new().num("count", json::int_of(&c, "count"));
                    let near = json::str_of(&c, "nearest_expiry");
                    if let Some(t) = crate::rollouts::parse_time(near) {
                        x = x
                            .str("nearest_expiry", near)
                            .num("days_left", days_left(now, t));
                    }
                    let names = json::strings_of(&c, "nearest_names");
                    if !names.is_empty() {
                        x = x.raw("nearest_names", &json::string_list(&names));
                    }
                    o = o.raw("certificates", &x.end());
                }
                o = o
                    .opt("connections", s.connections.as_deref())
                    .opt("reloads", s.reloads.as_deref())
                    .opt("upstreams", s.upstreams.as_deref());
                if s.must_change_password {
                    o = o.bool("must_change_password", true);
                }
                if let Some((crate::pass::READ_ONLY_VERSION, why)) = m.compatible(&s.digest) {
                    o = o.str("note", &why);
                }
            }
            if let Some(f) = firing.get(&mem.name) {
                o = o.raw("alerts_firing", &json::string_list(f));
            }
            rows.push(o.end());
        }
        let mut by = Obj::new();
        for (k, n) in &counts {
            by = by.num(k, n);
        }
        Ok(Obj::new()
            .raw("members", &format!("[{}]", rows.join(",")))
            .num("listed", rows.len())
            .num("total", members.len())
            .raw("by_status", &by.end())
            .raw("alerts", &alerts)
            .raw("read_at", &json::time(now))
            .end())
    }

    /// `cluster_templates`: the templates, their parts, variables and groups, and each member's
    /// sync as last read; with `name`, that template whole, its secrets masked, and each of its
    /// members' parts. Any role reads it.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    pub fn templates(&self, user: &str, name: &str) -> Result<String, String> {
        let m = self.m();
        m.allow(user, &Need::any(VIEWER)).map_err(text)?;
        let syncs = crate::lock(&m.0.tpl).last.clone();
        let d = m.doc();
        let row = |t: &crate::templates::Template| -> (String, Vec<String>) {
            let view = crate::templates::view(&d, t);
            let v = json::parse(view.as_bytes()).unwrap_or(Value::Null);
            let nodes = json::strings_of(&v, "nodes");
            let parts: Vec<String> = match v.get("parts") {
                Some(Value::Array(ps)) => ps
                    .iter()
                    .map(|p| json::str_of(p, "path").to_owned())
                    .collect(),
                _ => Vec::new(),
            };
            let mut by: BTreeMap<String, usize> = BTreeMap::new();
            for n in &nodes {
                let state = syncs
                    .get(n)
                    .and_then(|s| json::parse(s.as_bytes()))
                    .map_or_else(
                        || "not_read".to_owned(),
                        |s| json::str_of(&s, "state").to_owned(),
                    );
                let c = by.entry(state).or_default();
                *c = c.saturating_add(1);
            }
            let mut sync = Obj::new();
            for (k, n) in &by {
                sync = sync.num(k, n);
            }
            let list = |k: &str| json::string_list(&json::strings_of(&v, k));
            let mut o = Obj::new()
                .str("name", &t.name)
                .str_omit("description", json::str_of(&v, "description"))
                .raw("groups", &list("groups"))
                .num("order", json::int_of(&v, "order"))
                .raw("parts", &json::string_list(&parts))
                .raw("variables", &list("variables"));
            for k in ["warnings", "missing_groups"] {
                if !json::strings_of(&v, k).is_empty() {
                    o = o.raw(k, &list(k));
                }
            }
            let out = o
                .raw("members", &json::string_list(&nodes))
                .raw("members_by_sync", &sync.end())
                .end();
            (out, nodes)
        };
        if name.is_empty() {
            let list: Vec<String> = d.templates.iter().map(|t| row(t).0).collect();
            return Ok(Obj::new()
                .raw("templates", &format!("[{}]", list.join(",")))
                .str(
                    "note",
                    "sync states are as the manager last read each member; a rollout reads them \
                     again when it is planned",
                )
                .end());
        }
        let Some(t) = d.templates.iter().find(|t| t.name == name) else {
            return Err(format!("no template is named {}", quoted(name)));
        };
        let (out, nodes) = row(t);
        let members: Vec<String> = nodes
            .iter()
            .map(|n| {
                let Some(s) = syncs.get(n).and_then(|s| json::parse(s.as_bytes())) else {
                    return Obj::new().str("node", n).str("state", "not_read").end();
                };
                let parts: Vec<String> = match s.get("parts") {
                    Some(Value::Array(ps)) => ps
                        .iter()
                        .filter(|p| json::str_of(p, "template") == name)
                        .map(json::compact)
                        .collect(),
                    _ => Vec::new(),
                };
                let mut o = Obj::new()
                    .str("node", n)
                    .str("state", json::str_of(&s, "state"));
                for k in ["checked", "error", "errors"] {
                    if let Some(x) = s.get(k) {
                        o = o.raw(k, &json::compact(x));
                    }
                }
                if !parts.is_empty() {
                    o = o.raw("parts", &format!("[{}]", parts.join(",")));
                }
                o.str_omit("note", json::str_of(&s, "note")).end()
            })
            .collect();
        let masked = crate::templates::masked(&t.config, crate::templates::SECRET_MASK);
        Ok(Obj::new()
            .raw("template", &out)
            .raw("config", &json::compact(&masked))
            .raw("members", &format!("[{}]", members.join(",")))
            .end())
    }

    /// `cluster_rollouts`: the latest rollouts, batch by batch, with each member's result, and
    /// the latest operations; with `id`, that rollout whole, with its changes' values while it
    /// keeps them, cut. Any role reads it.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    pub fn rollouts(&self, user: &str, id: &str) -> Result<String, String> {
        let m = self.m();
        m.allow(user, &Need::any(VIEWER)).map_err(text)?;
        if !id.is_empty() {
            let r = crate::lock(&m.0.ro).get(id).cloned();
            return match r {
                Some(r) => Ok(plan_view(r, true, "")),
                None => Err(format!("no rollout {} is kept", quoted(id))),
            };
        }
        let (list, total) = {
            let ro = crate::lock(&m.0.ro);
            let list: Vec<String> = ro
                .list
                .iter()
                .rev()
                .take(ROLLOUTS)
                .map(|r| r.json(false, false))
                .collect();
            (list, ro.list.len())
        };
        let ops = crate::ops::latest(m, OPS);
        let mut o = Obj::new()
            .raw("rollouts", &format!("[{}]", list.join(",")))
            .raw("operations", &format!("[{}]", ops.join(",")));
        if total > ROLLOUTS {
            o = o.str(
                "note",
                &format!(
                    "{} older rollouts are not listed",
                    total.saturating_sub(ROLLOUTS)
                ),
            );
        }
        Ok(o.end())
    }

    /// Waits until the rollout `id` is planned, or `wait` ends, and answers it as it is then.
    fn planned(&self, id: &str, wait: Duration) -> String {
        let m = self.m();
        let deadline = Instant::now().checked_add(wait);
        let mut ro = crate::lock(&m.0.ro);
        loop {
            let planning = ro.get(id).is_some_and(|r| r.state == PLANNING);
            let left = deadline.map_or(Duration::ZERO, |d| {
                d.saturating_duration_since(Instant::now())
            });
            if !planning || left.is_zero() {
                break;
            }
            // The plan's thread ends once the plan is made, and says so on this condvar.
            ro =
                m.0.ro_cv
                    .wait_timeout(ro, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
        }
        let r = ro.get(id).cloned().unwrap_or_default();
        drop(ro);
        let note = match r.state.as_str() {
            PLANNING => PLAN_WAIT_NOTE,
            PLANNED => {
                "planned: nothing was applied. A person starts it on the Rollouts page, with a \
                 strategy and a confirm."
            }
            _ => "",
        };
        plan_view(r, true, note)
    }

    /// `rollout_propose`: plans the rollout `req` (fit's `ProposeRequest`, JSON: a rollout and
    /// the strategy suggested for it) as `user`, and waits for its plan until `wait` ends: each
    /// member's diff and the member's own dry run. Nothing is applied: a person starts it on the
    /// Rollouts page.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    pub fn plan_rollout(&self, user: &str, req: &str, wait: Duration) -> Result<String, String> {
        let v = json::parse(req.as_bytes())
            .filter(|v| matches!(v, Value::Object(_)))
            .ok_or_else(|| "the rollout is not what a plan takes: not a JSON object".to_owned())?;
        if let Some(k) = unknown(
            &v,
            &[
                "kind",
                "template",
                "group",
                "nodes",
                "from",
                "paths",
                "config",
                "description",
                "strategy",
            ],
        ) {
            return Err(format!(
                "the rollout is not what a plan takes: unknown field {}",
                quoted(&k)
            ));
        }
        let mut r = Request::from_value(&v);
        if let Some(s) = v.get("strategy").filter(|s| **s != Value::Null) {
            let mut s = Strategy::from_value(s).map_err(text)?;
            let mut n = r.nodes.len().max(2);
            if s.mode == crate::rollouts::ROLLING || s.mode == crate::rollouts::CANARY {
                let at_least = |x: i64| usize::try_from(x).unwrap_or(0);
                n = n
                    .max(at_least(s.batch_size))
                    .max(at_least(s.canary.saturating_add(1)));
            }
            s.check(n).map_err(text)?;
            r.suggested = Some(s);
        }
        PLAN_SOURCE.clone_into(&mut r.source);
        let out = self.m().plan_rollout(user, r).map_err(text)?;
        let id = json::parse(out.as_bytes())
            .map(|p| json::str_of(&p, "id").to_owned())
            .unwrap_or_default();
        Ok(self.planned(&id, wait))
    }

    /// `cluster_op_propose`: checks the operation `req` (`POST /api/ops`'s JSON) as `user` would
    /// start it now, without starting it, and answers its members and the link of the page where
    /// a person starts it with its confirm.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    pub fn check_op(&self, user: &str, req: &str) -> Result<String, String> {
        let v = json::parse(req.as_bytes())
            .filter(|v| matches!(v, Value::Object(_)))
            .ok_or_else(|| {
                "the operation is not what POST /api/ops takes: not a JSON object".to_owned()
            })?;
        if let Some(k) = unknown(&v, &["op", "group", "members", "purge"]) {
            return Err(format!(
                "the operation is not what POST /api/ops takes: unknown field {}",
                quoted(&k)
            ));
        }
        let (op, group, names, purge) = self.m().check_op(user, &v).map_err(text)?;
        let purge = purge.map(|p| p.json());
        let mut o = Obj::new()
            .str("op", &op)
            .str_omit("group", &group)
            .raw("members", &json::string_list(&names))
            .opt("purge", purge.as_deref());
        o = o
            .str("link", &op_link(&op, &group, &names, purge.as_deref()))
            .str(
                "note",
                "not started: a person starts it on the operations page, which opens with it \
                 filled in, with their own confirm",
            );
        Ok(o.end())
    }

    /// `drift_fix_propose` for the members `nodes`: those out of sync with their templates (or in
    /// conflict) in a sync rollout's plan, as the Drift page's Fix makes; those whose own
    /// consistency check finds differences in a reload, checked as an operation; and those with
    /// nothing to fix said so.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    pub fn fix_drift(
        &self,
        user: &str,
        nodes: &[String],
        wait: Duration,
    ) -> Result<String, String> {
        let m = self.m();
        if nodes.is_empty() {
            return Err(field("nodes", "name the members whose drift to fix"));
        }
        if nodes.len() > m.max_nodes() {
            return Err(field(
                "nodes",
                format!("{} members, more than {}", nodes.len(), m.max_nodes()),
            ));
        }
        let drift = json::parse(m.drift_json().as_bytes()).unwrap_or(Value::Null);
        let states: Vec<&Value> = match drift.get("nodes") {
            Some(Value::Array(a)) => a.iter().collect(),
            _ => Vec::new(),
        };
        let (mut sync, mut reload, mut nothing): (Vec<String>, Vec<String>, Vec<String>) =
            (Vec::new(), Vec::new(), Vec::new());
        for n in nodes {
            let Some(d) = states.iter().find(|d| json::str_of(d, "node") == n) else {
                return Err(format!("no member is named {}", quoted(n)));
            };
            if sync.contains(n) || reload.contains(n) || nothing.contains(n) {
                continue;
            }
            let mut fixed = false;
            if json::bool_of(d, "fixable") {
                sync.push(n.clone());
                fixed = true;
            }
            if d.get("consistency")
                .is_some_and(|c| json::int_of(c, "count") > 0)
            {
                reload.push(n.clone());
                fixed = true;
            }
            if !fixed {
                nothing.push(n.clone());
            }
        }
        let mut link = String::new();
        let mut rollout = None;
        if !sync.is_empty() {
            let out = m.fix_drift(user, sync).map_err(text)?;
            let id = json::parse(out.as_bytes())
                .map(|p| json::str_of(&p, "id").to_owned())
                .unwrap_or_default();
            link = format!("#/cluster/rollout/{}", path_escape(&id));
            rollout = Some(self.planned(&id, wait));
        }
        let mut op = None;
        if !reload.is_empty() {
            let req = Obj::new()
                .str("op", "reload")
                .raw("members", &json::string_list(&reload))
                .end();
            op = Some(self.check_op(user, &req)?);
            if link.is_empty() {
                link = op_link("reload", "", &reload, None);
            }
        }
        let mut o = Obj::new().str_omit("link", &link);
        if !nothing.is_empty() {
            o = o.raw("nothing_to_fix", &json::string_list(&nothing));
        }
        Ok(o.opt("reload", op.as_deref())
            .opt("rollout", rollout.as_deref())
            .end())
    }

    /// The members a read names: `nodes`, the group's, or every member; checked to be ones
    /// `user` may read.
    fn targets(&self, user: &str, group: &str, nodes: &[String]) -> Result<Vec<String>, String> {
        let m = self.m();
        let d = m.doc();
        let mut names: Vec<String> = Vec::new();
        if !nodes.is_empty() {
            for n in nodes {
                if d.index(n).is_none() {
                    return Err(format!("no member is named {}", quoted(n)));
                }
                if !names.contains(n) {
                    names.push(n.clone());
                }
            }
        } else if !group.is_empty() {
            let Some(g) = d.groups.iter().find(|g| g.name == group) else {
                return Err(format!("no group is named {}", quoted(group)));
            };
            names = groups::nodes_of(&d, g);
        } else {
            names = d.members.iter().map(|x| x.name.clone()).collect();
        }
        names.sort();
        m.allow(user, &Need::on(VIEWER, names.clone()))
            .map_err(text)?;
        Ok(names)
    }

    /// GETs `/status` of each of `names`, at most `max_concurrency` at once, each call bounded
    /// by the calls' timeout and the whole by `wait`: a member that has not answered when it ends
    /// is said not to have, and its call is left to end on its own.
    fn read_status(&self, names: &[String], wait: Duration) -> Vec<Read> {
        let m = self.m();
        let deadline = Instant::now().checked_add(wait);
        // Room for every answer: a callback never waits.
        let (tx, rx) = mpsc::sync_channel::<(usize, Result<Value, String>)>(names.len().max(1));
        let mut got: Vec<Option<Result<Value, String>>> = vec![None; names.len()];
        let (mut next, mut out) = (0usize, 0usize);
        let max = m.0.concurrency.max(1);
        let mut answered = 0usize;
        while answered < names.len() {
            while next < names.len() && out < max {
                let (tx, i) = (tx.clone(), next);
                let name = names.get(i).cloned().unwrap_or_default();
                m.call_member(
                    &name,
                    "GET",
                    "/status",
                    Vec::new(),
                    None,
                    Box::new(move |r| {
                        let r = match r {
                            Err(p) => Err(problem_out(&p)),
                            Ok(rep) => json::parse(&rep.body).ok_or_else(|| {
                                problem_out(&Problem::new(
                                    crate::transport::KIND_BAD_ANSWER,
                                    "its GET /status is not JSON",
                                ))
                            }),
                        };
                        let _ = tx.try_send((i, r));
                    }),
                );
                next = next.saturating_add(1);
                out = out.saturating_add(1);
            }
            let left = deadline.map_or(Duration::ZERO, |d| {
                d.saturating_duration_since(Instant::now())
            });
            match rx.recv_timeout(left) {
                Ok((i, r)) => {
                    if let Some(slot) = got.get_mut(i) {
                        *slot = Some(r);
                    }
                    answered = answered.saturating_add(1);
                    out = out.saturating_sub(1);
                }
                Err(_) => break,
            }
        }
        names
            .iter()
            .zip(got)
            .map(|(n, r)| Read {
                name: n.clone(),
                status: r.unwrap_or_else(|| {
                    Err(problem_out(&Problem::new(
                        KIND_TIMEOUT,
                        "the member did not answer before the read across members ended; its \
                         last poll's state is in cluster_members",
                    )))
                }),
            })
            .collect()
    }

    /// `cluster_metrics`: each member's requests by class, connections, reloads and upstreams'
    /// backends down, read now from its `GET /status`, and their sums by group; totals since each
    /// member started; and the manager's series.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    pub fn metrics(
        &self,
        user: &str,
        group: &str,
        nodes: &[String],
        wait: Duration,
    ) -> Result<String, String> {
        let names = self.targets(user, group, nodes)?;
        let m = self.m();
        let d = m.doc();
        #[derive(Default)]
        struct Sum {
            members: u64,
            read: u64,
            requests: u64,
            classes: BTreeMap<String, u64>,
            open: i64,
            backends_down: u64,
            reloads_failed: u64,
        }
        let mut sums: BTreeMap<String, Sum> = BTreeMap::new();
        let mut rows = Vec::new();
        for r in self.read_status(&names, wait) {
            let groups = d
                .members
                .iter()
                .find(|x| x.name == r.name)
                .map(|x| groups::groups_of(&d, &x.name, &x.labels))
                .unwrap_or_default();
            let mut o = Obj::new()
                .str("node", &r.name)
                .raw("groups", &json::string_list(&groups));
            let mut row = Sum::default();
            let ok = match &r.status {
                Err(p) => {
                    o = o.raw("error", p);
                    false
                }
                Ok(st) => {
                    let conns = st.get("connections").cloned().unwrap_or(Value::Null);
                    let reloads = st.get("reloads").cloned().unwrap_or(Value::Null);
                    if let Some(rq @ Value::Object(_)) = st.get("requests") {
                        row.requests = json::uint_of(rq, "total");
                        o = o.num("requests", row.requests);
                        if let Some(Value::Object(cs)) = rq.get("classes") {
                            let mut c = Obj::new();
                            for (k, v) in cs {
                                let n = match v {
                                    Value::Number(n) => n.parse::<u64>().unwrap_or(0),
                                    _ => 0,
                                };
                                row.classes.insert(k.clone(), n);
                                c = c.num(k, n);
                            }
                            o = o.raw("requests_by_class", &c.end());
                        }
                    }
                    row.open = json::int_of(&conns, "open");
                    row.reloads_failed = json::uint_of(&reloads, "failed");
                    let (mut backends, mut down) = (0u64, 0u64);
                    if let Some(Value::Array(ups)) = st.get("upstreams") {
                        for u in ups {
                            if let Some(Value::Array(bs)) = u.get("backends") {
                                for b in bs {
                                    backends = backends.saturating_add(1);
                                    let up = matches!(b.get("up"), Some(Value::Bool(true)))
                                        || matches!(b.get("healthy"), Some(Value::Bool(true)));
                                    if !up {
                                        down = down.saturating_add(1);
                                    }
                                }
                            }
                        }
                    }
                    row.backends_down = down;
                    o = o
                        .num("connections_open", row.open)
                        .num("connections_refused", json::uint_of(&conns, "refused"))
                        .raw("reloads", &json::compact(&reloads))
                        .num("backends", backends)
                        .num("backends_down", down);
                    true
                }
            };
            rows.push(o.end());
            for g in std::iter::once("(all)".to_owned()).chain(groups) {
                let s = sums.entry(g).or_default();
                s.members = s.members.saturating_add(1);
                if !ok {
                    continue;
                }
                s.read = s.read.saturating_add(1);
                s.requests = s.requests.saturating_add(row.requests);
                for (k, v) in &row.classes {
                    let c = s.classes.entry(k.clone()).or_default();
                    *c = c.saturating_add(*v);
                }
                s.open = s.open.saturating_add(row.open);
                s.backends_down = s.backends_down.saturating_add(row.backends_down);
                s.reloads_failed = s.reloads_failed.saturating_add(row.reloads_failed);
            }
        }
        let mut by = Obj::new();
        for (g, s) in &sums {
            let mut c = Obj::new();
            for (k, v) in &s.classes {
                c = c.num(k, v);
            }
            by = by.raw(
                g,
                &Obj::new()
                    .num("members", s.members)
                    .num("read", s.read)
                    .num("requests", s.requests)
                    .raw("requests_by_class", &c.end())
                    .num("connections_open", s.open)
                    .num("backends_down", s.backends_down)
                    .num("reloads_failed", s.reloads_failed)
                    .end(),
            );
        }
        let q = crate::insight::MetricsQuery {
            nodes: names,
            groups: if group.is_empty() {
                Vec::new()
            } else {
                vec![group.to_owned()]
            },
            points: SERIES,
        };
        let series = m.metrics(&q).map_err(text)?;
        Ok(Obj::new()
            .raw("members", &format!("[{}]", rows.join(",")))
            .raw("by_group", &by.end())
            .raw("read_at", &json::time(SystemTime::now()))
            .raw("series", &series)
            .str(
                "note",
                "members and by_group are counters since each member started, read now; series \
                 are the manager's per poll, rates a second, oldest first; requests are counted \
                 only where the member's config sets metrics",
            )
            .end())
    }

    /// `cluster_certs`: the certificate inventory, every certificate the members serve as their
    /// latest polls read them, the one that expires first first, of `nodes`, the group's, or
    /// every member; with `within_days`, only those that expire within that many days; at most
    /// [`CERTS`]. It reads no member: the poller did.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    pub fn certs(
        &self,
        user: &str,
        group: &str,
        nodes: &[String],
        within_days: u64,
    ) -> Result<String, String> {
        let names = self.targets(user, group, nodes)?;
        let inv = json::parse(self.m().certificates().as_bytes()).unwrap_or(Value::Null);
        let within = i64::try_from(within_days).unwrap_or(i64::MAX);
        let list: Vec<String> = match inv.get("certificates") {
            Some(Value::Array(cs)) => cs
                .iter()
                .filter(|c| {
                    names.iter().any(|n| n == json::str_of(c, "node"))
                        && (within == 0 || json::int_of(c, "days_left") <= within)
                })
                .map(json::compact)
                .collect(),
            _ => Vec::new(),
        };
        let unread: Vec<String> = match inv.get("nodes") {
            Some(Value::Array(ns)) => ns
                .iter()
                .filter(|n| {
                    names.iter().any(|x| x == json::str_of(n, "name")) && n.get("read").is_none()
                })
                .map(json::compact)
                .collect(),
            _ => Vec::new(),
        };
        let total = list.len();
        let shown: Vec<String> = list.into_iter().take(CERTS).collect();
        let note = if total > CERTS {
            format!("{total} certificates; the {CERTS} that expire first are listed")
        } else {
            "as each member's latest poll read them".to_owned()
        };
        let mut o = Obj::new()
            .raw("certificates", &format!("[{}]", shown.join(",")))
            .raw(
                "read_at",
                &inv.get("now")
                    .map_or_else(|| "null".to_owned(), json::compact),
            )
            .str("note", &note);
        if !unread.is_empty() {
            o = o.raw("not_read", &format!("[{}]", unread.join(",")));
        }
        Ok(o.end())
    }

    /// `cluster_log_tail`: the latest messages of the members' own logs (the merged tail of
    /// their rings), of `nodes` or the group's, at most 16, merged by time, filtered by logger,
    /// least level and text, `limit` a member ([`TAIL`] when 0); waited for until `wait` ends.
    /// Each member's outcome is said, one slow or down as its problem.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    #[allow(clippy::too_many_arguments)]
    pub fn logs(
        &self,
        user: &str,
        group: &str,
        nodes: &[String],
        logger: &str,
        level: &str,
        contains: &str,
        limit: u64,
        wait: Duration,
    ) -> Result<String, String> {
        if nodes.is_empty() && group.is_empty() {
            return Err(field(
                "nodes",
                format!(
                    "name the members whose logs to read, or a group, of {} members at most",
                    crate::insight::MAX_TAIL_NODES
                ),
            ));
        }
        let names = self.targets(user, group, nodes)?;
        let limit = match usize::try_from(limit).unwrap_or(usize::MAX) {
            0 => TAIL,
            n => n,
        };
        let (tx, rx) = mpsc::sync_channel(1);
        self.m().tail_logs(
            crate::insight::TailQuery {
                nodes: names,
                logger: logger.to_owned(),
                level: level.to_owned(),
                contains: contains.to_owned(),
                limit,
                cursor: String::new(),
            },
            Box::new(move |r| {
                let _ = tx.try_send(r);
            }),
        );
        match rx.recv_timeout(wait) {
            Ok(Ok(body)) => {
                // The cursor is the pages'; the assistant reads the latest again.
                let mut v = json::parse(body.as_bytes()).unwrap_or(Value::Null);
                if let Value::Object(ms) = &mut v {
                    ms.retain(|(k, _)| k != "cursor");
                }
                Ok(json::compact(&v))
            }
            Ok(Err(e)) => Err(text(e)),
            Err(_) => Err("the members' logs did not come in time".to_owned()),
        }
    }

    /// A read tool's `member` argument: the member's Admin API as `user`, who needs a role on
    /// it: a GET of what the read tools read, or a render or parse of config text. It answers the
    /// member's status, header fields and body whatever its status, and a note when the member
    /// runs another version; or why there is no answer. It waits for the answer until `wait`
    /// ends.
    #[must_use]
    pub fn member_call(
        &self,
        user: &str,
        member: &str,
        method: &str,
        target: &str,
        body: Vec<u8>,
        wait: Duration,
    ) -> MemberReply {
        let fail = |e: String, note: String| MemberReply {
            answer: Err(e),
            note,
        };
        let m = self.m();
        let path = target.split_once('?').map_or(target, |(p, _)| p);
        let allowed = match method {
            "GET" => member_path(path),
            "POST" => MEMBER_POSTS.contains(&path),
            _ => false,
        };
        if !allowed {
            return fail(
                format!(
                    "{method} {path} is not read on a member: a member is read, never changed, \
                     by the assistant's tools"
                ),
                String::new(),
            );
        }
        if let Err(e) = m.allow(user, &Need::on(VIEWER, vec![member.to_owned()])) {
            return fail(text(e), String::new());
        }
        let note = m
            .node(member)
            .and_then(|n| m.compatible(&n.state().digest))
            .filter(|(k, _)| *k == crate::pass::READ_ONLY_VERSION)
            .map(|(_, why)| why)
            .unwrap_or_default();
        let (tx, rx) = mpsc::sync_channel(1);
        let (headers, body) = if method == "POST" {
            (
                vec![("Content-Type".to_owned(), "application/json".to_owned())],
                Some(body),
            )
        } else {
            (Vec::new(), None)
        };
        m.call_member_raw(
            member,
            method,
            target,
            headers,
            body,
            Box::new(move |r| {
                let _ = tx.try_send(r);
            }),
        );
        match rx.recv_timeout(wait) {
            Ok(Ok(rep)) => MemberReply {
                answer: Ok((rep.status, rep.headers, rep.body)),
                note,
            },
            Ok(Err(p)) => fail(
                format!("the member {}: {}: {}", quoted(member), p.kind, p.message),
                note,
            ),
            Err(_) => fail(
                format!("the member {} did not answer in time", quoted(member)),
                note,
            ),
        }
    }

    /// Calls `member`'s Admin API as the assistant's `admin_exec` tool (I229, fit's `MemberExec`):
    /// `GET` needs `viewer`, any other method needs `admin`, a writable manager, schema
    /// compatibility, and records an entry in the cluster audit log.
    ///
    /// # Errors
    ///
    /// When the method is invalid, the body exceeds `max_response_bytes`, the member is unknown,
    /// the user lacks permission, the manager is read-only, the schema is incompatible, the audit
    /// queue is full, or the member fails to answer in time.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    pub fn member_exec(
        &self,
        user: &str,
        member: &str,
        method: &str,
        target: &str,
        ctype: &str,
        if_match: &str,
        body: Vec<u8>,
        wait: Duration,
    ) -> Result<(u16, Vec<(String, String)>, Vec<u8>), String> {
        if !matches!(method, "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
            return Err(format!(
                "{method} is not a method a member's Admin API takes"
            ));
        }
        let m = self.m();
        let max_bytes = m.limits().max_bytes;
        if body.len() > max_bytes {
            return Err(format!(
                "the request to the member {} is {} bytes; a request to a member is {max_bytes} at most (max_response_bytes)",
                quoted(member),
                body.len()
            ));
        }
        let Some(node) = m.node(member) else {
            return Err(format!("no member is named {}", quoted(member)));
        };
        let is_write = method != "GET";
        let need_role = if is_write {
            crate::roles::ADMIN
        } else {
            VIEWER
        };
        if let Err(e) = m.allow(user, &Need::on(need_role, vec![member.to_owned()])) {
            return Err(text(e));
        }
        if is_write {
            let ro = m.read_only();
            if !ro.is_empty() {
                return Err(format!(
                    "the manager's members cannot be written ({ro}), so a change to the member {} through it could not be recorded",
                    quoted(member)
                ));
            }
            if let Some((_, why)) = m.compatible(&node.state().digest) {
                return Err(format!(
                    "the member {} is not written: {why}",
                    quoted(member)
                ));
            }
            if !m.hold_audit() {
                return Err(
                    "other changes to members are still being recorded; try again".to_owned(),
                );
            }
        }
        let before = if is_write {
            node.state().config_version
        } else {
            0
        };
        let mut headers = Vec::new();
        if !ctype.is_empty() {
            headers.push(("Content-Type".to_owned(), ctype.to_owned()));
        }
        if !if_match.is_empty() {
            headers.push(("If-Match".to_owned(), if_match.to_owned()));
        }
        let shown = target.split_once('?').map_or(target, |(p, _)| p).to_owned();
        let (tx, rx) = mpsc::sync_channel(1);
        let body_opt = if body.is_empty() {
            None
        } else {
            Some(body.clone())
        };
        let m_cb = m.clone();
        let (u_cb, mem_cb, meth_cb) = (user.to_owned(), member.to_owned(), method.to_owned());
        m.call_member_raw(
            member,
            method,
            target,
            headers,
            body_opt,
            Box::new(move |r| {
                if is_write {
                    match &r {
                        Ok(rep) => m_cb.audited(
                            &u_cb,
                            &mem_cb,
                            &meth_cb,
                            &shown,
                            &body,
                            before,
                            Some(rep),
                            None,
                        ),
                        Err(prob) => m_cb.audited(
                            &u_cb,
                            &mem_cb,
                            &meth_cb,
                            &shown,
                            &body,
                            before,
                            None,
                            Some(prob),
                        ),
                    }
                }
                let _ = tx.try_send(r);
            }),
        );
        match rx.recv_timeout(wait) {
            Ok(Ok(rep)) => Ok((rep.status, rep.headers, rep.body)),
            Ok(Err(p)) => Err(format!(
                "the member {}: {}: {}",
                quoted(member),
                p.kind,
                p.message
            )),
            Err(_) => Err(format!(
                "the member {} did not answer in time",
                quoted(member)
            )),
        }
    }
}

/// A member's answer as it gave it: its status, header fields and body.
pub type Raw = (u16, Vec<(String, String)>, Vec<u8>);

/// A member's answer to a read tool's call: its status, header fields and body; or why there is
/// none. With the note of a member of another version, whichever.
#[derive(Debug, Clone)]
pub struct MemberReply {
    /// The answer.
    pub answer: Result<Raw, String>,
    /// The note, or empty.
    pub note: String,
}

/// The rollout `r` as the assistant reads it: with `full`, its changes' values, each cut to
/// [`CHANGE_BYTES`], for [`PLAN_MEMBERS`] members; its link, where a person starts it; and
/// `note`, with what the cut leaves out.
fn plan_view(mut r: Rollout, full: bool, note: &str) -> String {
    let many = r.members.len() > PLAN_MEMBERS;
    for (i, x) in r.members.iter_mut().enumerate() {
        if !full || i >= PLAN_MEMBERS {
            x.changes.clear();
            continue;
        }
        for c in &mut x.changes {
            c.have = c.have.take().map(cut_json);
            c.want = c.want.take().map(cut_json);
        }
    }
    let mut note = note.to_owned();
    if full && many {
        if !note.is_empty() {
            note.push(' ');
        }
        note.push_str(&format!(
            "the changes of the first {PLAN_MEMBERS} members are listed; the rollout's page \
             shows every one"
        ));
    }
    let base = r.json(full, false);
    let tail = Obj::new()
        .str("link", &format!("#/cluster/rollout/{}", path_escape(&r.id)))
        .str_omit("note", &note)
        .end();
    format!(
        "{},{}",
        base.strip_suffix('}').unwrap_or(&base),
        tail.strip_prefix('{').unwrap_or(&tail)
    )
}

/// `v`, or, past [`CHANGE_BYTES`], a string saying how large it is and how it starts.
fn cut_json(v: String) -> String {
    if v.len() <= CHANGE_BYTES {
        return v;
    }
    let mut end = CHANGE_BYTES.saturating_sub(64);
    while end > 0 && !v.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    quoted(&format!(
        "({} bytes, cut) {}…",
        v.len(),
        v.get(..end).unwrap_or("")
    ))
}

/// The page where a person starts the operation `op` on `names`: a group's, or every member's,
/// with the operation and the members in its query, and a purge's params.
fn op_link(op: &str, group: &str, names: &[String], purge: Option<&str>) -> String {
    let base = if group.is_empty() {
        "#/cluster/ops".to_owned()
    } else {
        format!("#/cluster/group/{}", path_escape(group))
    };
    let mut q = format!(
        "op={}&members={}",
        crate::insight::query_escape(op),
        crate::insight::query_escape(&names.join(","))
    );
    if let Some(p) = purge {
        q.push_str(&format!("&purge={}", crate::insight::query_escape(p)));
    }
    format!("{base}?{q}")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::rollouts::{Change, RolloutMember};

    #[test]
    fn member_paths() {
        // fit's memberPaths: what the read tools read, never what writes or holds secrets.
        for p in [
            "/config",
            "/config/effective",
            "/config/check",
            "/versions",
            "/versions/12",
            "/status",
            "/metrics",
            "/cache",
            "/node",
            "/schema",
            "/media/library/items",
            "/streaming/push",
            "/bittorrent/summary",
            "/bittorrent/torrents/0123456789abcdef0123456789abcdef01234567/peers",
            "/bittorrent/tracker/torrents/0123456789abcdef0123456789abcdef01234567",
        ] {
            assert!(member_path(p), "{p}");
        }
        for p in [
            "/tokens",
            "/logs",
            "/logs/recent",
            "/reload",
            "/node/managed",
            "/versions/x",
            "/config/text",
            "config",
            "/bittorrent/torrents/xyz",
            "/media/libraryx",
        ] {
            assert!(!member_path(p), "{p}");
        }
    }

    #[test]
    fn plans_cut() {
        // fit's TestAssistantLists, past the bounds: a change's values are cut; the changes of
        // the members past the first are left out.
        let big = format!("\"{}\"", "x".repeat(CHANGE_BYTES));
        let c = cut_json(big);
        assert!(c.len() <= CHANGE_BYTES && c.contains("bytes, cut"), "{c}");
        let mut r = Rollout {
            id: "x".into(),
            ..Rollout::default()
        };
        for i in 0..=PLAN_MEMBERS {
            let mut m = RolloutMember::new(&format!("n{i}"), "ready");
            m.changes.push(Change {
                path: "log".into(),
                ..Change::default()
            });
            r.members.push(m);
        }
        let v = json::parse(plan_view(r, true, "").as_bytes()).unwrap();
        let ms = match v.get("members") {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        assert!(ms[0].get("changes").is_some());
        assert!(ms[PLAN_MEMBERS].get("changes").is_none());
        assert!(json::str_of(&v, "note").contains("first 64"));
        assert_eq!(json::str_of(&v, "link"), "#/cluster/rollout/x");
        assert_eq!(
            op_link(
                "purge",
                "edge",
                &["m1".into(), "m2".into()],
                Some(r#"{"zone":"z","prefixes":["https://a.example/img/"]}"#)
            ),
            "#/cluster/group/edge?op=purge&members=m1%2Cm2&purge=%7B%22zone%22%3A%22z%22%2C%22prefixes%22%3A%5B%22https%3A%2F%2Fa.example%2Fimg%2F%22%5D%7D"
        );
    }
}
