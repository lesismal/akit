//! The BitTorrent propose tools (I158, fit's `assistant/proposals_bt.go`). As the media propose
//! tools, each adds a step to the conversation's one pending proposal and changes nothing: their
//! steps are actions on the `bittorrent.client` role, not config, which go with a config change of
//! any kind and run after it, in the order proposed, through the Admin API's `/bittorrent`
//! endpoints, as the person who applies the proposal after its second confirm. They share the
//! media steps' place in the proposal ([`MediaAction`]), so that the panel, the apply and the
//! audit treat them alike.

use akio_bittorrent::magnet::Magnet;
use akit_config::assistant::Level;
use akit_config::value::Value;

use super::{GROUP, torrent_id};
use crate::Assistant;
use crate::json::{Obj, quoted};
use crate::media::propose::{Media, MediaAction, MediaResult, StepArgs};
use crate::registry::{Call, Kind, Tool};

/// The tool that proposes adding a torrent.
pub const ADD_PROPOSE: &str = "bt_add_propose";
/// The tool that proposes pausing torrents.
pub const PAUSE_PROPOSE: &str = "bt_pause_propose";
/// The tool that proposes resuming torrents.
pub const RESUME_PROPOSE: &str = "bt_resume_propose";

/// The operations of a proposal's BitTorrent steps.
pub(crate) const ADD: &str = "bt_add";
pub(crate) const PAUSE: &str = "bt_pause";
pub(crate) const RESUME: &str = "bt_resume";

/// The torrents one pause or resume names, at most.
const MAX_REFS: usize = 100;
/// A magnet link's or a URL's length, at most.
const MAX_SOURCE: usize = 8192;

/// A torrent a step names: its ID and its name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BtRef {
    pub(crate) id: String,
    pub(crate) name: String,
}

impl BtRef {
    pub(crate) fn json(&self) -> String {
        Obj::new().str("id", &self.id).str("name", &self.name).end()
    }
}

/// Whether `name` is a BitTorrent propose tool.
pub(crate) fn is_bt_tool(name: &str) -> bool {
    matches!(name, ADD_PROPOSE | PAUSE_PROPOSE | RESUME_PROPOSE)
}

/// The BitTorrent propose tools.
#[must_use]
pub fn tools() -> Vec<Tool> {
    let t = |name, description, parameters, run| Tool {
        name,
        group: GROUP,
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
            ADD_PROPOSE,
            concat!(
                "Propose adding a torrent to the BitTorrent client by a magnet link or the http(s) URL of a .torrent file, which the client downloads when the proposal is applied: in a category of the client's (its directory and limits; none when left out), paused, or downloading its pieces in order (sequential). A torrent the client holds already is refused, as is a category it does not have.",
                " The step joins the conversation's one pending proposal, with any config change, and runs after it when the person applies the proposal, in the panel, after a second confirm. You cannot apply it."
            ),
            r#"{"type":"object","properties":{"summary":{"type":"string","description":"what this step does, in one short sentence the person reads before applying"},"magnet":{"type":"string","description":"a magnet link, magnet:?xt=urn:btih:..."},"url":{"type":"string","description":"the http or https URL of a .torrent file"},"category":{"type":"string"},"paused":{"type":"boolean"},"sequential":{"type":"boolean"}},"required":["summary"]}"#,
            run_add,
        ),
        t(
            PAUSE_PROPOSE,
            concat!(
                "Propose pausing torrents of the client, by their IDs as bt_torrents lists them (at most 100): they stop downloading and seeding until resumed. Those paused already are left out, with a note.",
                " The step joins the conversation's one pending proposal, with any config change, and runs after it when the person applies the proposal, in the panel, after a second confirm. You cannot apply it."
            ),
            r#"{"type":"object","properties":{"summary":{"type":"string","description":"what this step does, in one short sentence the person reads before applying"},"torrents":{"type":"array","items":{"type":"string","description":"a torrent's ID, as bt_torrents lists it"},"minItems":1,"maxItems":100}},"required":["summary","torrents"]}"#,
            run_pause,
        ),
        t(
            RESUME_PROPOSE,
            concat!(
                "Propose resuming paused torrents of the client, by their IDs (at most 100); the queue may still hold one past max_active_downloads or max_active_seeds. Those not paused are left out, with a note.",
                " The step joins the conversation's one pending proposal, with any config change, and runs after it when the person applies the proposal, in the panel, after a second confirm. You cannot apply it."
            ),
            r#"{"type":"object","properties":{"summary":{"type":"string","description":"what this step does, in one short sentence the person reads before applying"},"torrents":{"type":"array","items":{"type":"string","description":"a torrent's ID, as bt_torrents lists it"},"minItems":1,"maxItems":100}},"required":["summary","torrents"]}"#,
            run_resume,
        ),
    ]
}

fn run_add(c: &Call<'_>) -> Result<String, String> {
    crate::proposal::propose(c, ADD_PROPOSE)
}

fn run_pause(c: &Call<'_>) -> Result<String, String> {
    crate::proposal::propose(c, PAUSE_PROPOSE)
}

fn run_resume(c: &Call<'_>) -> Result<String, String> {
    crate::proposal::propose(c, RESUME_PROPOSE)
}

/// Checks the BitTorrent step `i` and adds what it does to `media`.
pub(crate) fn step(
    media: &mut Media,
    a: &Assistant,
    i: usize,
    args: &StepArgs<'_>,
) -> Result<(), String> {
    if args.tool == ADD_PROPOSE {
        add(media, a, i, args)
    } else {
        pause_resume(media, a, i, args)
    }
}

/// The ID of the torrent a magnet link names, checked.
pub(crate) fn source_id(magnet: &str) -> Result<String, String> {
    match Magnet::parse(magnet) {
        Ok(m) if m.info_hash != akio_bittorrent::metainfo::InfoHash::default() => {
            Ok(m.info_hash.to_hex())
        }
        _ => Err(
            "magnet is a magnet link that names its torrent: magnet:?xt=urn:btih:<info hash>"
                .to_owned(),
        ),
    }
}

/// `GET target`, its status and, for a 2xx, the JSON it answered.
fn get(a: &Assistant, target: &str) -> Result<(u16, Value), String> {
    let ans = a.api_call("GET", target, Vec::new())?;
    if !(200..300).contains(&ans.status) {
        return Ok((ans.status, Value::Null));
    }
    let v = akit_config::value::parse(&ans.text())
        .map_err(|_| format!("GET {target}: the answer is not what it should be: not JSON"))?;
    Ok((ans.status, v))
}

fn str_of(v: &Value, k: &str) -> String {
    crate::json::str_of(v, k).to_owned()
}

fn add(media: &mut Media, a: &Assistant, i: usize, args: &StepArgs<'_>) -> Result<(), String> {
    let magnet = args.str("magnet")?;
    let url = args.str("url")?;
    let mut m = MediaAction {
        step: i.saturating_add(1),
        tool: ADD_PROPOSE,
        op: ADD,
        category: args.str("category")?,
        paused: args.flag("paused")?,
        sequential: args.flag("sequential")?,
        ..MediaAction::default()
    };
    let mut id = String::new();
    if magnet.is_empty() == url.is_empty() {
        return Err("give the torrent by magnet or by url, one of them".to_owned());
    }
    if magnet.len() > MAX_SOURCE || url.len() > MAX_SOURCE {
        return Err(format!(
            "a magnet link or a URL is at most {MAX_SOURCE} bytes"
        ));
    }
    if magnet.is_empty() {
        let ok = url.split_once("://").is_some_and(|(scheme, rest)| {
            matches!(scheme, "http" | "https")
                && rest
                    .split(['/', '?', '#'])
                    .next()
                    .is_some_and(|host| !host.is_empty())
        });
        if !ok {
            return Err("url is the http or https URL of a .torrent file".to_owned());
        }
        m.url = url;
    } else {
        id = source_id(&magnet)?;
        m.magnet = magnet;
    }
    if media.steps.iter().any(|x| {
        x.op == ADD
            && ((!x.magnet.is_empty() && x.magnet == m.magnet)
                || (!x.url.is_empty() && x.url == m.url))
    }) {
        return Err("the proposal adds this torrent already".to_owned());
    }
    // The role runs here, and its client: GET /bittorrent/alt_speed answers 404 or 503
    // otherwise.
    a.api_json("GET", "/bittorrent/alt_speed", Vec::new())?;
    if !m.category.is_empty() {
        let names: Vec<String> = match args
            .base
            .get("bittorrent")
            .and_then(|b| b.get("client"))
            .and_then(|c| c.get("categories"))
        {
            Some(Value::Array(cs)) => cs.iter().map(|c| str_of(c, "name")).collect(),
            _ => Vec::new(),
        };
        if !names.contains(&m.category) {
            if names.is_empty() {
                return Err(format!(
                    "the client has no categories, so not {}: leave category out",
                    quoted(&m.category)
                ));
            }
            return Err(format!(
                "the client has no category {}; it has {}",
                quoted(&m.category),
                names.join(", ")
            ));
        }
    }
    if !id.is_empty() {
        let (status, st) = get(a, &format!("/bittorrent/torrents/{id}"))?;
        let name = str_of(&st, "name");
        match status {
            200..=299 if matches!(st.get("temporary"), Some(Value::Bool(true))) => {
                m.warning = format!(
                    "bt_stream added {name} on the fly: adding it keeps it as an ordinary \
                     torrent, as it is, its category, pause and order not changed"
                );
            }
            200..=299 => {
                return Err(format!(
                    "the client holds this torrent already, as {} ({id})",
                    quoted(&name)
                ));
            }
            404 => {}
            _ => {
                // The error as the Admin API gave it.
                a.api_json("GET", &format!("/bittorrent/torrents/{id}"), Vec::new())?;
            }
        }
        m.torrents = vec![BtRef { id, name }];
    }
    media.steps.push(m);
    Ok(())
}

fn pause_resume(
    media: &mut Media,
    a: &Assistant,
    i: usize,
    args: &StepArgs<'_>,
) -> Result<(), String> {
    let (op, paused) = if args.tool == RESUME_PROPOSE {
        (RESUME, false)
    } else {
        (PAUSE, true)
    };
    let given = match args.v.get("torrents") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(xs)) => xs
            .iter()
            .map(|x| match x {
                Value::String(s) => Ok(s.clone()),
                _ => Err(args.bad("torrents is a list of strings")),
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(args.bad("torrents is a list of strings")),
    };
    if given.is_empty() || given.len() > MAX_REFS {
        return Err(format!(
            "torrents are 1 to {MAX_REFS} torrents' IDs, as bt_torrents lists them"
        ));
    }
    let mut m = MediaAction {
        step: i.saturating_add(1),
        tool: if paused {
            PAUSE_PROPOSE
        } else {
            RESUME_PROPOSE
        },
        op,
        ..MediaAction::default()
    };
    let mut seen: Vec<String> = Vec::new();
    let mut already: Vec<String> = Vec::new();
    for raw in &given {
        let id = torrent_id(raw)?;
        if seen.contains(&id) {
            return Err(format!("the torrent {id} is named twice"));
        }
        seen.push(id.clone());
        if media
            .steps
            .iter()
            .any(|x| x.op == op && x.torrents.iter().any(|r| r.id == id))
        {
            return Err(format!("the proposal's step {op} names {id} already"));
        }
        let st = a.api_value(&format!("/bittorrent/torrents/{id}"))?;
        let name = str_of(&st, "name");
        if matches!(st.get("paused"), Some(Value::Bool(true))) == paused {
            already.push(name);
            continue;
        }
        m.torrents.push(BtRef { id, name });
    }
    let word = if paused { "paused" } else { "not paused" };
    if m.torrents.is_empty() {
        return Err(format!("every torrent named is {word} already"));
    }
    if !already.is_empty() {
        m.warning = format!(
            "{} of the torrents are {word} already, and are left out: {}",
            already.len(),
            already.join(", ")
        );
    }
    media.steps.push(m);
    Ok(())
}

/// The Admin API calls that apply `m`, a BitTorrent step, in order: method, target and body;
/// `None` for another step.
pub(crate) fn calls(m: &MediaAction) -> Option<Vec<(&'static str, String, String)>> {
    match m.op {
        ADD => {
            // As Go writes a map: by name.
            let mut o = Obj::new().str("category", &m.category);
            if m.magnet.is_empty() {
                o = o
                    .bool("paused", m.paused)
                    .bool("sequential", m.sequential)
                    .str("url", &m.url);
            } else {
                o = o
                    .str("magnet", &m.magnet)
                    .bool("paused", m.paused)
                    .bool("sequential", m.sequential);
            }
            Some(vec![("POST", "/bittorrent/torrents".to_owned(), o.end())])
        }
        PAUSE | RESUME => {
            let action = m.op.trim_start_matches("bt_");
            Some(
                m.torrents
                    .iter()
                    .map(|t| {
                        (
                            "POST",
                            format!("/bittorrent/torrents/{}", t.id),
                            Obj::new().str("action", action).end(),
                        )
                    })
                    .collect(),
            )
        }
        _ => None,
    }
}

/// What the answers of `m`'s calls make of it, a BitTorrent step; `None` for another step.
pub(crate) fn result(m: &MediaAction, answers: &[crate::ApiAnswer]) -> Option<MediaResult> {
    let ok = |a: &crate::ApiAnswer| (200..300).contains(&a.status);
    let mut res = MediaResult::failed(m, "");
    match m.op {
        ADD => {
            let Some(a) = answers.first() else {
                res.error = crate::NO_API.to_owned();
                return Some(res);
            };
            if ok(a) {
                let v = akit_config::value::parse(&a.text()).unwrap_or(Value::Null);
                res.result = Obj::new()
                    .str("id", crate::json::str_of(&v, "id"))
                    .str("name", crate::json::str_of(&v, "name"))
                    .str("state", crate::json::str_of(&v, "state"))
                    .end();
            } else {
                res.error = a.message();
            }
        }
        PAUSE | RESUME => {
            let (mut done, mut gone) = (0usize, 0usize);
            for a in answers {
                if ok(a) {
                    done = done.saturating_add(1);
                } else if a.status == 404 {
                    gone = gone.saturating_add(1);
                } else if res.error.is_empty() {
                    res.error = a.message();
                }
            }
            let key = if m.op == PAUSE { "paused" } else { "resumed" };
            res.result = Obj::new().num("gone", gone).num(key, done).end();
        }
        _ => return None,
    }
    Some(res)
}
