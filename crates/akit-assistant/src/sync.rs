//! The sync tools (I197, fit's `assistant/tools_sync.go`, its I190): they read the sync role's
//! pipelines (I195, I196) through the Admin API in process, as the console's Sync pages do: each
//! pipeline's state, counts, lag and errors, its config, its connection tests, a dry run of its
//! first records and its dead letters. None changes a pipeline: a pause, a resume, a snapshot, a
//! checkpoint's change or a replay is the person's, on the pages. The records a dry run reads and a
//! dead letter holds are rows of the person's data: unless `data.send_records` allows them, the
//! model is shown each value as its kind only, so that it sees namespaces, operations, fields and
//! errors, never what the fields hold.

use akit_config::assistant::Level;
use akit_config::value::Value;

use crate::apply::query_escape;
use crate::json::compact;
use crate::redact::HIDDEN;
use crate::registry::{Call, Kind, Tool};

#[cfg(test)]
mod tests;

/// The sync tools' group.
pub const GROUP: &str = "sync";

/// The bounds of `sync_dead_letters`' page.
const DEFAULT_LETTERS: i64 = 20;
const MAX_LETTERS: i64 = 100;
/// The bounds of `sync_dry_run`'s records.
const DEFAULT_DRY_RUN: i64 = 5;
const MAX_DRY_RUN: i64 = 20;
/// How long a dry run waits for its records.
const DRY_RUN_WAIT: &str = "5s";
/// Why a record's values are shown as kinds.
const VALUES_HIDDEN: &str = "each value is shown as its kind only: data.send_records is off";

/// The members of a pipeline's status in `sync_pipelines`' short form.
const SHORT_KEYS: &[&str] = &[
    "name",
    "state",
    "paused",
    "error",
    "error_at",
    "errors",
    "read",
    "acknowledged",
    "failed",
    "throughput",
    "lag_seconds",
    "source_lag",
    "next",
];

/// The sync tools.
#[must_use]
pub fn tools() -> Vec<Tool> {
    let t = |name, description, parameters, run| Tool {
        name,
        group: GROUP,
        level: Level::Read,
        description,
        parameters,
        max_bytes: 0,
        kind: Kind::Pool,
        enabled: None,
        run: Some(run),
    };
    vec![
        t(
            "sync_pipelines",
            "The sync role's pipelines: without pipeline, each one's state (running, paused, retrying, finished, stopped, scheduled, killed), its last error, its counts of records read, acknowledged and failed, throughput, lag (seconds from commit to acknowledgement, and the source's behind its server) and dead letters kept; with pipeline, its whole status (checkpoint, queue against its bounds, each sink's records, batches, retries and errors, a job's progress) and its config as it runs.",
            r#"{"type":"object","properties":{"pipeline":{"type":"string","description":"one pipeline by name; all in short when left out"}}}"#,
            sync_pipelines,
        ),
        t(
            "sync_test",
            "Tests the connections of a running pipeline's source, sinks and dead_letter sink, as Test connection on the Sync pages does: each connector's result, tested false for one that has no test. Writes no record.",
            r#"{"type":"object","properties":{"pipeline":{"type":"string"}},"required":["pipeline"]}"#,
            sync_test,
        ),
        t(
            "sync_dry_run",
            "Reads a running pipeline's first records through its transforms, as Dry run on the Sync pages does, writing nothing and saving no position: each source record and what the transforms made of it, or the transform's error, and whether the source ended, timed out or failed. from is checkpoint (the default) or start. Values show as their kinds unless data.send_records is set.",
            r#"{"type":"object","properties":{"pipeline":{"type":"string"},"limit":{"type":"integer","description":"the most records, 5 when left out, at most 20"},"from":{"type":"string","enum":["checkpoint","start"]}},"required":["pipeline"]}"#,
            sync_dry_run,
        ),
        t(
            "sync_dead_letters",
            "A pipeline's dead letters, oldest first, when its dead_letter sink is dead_letters: each one's ID, when it was saved, its error, where it failed (sink <name> or transform <n>), its attempts and its record. Values show as their kinds unless data.send_records is set. Replaying or dropping them is the person's, on the Sync pages.",
            r#"{"type":"object","properties":{"pipeline":{"type":"string"},"after":{"type":"integer","description":"only letters after this ID"},"limit":{"type":"integer","description":"the most letters, 20 when left out, at most 100"}},"required":["pipeline"]}"#,
            sync_dead_letters,
        ),
    ]
}

/// The Admin API's path of `pipeline`.
fn pipeline_path(pipeline: &str) -> Result<String, String> {
    if pipeline.is_empty() {
        return Err("pipeline is a pipeline's name, as sync_pipelines lists them".to_owned());
    }
    Ok(format!("/sync/pipelines/{}", path_escape(pipeline)))
}

/// `s` escaped as Go's `url.PathEscape` escapes a path segment.
fn path_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'_' | b'.' | b'~' | b'$' | b'&' | b'+' | b',' | b';' | b'=' | b':' | b'@'
            )
        {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The limit argument, `def` when left out, 1 to `most`.
fn limit_arg(c: &Call<'_>, def: i64, most: i64) -> Result<i64, String> {
    let limit = match c.args.get("limit") {
        None | Some(Value::Null) => 0,
        Some(Value::Number(n)) => n.parse::<i64>().map_err(|_| {
            "the arguments are not what the tool takes: limit is not a whole number".to_owned()
        })?,
        Some(_) => {
            return Err(
                "the arguments are not what the tool takes: limit is not a number".to_owned(),
            );
        }
    };
    if !(0..=most).contains(&limit) {
        return Err(format!("limit is 1 to {most}"));
    }
    Ok(if limit == 0 { def } else { limit })
}

/// `v`'s members by name, as Go writes a map, all the way down.
fn sorted(v: Value) -> Value {
    match v {
        Value::Object(mut ms) => {
            ms.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(ms.into_iter().map(|(k, x)| (k, sorted(x))).collect())
        }
        Value::Array(xs) => Value::Array(xs.into_iter().map(sorted).collect()),
        other => other,
    }
}

fn member<'v>(v: &'v Value, k: &str) -> Option<&'v Value> {
    match v {
        Value::Object(ms) => ms.iter().find(|(n, _)| n == k).map(|(_, x)| x),
        _ => None,
    }
}

fn set(v: &mut Value, k: &str, x: Value) {
    if let Value::Object(ms) = v {
        match ms.iter_mut().find(|(n, _)| n == k) {
            Some(m) => m.1 = x,
            None => ms.push((k.to_owned(), x)),
        }
    }
}

/// `body` compacted, or as it is when it is not JSON.
fn compact_text(body: &str) -> String {
    akit_config::value::parse(body).map_or_else(|_| body.to_owned(), |v| compact(&v))
}

fn sync_pipelines(c: &Call<'_>) -> Result<String, String> {
    let pipeline = c.str("pipeline")?;
    if pipeline.is_empty() {
        let v = c.a.api_value("/sync/pipelines")?;
        let all = match member(&v, "pipelines") {
            Some(Value::Array(ps)) => ps.clone(),
            _ => Vec::new(),
        };
        // The short form: what tells a pipeline's health at a glance.
        let short: Vec<Value> = all
            .iter()
            .map(|p| {
                let mut s = Value::Object(Vec::new());
                for k in SHORT_KEYS {
                    if let Some(x) = member(p, k) {
                        set(&mut s, k, x.clone());
                    }
                }
                if let Some(kept) = member(p, "dead_letters")
                    .and_then(|d| member(d, "store"))
                    .and_then(|st| member(st, "kept"))
                {
                    set(&mut s, "dead_letters_kept", kept.clone());
                }
                sorted(s)
            })
            .collect();
        return Ok(compact(&Value::Object(vec![(
            "pipelines".to_owned(),
            Value::Array(short),
        )])));
    }
    let path = pipeline_path(&pipeline)?;
    let st = c.a.api_value(&path)?;
    let mut out = vec![("status".to_owned(), st)];
    // The pipeline's config as it runs, its secrets redacted: the one this akit runs, or a
    // member's through the manager.
    if let Some(p) = running_pipeline(c, &pipeline) {
        out.insert(0, ("config".to_owned(), p));
    }
    Ok(compact(&Value::Object(out)))
}

/// The running config's pipeline `name`, redacted; `None` when there is none.
fn running_pipeline(c: &Call<'_>, name: &str) -> Option<Value> {
    let body = c.a.api_json("GET", "/config", Vec::new()).ok()?;
    let v = akit_config::value::parse(&body).ok()?;
    let red = c.a.redactor(c.settings).json(member(&v, "sync")?, HIDDEN);
    let v = akit_config::value::parse(&red).ok()?;
    match member(&v, "pipelines") {
        Some(Value::Array(ps)) => ps
            .iter()
            .find(|p| matches!(member(p, "name"), Some(Value::String(n)) if n == name))
            .cloned(),
        _ => None,
    }
}

fn sync_test(c: &Call<'_>) -> Result<String, String> {
    let path = pipeline_path(&c.str("pipeline")?)?;
    let body = c.a.api_json("POST", &format!("{path}/test"), Vec::new())?;
    Ok(compact_text(&body))
}

fn sync_dry_run(c: &Call<'_>) -> Result<String, String> {
    let path = pipeline_path(&c.str("pipeline")?)?;
    let limit = limit_arg(c, DEFAULT_DRY_RUN, MAX_DRY_RUN)?;
    let from = c.str("from")?;
    if !matches!(from.as_str(), "" | "checkpoint" | "start") {
        return Err(format!("from is checkpoint or start, not {from:?}"));
    }
    let mut req = String::from("{\"from\":");
    akit_config::value::write_string(&mut req, &from);
    req.push_str(&format!(
        ",\"limit\":{limit},\"timeout\":\"{DRY_RUN_WAIT}\"}}"
    ));
    let body =
        c.a.api_json("POST", &format!("{path}/dry-run"), req.into_bytes())?;
    if c.settings.data.send_records {
        return Ok(compact_text(&body));
    }
    let mut d = match akit_config::value::parse(&body) {
        Ok(v @ Value::Object(_)) => v,
        _ => {
            return Err(
                "the dry run's answer is not what it should be: it is not a JSON object".to_owned(),
            );
        }
    };
    if let Some(Value::Array(recs)) = member(&d, "records").cloned() {
        let recs = recs
            .into_iter()
            .map(|r| {
                let mut out = vec![("in".to_owned(), hide_values(member(&r, "in")))];
                let outs = match member(&r, "out") {
                    Some(Value::Array(os)) => os.iter().map(|o| hide_values(Some(o))).collect(),
                    _ => Vec::new(),
                };
                out.push(("out".to_owned(), Value::Array(outs)));
                if let Some(e @ Value::String(s)) = member(&r, "error") {
                    if !s.is_empty() {
                        out.push(("error".to_owned(), e.clone()));
                    }
                }
                Value::Object(out)
            })
            .collect();
        set(&mut d, "records", Value::Array(recs));
    }
    set(&mut d, "values", Value::String(VALUES_HIDDEN.to_owned()));
    // The answer's members by name, as Go writes a map; each record's as fit's struct has them.
    if let Value::Object(ms) = &mut d {
        ms.sort_by(|a, b| a.0.cmp(&b.0));
    }
    Ok(compact(&d))
}

fn sync_dead_letters(c: &Call<'_>) -> Result<String, String> {
    let path = pipeline_path(&c.str("pipeline")?)?;
    let after = c.uint("after")?;
    let limit = limit_arg(c, DEFAULT_LETTERS, MAX_LETTERS)?;
    let mut q = Vec::new();
    if after > 0 {
        q.push(format!("after={after}"));
    }
    q.push(format!("limit={}", query_escape(&limit.to_string())));
    let body = c.a.api_json(
        "GET",
        &format!("{path}/dead-letters?{}", q.join("&")),
        Vec::new(),
    )?;
    if c.settings.data.send_records {
        return Ok(compact_text(&body));
    }
    let mut d = match akit_config::value::parse(&body) {
        Ok(v @ Value::Object(_)) => v,
        _ => {
            return Err(
                "the dead letters' answer is not what it should be: it is not a JSON object"
                    .to_owned(),
            );
        }
    };
    if let Some(Value::Array(letters)) = member(&d, "letters").cloned() {
        let letters = letters
            .into_iter()
            .map(|mut l| {
                if member(&l, "record").is_some() {
                    let r = hide_values(member(&l, "record"));
                    set(&mut l, "record", r);
                }
                l
            })
            .collect();
        set(&mut d, "letters", Value::Array(letters));
    }
    set(&mut d, "values", Value::String(VALUES_HIDDEN.to_owned()));
    Ok(compact(&sorted(d)))
}

/// The members of a record in its canonical JSON that hold values; the others (source,
/// namespace, op, `commit_time`, tx, position) say where it comes from, and stay.
const RECORD_PARTS: &[&str] = &["key", "before", "after"];
const RECORD_MEMBERS: &[&str] = &[
    "source",
    "namespace",
    "op",
    "commit_time",
    "tx",
    "position",
    "key",
    "before",
    "after",
];

/// `rec`, a record in its canonical JSON, with each value of its key, before and after replaced
/// by its kind: `"(string)"`, `"(int)"`, a map's members by name (fit's `hideValues`). A document
/// that is not a record's is hidden whole, by the same rule; none is `"(not JSON)"`.
pub(crate) fn hide_values(rec: Option<&Value>) -> Value {
    let Some(v) = rec else {
        return Value::String("(not JSON)".to_owned());
    };
    let v = v.clone();
    let is_record = matches!(&v, Value::Object(ms) if ms.iter().all(|(k, _)| RECORD_MEMBERS.contains(&k.as_str())));
    let out = match v {
        Value::Object(ms) if is_record => Value::Object(
            ms.into_iter()
                .map(|(k, x)| {
                    let x = if RECORD_PARTS.contains(&k.as_str()) {
                        kind_of(x)
                    } else {
                        x
                    };
                    (k, x)
                })
                .collect(),
        ),
        other => kind_of(other),
    };
    sorted(out)
}

/// The kinds a value's canonical JSON names in an object of one member.
const CANONICAL_KINDS: &[&str] = &[
    "int", "uint", "float", "decimal", "bytes", "time", "date", "json",
];

/// `v`, a value in its canonical JSON (or plain JSON), with every leaf replaced by its kind.
fn kind_of(v: Value) -> Value {
    match v {
        Value::Null => Value::Null,
        Value::Bool(_) => Value::String("(bool)".to_owned()),
        Value::Number(_) => Value::String("(number)".to_owned()),
        Value::String(_) => Value::String("(string)".to_owned()),
        Value::Array(xs) => Value::Array(xs.into_iter().map(kind_of).collect()),
        Value::Object(ms) => {
            if let [(k, inner)] = ms.as_slice() {
                if CANONICAL_KINDS.contains(&k.as_str()) {
                    return Value::String(format!("({k})"));
                }
                if k == "map" {
                    if let Value::Object(_) = inner {
                        return Value::Object(vec![(
                            "map".to_owned(),
                            kind_members(inner.clone()),
                        )]);
                    }
                }
            }
            kind_members(Value::Object(ms))
        }
    }
}

/// The members of the object `m`, each value as its kind.
fn kind_members(m: Value) -> Value {
    match m {
        Value::Object(ms) => Value::Object(ms.into_iter().map(|(k, x)| (k, kind_of(x))).collect()),
        other => kind_of(other),
    }
}
