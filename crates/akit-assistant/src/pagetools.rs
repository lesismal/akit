//! The page tools (I167, fit's I154, `assistant/pagetools.go`): `page_get`, `page_edit` and
//! `page_revert` run in the open page, not in akit. The chat sends a call to the panel over its
//! stream as the event `page_call`, the panel hands it to the page, and the page's answer comes
//! back with `POST /api/chat/page` as the call's result, redacted, bounded and audited as any
//! other; the chat waits for it within its bound, and no longer than the browser stays. A
//! `page_edit` call is checked in akit first, on the tools' pool. A page tool is offered only
//! while the page context declares an editor (`editable`), and never over MCP, which has no open
//! page. Nothing a page tool does submits or saves: the draft waits for the person's Save and
//! apply on the page.

use std::time::Duration;

use akit_config::assistant::Level;
use akit_config::value::{Value, parse};

use crate::json::quoted;
use crate::redact::{secret_name, secret_path};
use crate::registry::{Kind, Tool};
use crate::tree::{OP_ADD, OP_REMOVE, OP_REPLACE, parse_pointer, pointer_of};

/// The page tools' names.
pub const PAGE_GET: &str = "page_get";
/// See [`PAGE_GET`].
pub const PAGE_EDIT: &str = "page_edit";
/// See [`PAGE_GET`].
pub const PAGE_REVERT: &str = "page_revert";

/// The page tools' group.
pub const GROUP_PAGE: &str = "page";

/// A `page_edit` call's arguments: a draft over it is refused, and the model told so.
pub const MAX_DRAFT_BYTES: usize = 256 << 10;

/// The members a page declares it edits.
const MAX_EDITABLE_MEMBERS: usize = 64;

/// The wait for the page's answer to a page tool's call.
pub const PAGE_TIMEOUT: Duration = Duration::from_secs(30);

/// The event a page tool's call is sent to the panel as.
pub const EVENT_PAGE_CALL: &str = "page_call";

/// What a page declares it edits, as the page context's `editable` carries it: the top-level
/// members of the config its form and text tabs hold, and the text formats it has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Editable {
    /// The members, never `admin`.
    pub members: Vec<String>,
    /// The formats of its text tabs; any when empty.
    pub formats: Vec<String>,
}

/// What the page context `page` (JSON, as the chat keeps it) edits, or `None` when it edits
/// nothing.
#[must_use]
pub fn editable_of(page: &str) -> Option<Editable> {
    if page.is_empty() {
        return None;
    }
    let v = parse(page).ok()?;
    let e = v.get("editable")?;
    let strings = |k: &str| -> Vec<String> {
        match e.get(k) {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|x| match x {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    };
    if !matches!(e, Value::Object(_)) {
        return None;
    }
    let mut members: Vec<String> = Vec::new();
    for m in strings("members") {
        if !m.is_empty()
            && m != "admin"
            && !members.contains(&m)
            && members.len() < MAX_EDITABLE_MEMBERS
        {
            members.push(m);
        }
    }
    if members.is_empty() {
        return None;
    }
    Some(Editable {
        members,
        formats: strings("formats"),
    })
}

/// `tools` without the page tools when the page `page` edits nothing.
#[must_use]
pub fn with_page(mut tools: Vec<Tool>, page: &str) -> Vec<Tool> {
    if editable_of(page).is_none() {
        tools.retain(|t| t.kind != Kind::Page);
    }
    tools
}

/// The page tools, as the registry holds them.
#[must_use]
pub fn tools() -> Vec<Tool> {
    const NONE: &str = r#"{"type":"object","properties":{}}"#;
    const EDIT: &str = r#"{"type":"object","properties":{"summary":{"type":"string","description":"what the draft does, in a few words, shown on the page"},"members":{"type":"object","description":"top-level members the page edits, set to these values; null removes one"},"ops":{"type":"array","items":{"type":"object","properties":{"op":{"type":"string","enum":["add","replace","remove"]},"path":{"type":"string","description":"a JSON pointer, as /routes/0/handle or /upstreams/-"},"value":{"description":"the value of an add or a replace"}},"required":["op","path"]}},"text":{"type":"string","description":"the page's members as config text, written into its tab of format"},"format":{"type":"string","enum":["conf","yaml","json"]}},"required":["summary"]}"#;
    let tool = |name, level, description, parameters| Tool {
        name,
        group: GROUP_PAGE,
        level,
        description,
        parameters,
        max_bytes: 0,
        kind: Kind::Page,
        enabled: None,
        run: None,
    };
    vec![
        tool(
            PAGE_GET,
            Level::Read,
            "Read what the open page holds now: the members of the config it edits as its draft has them, unsaved edits and your drafts included, the tab shown, a text that does not parse, and the last save's problems. Secrets are redacted.",
            NONE,
        ),
        tool(
            PAGE_EDIT,
            Level::Edit,
            concat!(
                "Draft a change into the open page, for the members it edits (page_context's editable.members) only: top-level members set whole (members; null removes one), operations at JSON pointers into its form (ops: add, replace or remove; /routes/- appends), or the page's part of the config as text in one of its tabs (text, with format conf, yaml or json). Copy [redacted] values back where they were; a secret, admin or a member the page does not edit cannot be drafted: propose that instead when you may.",
                " It changes only what the open page holds, as an unsaved draft marked as yours: it never submits or saves, and the config, its version and its ETag stay as they are until the person clicks Save and apply on the page."
            ),
            EDIT,
        ),
        tool(
            PAGE_REVERT,
            Level::Edit,
            concat!(
                "Remove your drafts from the open page, as the person asks: the page returns to what it held before your first draft. Refused when the person has edited the page since; they then revert or discard on the page.",
                " It changes only what the open page holds, as an unsaved draft marked as yours: it never submits or saves, and the config, its version and its ETag stay as they are until the person clicks Save and apply on the page."
            ),
            NONE,
        ),
    ]
}

fn bad_args(why: &str) -> String {
    format!("the arguments are not what the tool takes: {why}")
}

fn str_arg(v: &Value, k: &str) -> Result<String, String> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(bad_args(&format!("{k} is not a string"))),
    }
}

/// Checks a `page_edit` call, `args` its arguments, of a user of `level` on the page `page`
/// before the page gets it: what it changes is on the page and not in admin, it writes no secret,
/// and its text parses. The page checks it again against its draft, puts back the redacted values
/// it copies, and runs its own check of the text. The arguments the page gets.
///
/// # Errors
///
/// Why the draft is refused.
pub fn check_page_edit(args: &str, level: Level, page: &str) -> Result<String, String> {
    let v = if args.trim().is_empty() {
        Value::Object(Vec::new())
    } else {
        match parse(args) {
            Ok(v @ Value::Object(_)) => v,
            _ => return Err(bad_args("not a JSON object")),
        }
    };
    let summary = str_arg(&v, "summary")?;
    let text = str_arg(&v, "text")?;
    let format = str_arg(&v, "format")?;
    let members = v.get("members").filter(|m| **m != Value::Null);
    let ops = match v.get("ops") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Err(bad_args("ops is not a list")),
    };
    let Some(ed) = editable_of(page) else {
        return Err(format!(
            "no open page edits the config: {}",
            elsewhere(level)
        ));
    };
    if summary.trim().is_empty() {
        return Err("say in summary what the draft does".to_owned());
    }
    let has_text = !text.is_empty();
    let has_edits = members.is_some() || !ops.is_empty();
    if has_text == has_edits {
        return Err("give either members and ops, or text with its format".to_owned());
    }
    if has_text {
        check_draft_text(&ed, level, &text, &format)?;
        return Ok(args.to_owned());
    }
    if let Some(m) = members {
        let Value::Object(ms) = m else {
            return Err("members is not a JSON object".to_owned());
        };
        for (k, val) in ms {
            on_page(&ed, level, k)?;
            guard_draft(std::slice::from_ref(k), val, secret_name(k))?;
        }
    }
    for (n, op) in ops.iter().enumerate() {
        let Value::Object(_) = op else {
            return Err(bad_args(&format!("ops[{n}] is not an object")));
        };
        let name = str_arg(op, "op")?;
        let path = str_arg(op, "path")?;
        let tokens = parse_pointer(&path).map_err(|e| format!("ops[{n}]: {e}"))?;
        if tokens.is_empty() {
            return Err(format!(
                "ops[{n}]: the path names the whole config; set top-level members with members"
            ));
        }
        if name != OP_ADD && name != OP_REPLACE && name != OP_REMOVE {
            return Err(format!(
                "ops[{n}]: op is add, replace or remove, not {}",
                quoted(&name)
            ));
        }
        if let Some(first) = tokens.first() {
            on_page(&ed, level, first).map_err(|e| format!("ops[{n}]: {e}"))?;
        }
        if tokens.iter().any(|t| secret_name(t)) || secret_path(&tokens) {
            return Err(format!(
                "ops[{n}]: {path} is a secret field, which the assistant never writes: the person sets it on the page"
            ));
        }
        if name == OP_REMOVE {
            continue;
        }
        let Some(val) = op.get("value") else {
            return Err(format!("ops[{n}]: {name} needs a value"));
        };
        guard_draft(&tokens, val, false).map_err(|e| format!("ops[{n}]: {e}"))?;
    }
    Ok(args.to_owned())
}

/// Checks a draft written as text: it parses in its format, sets only members the page edits,
/// and writes no secret.
fn check_draft_text(ed: &Editable, level: Level, text: &str, format: &str) -> Result<(), String> {
    let f = match format {
        "conf" => akit_config::Format::Conf,
        "yaml" => akit_config::Format::Yaml,
        "json" => akit_config::Format::Json,
        _ => {
            return Err(format!(
                "format is conf, yaml or json, not {}",
                quoted(format)
            ));
        }
    };
    if !ed.formats.is_empty() && !ed.formats.iter().any(|x| x == format) {
        return Err(format!(
            "the page has no {format} tab: it has {}",
            ed.formats.join(", ")
        ));
    }
    let json = akit_config::adapt::document(&[akit_config::Source {
        name: None,
        format: f,
        src: text,
    }])
    .map_err(|errs| {
        let mut b = format!("the text does not parse as {format}:");
        for e in errs.as_slice() {
            b.push_str("\n- ");
            if e.line > 0 {
                b.push_str(&format!("line {}, column {}: ", e.line, e.col));
            }
            b.push_str(&e.msg);
        }
        b
    })?
    .write(akit_config::adapt::Target::Json)
    .map_err(|e| format!("the text does not parse as {format}: {e}"))?;
    let Ok(Value::Object(ms)) = parse(&json) else {
        return Err(format!(
            "the text does not parse as {format} into the config's members"
        ));
    };
    for (k, val) in &ms {
        on_page(ed, level, k)?;
        guard_draft(std::slice::from_ref(k), val, secret_name(k))?;
    }
    Ok(())
}

/// Refuses a member the page does not edit, and admin.
fn on_page(ed: &Editable, level: Level, member: &str) -> Result<(), String> {
    crate::proposal::forbidden(&[member])?;
    if !ed.members.iter().any(|m| m == member) {
        return Err(format!(
            "the open page edits {}, not {member}: {}",
            ed.members.join(", "),
            elsewhere(level)
        ));
    }
    Ok(())
}

/// What becomes of a change no open page can hold, at `level`.
#[must_use]
pub fn elsewhere(level: Level) -> &'static str {
    if level >= Level::Propose {
        "a change no open page can hold is proposed instead, with config_propose"
    } else {
        "describe the change, and the page that edits it, for the person to make there"
    }
}

/// Refuses a value at `tokens` that writes a secret: a string under a secret-named member must be
/// a redacted value `page_get` showed, which the page puts back as it holds it.
pub(crate) fn guard_draft(tokens: &[String], v: &Value, secret: bool) -> Result<(), String> {
    match v {
        Value::Object(ms) => {
            for (k, x) in ms {
                let mut sub = tokens.to_vec();
                sub.push(k.clone());
                let s = secret || secret_path(&sub);
                guard_draft(&sub, x, s)?;
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                let mut sub = tokens.to_vec();
                sub.push(i.to_string());
                guard_draft(&sub, x, secret)?;
            }
        }
        Value::String(s) => {
            if secret && !crate::proposal::is_redacted(s) {
                return Err(format!(
                    "{} holds a secret, which the assistant never writes: copy it as page_get shows it ([redacted]) or leave it out, and the person sets it on the page",
                    pointer_of(tokens)
                ));
            }
        }
        Value::Null => {}
        _ => {
            if secret {
                return Err(format!(
                    "{} holds a secret, which the assistant never writes: the person sets it on the page",
                    pointer_of(tokens)
                ));
            }
        }
    }
    Ok(())
}

/// What the system prompt says of the page tools while `page_edit` is offered.
const PAGE_PROMPT: &str = "\n\nPage drafts: the page the person is on edits the members of the config that page_context's editable.members lists, in its form and in its .conf, .yaml and .json tabs. When the person asks for a change those members hold, draft it there with page_edit: members set whole, ops at JSON pointers, or the page's part as text in one tab. The page writes it into its form or editor as an unsaved draft marked as yours; you never submit or save it, and nothing changes in akit until the person reviews it and clicks Save and apply on the page. Read the page first with page_get, change only what was asked, copy [redacted] values back where they were, and then say in a few words what you drafted and that it waits for the person's Save and apply. page_revert removes your drafts when the person asks. A change the page cannot hold (another member, a secret, admin, or a role's own settings) is not drafted: ";

/// What it says while only `page_get` is.
const PAGE_GET_PROMPT: &str = "\n\npage_get reads what the open page holds now, the person's unsaved edits included. You cannot draft on the page: describe a change, or show its config text, for the person to make there.";

/// Writes what the system prompt says of the page tools offered: `get` and `edit` say which, for
/// a person of `level`.
pub fn write_prompt(b: &mut String, level: Level, get: bool, edit: bool) {
    if edit {
        b.push_str(PAGE_PROMPT);
        b.push_str(if level >= Level::Propose {
            "propose it with the propose tools instead."
        } else {
            "describe it, and the page that edits it, for the person to make there."
        });
    } else if get {
        b.push_str(PAGE_GET_PROMPT);
    }
}

#[cfg(test)]
mod tests;
