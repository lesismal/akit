//! What outside agents reach of the assistant (I166, fit's `assistant/external.go`): the MCP
//! server ([`crate::mcp`]) calls the tools of the registry through [`Assistant::call_tool`], and
//! reads the config, the schema and the versions through [`Assistant::read_resource`], each
//! redacted and bounded as for the model, and each in the audit log with its source. It runs
//! nothing of the panel's: no model is called, and `ask_user`, which needs the person, is not
//! served (nor I167's page tools, which need an open page).

use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use akit_config::assistant::Level;
use akit_config::value::Value;

use crate::audit::{self, Entry};
use crate::conv::{Conversation, new_id, now_ms};
use crate::json::Obj;
use crate::prompt::{clip, cut_text};
use crate::proposal::Proposal;
use crate::redact::HIDDEN;
use crate::registry::{Call, Kind, Tool};
use crate::{Assistant, NO_API};

/// The source of what the MCP server did.
pub const SOURCE_MCP: &str = "mcp";

/// An audit entry of an outside agent's: a tool it called, or a resource or a prompt it read.
pub const KIND_TOOL: &str = "tool";

/// An outside agent's call that succeeded; one that failed is the chat's reason `error`.
pub const OUTCOME_OK: &str = "ok";

/// A resource's text: a config past it is cut, and says so.
pub const MAX_RESOURCE_BYTES: usize = 1 << 20;

/// What a resource URI that names none is answered with.
pub const NO_RESOURCE: &str = "no such resource";

/// What a panic said, when it said it as text.
fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "it panicked".to_owned())
}

/// Whether `t` is served to outside agents: a tool that runs in akit, on the pool. `ask_user`
/// waits for the person in the panel, and the page tools act on a page that is open, neither of
/// which an outside agent has.
#[must_use]
pub fn served(t: &Tool) -> bool {
    t.kind == Kind::Pool && t.group != "page"
}

/// Who calls from outside: the console user, the level the call has (its token's, within the
/// user's), and where from.
#[derive(Debug, Clone, Default)]
pub struct External {
    /// The console user.
    pub user: String,
    /// The call's level.
    pub level: Level,
    /// Where from, as [`SOURCE_MCP`], and the name of the caller's token, for the audit log.
    pub source: String,
    /// See [`source`](External::source).
    pub token: String,
    /// The user's conversation the caller's proposals are kept in, empty for none yet; `title`
    /// names one made for it.
    pub conversation: String,
    /// See [`conversation`](External::conversation).
    pub title: String,
}

/// A tool's result as an outside caller gets it: its text, redacted and cut to its bound, and
/// whether it failed or was cut. A propose tool's names the proposal it added to, and the
/// conversation it is kept in, which may be a new one.
#[derive(Debug, Clone, Default)]
pub struct ExternalResult {
    /// The text.
    pub text: String,
    /// Whether it failed.
    pub error: bool,
    /// Whether it was cut.
    pub cut: bool,
    /// The proposal a step was added to.
    pub proposal: String,
    /// Its revision.
    pub revision: u64,
    /// The conversation the caller's proposals are kept in.
    pub conversation: String,
    /// The console's link (`#/cluster/...`) of the rollout plan or operation a cluster propose
    /// tool made (I169), where a person starts it.
    pub link: String,
}

/// A resource the assistant serves outside.
#[derive(Debug, Clone, Copy)]
pub struct Resource {
    /// See [`Resource`].
    pub uri: &'static str,
    /// See [`Resource`].
    pub name: &'static str,
    /// See [`Resource`].
    pub title: &'static str,
    /// See [`Resource`].
    pub description: &'static str,
    /// See [`Resource`].
    pub mime: &'static str,
}

/// The resources: the config, as written and as it runs, the status, the kept versions, and the
/// schema; `akit://`, as decision row 101 has it.
pub const RESOURCES: &[Resource] = &[
    Resource {
        uri: "akit://config/base",
        name: "config-base",
        title: "The base config",
        description: "akit's config as written and kept, JSON, with secrets redacted and the assistant's, the console's users and the Admin API's own settings left out.",
        mime: "application/json",
    },
    Resource {
        uri: "akit://config/effective",
        name: "config-effective",
        title: "The effective config",
        description: "The config akit runs: the base config with what providers added, redacted as the base one is.",
        mime: "application/json",
    },
    Resource {
        uri: "akit://status",
        name: "status",
        title: "What akit runs now",
        description: "The config version, the listeners bound, connections, upstreams in short, the roles running and the uptime.",
        mime: "application/json",
    },
    Resource {
        uri: "akit://versions",
        name: "versions",
        title: "The kept config versions",
        description: "The config versions akit keeps, and the current one.",
        mime: "application/json",
    },
    Resource {
        uri: "akit://schema",
        name: "schema",
        title: "The config's schema, top level",
        description: "The config's top-level members from its schema: what each is, its type and default. akit://schema/{path} describes one.",
        mime: "application/json",
    },
];

/// A family of resources by a URI template.
#[derive(Debug, Clone, Copy)]
pub struct Template {
    /// See [`Template`].
    pub uri_template: &'static str,
    /// See [`Template`].
    pub name: &'static str,
    /// See [`Template`].
    pub title: &'static str,
    /// See [`Template`].
    pub description: &'static str,
    /// See [`Template`].
    pub mime: &'static str,
}

/// The families of resources.
pub const TEMPLATES: &[Template] = &[
    Template {
        uri_template: "akit://schema/{path}",
        name: "schema-member",
        title: "A member of the config's schema",
        description: "A member of the config, by its dotted path (as routes.handle or admin.console): what it is, its type, values, default and members.",
        mime: "application/json",
    },
    Template {
        uri_template: "akit://versions/{n}",
        name: "version",
        title: "A kept config version",
        description: "The config kept as version n, JSON, redacted as the base config is.",
        mime: "application/json",
    },
];

/// Why a resource is not read: it names none, or it failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// The URI names no resource; why, when the API said.
    NoResource(String),
    /// Reading it failed.
    Failed(String),
}

impl Assistant {
    /// The tools an outside caller of `level` may call under the settings in use, in the
    /// registry's order.
    #[must_use]
    pub fn external_tools(&self, level: Level) -> Vec<Tool> {
        self.registry()
            .for_level(level, &self.settings())
            .into_iter()
            .filter(served)
            .collect()
    }

    /// Runs the tool `name` for `x` with `args`, a JSON object, on the caller's thread, which is
    /// to be the tools' pool: it reads the Admin API in process, and a propose tool checks the
    /// config. The level is checked against the settings in use now; a propose tool keeps its step
    /// in `x`'s conversation, made when there is none. `expired`, once set, keeps a propose tool
    /// from adding its step.
    #[must_use]
    pub fn call_tool(
        &self,
        x: &External,
        name: &str,
        args: &str,
        expired: Option<&AtomicBool>,
    ) -> ExternalResult {
        let s = self.settings();
        let red = self.redactor(&s);
        let mut res = ExternalResult {
            conversation: x.conversation.clone(),
            ..ExternalResult::default()
        };
        let prop: Mutex<Option<(audit::Prop, String, u64)>> = Mutex::new(None);
        let r = (|| {
            let t = self
                .registry()
                .get(name)
                .filter(|t| served(t))
                .cloned()
                .ok_or_else(|| format!("there is no tool {name}"))?;
            if let Err(why) = t.allowed(x.level, &s) {
                return Err(format!(
                    "not run: the token's level is {}, and the tool {why}",
                    x.level.name()
                ));
            }
            let args = if args.trim().is_empty() || args.trim() == "null" {
                Value::Object(Vec::new())
            } else {
                match akit_config::value::parse(args) {
                    Ok(v @ Value::Object(_)) => v,
                    _ => return Err("the arguments are not a JSON object".to_owned()),
                }
            };
            let mut conv = String::new();
            // A cluster propose tool plans on the manager, not a step of a proposal: it needs no
            // conversation (I169).
            if t.level == Level::Propose && !crate::cluster::is_propose(name) {
                conv = self.ensure_conversation(&x.user, &x.conversation, &x.title)?;
                res.conversation.clone_from(&conv);
            }
            let hook = |p: &Proposal, changed: &[String]| {
                if let Ok(mut g) = prop.lock() {
                    *g = Some((audit::Prop::of(p, changed), p.id.clone(), p.revision));
                }
            };
            let call = Call {
                a: self,
                args,
                user: &x.user,
                settings: &s,
                conv: &conv,
                expired,
                chat: None,
                on_proposal: Some(&hook),
            };
            // A tool that panics fails its call, and leaves the pool's thread as it was.
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::cluster::run(&t, &call)
            }))
            .unwrap_or_else(|p| Err(format!("the tool failed: {}", panic_text(&*p))))?;
            if crate::cluster::is_propose(name) {
                res.link = crate::cluster::link_of(&out);
            }
            let mut limit = s.limits.tool_result_bytes();
            if t.max_bytes > 0 && t.max_bytes < limit {
                limit = t.max_bytes;
            }
            Ok(cut_text(
                &red.text(&out),
                usize::try_from(limit).unwrap_or(usize::MAX),
            ))
        })();
        let prop = prop.into_inner().ok().flatten();
        match r {
            Ok((text, cut)) => {
                res.text = text;
                res.cut = cut;
            }
            Err(e) => {
                res.text = red.text(&format!("error: {e}"));
                res.error = true;
            }
        }
        let mut e = Entry {
            user: x.user.clone(),
            source: x.source.clone(),
            token: x.token.clone(),
            kind: KIND_TOOL.to_owned(),
            calls: vec![audit::Call {
                tool: name.to_owned(),
                args: clip(&red.text(args), audit::MAX_ARGS),
                error: res.error,
            }],
            outcome: OUTCOME_OK.to_owned(),
            ..Entry::default()
        };
        if let Some((p, id, rev)) = prop {
            e.proposal = Some(p);
            e.conversation.clone_from(&res.conversation);
            res.proposal = id;
            res.revision = rev;
        }
        if res.error {
            crate::chat::REASON_ERROR.clone_into(&mut e.outcome);
            e.detail.clone_from(&res.text);
        }
        self.audit(e);
        res
    }

    /// `user`'s conversation `id`, made with `title` when there is none (it was never made, or
    /// was dropped past the bounds or deleted since); refused while it answers in the panel. It
    /// is kept as the most recent, so that the bounds drop others first.
    ///
    /// # Errors
    ///
    /// The conversation answers in the panel now.
    pub fn ensure_conversation(&self, user: &str, id: &str, title: &str) -> Result<String, String> {
        let now = now_ms();
        let max = usize::try_from(self.settings().limits.conversations()).unwrap_or(usize::MAX);
        let conv = {
            let mut chats = self.chats();
            let u = self.user_chats(&mut chats, user);
            let found = u.convs.iter().position(|c| !id.is_empty() && c.id == id);
            let id = match found {
                Some(i) => {
                    let mut c = u.convs.remove(i);
                    if c.busy {
                        u.convs.insert(i, c);
                        return Err(
                            "the conversation the proposals are kept in is answering in \
                                    the console's panel: try again once it is done"
                                .to_owned(),
                        );
                    }
                    c.updated = now;
                    let id = c.id.clone();
                    u.convs.push(c);
                    id
                }
                None => {
                    let title = if title.is_empty() { "MCP" } else { title };
                    let c = Conversation {
                        id: new_id(),
                        title: clip(title, 120),
                        created: now,
                        updated: now,
                        ..Conversation::default()
                    };
                    let id = c.id.clone();
                    u.convs.push(c);
                    id
                }
            };
            u.bound(max);
            id
        };
        self.save_chats(user);
        Ok(conv)
    }

    /// Adds to the audit log what an outside caller read that is not a tool: a resource or a
    /// prompt (`what`), named `arg`; `failed`, when not empty, why it failed.
    pub fn audit_read(&self, x: &External, what: &str, arg: &str, failed: &str) {
        let mut e = Entry {
            user: x.user.clone(),
            source: x.source.clone(),
            token: x.token.clone(),
            kind: KIND_TOOL.to_owned(),
            calls: vec![audit::Call {
                tool: what.to_owned(),
                args: clip(arg, audit::MAX_ARGS),
                error: !failed.is_empty(),
            }],
            outcome: OUTCOME_OK.to_owned(),
            ..Entry::default()
        };
        if !failed.is_empty() {
            crate::chat::REASON_ERROR.clone_into(&mut e.outcome);
            failed.clone_into(&mut e.detail);
        }
        self.audit(e);
    }

    /// The resource `uri` for `x`, redacted and cut to [`MAX_RESOURCE_BYTES`], and its media
    /// type. It reads the Admin API in process: on the tools' pool. Every read is in the audit
    /// log.
    ///
    /// # Errors
    ///
    /// `uri` names none, or reading it failed.
    pub fn read_resource(
        &self,
        x: &External,
        uri: &str,
    ) -> Result<(String, &'static str), ReadError> {
        let r = self.read_resource_of(x, uri);
        let failed = match &r {
            Ok(_) => String::new(),
            Err(ReadError::NoResource(m) | ReadError::Failed(m)) if !m.is_empty() => m.clone(),
            Err(_) => NO_RESOURCE.to_owned(),
        };
        self.audit_read(x, "resources/read", uri, &failed);
        r
    }

    fn read_resource_of(
        &self,
        x: &External,
        uri: &str,
    ) -> Result<(String, &'static str), ReadError> {
        if x.level < Level::Read {
            return Err(ReadError::Failed(format!(
                "the token's level is {}: it reads nothing",
                x.level.name()
            )));
        }
        let s = self.settings();
        let red = self.redactor(&s);
        let run = |tool: &str, args: &str| -> Result<String, String> {
            let t = self
                .registry()
                .get(tool)
                .ok_or_else(|| format!("no tool {tool}"))?;
            let call = Call {
                a: self,
                args: akit_config::value::parse(args).unwrap_or(Value::Object(Vec::new())),
                user: &x.user,
                settings: &s,
                conv: "",
                expired: None,
                chat: None,
                on_proposal: None,
            };
            t.run.map_or_else(|| Err(NO_API.to_owned()), |f| f(&call))
        };
        let none = || ReadError::NoResource(String::new());
        let text = match uri {
            "akit://config/base" => run("config_get", r#"{"source": "base"}"#),
            "akit://config/effective" => run("config_get", r#"{"source": "effective"}"#),
            "akit://status" => run("status_get", "{}"),
            "akit://versions" => run("versions_diff", "{}"),
            "akit://schema" => run("schema_describe", "{}"),
            _ => {
                if let Some(path) = uri.strip_prefix("akit://schema/") {
                    if path.is_empty() || path.contains(['/', '?', '#']) {
                        return Err(none());
                    }
                    run("schema_describe", &Obj::new().str("path", path).end())
                } else if let Some(n) = uri.strip_prefix("akit://versions/") {
                    let n: u64 = n.parse().ok().filter(|n| *n > 0).ok_or_else(none)?;
                    self.version_text(&red, n)
                } else {
                    return Err(none());
                }
            }
        };
        let text = text.map_err(|e| {
            let e = red.text(&e);
            if e.contains("answered 404") || e.contains("no member") || e.contains("not a member") {
                ReadError::NoResource(e)
            } else {
                ReadError::Failed(e)
            }
        })?;
        Ok((
            cut_text(&red.text(&text), MAX_RESOURCE_BYTES).0,
            "application/json",
        ))
    }

    /// The config kept as version `n`, redacted.
    fn version_text(&self, red: &crate::redact::Redactor, n: u64) -> Result<String, String> {
        let data = self.api_json("GET", &format!("/versions/{n}"), Vec::new())?;
        red.json_text(&data, HIDDEN)
            .ok_or_else(|| "the version is not JSON".to_owned())
    }
}
