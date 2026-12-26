//! The assistant across a cluster (I169, fit's `assistant/tools_cluster.go`, its I153): on a
//! manager of other akits (`admin.cluster`), the cluster tools read its members, templates,
//! rollouts, series, logs and certificates, and propose a change across members as a rollout
//! plan (`rollout_propose`, `drift_fix_propose`) or an operation (`cluster_op_propose`), which a
//! person starts on the Cluster pages with that page's own confirm: none of them is a step of the
//! conversation's proposal, and the panel's Apply never starts one. The read tools that read the
//! Admin API take a `member` argument there, which reads that member instead, through the
//! manager's session with it.
//!
//! Every call acts as the user, whose roles on the manager the manager checks, beside the
//! assistant's level, which the registry checks and the roles cap ([`crate::LevelCap`]): the
//! narrower wins. Nothing of a member's credentials reaches a tool's result: the manager answers
//! none, and the result is redacted as every tool's is. Each wait on the manager is bounded
//! ([`READ_WAIT`], [`PLAN_WAIT`], [`MEMBER_WAIT`]) inside the chat's tool timeout; the calls run
//! on the assistant's tools' pool, never on an I/O thread.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use akit_config::assistant::Level;
use akit_config::value::Value;

use crate::json::{self, Obj};
use crate::registry::{Call, Kind, Tool};
use crate::{ApiAnswer, Assistant};

/// A manager of other akits, as the cluster tools reach it: `akit_cluster`'s `AssistantApi`,
/// adapted by the `akit` binary. Each method acts as `user`, checks the user's roles, and
/// answers JSON, or why not. They are called on the assistant's tools' pool, where they may
/// block, each for its `wait` at most.
pub trait Cluster: Send + Sync {
    /// `cluster_members`: the members as the manager's poller last read them, filtered.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    fn members(
        &self,
        user: &str,
        group: &str,
        selector: &str,
        status: &str,
    ) -> Result<String, String>;

    /// `cluster_templates`: the templates, or the one named.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    fn templates(&self, user: &str, name: &str) -> Result<String, String>;

    /// `cluster_rollouts`: the latest rollouts and operations, or the rollout `id` whole.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    fn rollouts(&self, user: &str, id: &str) -> Result<String, String>;

    /// `cluster_metrics`: the members' counters read now and the manager's series.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    fn metrics(
        &self,
        user: &str,
        group: &str,
        nodes: &[String],
        wait: Duration,
    ) -> Result<String, String>;

    /// `cluster_certs`: the certificate inventory, those expiring within `within_days` when not
    /// 0.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    fn certs(
        &self,
        user: &str,
        group: &str,
        nodes: &[String],
        within_days: u64,
        wait: Duration,
    ) -> Result<String, String>;

    /// `cluster_log_tail`: the members' latest log lines, merged.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    fn logs(&self, user: &str, q: &LogQuery, wait: Duration) -> Result<String, String>;

    /// `rollout_propose`: the rollout `req` (JSON) planned, its plan waited for until `wait`.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    fn plan_rollout(&self, user: &str, req: &str, wait: Duration) -> Result<String, String>;

    /// `cluster_op_propose`: the operation `req` (JSON) checked as `user` would start it, not
    /// started.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    fn check_op(&self, user: &str, req: &str) -> Result<String, String>;

    /// `drift_fix_propose`: the drift of `nodes` planned to be fixed.
    ///
    /// # Errors
    ///
    /// Why not, in words.
    fn fix_drift(&self, user: &str, nodes: &[String], wait: Duration) -> Result<String, String>;

    /// A read tool's `member` argument: `method` on `path` of the member's Admin API, as `user`,
    /// a read only, its answer whatever its status, waited for until `wait`.
    fn member_call(
        &self,
        user: &str,
        member: &str,
        method: &str,
        path: &str,
        body: Vec<u8>,
        wait: Duration,
    ) -> MemberAnswer;

    /// `admin_exec` on a cluster member (I229, fit's `MemberExec`): `GET` needs viewer, any other
    /// method needs admin and is recorded in the cluster audit log.
    ///
    /// # Errors
    ///
    /// When the user lacks permission, the member is unavailable, or the call fails.
    #[allow(clippy::too_many_arguments)]
    fn member_exec(
        &self,
        user: &str,
        member: &str,
        method: &str,
        path: &str,
        ctype: &str,
        if_match: &str,
        body: Vec<u8>,
        wait: Duration,
    ) -> Result<ApiAnswer, String> {
        let _ = (user, member, method, path, ctype, if_match, body, wait);
        Err("member_exec is not supported by this cluster".to_owned())
    }
}

/// A member's answer to a read tool's call, or why there is none; with what the manager notes of
/// the member (it runs another version), whichever.
#[derive(Debug, Clone)]
pub struct MemberAnswer {
    /// The answer.
    pub answer: Result<ApiAnswer, String>,
    /// The note, or empty.
    pub note: String,
}

/// What `cluster_log_tail` asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogQuery {
    /// A group's members, when `nodes` names none.
    pub group: String,
    /// The members, by name.
    pub nodes: Vec<String>,
    /// The logger, the least level and text, as `log_tail` takes them.
    pub logger: String,
    /// See [`logger`](LogQuery::logger).
    pub level: String,
    /// See [`logger`](LogQuery::logger).
    pub contains: String,
    /// The lines a member, the manager's default when 0.
    pub limit: u64,
}

/// The wait of a read across members.
pub const READ_WAIT: Duration = Duration::from_secs(20);
/// The wait for a plan's members read and dry run.
pub const PLAN_WAIT: Duration = Duration::from_secs(20);
/// The wait for a member's read.
pub const MEMBER_WAIT: Duration = Duration::from_secs(20);

/// What a cluster tool says on an akit that manages no other: fit's `errNoCluster`.
pub const NO_CLUSTER: &str = "this akit manages no other akits (admin.cluster)";

/// The cluster tools' group.
pub const GROUP: &str = "cluster";

/// The cluster's propose tools.
pub const ROLLOUT_PROPOSE: &str = "rollout_propose";
/// See [`ROLLOUT_PROPOSE`].
pub const CLUSTER_OP_PROPOSE: &str = "cluster_op_propose";
/// See [`ROLLOUT_PROPOSE`].
pub const DRIFT_FIX_PROPOSE: &str = "drift_fix_propose";

/// Whether `name` is a cluster propose tool's: it plans on the manager, and adds no step to a
/// conversation's proposal.
#[must_use]
pub fn is_propose(name: &str) -> bool {
    matches!(
        name,
        ROLLOUT_PROPOSE | CLUSTER_OP_PROPOSE | DRIFT_FIX_PROPOSE
    )
}

/// The read tools that take a `member` argument on a manager: those that read the Admin API.
/// fit's list, of which akit has those its registry holds.
pub const MEMBER_TOOLS: &[&str] = &[
    "config_get",
    "config_sources",
    "versions_diff",
    "status_get",
    "metrics_query",
    "upstream_health",
    "consistency_check",
    "certs_list",
    "cache_zones",
    "media_library_search",
    "media_item_get",
    "channels_status",
    "playback_sessions",
    "sync_pipelines",
    "sync_dead_letters",
    "bt_torrents",
    "bt_torrent",
    "bt_tracker_stats",
    "bt_rss",
    "webdav_shares",
    "webdav_locks",
];

/// The manager the assistant runs on, and its waits (the tests shorten them).
pub(crate) struct Hub {
    pub(crate) api: Arc<dyn Cluster>,
    read_ms: AtomicU64,
    member_ms: AtomicU64,
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

impl Hub {
    pub(crate) fn new(api: Arc<dyn Cluster>) -> Hub {
        Hub {
            api,
            read_ms: AtomicU64::new(millis(READ_WAIT)),
            member_ms: AtomicU64::new(millis(MEMBER_WAIT)),
        }
    }

    fn read_wait(&self) -> Duration {
        Duration::from_millis(self.read_ms.load(Ordering::SeqCst))
    }

    fn member_wait(&self) -> Duration {
        Duration::from_millis(self.member_ms.load(Ordering::SeqCst))
    }

    #[cfg(test)]
    pub(crate) fn set_waits(&self, read: Duration, member: Duration) {
        self.read_ms.store(millis(read), Ordering::SeqCst);
        self.member_ms.store(millis(member), Ordering::SeqCst);
    }
}

fn hub<'c>(c: &'c Call<'_>) -> Result<&'c Hub, String> {
    c.a.0.cluster.as_ref().ok_or_else(|| NO_CLUSTER.to_owned())
}

/// The cluster tools, which run on the manager the assistant has; without one, they fail.
#[must_use]
pub fn tools() -> Vec<Tool> {
    let t = |name, group, level, description, parameters, run| Tool {
        name,
        group,
        level,
        description,
        parameters,
        max_bytes: 0,
        kind: Kind::Pool,
        enabled: None,
        run: Some(run),
    };
    vec![
        t(
            "cluster_members",
            GROUP,
            Level::Read,
            "The members this manager manages, as its poller last read them: each one's status (up, down, error, unknown) and since when, its last error, latency, akit or fit version, uptime, config version, consistency drift, sync with its templates, nearest certificate expiry and days left, connections, reloads, upstream backends down, and alerts firing on it; filtered by group, label selector (k=v, k!=v, k, !k) or status, with the counts by status.",
            r#"{"type":"object","properties":{"group":{"type":"string","description":"a group's name"},"selector":{"type":"string","description":"a label selector, as region=eu,tier!=edge"},"status":{"type":"string","enum":["up","down","error","unknown"]}}}"#,
            cluster_members,
        ),
        t(
            "cluster_templates",
            GROUP,
            Level::Read,
            "The templates: config a group's members share. Each one's parts (top-level members, and routes, upstreams, listeners and services by name), variables, groups, members and how many are in sync, out of sync, in conflict or in error; with template, that one's config (secrets masked as [secret]) and each member's parts as last read, with why one is out of sync or in conflict.",
            r#"{"type":"object","properties":{"template":{"type":"string","description":"one template, whole"}}}"#,
            cluster_templates,
        ),
        t(
            "cluster_rollouts",
            GROUP,
            Level::Read,
            "Rollouts planned, under way and past, the latest first, batch by batch with each member's status, versions, gate and error, and the latest operations on many members with each one's outcome; with rollout, that one whole, with each member's changes and dry run.",
            r#"{"type":"object","properties":{"rollout":{"type":"string","description":"a rollout's ID"}}}"#,
            cluster_rollouts,
        ),
        t(
            "cluster_metrics",
            GROUP,
            Level::Read,
            "Each member's requests by status class, connections open and refused, reloads and upstream backends down, read now from the members, and their sums by group (counters since each member started); and the manager's series of the last polls, per member and group: requests, 4xx and 5xx a second, connections, reloads. A member slow or down is reported, not waited for.",
            concat!(
                r#"{"type":"object","properties":{"group":{"type":"string","description":"a group's name"},"#,
                r#""nodes":{"type":"array","items":{"type":"string"},"description":"members by name; the group's, or every member, when left out"}}}"#
            ),
            cluster_metrics,
        ),
        t(
            "cluster_certs",
            GROUP,
            Level::Read,
            "The certificate inventory: every certificate the members serve, with its member, listener, names, issuer, serial, expiry, days left and the member's status, the one that expires first first, as each member's latest poll read them; within_days keeps those expiring within that many days.",
            concat!(
                r#"{"type":"object","properties":{"group":{"type":"string","description":"a group's name"},"#,
                r#""nodes":{"type":"array","items":{"type":"string"},"description":"members by name; the group's, or every member, when left out"},"#,
                r#""within_days":{"type":"integer","description":"only certificates expiring within these days"}}}"#
            ),
            cluster_certs,
        ),
        Tool {
            enabled: Some(|s| {
                if s.data.send_logs {
                    Ok(())
                } else {
                    Err("data.send_logs is off")
                }
            }),
            ..t(
                "cluster_log_tail",
                GROUP,
                Level::Read,
                "The latest lines of members' own logs, merged by time, oldest first: of nodes or a group's members (16 at most), by logger, least level and text, limit lines a member (50 when left out). Each member's outcome is said; one slow or down does not hold the others. Secrets are redacted.",
                concat!(
                    r#"{"type":"object","properties":{"group":{"type":"string","description":"a group's name"},"#,
                    r#""nodes":{"type":"array","items":{"type":"string"},"description":"members by name; the group's when left out"},"#,
                    r#""logger":{"type":"string"},"level":{"type":"string","enum":["debug","info","warn","error"]},"contains":{"type":"string"},"limit":{"type":"integer","description":"lines a member, 50 when left out"}}}"#
                ),
                cluster_log_tail,
            )
        },
        t(
            ROLLOUT_PROPOSE,
            "change",
            Level::Propose,
            "Plan a change across members as a rollout: each member's diff, checked by the member's own dry run, nothing applied. kind template rolls out a template as it is, or, with config, a draft of its new config, saved as the template when a person starts the rollout (a cluster-wide admin's); sync brings members in sync with their templates; patch puts config (top-level members whole, named routes, upstreams, listeners and services by name) on nodes or a group's members as they are, for config no template owns (an admin's of each member); copy copies paths from the member from. Secrets stay [redacted], which keeps each one's own. strategy suggests how a person runs it. The answer is the plan with its link: a person starts it on the Rollouts page, with its confirm.",
            concat!(
                r#"{"type":"object","properties":{"summary":{"type":"string","description":"what the change does and why, in a sentence, for the person who reviews it"},"#,
                r#""kind":{"type":"string","enum":["template","sync","patch","copy"]},"template":{"type":"string"},"group":{"type":"string","description":"a group's name"},"#,
                r#""nodes":{"type":"array","items":{"type":"string"},"description":"members by name; the group's, or every member, when left out"},"#,
                r#""from":{"type":"string","description":"copy: the member copied from"},"paths":{"type":"array","items":{"type":"string"},"description":"copy: the parts, as log or routes[api]"},"#,
                r#""config":{"type":"object","description":"patch: the parts put on the members; template: the template's whole new config"},"description":{"type":"string"},"#,
                r#""strategy":{"type":"object","description":"suggested: mode all, rolling or canary; batch_size or batch_percent; canary (members first); pause_ms; on_failure batch or all; gate {wait_ms, max_5xx_ratio, window_ms, min_requests}"}},"required":["summary","kind"]}"#
            ),
            rollout_propose,
        ),
        t(
            CLUSTER_OP_PROPOSE,
            "change",
            Level::Propose,
            "Propose an operation on many members: reload (apply the running config again), rollback (to the previous kept version), check (the consistency check), purge (cache zones by keys, prefixes, tags or all) or test (reach each one). It is checked, not started: the answer links the operations page, filled in, where a person starts it with its confirm.",
            concat!(
                r#"{"type":"object","properties":{"summary":{"type":"string","description":"what the change does and why, in a sentence, for the person who reviews it"},"#,
                r#""op":{"type":"string","enum":["reload","rollback","check","purge","test"]},"group":{"type":"string","description":"a group's name"},"#,
                r#""members":{"type":"array","items":{"type":"string"}},"purge":{"type":"object","properties":{"zone":{"type":"string"},"keys":{"type":"array","items":{"type":"string"}},"prefixes":{"type":"array","items":{"type":"string"}},"tags":{"type":"array","items":{"type":"string"}},"all":{"type":"boolean"}}}},"required":["summary","op"]}"#
            ),
            cluster_op_propose,
        ),
        t(
            DRIFT_FIX_PROPOSE,
            "change",
            Level::Propose,
            "Propose the fix of members' drift: those out of sync with their templates, or in conflict, in a sync rollout's plan (each member's diff and dry run, as the Drift page's Fix plans it); those whose own consistency check finds differences in a reload, checked as an operation. Nothing starts: the answer links where a person does.",
            r#"{"type":"object","properties":{"summary":{"type":"string","description":"what the change does and why, in a sentence, for the person who reviews it"},"nodes":{"type":"array","items":{"type":"string"},"minItems":1}},"required":["summary","nodes"]}"#,
            drift_fix_propose,
        ),
    ]
}

/// A manager's answer as a tool's result, redacted.
fn result(c: &Call<'_>, r: Result<String, String>) -> Result<String, String> {
    let data = r?;
    c.a.redactor(c.settings)
        .json_text(&data, &[])
        .ok_or_else(|| "the manager's answer is not JSON".to_owned())
}

fn cluster_members(c: &Call<'_>) -> Result<String, String> {
    let h = hub(c)?;
    let (group, selector, status) = (c.str("group")?, c.str("selector")?, c.str("status")?);
    result(c, h.api.members(c.user, &group, &selector, &status))
}

fn cluster_templates(c: &Call<'_>) -> Result<String, String> {
    let h = hub(c)?;
    let name = c.str("template")?;
    result(c, h.api.templates(c.user, &name))
}

fn cluster_rollouts(c: &Call<'_>) -> Result<String, String> {
    let h = hub(c)?;
    let id = c.str("rollout")?;
    result(c, h.api.rollouts(c.user, &id))
}

fn cluster_metrics(c: &Call<'_>) -> Result<String, String> {
    let h = hub(c)?;
    let (group, nodes) = (c.str("group")?, c.strings("nodes")?);
    result(c, h.api.metrics(c.user, &group, &nodes, h.read_wait()))
}

fn cluster_certs(c: &Call<'_>) -> Result<String, String> {
    let h = hub(c)?;
    let (group, nodes, within) = (c.str("group")?, c.strings("nodes")?, c.uint("within_days")?);
    result(
        c,
        h.api.certs(c.user, &group, &nodes, within, h.read_wait()),
    )
}

fn cluster_log_tail(c: &Call<'_>) -> Result<String, String> {
    let h = hub(c)?;
    let q = LogQuery {
        group: c.str("group")?,
        nodes: c.strings("nodes")?,
        logger: c.str("logger")?,
        level: c.str("level")?,
        contains: c.str("contains")?,
        limit: c.uint("limit")?,
    };
    result(c, h.api.logs(c.user, &q, h.read_wait()))
}

/// Refuses a propose call given up on past its timeout: it plans nothing.
fn stale(c: &Call<'_>) -> Result<(), String> {
    if c.expired() {
        return Err("the call was given up on: nothing was planned".to_owned());
    }
    Ok(())
}

/// The summary a propose call must give.
fn summary(c: &Call<'_>, what: &str) -> Result<String, String> {
    let s = c.str("summary")?;
    if s.trim().is_empty() {
        return Err(format!(
            "summary says what the {what} does, for the person who starts it"
        ));
    }
    Ok(s.trim().to_owned())
}

/// The argument `k` as JSON, when it is there and not null.
fn raw(c: &Call<'_>, k: &str) -> Option<String> {
    c.args
        .get(k)
        .filter(|v| **v != Value::Null)
        .map(json::compact)
}

fn rollout_propose(c: &Call<'_>) -> Result<String, String> {
    let h = hub(c)?;
    let kind = c.str("kind")?;
    let (template, group, from) = (c.str("template")?, c.str("group")?, c.str("from")?);
    let (nodes, paths) = (c.strings("nodes")?, c.strings("paths")?);
    let description = c.str("description")?;
    let summary = summary(c, "rollout")?;
    let config = match c.args.get("config").filter(|v| **v != Value::Null) {
        Some(cfg) => Some(masks(cfg)?),
        None => None,
    };
    let desc = match description.trim() {
        "" => summary,
        d => d.to_owned(),
    };
    // Its members sorted, as fit's map is written.
    let mut o = Obj::new();
    if let Some(cfg) = &config {
        o = o.raw("config", cfg);
    }
    o = o
        .str("description", &crate::prompt::clip(&desc, 500))
        .str_omit("from", &from)
        .str_omit("group", &group)
        .str("kind", &kind);
    if !nodes.is_empty() {
        o = o.raw("nodes", &json::strings(&nodes));
    }
    if !paths.is_empty() {
        o = o.raw("paths", &json::strings(&paths));
    }
    if let Some(s) = raw(c, "strategy") {
        o = o.raw("strategy", &s);
    }
    let req = o.str_omit("template", &template).end();
    stale(c)?;
    result(c, h.api.plan_rollout(c.user, &req, h.read_wait()))
}

/// Checks a config the assistant proposes for members: it writes no secret, and each secret it
/// copied as `[redacted]` goes as the manager's mask, `[secret]`, which keeps the secret there (a
/// template's, or each member's). fit's `masks`.
///
/// # Errors
///
/// It is not an object, or writes a secret.
pub fn masks(cfg: &Value) -> Result<String, String> {
    if !matches!(cfg, Value::Object(_)) {
        return Err("config is a JSON object of top-level members".to_owned());
    }
    crate::pagetools::guard_draft(&[], cfg, false).map_err(|e| {
        e.replace(
            "copy it as page_get shows it ([redacted]) or leave it out, and the person sets it on the page",
            "copy it as it was read ([redacted]), which keeps each one's own, or leave it out; a person sets a new secret on the Templates page or the member's own",
        )
    })?;
    fn mask(tokens: &mut Vec<String>, v: &mut Value, secret: bool) {
        match v {
            Value::Object(ms) => {
                for (k, x) in ms.iter_mut() {
                    tokens.push(k.clone());
                    let s = secret || crate::redact::secret_path(tokens);
                    mask(tokens, x, s);
                    tokens.pop();
                }
            }
            Value::Array(a) => {
                for x in a.iter_mut() {
                    mask(tokens, x, secret);
                }
            }
            Value::String(s) if secret && crate::proposal::is_redacted(s) => {
                "[secret]".clone_into(s);
            }
            _ => {}
        }
    }
    let mut v = cfg.clone();
    mask(&mut Vec::new(), &mut v, false);
    Ok(json::compact(&v))
}

fn cluster_op_propose(c: &Call<'_>) -> Result<String, String> {
    let h = hub(c)?;
    let (op, group, members) = (c.str("op")?, c.str("group")?, c.strings("members")?);
    summary(c, "operation")?;
    let mut o = Obj::new().str_omit("group", &group);
    if !members.is_empty() {
        o = o.raw("members", &json::strings(&members));
    }
    o = o.str("op", &op);
    if let Some(p) = raw(c, "purge") {
        o = o.raw("purge", &p);
    }
    let req = o.end();
    result(c, h.api.check_op(c.user, &req))
}

fn drift_fix_propose(c: &Call<'_>) -> Result<String, String> {
    let h = hub(c)?;
    let nodes = c.strings("nodes")?;
    summary(c, "fix")?;
    stale(c)?;
    result(c, h.api.fix_drift(c.user, &nodes, h.read_wait()))
}

/// The link of what a cluster propose tool planned, in its result: where a person starts it.
#[must_use]
pub fn link_of(out: &str) -> String {
    akit_config::value::parse(out)
        .ok()
        .map(|v| json::str_of(&v, "link").to_owned())
        .unwrap_or_default()
}

// ---- The member argument ----

/// The member a read tool's call reads, as whom, and what the manager noted of it.
struct Target {
    user: String,
    name: String,
    note: String,
}

thread_local! {
    /// The member the call running on this thread reads, set for that call alone: the read
    /// tools run on the tools' pool, one call at a time a thread, and read the Admin API through
    /// [`Assistant::api_call`], which reads the member instead while it is set.
    static TARGET: RefCell<Option<Target>> = const { RefCell::new(None) };
}

/// Sets the target for a call, and takes it back when dropped, whatever the call did.
struct Set;

impl Set {
    fn new(t: Target) -> Set {
        TARGET.with(|c| *c.borrow_mut() = Some(t));
        Set
    }

    fn note(&self) -> String {
        TARGET
            .with(|c| c.borrow().as_ref().map(|t| t.note.clone()))
            .unwrap_or_default()
    }
}

impl Drop for Set {
    fn drop(&mut self) {
        TARGET.with(|c| *c.borrow_mut() = None);
    }
}

/// The member the call running here reads, or `None` for this akit.
#[must_use]
pub fn on_member() -> Option<String> {
    TARGET.with(|c| c.borrow().as_ref().map(|t| t.name.clone()))
}

impl Assistant {
    /// `method` on `target` of the member the call running here reads, through the manager: a
    /// read only, within the member's wait.
    pub(crate) fn member_api(
        &self,
        method: &str,
        target: &str,
        body: Vec<u8>,
    ) -> Result<ApiAnswer, String> {
        let Some((user, name)) = TARGET.with(|c| {
            c.borrow()
                .as_ref()
                .map(|t| (t.user.clone(), t.name.clone()))
        }) else {
            return Err("no member is read here".to_owned());
        };
        let Some(h) = &self.0.cluster else {
            return Err(NO_CLUSTER.to_owned());
        };
        let a = h
            .api
            .member_call(&user, &name, method, target, body, h.member_wait());
        if !a.note.is_empty() {
            TARGET.with(|c| {
                if let Some(t) = c.borrow_mut().as_mut() {
                    t.note = a.note;
                }
            });
        }
        a.answer
    }
}

/// Runs the call of `t`: on a manager, a read tool's call that names a member reads that member
/// instead, its result wrapped with the member's name and the manager's note. What this akit
/// alone knows (its uptime, its running config's settings) is then left out by the tool.
///
/// # Errors
///
/// The tool's.
pub fn run(t: &Tool, c: &Call<'_>) -> Result<String, String> {
    let Some(f) = t.run else {
        return Err("the tool has nothing to run".to_owned());
    };
    if c.a.0.cluster.is_none() || !MEMBER_TOOLS.contains(&t.name) {
        return f(c);
    }
    let member = match c.args.get("member") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        None | Some(Value::Null) => return f(c),
        Some(Value::String(_)) => return f(c),
        Some(_) => {
            return Err("the arguments are not what the tool takes: member is not a string".into());
        }
    };
    let set = Set::new(Target {
        user: c.user.to_owned(),
        name: member.clone(),
        note: String::new(),
    });
    let out = f(c)?;
    let note = set.note();
    drop(set);
    if let Ok(v) = akit_config::value::parse(&out) {
        return Ok(Obj::new()
            .str("member", &member)
            .raw("result", &json::compact(&v))
            .str_omit("note", &note)
            .end());
    }
    let mut head = format!("member {member}");
    if !note.is_empty() {
        head.push_str(&format!(" ({note})"));
    }
    Ok(format!("{head}:\n{out}"))
}

/// The description and parameters of a read tool that takes `member`, made once a tool for the
/// process: what the registry of a manager offers.
fn member_strings(t: &Tool) -> (&'static str, &'static str) {
    type Made = Vec<(&'static str, &'static str, &'static str)>;
    static MADE: Mutex<Made> = Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, d, p)) = made.iter().find(|(n, _, _)| *n == t.name) {
        return (d, p);
    }
    let d = format!(
        "{} On this manager, member reads it on that member instead, through the manager.",
        t.description
    );
    let mut p = akit_config::value::parse(t.parameters).unwrap_or(Value::Object(Vec::new()));
    if let Value::Object(top) = &mut p {
        let member = akit_config::value::parse(
            r#"{"type":"string","description":"a member of this manager's, by name: read on it instead of here"}"#,
        )
        .unwrap_or(Value::Null);
        match top.iter_mut().find(|(k, _)| k == "properties") {
            Some((_, Value::Object(props))) => {
                props.retain(|(k, _)| k != "member");
                props.push(("member".to_owned(), member));
            }
            _ => {
                top.retain(|(k, _)| k != "properties");
                top.push((
                    "properties".to_owned(),
                    Value::Object(vec![("member".to_owned(), member)]),
                ));
            }
        }
    }
    // Made once a tool name, of the few MEMBER_TOOLS names: bounded for the process.
    let d: &'static str = Box::leak(d.into_boxed_str());
    let p: &'static str = Box::leak(json::compact(&p).into_boxed_str());
    made.push((t.name, d, p));
    (d, p)
}

/// The tools of a manager's registry: `tools` with `member` on the read tools that take it and
/// on `admin_exec` (I229), plus the cluster tools.
pub(crate) fn on_manager(tools: &mut Vec<Tool>) {
    for t in tools.iter_mut() {
        if MEMBER_TOOLS.contains(&t.name) || t.name == crate::admin_exec::TOOL_ADMIN_EXEC {
            let (d, p) = member_strings(t);
            t.description = d;
            t.parameters = p;
        }
    }
    tools.extend(self::tools());
}

/// What the system prompt says on a manager.
#[must_use]
pub fn note() -> String {
    format!(
        "This akit is a manager of other akits (a cluster). The cluster tools read its members; \
         the read tools that take member ({}, …) read that member instead. A change across \
         members is proposed with {ROLLOUT_PROPOSE}, {CLUSTER_OP_PROPOSE} or {DRIFT_FIX_PROPOSE}: \
         each makes a rollout plan or a checked operation that a person starts on the Cluster \
         pages, never applied here; give the person its link.",
        MEMBER_TOOLS.get(..6).unwrap_or(&[]).join(", ")
    )
}

#[cfg(test)]
mod tests;
