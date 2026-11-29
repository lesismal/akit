//! The media tools (I168, fit's `assistant/tools_media.go`): they read the media libraries,
//! channels and playback sessions of I140–I149 through the Admin API in process, as the console's
//! media pages do, and propose what a person may then apply ([`propose`]): a rescan, the end of
//! playback sessions, a key's rotation, a change of a library's files. None hands the model a key,
//! a signature or a playback URL: the endpoints they read show none, and the redaction takes out
//! a signed URL wherever one is; a session's subject goes as a hash of it unless
//! `data.send_subjects` is set.

use std::sync::atomic::Ordering;

use akio_crypto::hash::Sha256;
use akio_crypto::mac::Hmac;
use akit_config::assistant::{Assistant as Settings, Level};
use akit_config::value::Value;

use crate::Assistant;
use crate::json::{self, compact};
use crate::registry::{Call, Kind, Tool};

pub mod propose;

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;

/// The bounds of `media_library_search`'s page of items.
const DEFAULT_MEDIA_ITEMS: i64 = 25;
const MAX_MEDIA_ITEMS: i64 = 100;
/// The bounds of `playback_sessions`' page of sessions.
const DEFAULT_MEDIA_SESSIONS: i64 = 50;
const MAX_MEDIA_SESSIONS: i64 = 200;
/// What starts a subject's hash.
pub(crate) const SUBJECT_PREFIX: &str = "subject-";
/// The page the tools read the Admin API's sessions in, and the most sessions they read of a
/// policy, to count each subject's and to find a subject given as its hash: the defaults of
/// [`Assistant`]'s own, which the tests lower.
pub(crate) const SESSIONS_PAGE: usize = 1000;
pub(crate) const MAX_SESSIONS_SCAN: usize = 20_000;
/// The most bytes of an item's ID, as the media library's.
const MAX_ID_LENGTH: usize = 256;
/// How `playback_sessions` names a policy's one secret, which a rotation names with no key.
pub(crate) const SINGLE_SECRET: &str = "(the single secret)";

/// The media tools: the read tools here, and the propose tools of [`propose`].
#[must_use]
pub fn tools() -> Vec<Tool> {
    let t = |name, description, parameters, run| Tool {
        name,
        group: "media",
        level: Level::Read,
        description,
        parameters,
        max_bytes: 0,
        kind: Kind::Pool,
        enabled: None,
        run: Some(run),
    };
    let mut v = vec![
        t(
            "media_library_search",
            "The media libraries (I140): without library, each library with its scan's status, items, errors, problems, bytes and file pool; with library, its status, the catalog's problems and a page of its items searched (q, in the ID or title) and filtered (codec, as h264 or opus; errors, items with or without a probe error; min_height and max_height of the largest rendition).",
            r#"{"type":"object","properties":{"library":{"type":"string","description":"the library's name; all libraries in short when left out"},"q":{"type":"string"},"codec":{"type":"string"},"errors":{"type":"boolean","description":"true: only items whose file or a rendition, audio or subtitle failed to probe; false: only those without"},"min_height":{"type":"integer"},"max_height":{"type":"integer"},"offset":{"type":"integer"},"limit":{"type":"integer","description":"the most items, 25 when left out, at most 100"}}}"#,
            media_library_search,
        ),
        t(
            "media_item_get",
            "A media library's item whole: its files, tracks and codecs, renditions, audio, subtitles, poster, sidecar and probe errors; what uses it now (the channels whose list or schedule names it, those playing it now or next, and the playback sessions playing it); and, with sidecar, its sidecar as the library reads it, or a draft of one from its files' names, with the files under its directory.",
            r#"{"type":"object","properties":{"library":{"type":"string"},"item":{"type":"string","description":"the item's ID, as films/bbb"},"sidecar":{"type":"boolean","description":"include the item's sidecar, or a draft of one"}},"required":["library","item"]}"#,
            media_item_get,
        ),
        t(
            "channels_status",
            "The streaming role's channels (I145): each one's state, its error, what it plays now and next with the position, the schedule's next slot, its counters, and its push targets' state, bytes, bitrate and last error; and the push targets of streaming's own streams. A push target's URL shows its scheme, host and app only.",
            r#"{"type":"object","properties":{"channel":{"type":"string","description":"one channel by its stream's name, as tv/films; all when left out"}}}"#,
            channels_status,
        ),
        t(
            "playback_sessions",
            "The media_auth policies' playback (I143, I144): each policy's url_signing settings (ttl, play_grace, session_idle, max_sessions, on_limit), its keys' names, the sessions playing and the URLs refused by reason (expired, signature, address, referer, origin, session_limit, session_ended); the resources played most; the vod routes' cache; and, for a policy, a page of its sessions by subject and start, with each subject's sessions playing set against max_sessions. Subjects are shown as subject-<hash> unless the settings send them; give one back as shown.",
            r#"{"type":"object","properties":{"policy":{"type":"string","description":"the policy whose sessions to list; the only one that signs URLs when left out"},"resource":{"type":"string","description":"only sessions of resources starting with this, as /vod/films/films/bbb/"},"subject":{"type":"string","description":"only this subject's sessions, as shown"},"offset":{"type":"integer"},"limit":{"type":"integer","description":"the most sessions, 50 when left out, at most 200"}}}"#,
            playback_sessions,
        ),
    ];
    v.extend(propose::tools());
    v
}

/// Whether `s` lets subjects reach the model as they are.
fn subjects_sent(s: &Settings) -> bool {
    s.data.send_subjects
}

/// The subject key: random, made anew each time akit starts.
pub(crate) fn subject_key() -> [u8; 32] {
    let mut k = [0u8; 32];
    if akio_crypto::rand::fill_random(&mut k).is_err() {
        // No randomness from the system: a key of the time and the process, which still keeps
        // the subjects from a model that does not know when akit started.
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let seed = format!("{t}:{}", std::process::id());
        k = Sha256::digest(seed.as_bytes());
    }
    k
}

fn hex8(b: &[u8]) -> String {
    b.iter().take(8).map(|x| format!("{x:02x}")).collect()
}

impl Assistant {
    /// `subject` as the model is shown it under `s`: as it is, or as `subject-` and 16 hex digits
    /// of an HMAC of it with the assistant's key, the same for one subject while akit runs, which
    /// the propose tools match again.
    pub(crate) fn subject_out(&self, s: &Settings, subject: &str) -> String {
        if subjects_sent(s) {
            return subject.to_owned();
        }
        self.subject_hash(subject)
    }

    fn subject_hash(&self, subject: &str) -> String {
        let tag = Hmac::<Sha256>::mac(&self.0.subject_key, subject.as_bytes());
        format!("{SUBJECT_PREFIX}{}", hex8(tag.as_ref()))
    }

    /// Whether `given`, a subject as the model gave it, names `subject`: its hash, or, while the
    /// settings send subjects, itself.
    pub(crate) fn subject_is(&self, s: &Settings, given: &str, subject: &str) -> bool {
        (given == subject && subjects_sent(s)) || given == self.subject_hash(subject)
    }

    /// `GET target` of the Admin API, a JSON answer, read.
    pub(crate) fn api_value(&self, target: &str) -> Result<Value, String> {
        let body = self.api_json("GET", target, Vec::new())?;
        let path = target.split_once('?').map_or(target, |(p, _)| p);
        akit_config::value::parse(&body)
            .map_err(|_| format!("GET {path}: the answer is not what it should be: not JSON"))
    }

    /// `GET target` of the Admin API, compact, as a tool's result: the text as it is when it is
    /// not JSON.
    fn api_text(&self, target: &str) -> Result<String, String> {
        let body = self.api_json("GET", target, Vec::new())?;
        Ok(akit_config::value::parse(&body).map_or(body, |v| compact(&v)))
    }

    /// `GET /media/auth`'s policies.
    pub(crate) fn auth_policies(&self) -> Result<Vec<PolicyView>, String> {
        let v = self.api_value("/media/auth")?;
        match v.get("policies") {
            Some(Value::Array(ps)) => ps.iter().map(PolicyView::from).collect(),
            Some(Value::Null) | None => Ok(Vec::new()),
            Some(_) => Err(not_what("/media/auth", "policies is not a list")),
        }
    }

    /// The sessions of `policy`, at most the scan's bound, by subject and start, the policy's
    /// `max_sessions`, and how many there are; `subject`, when not empty, is a subject as it is,
    /// which the Admin API filters by.
    pub(crate) fn policy_sessions(
        &self,
        policy: &str,
        subject: &str,
    ) -> Result<(Vec<SessionView>, u64, u64), String> {
        let page = self.0.media_scan[0].load(Ordering::Relaxed).max(1);
        let most = self.0.media_scan[1].load(Ordering::Relaxed);
        let (mut list, mut max_sessions, mut total) = (Vec::new(), 0, 0);
        let mut offset = 0usize;
        while offset < most {
            let mut q = format!("offset={offset}&limit={page}");
            if !subject.is_empty() {
                q.push_str(&format!("&subject={}", crate::apply::query_escape(subject)));
            }
            let path = format!("/media/auth/{}/sessions", path_escape(policy));
            let v = self.api_value(&format!("{path}?{q}"))?;
            let rows = match v.get("page") {
                Some(Value::Array(a)) => a,
                Some(Value::Null) | None => &Vec::new(),
                Some(_) => return Err(not_what(&path, "page is not a list")),
            };
            let n = rows.len();
            for r in rows {
                list.push(SessionView::from(r).ok_or_else(|| not_what(&path, "a session"))?);
            }
            max_sessions = uint_of(&v, "max_sessions");
            total = uint_of(&v, "matched");
            if n < page || list.len() as u64 >= total {
                break;
            }
            offset = offset.saturating_add(page);
        }
        Ok((list, max_sessions, total))
    }
}

fn not_what(path: &str, why: &str) -> String {
    format!("GET {path}: the answer is not what it should be: {why}")
}

/// Member `k` of `v`, a whole number of 0 or more; 0 when not one.
pub(crate) fn uint_of(v: &Value, k: &str) -> u64 {
    match v.get(k) {
        Some(Value::Number(n)) => n.parse().unwrap_or(0),
        _ => 0,
    }
}

fn bool_of(v: &Value, k: &str) -> bool {
    matches!(v.get(k), Some(Value::Bool(true)))
}

/// A policy as `GET /media/auth` answers it, as far as the tools read it: never a secret, nor a
/// key's file.
#[derive(Debug, Clone, Default)]
pub(crate) struct PolicyView {
    pub(crate) name: String,
    pub(crate) url_signing: bool,
    settings: Option<Value>,
    pub(crate) keys: Vec<KeyView>,
    sessions: u64,
    subjects: u64,
    refusals: Option<Value>,
    token_routes: Option<Value>,
}

/// A policy's key: its name, empty for a single secret, and whether it is kept in a file, which
/// a rotation writes.
#[derive(Debug, Clone, Default)]
pub(crate) struct KeyView {
    pub(crate) name: String,
    pub(crate) file: bool,
}

impl PolicyView {
    fn from(v: &Value) -> Result<PolicyView, String> {
        let bad = || not_what("/media/auth", "a policy");
        if !matches!(v, Value::Object(_)) {
            return Err(bad());
        }
        let keys = match v.get("keys") {
            Some(Value::Array(ks)) => ks
                .iter()
                .map(|k| KeyView {
                    name: json::str_of(k, "name").to_owned(),
                    file: bool_of(k, "file"),
                })
                .collect(),
            Some(Value::Null) | None => Vec::new(),
            Some(_) => return Err(bad()),
        };
        let some = |k: &str| v.get(k).filter(|x| **x != Value::Null).cloned();
        Ok(PolicyView {
            name: json::str_of(v, "name").to_owned(),
            url_signing: bool_of(v, "url_signing"),
            settings: some("settings"),
            keys,
            sessions: uint_of(v, "sessions"),
            subjects: uint_of(v, "subjects"),
            refusals: some("refusals"),
            token_routes: some("token_routes"),
        })
    }
}

/// A playback session as `GET /media/auth/{policy}/sessions` answers it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionView {
    pub(crate) subject: String,
    pub(crate) id: String,
    pub(crate) resource: String,
    address: String,
    start: String,
    last: String,
    pub(crate) ended: bool,
}

impl SessionView {
    fn from(v: &Value) -> Option<SessionView> {
        let Value::Object(_) = v else { return None };
        Some(SessionView {
            subject: json::str_of(v, "subject").to_owned(),
            id: json::str_of(v, "id").to_owned(),
            resource: json::str_of(v, "resource").to_owned(),
            address: json::str_of(v, "address").to_owned(),
            start: json::str_of(v, "start").to_owned(),
            last: json::str_of(v, "last").to_owned(),
            ended: bool_of(v, "ended"),
        })
    }

    /// As fit writes it, the subject shown as `subject`.
    pub(crate) fn value(&self, subject: &str) -> Value {
        let s = |x: &str| Value::String(x.to_owned());
        let mut m = vec![
            ("subject".to_owned(), s(subject)),
            ("id".to_owned(), s(&self.id)),
            ("resource".to_owned(), s(&self.resource)),
            ("address".to_owned(), s(&self.address)),
            ("start".to_owned(), s(&self.start)),
            ("last".to_owned(), s(&self.last)),
        ];
        if self.ended {
            m.push(("ended".to_owned(), Value::Bool(true)));
        }
        Value::Object(m)
    }
}

/// `s` as Go's `url.PathEscape` writes it.
pub(crate) fn path_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'$'
            | b'&'
            | b'+'
            | b','
            | b':'
            | b';'
            | b'='
            | b'@' => out.push(char::from(b)),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Each segment of a slash path escaped.
fn escape_path(p: &str) -> String {
    p.split('/').map(path_escape).collect::<Vec<_>>().join("/")
}

/// The Admin API's path of `library`, or why the name is none.
pub(crate) fn library_path(library: &str) -> Result<String, String> {
    if library.is_empty() {
        return Err("library is the library's name, as media_library_search lists it".to_owned());
    }
    Ok(format!("/media/library/{}", path_escape(library)))
}

/// Whether `id` is an item's ID: parts of letters, digits, `.`, `_`, `~` and `-`, none starting
/// with `.`, each at most 128 bytes, joined by `/` (the media library's `valid_id`).
pub(crate) fn valid_id(id: &str) -> bool {
    let part = |p: &str| {
        let b = p.as_bytes();
        !b.is_empty()
            && b.len() <= 128
            && b.first().is_some_and(|c| *c != b'.')
            && b.iter()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'~' | b'-'))
    };
    !id.is_empty() && id.len() <= MAX_ID_LENGTH && id.split('/').all(part)
}

/// Refuses an ID that is no item's.
pub(crate) fn check_item(id: &str) -> Result<(), String> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(format!(
            "{id:?} is not an item's ID: parts of letters, digits, '.', '_', '~' and '-' joined \
             by '/', as films/bbb"
        ))
    }
}

/// Integer argument `k`, `None` when left out.
fn int_arg(c: &Call<'_>, k: &str) -> Result<Option<i64>, String> {
    match c.args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.parse::<i64>().map(Some).map_err(|_| {
            format!("the arguments are not what the tool takes: {k} is not a whole number")
        }),
        Some(_) => Err(format!(
            "the arguments are not what the tool takes: {k} is not a number"
        )),
    }
}

/// Boolean argument `k`, `None` when left out.
fn bool_arg(c: &Call<'_>, k: &str) -> Result<Option<bool>, String> {
    match c.args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!(
            "the arguments are not what the tool takes: {k} is not true or false"
        )),
    }
}

/// A page's offset and limit checked, the limit `def` when left out.
fn page_args(c: &Call<'_>, def: i64, most: i64) -> Result<(usize, usize), String> {
    let offset = int_arg(c, "offset")?.unwrap_or(0);
    let limit = int_arg(c, "limit")?.unwrap_or(0);
    if offset < 0 {
        return Err("offset is 0 or more".to_owned());
    }
    if limit < 0 || limit > most {
        return Err(format!("limit is 1 to {most}"));
    }
    let limit = if limit == 0 { def } else { limit };
    Ok((
        usize::try_from(offset).unwrap_or(usize::MAX),
        usize::try_from(limit).unwrap_or(0),
    ))
}

/// An object of `members` with its members by name, as Go writes a map.
fn sorted(mut members: Vec<(&str, String)>) -> String {
    members.sort_by(|a, b| a.0.cmp(b.0));
    let mut o = json::Obj::new();
    for (k, v) in members {
        o = o.raw(k, &v);
    }
    o.end()
}

fn media_library_search(c: &Call<'_>) -> Result<String, String> {
    let library = c.str("library")?;
    let q = c.str("q")?;
    let codec = c.str("codec")?;
    let errors = bool_arg(c, "errors")?;
    let min_height = int_arg(c, "min_height")?;
    let max_height = int_arg(c, "max_height")?;
    let (offset, limit) = page_args(c, DEFAULT_MEDIA_ITEMS, MAX_MEDIA_ITEMS)?;
    if library.is_empty() {
        return c.a.api_text("/media/library");
    }
    let mut query = format!("offset={offset}&limit={limit}");
    if !q.is_empty() {
        query.push_str(&format!("&q={}", crate::apply::query_escape(&q)));
    }
    if !codec.is_empty() {
        query.push_str(&format!("&codec={}", crate::apply::query_escape(&codec)));
    }
    if let Some(e) = errors {
        query.push_str(&format!("&error={e}"));
    }
    for (name, v) in [("min_height", min_height), ("max_height", max_height)] {
        if let Some(v) = v {
            if v < 0 {
                return Err(format!("{name} is 0 or more"));
            }
            query.push_str(&format!("&{name}={v}"));
        }
    }
    c.a.api_text(&format!("{}?{query}", library_path(&library)?))
}

fn media_item_get(c: &Call<'_>) -> Result<String, String> {
    let library = c.str("library")?;
    let item = c.str("item")?;
    let sidecar = bool_arg(c, "sidecar")?.unwrap_or(false);
    let path = library_path(&library)?;
    check_item(&item)?;
    let it = c.a.api_text(&format!("{path}/items/{item}"))?;
    let esc = crate::apply::query_escape(&item);
    let mut out = vec![("item", it)];
    match c.a.api_text(&format!("{path}/usage?item={esc}")) {
        Ok(u) => out.push(("usage", u)),
        Err(e) => out.push(("usage_error", json::quoted(&e))),
    }
    if sidecar {
        match c.a.api_text(&format!("{path}/sidecar?item={esc}")) {
            Ok(s) => out.push(("sidecar", s)),
            Err(e) => out.push(("sidecar_error", json::quoted(&e))),
        }
    }
    Ok(sorted(out))
}

fn channels_status(c: &Call<'_>) -> Result<String, String> {
    let channel = c.str("channel")?;
    let mut out = Vec::new();
    if channel.is_empty() {
        let v = c.a.api_value("/streaming/channels")?;
        out.push((
            "channels",
            v.get("channels").map_or_else(|| "null".to_owned(), compact),
        ));
    } else {
        let ch =
            c.a.api_text(&format!("/streaming/channels/{}", escape_path(&channel)))?;
        out.push(("channel", ch));
    }
    // A channel's targets are with the channel; streaming's own here.
    if let Ok(v) = c.a.api_value("/streaming/push") {
        if let Some(Value::Array(ps)) = v.get("push") {
            let own: Vec<Value> = ps
                .iter()
                .filter(|p| json::str_of(p, "channel").is_empty())
                .cloned()
                .collect();
            out.push(("streaming_push", compact(&Value::Array(own))));
        }
    }
    Ok(sorted(out))
}

/// `v`'s members by name, as Go writes a map.
fn sort_members(v: &Value) -> Value {
    match v {
        Value::Object(ms) => {
            let mut ms = ms.clone();
            ms.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(ms)
        }
        other => other.clone(),
    }
}

#[allow(clippy::too_many_lines)]
fn playback_sessions(c: &Call<'_>) -> Result<String, String> {
    let policy = c.str("policy")?;
    let resource = c.str("resource")?;
    let subject = c.str("subject")?;
    let (offset, limit) = page_args(c, DEFAULT_MEDIA_SESSIONS, MAX_MEDIA_SESSIONS)?;
    let (a, s) = (c.a, c.settings);
    let pols = a.auth_policies()?;
    let stats = a.api_value("/media/stats").ok();
    let mut out: Vec<(&str, String)> = vec![("subjects_hashed", (!subjects_sent(s)).to_string())];
    let mut list = Vec::new();
    let mut signing = Vec::new();
    for p in &pols {
        let mut key_names = Vec::new();
        let mut rotates = Vec::new();
        for k in &p.keys {
            let name = if k.name.is_empty() {
                SINGLE_SECRET
            } else {
                &k.name
            };
            key_names.push(name.to_owned());
            if k.file {
                rotates.push(name.to_owned());
            }
        }
        let mut o = json::Obj::new()
            .str("name", &p.name)
            .bool("url_signing", p.url_signing);
        if let Some(v) = &p.settings {
            o = o.raw("settings", &compact(v));
        }
        o = o
            .raw("key_names", &json::strings(&key_names))
            .raw("rotatable_key_names", &json::strings(&rotates))
            .num("sessions_playing", p.sessions)
            .num("subjects_playing", p.subjects)
            .raw(
                "refused_by_reason",
                &p.refusals
                    .as_ref()
                    .map_or_else(|| "null".to_owned(), |v| compact(&sort_members(v))),
            );
        if let Some(v) = &p.token_routes {
            o = o.raw("token_routes", &compact(v));
        }
        let resources = stats.as_ref().and_then(|st| match st.get("policies") {
            Some(Value::Array(ps)) => ps
                .iter()
                .find(|x| json::str_of(x, "name") == p.name)
                .and_then(|x| x.get("resources"))
                .filter(|r| **r != Value::Null)
                .cloned(),
            _ => None,
        });
        if let Some(r) = resources {
            o = o.raw("top_resources", &compact(&r));
        }
        list.push(o.end());
        if p.url_signing {
            signing.push(p.name.clone());
        }
    }
    out.push(("policies", format!("[{}]", list.join(","))));
    if let Some(st) = &stats {
        if let Some(v) = st.get("vod").filter(|v| **v != Value::Null) {
            out.push(("vod_cache", compact(v)));
        }
        if let Some(v) = st.get("libraries").filter(|v| **v != Value::Null) {
            out.push(("library_pools", compact(v)));
        }
    }
    let policy = match (policy.is_empty(), signing.as_slice()) {
        (true, [one]) => one.clone(),
        _ => policy,
    };
    if policy.is_empty() {
        let note = if pols.is_empty() {
            "no media_auth policy runs here".to_owned()
        } else {
            format!("name a policy to list its sessions: {}", signing.join(", "))
        };
        out.push(("note", json::quoted(&note)));
        return Ok(sorted(out));
    }
    if !pols.iter().any(|p| p.name == policy) {
        return Err(format!("no media_auth policy named {policy:?} runs here"));
    }
    // A subject as it is narrows the Admin API's list; a hash is matched here.
    let plain = if !subject.is_empty() && subjects_sent(s) && !subject.starts_with(SUBJECT_PREFIX) {
        subject.clone()
    } else {
        String::new()
    };
    let (all, max_sessions, total) = a.policy_sessions(&policy, &plain)?;
    let read = all.len() as u64;
    // Each subject's sessions playing, of every resource, against max_sessions; then the list
    // narrowed.
    let mut counts: std::collections::HashMap<&str, u64> = std::collections::HashMap::new();
    for ss in &all {
        if !ss.ended {
            let n = counts.entry(&ss.subject).or_insert(0);
            *n = n.saturating_add(1);
        }
    }
    let kept: Vec<&SessionView> = all
        .iter()
        .filter(|ss| {
            ss.resource.starts_with(&resource)
                && (subject.is_empty()
                    || !plain.is_empty()
                    || a.subject_is(s, &subject, &ss.subject))
        })
        .collect();
    let mut page = Vec::new();
    let mut subjects: Vec<(String, u64)> = Vec::new();
    for ss in kept.iter().skip(offset).take(limit) {
        let shown = a.subject_out(s, &ss.subject);
        if subjects.last().is_none_or(|(x, _)| *x != shown) {
            let n = counts.get(ss.subject.as_str()).copied().unwrap_or(0);
            subjects.push((shown.clone(), n));
        }
        page.push(compact(&ss.value(&shown)));
    }
    let per: Vec<String> = subjects
        .iter()
        .map(|(x, n)| {
            let o = json::Obj::new().str("subject", x).num("playing", n);
            if max_sessions > 0 && *n >= max_sessions {
                o.bool("at_max_sessions", true).end()
            } else {
                o.end()
            }
        })
        .collect();
    out.extend([
        ("policy", json::quoted(&policy)),
        ("max_sessions", max_sessions.to_string()),
        ("matched", kept.len().to_string()),
        ("offset", offset.to_string()),
        ("limit", limit.to_string()),
        ("sessions", format!("[{}]", page.join(","))),
        ("per_subject", format!("[{}]", per.join(","))),
    ]);
    if read < total {
        out.push((
            "note",
            json::quoted(&format!(
                "the policy has {total} sessions, and the {read} first by subject were read"
            )),
        ));
    }
    Ok(sorted(out))
}
