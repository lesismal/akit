//! The media propose tools (I168, fit's `assistant/proposals_media.go`). Each adds a step to the
//! conversation's one pending proposal, as the config's propose tools do; none changes anything.
//! Their steps are actions, not config: they go with a config change of any kind, as cache purges
//! do, and are applied after it, in the order they were proposed, through the Admin API's media
//! endpoints, as the person who applies them; then the purges.

use akio_crypto::hash::Sha256;
use akit_config::assistant::{Assistant as Settings, Level};
use akit_config::value::Value;

use super::{PolicyView, SINGLE_SECRET, SessionView, check_item, library_path, path_escape};
use crate::Assistant;
use crate::json::{self, Obj, compact};
use crate::registry::{Call, Kind, Tool};

/// The tools.
pub const SCAN_PROPOSE: &str = "media_scan_propose";
/// See [`SCAN_PROPOSE`].
pub const SESSION_END_PROPOSE: &str = "media_session_end_propose";
/// See [`SCAN_PROPOSE`].
pub const KEY_ROTATE_PROPOSE: &str = "media_key_rotate_propose";
/// See [`SCAN_PROPOSE`].
pub const FILE_PROPOSE: &str = "media_file_propose";

/// The operations of a proposal's media steps.
const SCAN: &str = "scan";
const END_SESSIONS: &str = "end_sessions";
const ROTATE: &str = "rotate";
const RENAME: &str = "rename";
const MOVE: &str = "move";
const DELETE: &str = "delete";
const SIDECAR: &str = "sidecar";

/// The sessions one step ends.
const MAX_SESSION_REFS: usize = 100;
/// A rename's new name and a move's directory.
const MAX_FILE_NAME: usize = 1024;
/// A sidecar's diff.
const MAX_DIFF_BYTES: usize = 256 << 10;

/// What uses a library's item, as `GET /media/library/{name}/usage` answers it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ItemUsage {
    pub(crate) channels: Vec<String>,
    pub(crate) playing: Vec<String>,
    pub(crate) sessions: u64,
    pub(crate) counted: bool,
    pub(crate) in_use: bool,
}

impl ItemUsage {
    fn from(v: &Value) -> ItemUsage {
        let list = |k: &str| match v.get(k) {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|x| match x {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        ItemUsage {
            channels: list("channels"),
            playing: list("playing"),
            sessions: super::uint_of(v, "sessions"),
            counted: super::bool_of(v, "sessions_counted"),
            in_use: super::bool_of(v, "in_use"),
        }
    }

    fn json(&self) -> String {
        Obj::new()
            .raw("channels", &json::strings(&self.channels))
            .raw("playing", &json::strings(&self.playing))
            .num("sessions", self.sessions)
            .bool("sessions_counted", self.counted)
            .bool("in_use", self.in_use)
            .end()
    }
}

/// A media step of a proposal, checked on what runs now: what it does, and, for a change of
/// files, what uses the item, which the person sees before applying.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MediaAction {
    /// The proposal's step it is, from 1.
    pub(crate) step: usize,
    pub(crate) tool: &'static str,
    pub(crate) op: &'static str,
    pub(crate) library: String,
    pub(crate) item: String,
    pub(crate) name: String,
    pub(crate) dir: String,
    /// The sidecar a sidecar step writes, compact, and its change from the one the item has, or
    /// from the draft of its files' names.
    pub(crate) sidecar: String,
    pub(crate) diff: String,
    pub(crate) policy: String,
    pub(crate) key: String,
    pub(crate) all: bool,
    /// The sessions an `end_sessions` step ends, playing now.
    pub(crate) sessions: Vec<SessionView>,
    /// What uses a file step's item now, and the warning that says it.
    pub(crate) usage: Option<ItemUsage>,
    pub(crate) warning: String,
    /// The sidecar's time the change is made from, empty when the item has none.
    pub(crate) modified: String,
    /// A BitTorrent step's (I158): the torrents a pause or a resume names, or the one an add
    /// names by its magnet link; the magnet link or URL an add gives, and its options.
    pub(crate) torrents: Vec<crate::bt::propose::BtRef>,
    pub(crate) magnet: String,
    pub(crate) url: String,
    pub(crate) category: String,
    pub(crate) paused: bool,
    pub(crate) sequential: bool,
    /// A WebDAV step's (I227): the share whose locks it removes, and the locks.
    pub(crate) root: String,
    pub(crate) locks: Vec<crate::webdav::LockRef>,
}

impl MediaAction {
    /// As fit writes it, each session's subject as `subject` makes it.
    pub(crate) fn json(&self, subject: &dyn Fn(&str) -> String) -> String {
        let mut o = Obj::new()
            .num("step", self.step)
            .str("tool", self.tool)
            .str("op", self.op)
            .str_omit("library", &self.library)
            .str_omit("item", &self.item)
            .str_omit("name", &self.name)
            .str_omit("dir", &self.dir);
        if !self.sidecar.is_empty() {
            o = o.raw("sidecar", &self.sidecar);
        }
        o = o
            .str_omit("diff", &self.diff)
            .str_omit("policy", &self.policy)
            .str_omit("key", &self.key);
        if self.all {
            o = o.bool("all", true);
        }
        if !self.sessions.is_empty() {
            let ss: Vec<String> = self
                .sessions
                .iter()
                .map(|s| compact(&s.value(&subject(&s.subject))))
                .collect();
            o = o.raw("sessions", &format!("[{}]", ss.join(",")));
        }
        if let Some(u) = &self.usage {
            o = o.raw("usage", &u.json());
        }
        o = o.str_omit("warning", &self.warning);
        if !self.torrents.is_empty() {
            let ts: Vec<String> = self.torrents.iter().map(|t| t.json()).collect();
            o = o.raw("torrents", &format!("[{}]", ts.join(",")));
        }
        o = o
            .str_omit("magnet", &self.magnet)
            .str_omit("url", &self.url)
            .str_omit("category", &self.category);
        if self.paused {
            o = o.bool("paused", true);
        }
        if self.sequential {
            o = o.bool("sequential", true);
        }
        o = o.str_omit("root", &self.root);
        if !self.locks.is_empty() {
            let ls: Vec<String> = self
                .locks
                .iter()
                .map(crate::webdav::LockRef::json)
                .collect();
            o = o.raw("locks", &format!("[{}]", ls.join(",")));
        }
        o.end()
    }
}

/// The media steps as JSON, the subjects as `subject` makes them.
pub(crate) fn list_json(media: &[MediaAction], subject: &dyn Fn(&str) -> String) -> String {
    let items: Vec<String> = media.iter().map(|m| m.json(subject)).collect();
    format!("[{}]", items.join(","))
}

/// Whether `name` is a media propose tool.
pub(crate) fn is_media_tool(name: &str) -> bool {
    matches!(
        name,
        SCAN_PROPOSE | SESSION_END_PROPOSE | KEY_ROTATE_PROPOSE | FILE_PROPOSE
    )
}

/// The media propose tools.
#[must_use]
pub fn tools() -> Vec<Tool> {
    let t = |name, description, parameters, run| Tool {
        name,
        group: "media",
        level: Level::Propose,
        description,
        parameters,
        max_bytes: 0,
        kind: Kind::Pool,
        enabled: None,
        run: Some(run),
    };
    vec![
        t(
            SCAN_PROPOSE,
            concat!(
                "Propose scanning a media library again at once, as after files were added or fixed outside akit.",
                " The step joins the conversation's one pending proposal, with any config change, and runs after it when the person applies the proposal, in the panel, after a second confirm. You cannot apply it."
            ),
            r#"{"type":"object","properties":{"summary":{"type":"string","description":"what this step does, in one short sentence the person reads before applying"},"library":{"type":"string"}},"required":["summary","library"]}"#,
            run_scan,
        ),
        t(
            SESSION_END_PROPOSE,
            concat!(
                "Propose ending playback sessions of a media_auth policy, as playback_sessions lists them: each by its subject, as shown, and its ID. A session ended stops being served at once; its viewer needs a new URL.",
                " The step joins the conversation's one pending proposal, with any config change, and runs after it when the person applies the proposal, in the panel, after a second confirm. You cannot apply it."
            ),
            r#"{"type":"object","properties":{"summary":{"type":"string","description":"what this step does, in one short sentence the person reads before applying"},"policy":{"type":"string"},"sessions":{"type":"array","items":{"type":"object","properties":{"subject":{"type":"string"},"id":{"type":"string"}},"required":["subject","id"]},"minItems":1,"maxItems":100}},"required":["summary","policy","sessions"]}"#,
            run_sessions,
        ),
        t(
            KEY_ROTATE_PROPOSE,
            concat!(
                "Propose rotating a media_auth policy's signing key, written anew to its secret_file and used at once: one key of the keyring by name, all of them, or, with neither, the policy's single secret. Every URL and grant signed with an old key is refused from then on. Only a key kept in a file rotates; playback_sessions lists them. The new secret is never shown.",
                " The step joins the conversation's one pending proposal, with any config change, and runs after it when the person applies the proposal, in the panel, after a second confirm. You cannot apply it."
            ),
            r#"{"type":"object","properties":{"summary":{"type":"string","description":"what this step does, in one short sentence the person reads before applying"},"policy":{"type":"string"},"key":{"type":"string","description":"a key of the keyring by name; left out for the single secret, or with all"},"all":{"type":"boolean"}},"required":["summary","policy"]}"#,
            run_rotate,
        ),
        t(
            FILE_PROPOSE,
            concat!(
                "Propose a change of a media library's item's files: rename (name, the item's new file name without its directory), move (dir, a directory of the root, \"\" for its top), delete (every file of the item), or sidecar (the item's sidecar JSON written whole: id, title, poster, renditions, audio, subtitles, each file by its path from the sidecar's directory; media_item_get with sidecar reads it). The result says what uses the item now, the channels that name or play it and the viewers playing it, which the person is warned of before applying; say it too. One step per item.",
                " The step joins the conversation's one pending proposal, with any config change, and runs after it when the person applies the proposal, in the panel, after a second confirm. You cannot apply it."
            ),
            r#"{"type":"object","properties":{"summary":{"type":"string","description":"what this step does, in one short sentence the person reads before applying"},"library":{"type":"string"},"item":{"type":"string","description":"the item's ID"},"op":{"type":"string","enum":["rename","move","delete","sidecar"]},"name":{"type":"string"},"dir":{"type":"string"},"sidecar":{"type":"object"}},"required":["summary","library","item","op"]}"#,
            run_file,
        ),
    ]
}

fn run_scan(c: &Call<'_>) -> Result<String, String> {
    crate::proposal::propose(c, SCAN_PROPOSE)
}

fn run_sessions(c: &Call<'_>) -> Result<String, String> {
    crate::proposal::propose(c, SESSION_END_PROPOSE)
}

fn run_rotate(c: &Call<'_>) -> Result<String, String> {
    crate::proposal::propose(c, KEY_ROTATE_PROPOSE)
}

fn run_file(c: &Call<'_>) -> Result<String, String> {
    crate::proposal::propose(c, FILE_PROPOSE)
}

/// What a proposal's checks of its media steps keep: the steps, and the policies `GET
/// /media/auth` answered, read once.
#[derive(Debug, Default)]
pub(crate) struct Media {
    pub(crate) steps: Vec<MediaAction>,
    policies: Option<Vec<PolicyView>>,
}

/// The arguments a media step reads.
pub(crate) struct StepArgs<'v> {
    pub(crate) tool: &'v str,
    pub(crate) v: &'v Value,
    /// The running config, whose BitTorrent client's categories an add is checked against.
    pub(crate) base: &'v Value,
}

impl StepArgs<'_> {
    pub(crate) fn bad(&self, why: &str) -> String {
        format!("the arguments are not what {} takes: {why}", self.tool)
    }

    pub(crate) fn str(&self, k: &str) -> Result<String, String> {
        match self.v.get(k) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(s)) => Ok(s.clone()),
            Some(_) => Err(self.bad(&format!("{k} is not a string"))),
        }
    }

    pub(crate) fn flag(&self, k: &str) -> Result<bool, String> {
        match self.v.get(k) {
            None | Some(Value::Null) => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(self.bad(&format!("{k} is not true or false"))),
        }
    }
}

impl Media {
    /// Checks the media step `i` and adds what it does.
    pub(crate) fn step(
        &mut self,
        a: &Assistant,
        i: usize,
        args: &StepArgs<'_>,
    ) -> Result<(), String> {
        match args.tool {
            SCAN_PROPOSE => self.scan(a, i, args),
            SESSION_END_PROPOSE => self.end_sessions(a, i, args),
            KEY_ROTATE_PROPOSE => self.rotate(a, i, args),
            _ => self.file(a, i, args),
        }
    }

    fn scan(&mut self, a: &Assistant, i: usize, args: &StepArgs<'_>) -> Result<(), String> {
        let library = args.str("library")?;
        let path = library_path(&library)?;
        if self
            .steps
            .iter()
            .any(|m| m.op == SCAN && m.library == library)
        {
            return Err(format!("the proposal scans {library} already"));
        }
        a.api_value(&format!("{path}?limit=1"))?;
        self.steps.push(MediaAction {
            step: i.saturating_add(1),
            tool: SCAN_PROPOSE,
            op: SCAN,
            library,
            ..MediaAction::default()
        });
        Ok(())
    }

    /// The policy `name` as `GET /media/auth` answers it, read once for the build.
    fn policy(&mut self, a: &Assistant, name: &str) -> Result<PolicyView, String> {
        if name.is_empty() {
            return Err(
                "policy is a media_auth policy's name, as playback_sessions lists them".to_owned(),
            );
        }
        if self.policies.is_none() {
            self.policies = Some(a.auth_policies()?);
        }
        self.policies
            .as_ref()
            .and_then(|ps| ps.iter().find(|p| p.name == name))
            .cloned()
            .ok_or_else(|| format!("no media_auth policy named {name:?} runs here"))
    }

    fn end_sessions(&mut self, a: &Assistant, i: usize, args: &StepArgs<'_>) -> Result<(), String> {
        let policy = args.str("policy")?;
        let refs = match args.v.get("sessions") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(xs)) => xs
                .iter()
                .map(|x| {
                    let ok = matches!(x, Value::Object(_))
                        && matches!(x.get("subject"), None | Some(Value::String(_)))
                        && matches!(x.get("id"), None | Some(Value::String(_)));
                    if ok {
                        Ok((
                            json::str_of(x, "subject").to_owned(),
                            json::str_of(x, "id").to_owned(),
                        ))
                    } else {
                        Err(args.bad("a session is its subject and id"))
                    }
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(args.bad("sessions is not a list")),
        };
        if refs.is_empty() || refs.len() > MAX_SESSION_REFS {
            return Err(format!(
                "sessions are 1 to {MAX_SESSION_REFS} sessions, each its subject and id"
            ));
        }
        if self
            .steps
            .iter()
            .any(|m| m.op == END_SESSIONS && m.policy == policy)
        {
            return Err(format!(
                "the proposal ends sessions of {policy} already: add these to that step's, in a \
                 proposal of their own"
            ));
        }
        let p = self.policy(a, &policy)?;
        if !p.url_signing {
            return Err(format!(
                "the policy {} has no url_signing, and so no playback sessions",
                p.name
            ));
        }
        let mut ids = std::collections::HashSet::new();
        for (subject, id) in &refs {
            if subject.is_empty() || id.is_empty() || !ids.insert(id.as_str()) {
                return Err(
                    "each session is its subject and id, as playback_sessions lists it, each once"
                        .to_owned(),
                );
            }
        }
        let (all, _, _) = a.policy_sessions(&p.name, "")?;
        let s = a.settings();
        let mut m = MediaAction {
            step: i.saturating_add(1),
            tool: SESSION_END_PROPOSE,
            op: END_SESSIONS,
            policy: p.name.clone(),
            ..MediaAction::default()
        };
        let mut gone = Vec::new();
        for (subject, id) in &refs {
            match all
                .iter()
                .find(|ss| ss.id == *id && a.subject_is(&s, subject, &ss.subject))
            {
                Some(ss) if !ss.ended => m.sessions.push(ss.clone()),
                _ => gone.push(id.clone()),
            }
        }
        if m.sessions.is_empty() {
            return Err(format!(
                "none of the sessions plays now under {}: read them again with playback_sessions",
                p.name
            ));
        }
        if !gone.is_empty() {
            m.warning = format!(
                "{} of the sessions no longer play, and are left out: {}",
                gone.len(),
                gone.join(", ")
            );
        }
        self.steps.push(m);
        Ok(())
    }

    fn rotate(&mut self, a: &Assistant, i: usize, args: &StepArgs<'_>) -> Result<(), String> {
        let policy = args.str("policy")?;
        let key = args.str("key")?;
        let all = args.flag("all")?;
        let p = self.policy(a, &policy)?;
        if self
            .steps
            .iter()
            .any(|m| m.op == ROTATE && m.policy == p.name)
        {
            return Err(format!("the proposal rotates a key of {} already", p.name));
        }
        let key = if key == SINGLE_SECRET {
            String::new()
        } else {
            key
        };
        if all && !key.is_empty() {
            return Err("name a key, or all, not both".to_owned());
        }
        let ring = p.keys.iter().any(|k| !k.name.is_empty());
        let mut rotated = 0usize;
        for k in &p.keys {
            if (all && ring) || (!all && key == k.name) {
                if !k.file {
                    return Err(format!(
                        "the key {:?} of {} is written in the config, not kept in a \
                         secret_file, so it is not rotated here: the person changes it in the \
                         config",
                        k.name, p.name
                    ));
                }
                rotated = rotated.saturating_add(1);
            }
        }
        if all && !ring {
            return Err(format!(
                "the policy {} has a single secret, not a keyring: rotate it with neither key \
                 nor all",
                p.name
            ));
        }
        if !all && key.is_empty() && ring {
            return Err(format!(
                "the policy {} has a keyring: name the key to rotate, or all",
                p.name
            ));
        }
        if rotated == 0 {
            return Err(format!("the policy {} has no key {key:?}", p.name));
        }
        self.steps.push(MediaAction {
            step: i.saturating_add(1),
            tool: KEY_ROTATE_PROPOSE,
            op: ROTATE,
            policy: p.name,
            key,
            all,
            ..MediaAction::default()
        });
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn file(&mut self, a: &Assistant, i: usize, args: &StepArgs<'_>) -> Result<(), String> {
        let library = args.str("library")?;
        let item = args.str("item")?;
        let op = args.str("op")?;
        let path = library_path(&library)?;
        check_item(&item)?;
        let mut m = MediaAction {
            step: i.saturating_add(1),
            tool: FILE_PROPOSE,
            library: library.clone(),
            item: item.clone(),
            ..MediaAction::default()
        };
        match op.as_str() {
            RENAME => {
                let name = args.str("name")?;
                if name.is_empty() || name.len() > MAX_FILE_NAME || name.contains(['/', '\\']) {
                    return Err("name is the item's new file name, without a directory".to_owned());
                }
                m.op = RENAME;
                m.name = name;
            }
            MOVE => {
                let dir = args.str("dir")?;
                if dir.len() > MAX_FILE_NAME {
                    return Err(
                        "dir is a directory of the item's root, \"\" for its top".to_owned()
                    );
                }
                m.op = MOVE;
                m.dir = dir;
            }
            DELETE => m.op = DELETE,
            SIDECAR => {
                let sd = args
                    .v
                    .get("sidecar")
                    .filter(|v| **v != Value::Null)
                    .and_then(sidecar_canon)
                    .ok_or(
                        "sidecar is the item's sidecar, a JSON object of id, title, poster, \
                         renditions, audio and subtitles, as media_item_get with sidecar shows it",
                    )?;
                let id = json::str_of(&sd, "id");
                if !id.is_empty() && !super::valid_id(id) {
                    return Err(format!("the sidecar's id {id:?} is not an item's ID"));
                }
                m.op = SIDECAR;
                m.sidecar = compact(&sd);
            }
            _ => return Err("op is rename, move, delete or sidecar".to_owned()),
        }
        if self
            .steps
            .iter()
            .any(|x| x.tool == FILE_PROPOSE && x.library == library && x.item == item)
        {
            return Err(format!(
                "the proposal changes the files of {item} already; one change of an item's files \
                 a proposal, as the first changes its ID"
            ));
        }
        a.api_json("GET", &format!("{path}/items/{item}"), Vec::new())?;
        let esc = crate::apply::query_escape(&item);
        let u = ItemUsage::from(&a.api_value(&format!("{path}/usage?item={esc}"))?);
        m.warning = usage_warning(m.op, &item, &u);
        m.usage = Some(u);
        if m.op == SIDECAR {
            let view = a.api_value(&format!("{path}/sidecar?item={esc}"))?;
            let exists = super::bool_of(&view, "exists");
            if exists {
                json::str_of(&view, "modified").clone_into(&mut m.modified);
            }
            let from = if exists {
                "the sidecar now"
            } else {
                "a draft of the files' names (no sidecar now)"
            };
            let now = view.get("sidecar").cloned().unwrap_or(Value::Null);
            let to = akit_config::value::parse(&m.sidecar).unwrap_or(Value::Null);
            let d = crate::linediff::unified(from, "proposed", &indent(&now), &indent(&to));
            m.diff = crate::prompt::cut_text(&d, MAX_DIFF_BYTES).0;
        }
        self.steps.push(m);
        Ok(())
    }
}

/// `v` indented as Go's `json.Indent` writes it with two spaces, and a final newline.
fn indent(v: &Value) -> String {
    fn write(b: &mut String, v: &Value, depth: usize) {
        let pad = |b: &mut String, d: usize| {
            b.push('\n');
            for _ in 0..d {
                b.push_str("  ");
            }
        };
        match v {
            Value::Array(a) if !a.is_empty() => {
                b.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        b.push(',');
                    }
                    pad(b, depth.saturating_add(1));
                    write(b, x, depth.saturating_add(1));
                }
                pad(b, depth);
                b.push(']');
            }
            Value::Object(ms) if !ms.is_empty() => {
                b.push('{');
                for (i, (k, x)) in ms.iter().enumerate() {
                    if i > 0 {
                        b.push(',');
                    }
                    pad(b, depth.saturating_add(1));
                    b.push_str(&json::quoted(k));
                    b.push_str(": ");
                    write(b, x, depth.saturating_add(1));
                }
                pad(b, depth);
                b.push('}');
            }
            other => json::write(b, other),
        }
    }
    let mut b = String::new();
    write(&mut b, v, 0);
    b.push('\n');
    b
}

/// `v` as the media library's sidecar reads it, its members in the sidecar's order and those
/// left empty left out (fit's `medialib.Sidecar`, decoded with unknown fields refused and encoded
/// again); `None` when it is not one.
fn sidecar_canon(v: &Value) -> Option<Value> {
    fn text(v: Option<&Value>) -> Option<Option<String>> {
        match v {
            None | Some(Value::Null) => Some(None),
            Some(Value::String(s)) => Some((!s.is_empty()).then(|| s.clone())),
            Some(_) => None,
        }
    }
    fn flag(v: Option<&Value>) -> Option<bool> {
        match v {
            None | Some(Value::Null) => Some(false),
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => None,
        }
    }
    fn files(v: Option<&Value>, forced: bool) -> Option<Option<Value>> {
        let xs = match v {
            None | Some(Value::Null) => return Some(None),
            Some(Value::Array(xs)) => xs,
            Some(_) => return None,
        };
        let mut out = Vec::new();
        for x in xs {
            let Value::Object(ms) = x else { return None };
            let allowed: &[&str] = if forced {
                &["file", "name", "language", "default", "forced"]
            } else {
                &["file", "name", "language", "default"]
            };
            if ms.iter().any(|(k, _)| !allowed.contains(&k.as_str())) {
                return None;
            }
            let mut o = vec![(
                "file".to_owned(),
                Value::String(text(x.get("file"))?.unwrap_or_default()),
            )];
            for k in ["name", "language"] {
                if let Some(s) = text(x.get(k))? {
                    o.push((k.to_owned(), Value::String(s)));
                }
            }
            for k in allowed.iter().skip(3) {
                if flag(x.get(k))? {
                    o.push(((*k).to_owned(), Value::Bool(true)));
                }
            }
            out.push(Value::Object(o));
        }
        Some((!out.is_empty()).then_some(Value::Array(out)))
    }
    let Value::Object(ms) = v else { return None };
    const KNOWN: [&str; 6] = ["id", "title", "poster", "renditions", "audio", "subtitles"];
    if ms.iter().any(|(k, _)| !KNOWN.contains(&k.as_str())) {
        return None;
    }
    let mut out = Vec::new();
    for k in ["id", "title", "poster"] {
        if let Some(s) = text(v.get(k))? {
            out.push((k.to_owned(), Value::String(s)));
        }
    }
    for (k, forced) in [("renditions", false), ("audio", false), ("subtitles", true)] {
        if let Some(fs) = files(v.get(k), forced)? {
            out.push((k.to_owned(), fs));
        }
    }
    Some(Value::Object(out))
}

/// Says what uses the item `id` that `op` changes, or nothing.
fn usage_warning(op: &str, id: &str, u: &ItemUsage) -> String {
    if !u.in_use {
        return String::new();
    }
    let mut parts = Vec::new();
    if !u.playing.is_empty() {
        parts.push(format!(
            "the channel {} plays it now or next",
            u.playing.join(", ")
        ));
    }
    let named: Vec<&String> = u
        .channels
        .iter()
        .filter(|c| !u.playing.contains(c))
        .collect();
    if !named.is_empty() {
        let named: Vec<&str> = named.iter().map(|s| s.as_str()).collect();
        parts.push(format!(
            "the channel {} names it in its list or schedule",
            named.join(", ")
        ));
    } else if !u.channels.is_empty() && !u.playing.is_empty() {
        if let Some(first) = parts.first_mut() {
            first.push_str(", and names it in its list or schedule");
        }
    }
    if u.sessions > 0 {
        parts.push(format!("{} viewers play it", u.sessions));
    }
    let what = match op {
        DELETE => "deleting it stops them, and a channel that names it skips it from then on",
        RENAME => {
            "renaming it may change its ID, which a channel names it by and viewers' URLs carry"
        }
        MOVE => "moving it changes its ID, which a channel names it by and viewers' URLs carry",
        _ => "a sidecar that changes its ID loses it to what names it by the old one",
    };
    format!("{id} is in use: {}; {what}.", parts.join("; "))
}

/// A digest of what uses the items the proposal's file steps change, as the person was shown it:
/// whether each is in use, the channels that name or play it, and whether viewers play it. An
/// apply that confirmed another is offered again; a channel's now and next moving between the
/// channels that name the item, or viewers coming and going while some play, do not change it.
pub(crate) fn media_tag(media: &[MediaAction]) -> String {
    let mut data = String::new();
    let mut n = 0usize;
    for m in media {
        if let Some(u) = &m.usage {
            let mut chans: Vec<&str> = u
                .channels
                .iter()
                .chain(&u.playing)
                .map(String::as_str)
                .collect();
            chans.sort_unstable();
            chans.dedup();
            data.push_str(&format!(
                "[{},{},{},{},{}]",
                m.step,
                json::quoted(&m.item),
                u.in_use,
                json::strings(&chans),
                u.sessions > 0
            ));
            n = n.saturating_add(1);
        }
    }
    if n == 0 {
        return String::new();
    }
    let h = Sha256::digest(data.as_bytes());
    super::hex8(h.as_ref())
}

/// The Admin API calls that apply `m`, in order: method, target and body.
pub(crate) fn calls(m: &MediaAction) -> Vec<(&'static str, String, String)> {
    if let Some(c) = crate::bt::propose::calls(m) {
        return c;
    }
    if let Some(c) = crate::webdav::calls(m) {
        return c;
    }
    let lib = format!("/media/library/{}", path_escape(&m.library));
    let force = m.usage.as_ref().is_some_and(|u| u.in_use);
    match m.op {
        SCAN => vec![("POST", format!("{lib}/rescan"), String::new())],
        END_SESSIONS => m
            .sessions
            .iter()
            .map(|ss| {
                (
                    "POST",
                    format!("/media/auth/{}/sessions/end", path_escape(&m.policy)),
                    Obj::new()
                        .str("id", &ss.id)
                        .str("subject", &ss.subject)
                        .end(),
                )
            })
            .collect(),
        ROTATE => vec![(
            "POST",
            format!("/media/auth/{}/rotate", path_escape(&m.policy)),
            Obj::new().bool("all", m.all).str("key", &m.key).end(),
        )],
        SIDECAR => {
            let mut o = Obj::new().bool("force", force).str("item", &m.item);
            if !m.modified.is_empty() {
                o = o.str("modified", &m.modified);
            }
            vec![(
                "PUT",
                format!("{lib}/sidecar"),
                o.raw("sidecar", &m.sidecar).end(),
            )]
        }
        op => {
            let mut o = Obj::new();
            if op == MOVE {
                o = o.str("dir", &m.dir);
            }
            o = o.bool("force", force).str("item", &m.item);
            if op == RENAME {
                o = o.str("name", &m.name);
            }
            vec![("POST", format!("{lib}/{op}"), o.end())]
        }
    }
}

/// A media step's outcome: the Admin API's answer, or why it failed.
#[derive(Debug, Clone, Default)]
pub(crate) struct MediaResult {
    pub(crate) step: usize,
    pub(crate) tool: &'static str,
    pub(crate) op: &'static str,
    pub(crate) result: String,
    pub(crate) error: String,
}

impl MediaResult {
    pub(crate) fn json(&self) -> String {
        let mut o = Obj::new()
            .num("step", self.step)
            .str("tool", self.tool)
            .str("op", self.op);
        if !self.result.is_empty() {
            o = o.raw("result", &self.result);
        }
        o.str_omit("error", &self.error).end()
    }

    /// A step that could not be applied, why.
    pub(crate) fn failed(m: &MediaAction, why: &str) -> MediaResult {
        MediaResult {
            step: m.step,
            tool: m.tool,
            op: m.op,
            result: String::new(),
            error: why.to_owned(),
        }
    }
}

/// What the answers of `m`'s calls make of it.
pub(crate) fn result(m: &MediaAction, answers: &[crate::ApiAnswer]) -> MediaResult {
    if let Some(r) = crate::bt::propose::result(m, answers) {
        return r;
    }
    if let Some(r) = crate::webdav::result(m, answers) {
        return r;
    }
    let mut res = MediaResult::failed(m, "");
    let ok = |a: &crate::ApiAnswer| (200..300).contains(&a.status);
    let json_of = |body: &str| {
        akit_config::value::parse(body)
            .ok()
            .map(|v| compact(&v))
            .unwrap_or_default()
    };
    if m.op == END_SESSIONS {
        let (mut ended, mut gone) = (0usize, 0usize);
        for a in answers {
            if ok(a) {
                ended = ended.saturating_add(1);
            } else if a.status == 404 {
                gone = gone.saturating_add(1);
            } else if res.error.is_empty() {
                res.error = a.message();
            }
        }
        res.result = Obj::new()
            .num("ended", ended)
            .num("ended_already", gone)
            .end();
        return res;
    }
    let Some(a) = answers.first() else {
        res.error = crate::NO_API.to_owned();
        return res;
    };
    let body = a.text();
    res.result = json_of(&body);
    if !ok(a) {
        res.error = a.message();
        if a.status == 409 && m.tool == FILE_PROPOSE && body.contains("\"usage\"") {
            res.error = format!(
                "the item came into use after the proposal was reviewed, so it was not changed: {}",
                res.error
            );
        }
    }
    res
}

/// The media steps as the model is shown them under `s`: the sessions' subjects as
/// `playback_sessions` shows them.
pub(crate) fn model_json(a: &Assistant, s: &Settings, media: &[MediaAction]) -> String {
    list_json(media, &|x| a.subject_out(s, x))
}
