//! The write tools and confirmation flow (I228, fit's I260/I263, `assistant/write.go`,
//! `write_config.go`, `write_proposal.go`).
//!
//! A write tool (`Kind::Write`) prepares a change (checks it and diffs it against the running
//! config) and changes nothing while the chat runs. The chat keeps it with the conversation and
//! ends the turn with a `confirm` SSE event (`REASON_CONFIRM`). A user whose level is `write`
//! confirms it via `POST /api/writes/{id}/confirm` (with revision and ETag, serialized by
//! `write_mu` so it runs at most once) or cancels it via `POST /api/writes/{id}/cancel`, and
//! every outcome is recorded in the audit log (`audit::KIND_WRITE`).

use std::collections::BTreeMap;
use std::sync::mpsc;

use akio_http::Context;
use akit_config::assistant::Level;
use akit_config::value::Value;
use akit_roles::pages;

use crate::apply::query_escape;
use crate::audit::{self, Entry};
use crate::conv::{new_id, now_ms};
use crate::json::{self, Obj, quoted};
use crate::prompt::clip;
use crate::proposal::{
    self, Built, CONFIG_PROPOSE, DIFF_FORMATS, KIND_PATCH, MAX_SUMMARY_BYTES, Problem, Step,
};
use crate::redact::Redactor;
use crate::registry::{Call, Kind, Tool};
use crate::{ApiAnswer, Assistant};

/// Bounds a write's arguments kept with the conversation it waits in.
pub const MAX_WRITE_BYTES: usize = 256 << 10;

/// Statuses of a prepared write.
pub const WRITE_PENDING: &str = "pending";
/// See [`WRITE_PENDING`].
pub const WRITE_APPLIED: &str = "applied";
/// See [`WRITE_PENDING`].
pub const WRITE_CANCELLED: &str = "cancelled";
/// See [`WRITE_PENDING`].
pub const WRITE_EXPIRED: &str = "expired";
/// See [`WRITE_PENDING`].
pub const WRITE_FAILED: &str = "failed";

/// The write tools' names.
pub const TOOL_CONFIG_WRITE: &str = "config_write";
/// See [`TOOL_CONFIG_WRITE`].
pub const TOOL_PROPOSAL_APPLY: &str = "proposal_apply";

/// Bounds what a decided write's note carries into the prompt.
const MAX_WRITE_NOTE_RESULT: usize = 1024;

/// A change a write tool prepared and has not made yet, kept with the conversation until the
/// person confirms or cancels it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Write {
    /// Unique write identifier.
    pub id: String,
    /// The write tool that prepared it.
    pub tool: String,
    /// Short human-readable summary.
    pub summary: String,
    /// Creation time, Unix milliseconds.
    pub created: i64,
    /// Revision number the confirm must match.
    pub revision: u64,
    /// Compact JSON of the call's arguments.
    pub args: String,
    /// Admin API request details (reserved for `admin_exec`, I229).
    pub method: String,
    /// See [`method`](Write::method).
    pub path: String,
    /// See [`method`](Write::method).
    pub query: String,
    /// See [`method`](Write::method).
    pub body: String,
    /// See [`method`](Write::method).
    pub body_format: String,
    /// See [`method`](Write::method).
    pub if_match: String,
    /// Cluster member target (reserved for `admin_exec`, I229).
    pub member: String,
    /// Top-level config members touched.
    pub members: Vec<String>,
    /// Diffs in each format (`conf`, `json`, `yaml`).
    pub diff: BTreeMap<String, String>,
    /// Whether the change checked cleanly.
    pub valid: bool,
    /// Validation problems, if any.
    pub problems: Vec<Problem>,
    /// Config version the write was checked against.
    pub base_version: u64,
    /// Config ETag the write was checked against.
    pub base_etag: String,
    /// Current status: `pending`, `applied`, `cancelled`, `expired`, or `failed`.
    pub status: String,
    /// New config version produced when applied.
    pub version: u64,
    /// HTTP status code (reserved for `admin_exec`, I229).
    pub status_code: u16,
    /// Result JSON/text returned to the model.
    pub result: String,
    /// Failure/expiry detail.
    pub error: String,
}

impl Write {
    /// Approximate size in bytes for conversation bounding.
    #[must_use]
    pub fn bytes(&self) -> usize {
        let mut n = 160usize
            .saturating_add(self.id.len())
            .saturating_add(self.tool.len())
            .saturating_add(self.summary.len())
            .saturating_add(self.args.len())
            .saturating_add(self.method.len())
            .saturating_add(self.path.len())
            .saturating_add(self.query.len())
            .saturating_add(self.body.len())
            .saturating_add(self.body_format.len())
            .saturating_add(self.if_match.len())
            .saturating_add(self.member.len())
            .saturating_add(self.result.len())
            .saturating_add(self.error.len())
            .saturating_add(self.base_etag.len());
        for m in &self.members {
            n = n.saturating_add(m.len()).saturating_add(4);
        }
        for (k, v) in &self.diff {
            n = n
                .saturating_add(k.len())
                .saturating_add(v.len())
                .saturating_add(8);
        }
        for p in &self.problems {
            n = n
                .saturating_add(p.path.len())
                .saturating_add(p.msg.len())
                .saturating_add(8);
        }
        n
    }

    /// A copy with arguments, request details, and result redacted for the panel.
    #[must_use]
    pub fn redacted(&self, red: &Redactor) -> Write {
        let mut v = self.clone();
        v.args = red.text(&self.args);
        v.path = red.text(&self.path);
        v.query = red.text(&self.query);
        v.body = red.text(&self.body);
        v.result = red.text(&self.result);
        v
    }

    /// Serializes as fit's `Write` JSON.
    #[must_use]
    pub fn json(&self) -> String {
        let mut o = Obj::new()
            .str("id", &self.id)
            .str("tool", &self.tool)
            .str_omit("summary", &self.summary)
            .num("created", self.created)
            .num("revision", self.revision);
        if !self.args.is_empty() {
            o = o.raw("args", &self.args);
        }
        o = o
            .str_omit("method", &self.method)
            .str_omit("path", &self.path)
            .str_omit("query", &self.query)
            .str_omit("body", &self.body)
            .str_omit("body_format", &self.body_format)
            .str_omit("if_match", &self.if_match)
            .str_omit("member", &self.member);
        if !self.members.is_empty() {
            o = o.raw("members", &json::strings(&self.members));
        }
        if !self.diff.is_empty() {
            let mut d = Obj::new();
            for (k, v) in &self.diff {
                d = d.str(k, v);
            }
            o = o.raw("diff", &d.end());
        }
        o = o.bool("valid", self.valid);
        if !self.problems.is_empty() {
            let ps: Vec<String> = self
                .problems
                .iter()
                .map(|p| {
                    Obj::new()
                        .str_omit("path", &p.path)
                        .str("msg", &p.msg)
                        .end()
                })
                .collect();
            o = o.raw("problems", &format!("[{}]", ps.join(",")));
        }
        if self.base_version > 0 {
            o = o.num("base_version", self.base_version);
        }
        o = o
            .str_omit("base_etag", &self.base_etag)
            .str("status", &self.status);
        if self.version > 0 {
            o = o.num("version", self.version);
        }
        if self.status_code > 0 {
            o = o.num("status_code", self.status_code);
        }
        o.str_omit("result", &self.result)
            .str_omit("error", &self.error)
            .end()
    }

    /// Reads a stored `Write` from JSON.
    #[must_use]
    pub fn from(v: &Value) -> Option<Write> {
        let id = json::str_of(v, "id");
        if id.is_empty() {
            return None;
        }
        let int = |k: &str| -> i64 {
            match v.get(k) {
                Some(Value::Number(n)) => n.parse().unwrap_or(0),
                _ => 0,
            }
        };
        let uint = |k: &str| -> u64 { u64::try_from(int(k)).unwrap_or(0) };
        let members = match v.get("members") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|x| match x {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let diff = match v.get("diff") {
            Some(Value::Object(ms)) => ms
                .iter()
                .filter_map(|(k, x)| match x {
                    Value::String(s) => Some((k.clone(), s.clone())),
                    _ => None,
                })
                .collect(),
            _ => BTreeMap::new(),
        };
        let problems = match v.get("problems") {
            Some(Value::Array(a)) => a
                .iter()
                .map(|p| Problem {
                    path: json::str_of(p, "path").to_owned(),
                    msg: json::str_of(p, "msg").to_owned(),
                })
                .collect(),
            _ => Vec::new(),
        };
        let args = v
            .get("args")
            .filter(|x| **x != Value::Null)
            .map(json::compact)
            .unwrap_or_default();
        Some(Write {
            id: id.to_owned(),
            tool: json::str_of(v, "tool").to_owned(),
            summary: json::str_of(v, "summary").to_owned(),
            created: int("created"),
            revision: uint("revision"),
            args,
            method: json::str_of(v, "method").to_owned(),
            path: json::str_of(v, "path").to_owned(),
            query: json::str_of(v, "query").to_owned(),
            body: json::str_of(v, "body").to_owned(),
            body_format: json::str_of(v, "body_format").to_owned(),
            if_match: json::str_of(v, "if_match").to_owned(),
            member: json::str_of(v, "member").to_owned(),
            members,
            diff,
            valid: matches!(v.get("valid"), Some(Value::Bool(true))),
            problems,
            base_version: uint("base_version"),
            base_etag: json::str_of(v, "base_etag").to_owned(),
            status: json::str_of(v, "status").to_owned(),
            version: uint("version"),
            status_code: u16::try_from(uint("status_code")).unwrap_or(0),
            result: json::str_of(v, "result").to_owned(),
            error: json::str_of(v, "error").to_owned(),
        })
    }
}

/// Outcome of executing a confirmed write.
#[derive(Debug, Clone, Default)]
pub struct Written {
    /// New config version, when a config change was saved.
    pub version: u64,
    /// Model-facing JSON/text result.
    pub text: String,
    /// HTTP status code (used by `admin_exec`, I229).
    pub status: u16,
}

/// Failure when executing a confirmed write.
#[derive(Debug, Clone)]
pub enum ExecError {
    /// Config moved on since `prepare` checked it (412, write expires).
    Stale(String),
    /// `admin_exec` got a non-2xx status from the Admin API.
    ExecFailed {
        /// HTTP status answered by the Admin API.
        status: u16,
        /// Redacted and bounded result JSON.
        result: String,
        /// Model-facing error message.
        msg: String,
    },
    /// Execution failed (422, write marked failed).
    Failed(String),
}

impl ExecError {
    pub(crate) fn msg(&self) -> &str {
        match self {
            ExecError::Stale(s) | ExecError::Failed(s) => s,
            ExecError::ExecFailed { msg, .. } => msg,
        }
    }

    pub(crate) fn written(&self) -> Option<Written> {
        match self {
            ExecError::ExecFailed { status, result, .. } => Some(Written {
                version: 0,
                text: result.clone(),
                status: *status,
            }),
            _ => None,
        }
    }
}

/// The write tools (`config_write`, `proposal_apply`).
#[must_use]
pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: TOOL_CONFIG_WRITE,
            group: "change",
            level: Level::Write,
            description: "Save a change to akit's config: top-level members set whole (members), or operations at JSON pointers (ops: add, replace or remove; /routes/- appends). akit checks the change as akit validate does and with a dry run through the Admin API, and only a change that checks is saved, as one new version, after the person confirms it in the panel. Read the config first, change only what was asked, copy [redacted] values back where they were, never write a secret, and report the new version and its warnings. If the config changed since you read it, read it again and save the change again.",
            parameters: r#"{"type":"object","properties":{"summary":{"type":"string","description":"what this change does, in one short sentence the person reads before confirming"},"members":{"type":"object","description":"top-level members set to these values; null removes one"},"ops":{"type":"array","items":{"type":"object","properties":{"op":{"type":"string","enum":["add","replace","remove"]},"path":{"type":"string","description":"a JSON pointer, as /routes/0/handle or /upstreams/-"},"value":{"description":"the value of an add or a replace"}},"required":["op","path"]}}},"required":["summary"]}"#,
            max_bytes: 0,
            kind: Kind::Write,
            enabled: None,
            run: None,
        },
        Tool {
            name: TOOL_PROPOSAL_APPLY,
            group: "change",
            level: Level::Write,
            description: "Apply this conversation's pending proposal, as the panel's Apply does: its config change as one new version with If-Match, then its cache purges and its media, BitTorrent and WebDAV steps, checked as the proposal was when it was shown. It waits for the person to confirm it in the panel, and applies the proposal as it was checked: if the config changed it is offered again, and a proposal that does not check is not applied. Report the new version, the purges' and media steps' results, or why it was not applied. Call it when the person asks you to apply the proposal.",
            parameters: r#"{"type":"object","properties":{}}"#,
            max_bytes: 0,
            kind: Kind::Write,
            enabled: None,
            run: None,
        },
        crate::admin_exec::tool(),
    ]
}

/// Dispatches `prepare` for a `Kind::Write` tool.
pub(crate) fn prepare(name: &str, c: &Call<'_>) -> Result<Write, String> {
    let mut w = match name {
        TOOL_CONFIG_WRITE => prepare_config_write(c)?,
        TOOL_PROPOSAL_APPLY => prepare_proposal_apply(c)?,
        crate::admin_exec::TOOL_ADMIN_EXEC => crate::admin_exec::prepare(c)?,
        other => return Err(format!("{other} is not a write tool")),
    };
    if w.tool.is_empty() {
        w.tool = name.to_owned();
    }
    if w.id.is_empty() {
        w.id = new_id();
    }
    if w.created == 0 {
        w.created = now_ms();
    }
    if w.revision == 0 {
        w.revision = 1;
    }
    if w.status.is_empty() {
        w.status = WRITE_PENDING.to_owned();
    }
    if w.args.len() > MAX_WRITE_BYTES {
        return Err(format!(
            "the write's arguments are larger than {MAX_WRITE_BYTES} bytes: change parts of large members with ops"
        ));
    }
    Ok(w)
}

/// Dispatches `execute` for a confirmed `Write`.
pub(crate) fn execute(c: &Call<'_>, w: &Write) -> Result<Written, ExecError> {
    match w.tool.as_str() {
        TOOL_CONFIG_WRITE => execute_config_write(c, w),
        TOOL_PROPOSAL_APPLY => execute_proposal_apply(c, w),
        crate::admin_exec::TOOL_ADMIN_EXEC => crate::admin_exec::execute(c, w),
        other => Err(ExecError::Failed(format!(
            "the tool {other} is not here any more, so the write was not made"
        ))),
    }
}

/// What the model is told of a decided write on the next turn.
#[must_use]
pub fn write_note_for(w: &Write) -> String {
    let who = write_name(w);
    let is_exec = w.tool == crate::admin_exec::TOOL_ADMIN_EXEC;
    match w.status.as_str() {
        WRITE_APPLIED if is_exec => format!(
            "The {who} was confirmed and made: the Admin API answered {}. Its result: {}",
            w.status_code,
            clip(&w.result, MAX_WRITE_NOTE_RESULT)
        ),
        WRITE_APPLIED => format!(
            "The write {who} was confirmed and saved as config version {}.",
            w.version
        ),
        WRITE_CANCELLED if is_exec => format!("The {who} was cancelled: nothing was sent."),
        WRITE_CANCELLED => format!("The write {who} was cancelled: nothing changed."),
        WRITE_EXPIRED => format!("The write {who} was not saved: {}", w.error),
        WRITE_FAILED => format!(
            "The write {who} failed: {}",
            clip(&w.error, MAX_WRITE_NOTE_RESULT)
        ),
        _ => String::new(),
    }
}

fn write_name(w: &Write) -> String {
    let mut s = if w.tool == crate::admin_exec::TOOL_ADMIN_EXEC {
        let mut t = format!("{} {} {}", w.tool, w.method, w.path);
        if !w.query.is_empty() {
            t.push('?');
            t.push_str(&w.query);
        }
        if !w.member.is_empty() {
            t.push_str(" on the member ");
            t.push_str(&w.member);
        }
        t
    } else {
        w.tool.clone()
    };
    if !w.summary.is_empty() {
        s.push_str(" (");
        s.push_str(&clip(&w.summary, MAX_SUMMARY_BYTES));
        s.push(')');
    }
    s
}

/// Synchronous wrapper around `Api::change` for use on the tools pool (never an I/O thread).
pub(crate) fn api_change_sync(
    a: &Assistant,
    method: &str,
    target: &str,
    if_match: &str,
    body: Vec<u8>,
) -> Result<ApiAnswer, String> {
    let Some(api) = a.0.o.api.clone() else {
        return Err(crate::NO_API.to_owned());
    };
    let (tx, rx) = mpsc::channel();
    api.change(
        method,
        target,
        if_match,
        body,
        Box::new(move |ans| {
            let _ = tx.send(ans);
        }),
    );
    rx.recv()
        .map_err(|_| "the Admin API did not answer the change".to_owned())
}

/// Synchronous wrapper around `Api::act` for use on the tools pool (never an I/O thread).
pub(crate) fn api_act_sync(
    a: &Assistant,
    user: &str,
    method: &str,
    target: &str,
    body: Vec<u8>,
) -> Result<ApiAnswer, String> {
    let Some(api) = a.0.o.api.clone() else {
        return Err(crate::NO_API.to_owned());
    };
    let (tx, rx) = mpsc::channel();
    api.act(
        user,
        method,
        target,
        body,
        Box::new(move |ans| {
            let _ = tx.send(ans);
        }),
    );
    rx.recv()
        .map_err(|_| "the Admin API did not answer the action".to_owned())
}

fn config_write_change(c: &Call<'_>, args: &Value) -> Result<(String, Built), String> {
    let summary = match args.get("summary") {
        Some(Value::String(s)) => s.trim().to_owned(),
        _ => String::new(),
    };
    if summary.is_empty() || summary.len() > MAX_SUMMARY_BYTES {
        return Err(format!(
            "summary is 1 to {MAX_SUMMARY_BYTES} bytes, saying what this change does"
        ));
    }
    let step = Step {
        tool: CONFIG_PROPOSE.to_owned(),
        summary: summary.clone(),
        args: json::compact(args),
        at: now_ms(),
    };
    let red = c.a.redactor(c.settings);
    let b = proposal::build(c.a, &red, &[step])?;
    if let Some(err) = b.step_errs.first().filter(|e| !e.is_empty()) {
        return Err(err.clone());
    }
    if !b.valid {
        if b.kind == KIND_PATCH && b.changed.is_empty() {
            return Err(
                "the change changes nothing, so nothing is saved: say what it sets, adds or removes"
                    .to_owned(),
            );
        }
        if !b.errors.is_empty() {
            return Err(format!(
                "the change does not check, so nothing is saved: {}",
                validation_problems(&b.errors)
            ));
        }
        return Err(
            "the change does not check, so nothing is saved: change what was asked, and only that"
                .to_owned(),
        );
    }
    if b.kind != KIND_PATCH || b.changed.is_empty() {
        return Err(
            "the change changes nothing, so nothing is saved: say what it sets, adds or removes"
                .to_owned(),
        );
    }
    Ok((summary, b))
}

fn config_write_diff(a: &Assistant, red: &Redactor, b: &Built) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for f in DIFF_FORMATS {
        let d = proposal::diff(a, red, b, f)
            .unwrap_or_else(|e| format!("(the diff could not be rendered in {f}: {e})"));
        out.insert(f.to_owned(), d);
    }
    out
}

fn dry_run_config(a: &Assistant, b: &Built) -> Result<(), String> {
    let target = format!(
        "/config/text?format=json&dry_run=1&members={}",
        query_escape(&b.changed.join(","))
    );
    let body = json::compact(&proposal::subset(&b.after, &b.changed));
    let ans = api_change_sync(a, "PUT", &target, &b.etag, body.into_bytes())?;
    if (200..300).contains(&ans.status) {
        return Ok(());
    }
    if ans.status == 412 {
        return Err(
            "the config changed since it was read: nothing was saved; read it again, then save the change again"
                .to_owned(),
        );
    }
    Err(format!(
        "the change does not check, so nothing is saved: {}",
        ans.message()
    ))
}

fn prepare_config_write(c: &Call<'_>) -> Result<Write, String> {
    let (summary, b) = config_write_change(c, &c.args)?;
    dry_run_config(c.a, &b)?;
    let red = c.a.redactor(c.settings);
    let diff = config_write_diff(c.a, &red, &b);
    Ok(Write {
        tool: TOOL_CONFIG_WRITE.to_owned(),
        summary,
        args: json::compact(&c.args),
        members: b.changed,
        diff,
        valid: true,
        base_version: b.version,
        base_etag: b.etag,
        status: WRITE_PENDING.to_owned(),
        ..Write::default()
    })
}

fn execute_config_write(c: &Call<'_>, w: &Write) -> Result<Written, ExecError> {
    let args = akit_config::value::parse(&w.args)
        .map_err(|e| ExecError::Failed(format!("the write's arguments do not load: {e}")))?;
    let (_, b) = config_write_change(c, &args).map_err(ExecError::Failed)?;
    if !w.base_etag.is_empty() && b.etag != w.base_etag {
        return Err(ExecError::Stale(format!(
            "the config changed since this write was checked (version {} is now {}): nothing was saved; read it again and save the change again",
            w.base_version, b.version
        )));
    }
    let target = format!(
        "/config/text?format=json&members={}",
        query_escape(&b.changed.join(","))
    );
    let body = json::compact(&proposal::subset(&b.after, &b.changed));
    let ans = api_change_sync(c.a, "PUT", &target, &b.etag, body.into_bytes())
        .map_err(ExecError::Failed)?;
    if ans.status == 412 {
        return Err(ExecError::Stale(
            "the config changed since it was read: nothing was saved; read it again, then save the change again"
                .to_owned(),
        ));
    }
    if !(200..300).contains(&ans.status) {
        return Err(ExecError::Failed(format!(
            "the change does not check, so nothing is saved: {}",
            ans.message()
        )));
    }
    let v = akit_config::value::parse(&ans.text()).unwrap_or(Value::Null);
    let version = match v.get("version") {
        Some(Value::Number(n)) => n.parse::<u64>().unwrap_or(0),
        _ => 0,
    };
    let warnings: Vec<String> = match v.get("warnings") {
        Some(Value::Array(ws)) => ws
            .iter()
            .filter_map(|x| match x {
                Value::String(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let red = c.a.redactor(c.settings);
    let mut o = Obj::new()
        .num("version", version)
        .raw("warnings", &json::strings(&warnings));
    if let Ok(d) = proposal::diff(c.a, &red, &b, "json") {
        if !d.is_empty() {
            o = o.str("diff", &d);
        }
    }
    Ok(Written {
        version,
        text: o.end(),
        status: 0,
    })
}

fn proposal_write_summary(p: &proposal::Proposal) -> String {
    let mut parts = Vec::new();
    for (i, st) in p.steps.iter().enumerate() {
        if i == 3 {
            parts.push(format!("and {} more", p.steps.len().saturating_sub(3)));
            break;
        }
        parts.push(clip(&st.summary, 120));
    }
    format!(
        "Apply the conversation's proposal ({} steps): {}",
        p.steps.len(),
        parts.join("; ")
    )
}

fn prepare_proposal_apply(c: &Call<'_>) -> Result<Write, String> {
    let p = {
        let mut chats = c.a.chats();
        let u = chats.users.entry(c.user.to_owned()).or_default();
        match u.get(c.conv) {
            None => return Err(format!("no conversation {}", c.conv)),
            Some(conv) => match &conv.proposal {
                None => {
                    return Err(
                        "the conversation has no pending proposal to apply: propose a change first"
                            .to_owned(),
                    );
                }
                Some(p) => p.clone(),
            },
        }
    };
    let red = c.a.redactor(c.settings);
    let b = proposal::build(c.a, &red, &p.steps)?;
    let stale = !b.kind.is_empty() && p.base_etag != b.etag;
    if stale {
        let mut next = p.clone();
        next.revision = next.revision.saturating_add(1);
        next.updated = now_ms();
        next.base_version = b.version;
        next.base_etag.clone_from(&b.etag);
        next.error.clear();
        c.a.set_proposal(c.user, c.conv, &p.id, p.revision, Some(next), "");
        return Err(format!(
            "the config changed since the proposal was checked: nothing was applied; it is offered again on version {}, so read it and apply it again",
            b.version
        ));
    }
    if !b.valid {
        if !b.errors.is_empty() {
            return Err(format!(
                "the proposal does not check, so it cannot be applied: {}",
                validation_problems(&b.errors)
            ));
        }
        return Err(
            "the proposal does not check, so it cannot be applied: mend it with another propose step first"
                .to_owned(),
        );
    }
    let args = Obj::new()
        .str("id", &p.id)
        .num("revision", p.revision)
        .str("etag", &b.etag)
        .str_omit("media_tag", &b.media_tag)
        .end();
    let diff = config_write_diff(c.a, &red, &b);
    Ok(Write {
        tool: TOOL_PROPOSAL_APPLY.to_owned(),
        summary: proposal_write_summary(&p),
        args,
        members: b.changed,
        diff,
        valid: b.valid,
        problems: b.errors,
        base_version: b.version,
        base_etag: b.etag,
        status: WRITE_PENDING.to_owned(),
        ..Write::default()
    })
}

fn execute_proposal_apply(c: &Call<'_>, w: &Write) -> Result<Written, ExecError> {
    let args = akit_config::value::parse(&w.args)
        .map_err(|e| ExecError::Failed(format!("the write's arguments do not load: {e}")))?;
    let id = json::str_of(&args, "id").to_owned();
    let revision = match args.get("revision") {
        Some(Value::Number(n)) => n.parse::<u64>().unwrap_or(0),
        _ => 0,
    };
    let etag = json::str_of(&args, "etag").to_owned();
    let media_tag = json::str_of(&args, "media_tag").to_owned();

    let p = {
        let mut chats = c.a.chats();
        let u = chats.users.entry(c.user.to_owned()).or_default();
        match u.get(c.conv).and_then(|conv| conv.proposal.clone()) {
            Some(p) if p.id == id => p,
            _ => {
                return Err(ExecError::Failed(
                    "the conversation has no matching pending proposal".to_owned(),
                ));
            }
        }
    };
    if p.revision != revision {
        return Err(ExecError::Failed(
            "the proposal changed since it was confirmed: review it again".to_owned(),
        ));
    }
    let red = c.a.redactor(c.settings);
    let b = proposal::build(c.a, &red, &p.steps).map_err(ExecError::Failed)?;
    let stale = !b.kind.is_empty() && (p.base_etag != b.etag || etag != b.etag);
    if stale || media_tag != b.media_tag {
        let mut next = p.clone();
        next.revision = next.revision.saturating_add(1);
        next.updated = now_ms();
        next.base_version = b.version;
        next.base_etag.clone_from(&b.etag);
        next.error.clear();
        c.a.set_proposal(c.user, c.conv, &p.id, p.revision, Some(next), "");
        return Err(ExecError::Stale(format!(
            "the config changed since the proposal was checked: it is offered again on version {}; review it and apply again",
            b.version
        )));
    }
    if !b.valid {
        return Err(ExecError::Failed(
            "the proposal does not check, so it cannot be applied".to_owned(),
        ));
    }

    let mut version = 0u64;
    let mut new_etag = String::new();
    let mut warnings: Vec<String> = Vec::new();
    if !b.kind.is_empty() && (b.kind != KIND_PATCH || !b.changed.is_empty()) {
        let (method, target, body) = match b.kind {
            KIND_PATCH => (
                "PUT",
                format!(
                    "/config/text?format=json&members={}",
                    query_escape(&b.changed.join(","))
                ),
                json::compact(&proposal::subset(&b.after, &b.changed)),
            ),
            proposal::KIND_RECONCILE => {
                let fixes: Vec<String> = b.fixes.iter().map(proposal::FixRef::json).collect();
                (
                    "POST",
                    "/config/reconcile".to_owned(),
                    format!("{{\"fixes\":[{}]}}", fixes.join(",")),
                )
            }
            _ => ("POST", format!("/rollback/{}", b.rollback), String::new()),
        };
        let ans = api_change_sync(c.a, method, &target, &b.etag, body.into_bytes())
            .map_err(ExecError::Failed)?;
        if ans.status == 412 {
            return Err(ExecError::Stale(
                "the config changed since the proposal was checked: review it and apply again"
                    .to_owned(),
            ));
        }
        if !(200..300).contains(&ans.status) {
            return Err(ExecError::Failed(red.text(&ans.message())));
        }
        if let Ok(v) = akit_config::value::parse(&ans.text()) {
            version = match v.get("version") {
                Some(Value::Number(n)) => n.parse().unwrap_or(0),
                _ => 0,
            };
            json::str_of(&v, "etag").clone_into(&mut new_etag);
            if let Some(Value::Array(ws)) = v.get("warnings") {
                warnings = ws
                    .iter()
                    .filter_map(|x| match x {
                        Value::String(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect();
            }
        }
    }

    let mut media_results = Vec::new();
    let mut partial = false;
    for m in &b.media.steps {
        let cs = crate::media::propose::calls(m);
        let mut answers = Vec::with_capacity(cs.len());
        for (method, target, body) in cs {
            match api_act_sync(c.a, c.user, method, &target, body.into_bytes()) {
                Ok(a) => answers.push(a),
                Err(e) => answers.push(ApiAnswer {
                    status: 502,
                    headers: Vec::new(),
                    body: format!("{{\"error\":{}}}", quoted(&e)).into_bytes(),
                }),
            }
        }
        let mr = crate::media::propose::result(m, &answers);
        if !mr.error.is_empty() {
            partial = true;
        }
        media_results.push(mr.json());
    }

    let mut purged = Vec::new();
    for pr in &b.purges {
        let body = pr.members().end();
        let ans = api_change_sync(c.a, "POST", "/cache/purge", "", body.into_bytes())
            .unwrap_or_else(|e| ApiAnswer {
                status: 502,
                headers: Vec::new(),
                body: format!("{{\"error\":{}}}", quoted(&e)).into_bytes(),
            });
        if (200..300).contains(&ans.status) {
            let count = akit_config::value::parse(&ans.text())
                .ok()
                .and_then(|v| match v.get("purged") {
                    Some(Value::Number(n)) => n.parse::<u64>().ok(),
                    _ => None,
                })
                .unwrap_or(0);
            purged.push(pr.members().num("purged", count).end());
        } else {
            partial = true;
            purged.push(pr.members().str("error", &red.text(&ans.message())).end());
        }
    }

    let outcome = if partial {
        audit::PARTIAL
    } else {
        audit::APPLIED
    };
    let note = if version > 0 {
        format!(
            "{} applied the proposal {} as config version {version}.",
            c.user, p.id
        )
    } else {
        format!("{} applied the proposal {}.", c.user, p.id)
    };
    c.a.set_proposal(c.user, c.conv, &p.id, p.revision, None, &note);
    c.a.audit(Entry {
        user: c.user.to_owned(),
        kind: audit::KIND_APPLY.to_owned(),
        conversation: c.conv.to_owned(),
        proposal: Some(audit::Prop::of(&p, &b.changed)),
        outcome: outcome.to_owned(),
        version,
        ..Entry::default()
    });

    let mut out = Obj::new().str("outcome", outcome);
    if version > 0 {
        out = out.num("version", version).str_omit("etag", &new_etag);
    }
    if !warnings.is_empty() {
        out = out.raw("warnings", &json::strings(&warnings));
    }
    if !purged.is_empty() {
        out = out.raw("purged", &format!("[{}]", purged.join(",")));
    }
    if !media_results.is_empty() {
        out = out.raw("media", &format!("[{}]", media_results.join(",")));
    }
    Ok(Written {
        version,
        text: out.end(),
        status: 0,
    })
}

fn validation_problems(errs: &[Problem]) -> String {
    let mut parts = Vec::new();
    for (i, e) in errs.iter().enumerate() {
        if i == 20 {
            parts.push(format!("and {} more", errs.len().saturating_sub(20)));
            break;
        }
        if e.path.is_empty() {
            parts.push(e.msg.clone());
        } else {
            parts.push(format!("{}: {}", e.path, e.msg));
        }
    }
    parts.join("; ")
}

fn write_answer_json(outcome: &str, version: u64, error: &str, write: Option<&Write>) -> String {
    let mut o = Obj::new().str("outcome", outcome);
    if version > 0 {
        o = o.num("version", version);
    }
    o = o.str_omit("error", error);
    if let Some(w) = write {
        o = o.raw("write", &w.json());
    }
    o.end()
}

impl Assistant {
    /// Stages `w` on `user`'s conversation `conv`, replacing any prior pending write.
    pub(crate) fn stage_write(&self, user: &str, conv_id: &str, w: Write) -> Result<(), String> {
        if w.args.len() > MAX_WRITE_BYTES {
            return Err(format!(
                "the write's arguments are larger than {MAX_WRITE_BYTES} bytes: change parts of large members with ops"
            ));
        }
        {
            let mut chats = self.chats();
            let u = chats.users.entry(user.to_owned()).or_default();
            let Some(conv) = u.get(conv_id) else {
                return Err(format!("no conversation {conv_id}"));
            };
            conv.write = Some(w);
            conv.write_note.clear();
            conv.updated = now_ms();
        }
        self.save_chats(user);
        Ok(())
    }

    /// Updates a conversation's write status and note by replacing `conv.write` (never mutating in
    /// place), returning the settled copy if it still matches `id` and `revision`.
    pub(crate) fn settle_write(
        &self,
        user: &str,
        conv_id: &str,
        w: &Write,
        status: &str,
        out: Option<&Written>,
        detail: &str,
    ) -> Option<Write> {
        let settled = {
            let mut chats = self.chats();
            let u = chats.users.entry(user.to_owned()).or_default();
            let conv = u.get(conv_id)?;
            let cur = conv.write.as_ref()?;
            if cur.id != w.id || cur.revision != w.revision {
                return None;
            }
            let mut v = cur.clone();
            v.status = status.to_owned();
            v.error = detail.to_owned();
            if let Some(o) = out {
                v.version = o.version;
                v.result.clone_from(&o.text);
                v.status_code = o.status;
            }
            conv.write_note = write_note_for(&v);
            conv.write = Some(v.clone());
            conv.updated = now_ms();
            Some(v)
        };
        if settled.is_some() {
            self.save_chats(user);
        }
        settled
    }

    /// Writes a `KIND_WRITE` (or `KIND_EXEC` for `admin_exec`) audit entry.
    pub(crate) fn audit_write(
        &self,
        user: &str,
        conv: &str,
        w: &Write,
        outcome: &str,
        out: Option<&Written>,
        detail: &str,
    ) {
        let mut e = Entry {
            user: user.to_owned(),
            kind: audit::KIND_WRITE.to_owned(),
            conversation: conv.to_owned(),
            tool: w.tool.clone(),
            members: w.members.clone(),
            outcome: outcome.to_owned(),
            detail: detail.to_owned(),
            version: out.map_or(0, |o| o.version),
            ..Entry::default()
        };
        if w.tool == crate::admin_exec::TOOL_ADMIN_EXEC {
            e.kind = audit::KIND_EXEC.to_owned();
            e.method.clone_from(&w.method);
            e.path = clip(&w.path, audit::MAX_AUDIT_PATH);
            e.query = clip(&w.query, audit::MAX_AUDIT_PATH);
            e.member.clone_from(&w.member);
            if let Some(o) = out {
                e.status = o.status;
                e.result = clip(&o.text, audit::MAX_AUDIT_RESULT);
            }
        }
        self.audit(e);
    }

    /// Looks up `id` in `user`'s conversations (or specifically `conv_id`).
    fn write_of(
        &self,
        user: &str,
        id: &str,
        conv_id: &str,
    ) -> Result<(String, Write), (u16, String)> {
        let mut chats = self.chats();
        let u = chats.users.entry(user.to_owned()).or_default();
        let conv = if !conv_id.is_empty() {
            u.get(conv_id)
                .ok_or_else(|| (404, format!("no conversation {conv_id}")))?
        } else {
            u.convs
                .iter()
                .find(|c| c.write.as_ref().is_some_and(|w| w.id == id))
                .ok_or_else(|| (404, format!("no conversation keeps the write {id}")))?
        };
        let Some(w) = &conv.write else {
            return Err((
                404,
                format!("the conversation does not keep the write {id}"),
            ));
        };
        if w.id != id {
            return Err((
                404,
                format!("the conversation does not keep the write {id}"),
            ));
        }
        if conv.busy {
            return Err((
                409,
                "the conversation is answering, and may prepare another write: wait for the answer, or stop it"
                    .to_owned(),
            ));
        }
        Ok((conv.id.clone(), w.clone()))
    }

    /// Handles `POST /api/writes/{id}/confirm` and `POST /api/writes/{id}/cancel`.
    pub(crate) fn writes(&self, ctx: &mut Context, user: &str, rest: &str) {
        let (id, action) = rest.split_once('/').unwrap_or((rest, ""));
        if *ctx.method() != akio_http::Method::Post || (action != "confirm" && action != "cancel") {
            return ctx.respond(pages::fail(405, "POST a write's confirm, or its cancel"));
        }
        let body = match pages::decode(ctx) {
            Ok(b) => b.0,
            Err(r) => return ctx.respond(r),
        };
        let conv_id = json::str_of(&body, "conversation").to_owned();
        let revision = match body.get("revision") {
            Some(Value::Number(n)) => n.parse::<u64>().unwrap_or(0),
            _ => 0,
        };
        let etag = json::str_of(&body, "etag").to_owned();
        let Some(d) = ctx.detach() else { return };
        let (me, user, id, is_cancel) = (
            self.clone(),
            user.to_owned(),
            id.to_owned(),
            action == "cancel",
        );
        self.run_tools(d, move |d| {
            let (status, json) = if is_cancel {
                me.cancel_write(&user, &id, &conv_id, revision)
            } else {
                me.confirm_write(&user, &id, &conv_id, revision, &etag)
            };
            d.respond(pages::json(status, json));
        });
    }

    /// Confirms a pending write, serialized by `write_mu` so it executes at most once.
    pub(crate) fn confirm_write(
        &self,
        user: &str,
        id: &str,
        conv_id: &str,
        revision: u64,
        etag: &str,
    ) -> (u16, String) {
        let s = self.settings();
        let level = self.level(user);
        if level < Level::Write {
            return (
                403,
                write_answer_json(
                    audit::REFUSED,
                    0,
                    &format!(
                        "{user}'s level is {}: only a user whose level is write confirms a write",
                        level.name()
                    ),
                    None,
                ),
            );
        }
        if revision == 0 {
            return (
                400,
                write_answer_json(
                    audit::REFUSED,
                    0,
                    "a confirm names the write's revision",
                    None,
                ),
            );
        }
        let _guard = self
            .0
            .write_mu
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (cid, w) = match self.write_of(user, id, conv_id) {
            Ok(x) => x,
            Err((st, msg)) => return (st, write_answer_json(audit::REFUSED, 0, &msg, None)),
        };
        let red = self.redactor(&s);
        let view = w.redacted(&red);
        if w.status != WRITE_PENDING {
            return (
                409,
                write_answer_json(
                    audit::REFUSED,
                    0,
                    &format!("the write was already {}: it is made once", w.status),
                    Some(&view),
                ),
            );
        }
        if revision != w.revision {
            return (
                409,
                write_answer_json(
                    audit::REFUSED,
                    0,
                    "the write changed since it was confirmed: review it again",
                    Some(&view),
                ),
            );
        }
        if !w.base_etag.is_empty() && etag.is_empty() {
            return (
                400,
                write_answer_json(
                    audit::REFUSED,
                    0,
                    "a confirm names the config's ETag it saw",
                    Some(&view),
                ),
            );
        }
        if !w.base_etag.is_empty() && etag != w.base_etag {
            return (
                409,
                write_answer_json(
                    audit::REFUSED,
                    0,
                    "the ETag is not the one this write was checked on: review it again",
                    Some(&view),
                ),
            );
        }
        if !w.base_etag.is_empty() && w.tool != TOOL_PROPOSAL_APPLY {
            match proposal::current(self) {
                Err(e) => return (502, write_answer_json(audit::FAILED, 0, &e, None)),
                Ok((_, cur_etag, cur_ver)) if cur_etag != w.base_etag => {
                    let msg = format!(
                        "the config changed since this write was checked (version {} is now {cur_ver}): nothing was saved; read it again and prepare the write again",
                        w.base_version
                    );
                    let settled = self.settle_write(user, &cid, &w, WRITE_EXPIRED, None, &msg);
                    self.audit_write(
                        user,
                        &cid,
                        &w,
                        audit::EXPIRED,
                        Some(&Written {
                            version: w.base_version,
                            ..Written::default()
                        }),
                        &msg,
                    );
                    let v = settled.as_ref().map(|x| x.redacted(&red));
                    return (412, write_answer_json(audit::EXPIRED, 0, &msg, v.as_ref()));
                }
                Ok(_) => {}
            }
        }
        let call = Call {
            a: self,
            args: akit_config::value::parse(&w.args).unwrap_or(Value::Object(Vec::new())),
            user,
            settings: &s,
            conv: &cid,
            expired: None,
            chat: None,
            on_proposal: None,
        };
        match execute(&call, &w) {
            Ok(out) => {
                let settled = self.settle_write(user, &cid, &w, WRITE_APPLIED, Some(&out), "");
                self.audit_write(user, &cid, &w, audit::APPLIED, Some(&out), "");
                (self.0.o.log)(format!(
                    "console: {user:?}: the write {} ({}) was confirmed: config version {}",
                    w.id, w.tool, out.version
                ));
                let v = settled.as_ref().map(|x| x.redacted(&red));
                (
                    200,
                    write_answer_json(audit::APPLIED, out.version, "", v.as_ref()),
                )
            }
            Err(ExecError::Stale(msg)) => {
                let settled = self.settle_write(user, &cid, &w, WRITE_EXPIRED, None, &msg);
                self.audit_write(
                    user,
                    &cid,
                    &w,
                    audit::EXPIRED,
                    Some(&Written {
                        version: w.base_version,
                        ..Written::default()
                    }),
                    &msg,
                );
                let v = settled.as_ref().map(|x| x.redacted(&red));
                (412, write_answer_json(audit::EXPIRED, 0, &msg, v.as_ref()))
            }
            Err(err) => {
                let msg = err.msg().to_owned();
                let failed = err.written();
                let settled =
                    self.settle_write(user, &cid, &w, WRITE_FAILED, failed.as_ref(), &msg);
                self.audit_write(user, &cid, &w, audit::FAILED, failed.as_ref(), &msg);
                (self.0.o.log)(format!(
                    "console: {user:?}: the write {} ({}) failed: {msg}",
                    w.id, w.tool
                ));
                let v = settled.as_ref().map(|x| x.redacted(&red));
                (422, write_answer_json(audit::FAILED, 0, &msg, v.as_ref()))
            }
        }
    }

    /// Cancels a pending write; nothing changes.
    pub(crate) fn cancel_write(
        &self,
        user: &str,
        id: &str,
        conv_id: &str,
        revision: u64,
    ) -> (u16, String) {
        let s = self.settings();
        let level = self.level(user);
        if level < Level::Write {
            return (
                403,
                write_answer_json(
                    audit::REFUSED,
                    0,
                    &format!(
                        "{user}'s level is {}: only a user whose level is write cancels a write",
                        level.name()
                    ),
                    None,
                ),
            );
        }
        let _guard = self
            .0
            .write_mu
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (cid, w) = match self.write_of(user, id, conv_id) {
            Ok(x) => x,
            Err((st, msg)) => return (st, write_answer_json(audit::REFUSED, 0, &msg, None)),
        };
        let red = self.redactor(&s);
        let view = w.redacted(&red);
        if w.status != WRITE_PENDING {
            return (
                409,
                write_answer_json(
                    audit::REFUSED,
                    0,
                    &format!("the write was already {}", w.status),
                    Some(&view),
                ),
            );
        }
        if revision != 0 && revision != w.revision {
            return (
                409,
                write_answer_json(
                    audit::REFUSED,
                    0,
                    "the write changed since it was shown: review it again",
                    Some(&view),
                ),
            );
        }
        let settled = self.settle_write(user, &cid, &w, WRITE_CANCELLED, None, "");
        self.audit_write(user, &cid, &w, audit::CANCELLED, None, "");
        let v = settled.as_ref().map(|x| x.redacted(&red));
        (200, write_answer_json(audit::CANCELLED, 0, "", v.as_ref()))
    }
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
    use akit_config::value::{Value, parse};

    use super::*;
    use crate::audit::Filter;
    use crate::conv::Conversation;
    use crate::{Api, Options};

    struct FakeWriteApi {
        version: Mutex<u64>,
        etag: Mutex<String>,
        config: Mutex<String>,
        saves: Mutex<Vec<String>>,
    }

    impl FakeWriteApi {
        fn new() -> Arc<FakeWriteApi> {
            Arc::new(FakeWriteApi {
                version: Mutex::new(1),
                etag: Mutex::new("\"v1\"".into()),
                config: Mutex::new(r#"{"listeners":[{"name":"http","address":":80"}],"routes":[{"name":"home","match":{"path":["/"]},"handler":{"module":"respond","params":{"body":"hi"}}}]}"#.into()),
                saves: Mutex::new(Vec::new()),
            })
        }
    }

    impl Api for FakeWriteApi {
        fn call(&self, method: &str, target: &str, _body: Vec<u8>) -> ApiAnswer {
            match (method, target) {
                ("GET", "/config") => {
                    let ver = *self.version.lock().unwrap();
                    let etag = self.etag.lock().unwrap().clone();
                    let cfg = self.config.lock().unwrap().clone();
                    ApiAnswer {
                        status: 200,
                        headers: vec![
                            ("etag".into(), etag),
                            (proposal::VERSION_HEADER.into(), ver.to_string()),
                        ],
                        body: cfg.into_bytes(),
                    }
                }
                ("POST", p) if p.starts_with("/config/validate") => ApiAnswer {
                    status: 200,
                    headers: Vec::new(),
                    body: br#"{"valid":true,"errors":[]}"#.to_vec(),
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
            if_match: &str,
            body: Vec<u8>,
            done: Box<dyn FnOnce(ApiAnswer) + Send>,
        ) {
            if method == "PUT" && target.starts_with("/config/text") {
                let cur_etag = self.etag.lock().unwrap().clone();
                if !if_match.is_empty() && if_match != cur_etag {
                    done(ApiAnswer {
                        status: 412,
                        headers: Vec::new(),
                        body: br#"{"error":"stale"}"#.to_vec(),
                    });
                    return;
                }
                if target.contains("dry_run=1") {
                    done(ApiAnswer {
                        status: 200,
                        headers: Vec::new(),
                        body: br#"{"ok":true}"#.to_vec(),
                    });
                    return;
                }
                let mut ver = self.version.lock().unwrap();
                *ver = ver.saturating_add(1);
                let new_ver = *ver;
                let new_etag = format!("\"v{new_ver}\"");
                *self.etag.lock().unwrap() = new_etag.clone();
                self.saves
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&body).into_owned());
                done(ApiAnswer {
                    status: 200,
                    headers: Vec::new(),
                    body: format!(
                        r#"{{"version":{new_ver},"etag":{},"warnings":[]}}"#,
                        quoted(&new_etag)
                    )
                    .into_bytes(),
                });
                return;
            }
            done(ApiAnswer {
                status: 404,
                headers: Vec::new(),
                body: br#"{"error":"not found"}"#.to_vec(),
            });
        }
    }

    fn assistant_for(api: Arc<FakeWriteApi>, level: Level) -> Assistant {
        let a = Assistant::new(Options {
            settings: Some(Settings {
                default_level: Some(level),
                users: vec![User {
                    username: "ada".into(),
                    level,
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
            cluster: None,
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
    fn config_write_confirm_replay_cancel_and_stale() {
        let api = FakeWriteApi::new();
        let a = assistant_for(Arc::clone(&api), Level::Write);
        let settings = a.settings();
        let args = parse(r#"{"summary":"add /health","ops":[{"op":"add","path":"/routes/-","value":{"name":"health","match":{"path":["/health"]},"handler":{"module":"respond","params":{"body":"ok"}}}}]}"#).unwrap();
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
        let w = prepare(TOOL_CONFIG_WRITE, &call).unwrap();
        assert_eq!(w.status, WRITE_PENDING);
        assert_eq!(w.base_version, 1);
        assert_eq!(w.base_etag, "\"v1\"");
        assert!(w.members.contains(&"routes".to_owned()));
        assert!(w.diff.contains_key("json"));

        // JSON round-trip.
        let rt = Write::from(&parse(&w.json()).unwrap()).unwrap();
        assert_eq!(rt.id, w.id);
        assert_eq!(rt.tool, TOOL_CONFIG_WRITE);
        assert_eq!(rt.members, w.members);

        // Stage and confirm: executes once and audits as KIND_WRITE / applied.
        a.stage_write("ada", "c1", w.clone()).unwrap();
        let (st, body) = a.confirm_write("ada", &w.id, "c1", w.revision, &w.base_etag);
        assert_eq!(st, 200, "{body}");
        let v = parse(&body).unwrap();
        assert_eq!(json::str_of(&v, "outcome"), audit::APPLIED);
        assert_eq!(v.get("version"), Some(&Value::Number("2".into())));
        assert_eq!(api.saves.lock().unwrap().len(), 1);

        // Replay confirm is refused with 409 (exactly once).
        let (st2, body2) = a.confirm_write("ada", &w.id, "c1", w.revision, &w.base_etag);
        assert_eq!(st2, 409, "{body2}");
        assert_eq!(api.saves.lock().unwrap().len(), 1);

        // Audit entry recorded KIND_WRITE.
        let (entries, _) = a.audit_entries(&Filter::default());
        assert!(
            entries.iter().any(|e| e.kind == audit::KIND_WRITE
                && e.tool == TOOL_CONFIG_WRITE
                && e.outcome == audit::APPLIED),
            "{entries:?}"
        );

        // Cancel flow.
        let w2 = prepare(TOOL_CONFIG_WRITE, &call).unwrap();
        a.stage_write("ada", "c1", w2.clone()).unwrap();
        let (st3, body3) = a.cancel_write("ada", &w2.id, "c1", w2.revision);
        assert_eq!(st3, 200, "{body3}");
        assert_eq!(
            json::str_of(&parse(&body3).unwrap(), "outcome"),
            audit::CANCELLED
        );
        assert_eq!(api.saves.lock().unwrap().len(), 1);

        // Stale config expires the write with 412.
        let w3 = prepare(TOOL_CONFIG_WRITE, &call).unwrap();
        a.stage_write("ada", "c1", w3.clone()).unwrap();
        *api.version.lock().unwrap() = 99;
        *api.etag.lock().unwrap() = "\"v99\"".into();
        let (st4, body4) = a.confirm_write("ada", &w3.id, "c1", w3.revision, &w3.base_etag);
        assert_eq!(st4, 412, "{body4}");
        assert_eq!(
            json::str_of(&parse(&body4).unwrap(), "outcome"),
            audit::EXPIRED
        );
        assert_eq!(api.saves.lock().unwrap().len(), 1);
    }

    #[test]
    fn write_confirm_refused_below_write_level_and_page_save_checks() {
        let api = FakeWriteApi::new();
        let a = assistant_for(Arc::clone(&api), Level::Apply);
        let (st, body) = a.confirm_write("ada", "w1", "c1", 1, "\"v1\"");
        assert_eq!(st, 403, "{body}");

        assert_eq!(
            crate::pagetools::check_page_save(r#"{"editable":{"members":["routes"]}}"#).unwrap(),
            r#"{"confirm":true}"#
        );
        assert!(crate::pagetools::check_page_save(r#"{"editable":{"members":[]}}"#).is_err());
        assert!(crate::pagetools::check_page_save("{}").is_err());
    }
}
