//! `akit sync status|pause|resume|snapshot|checkpoint|test|dry-run|dead-letters` (I195, I196, fit's
//! `cli/syncadmin.go`, its I188): the pipelines of a running akit seen and steered through its
//! Admin API, which the bootstrap config's `admin` names, as `akit token` and `akit bt` reach it.
//! Exits 1 when the Admin API refuses or a connection test fails, 2 when used wrongly.

use std::fmt::Write as _;
use std::process::ExitCode;
use std::time::Duration;

use akio_http::Method;
use akit_config::value::{Value, write_string};

use crate::cli::bt::table;
use crate::cli::token::{Api, Given};
use crate::flags::{self, Spec};

pub(crate) const USAGE: &str = "\
Usage: akit sync <command> [flags] [<pipeline>]

Run one pipeline on its own:

	akit sync run [-c config]... [--once] <pipeline>    (akit sync run -h)

See and steer the pipelines of a running akit, through its Admin API:

	akit sync status [<pipeline>]           every pipeline's state, or one's in full
	akit sync pause <pipeline>              hold its source; what it read is written
	akit sync resume <pipeline>             let it go on; one stopped on an error
	                                        starts again from its checkpoint
	akit sync snapshot [-confirm] <pipeline>
	                                        read its source again from the start
	akit sync checkpoint <pipeline>         show its checkpoint
	akit sync checkpoint -set JSON [-confirm] <pipeline>
	akit sync checkpoint -reset [-confirm] <pipeline>
	                                        set it, or remove it, and restart the
	                                        pipeline from there
	akit sync test <pipeline>               test its connectors' connections
	akit sync dry-run [-limit N] [-wait D] [-from-start] <pipeline>
	                                        read its first records through its
	                                        transforms, writing nothing
	akit sync dead-letters [-after ID] [-limit N] <pipeline>
	                                        list the dead letters its dead_letters
	                                        sink keeps
	akit sync dead-letters -replay [-all] <pipeline> [ID...]
	                                        write them, or every one, to the
	                                        sinks they failed at again, and drop
	                                        those written; the pipeline stops
	                                        meanwhile and starts again after
	akit sync dead-letters -drop [-all] <pipeline> [ID...]
	                                        drop them, or every one

A change of the checkpoint that would skip or replay records is refused
without -confirm. Every command takes -c, the bootstrap config whose admin
says where the Admin API is, -timeout, -json and the TLS flags of akit
token. Exits 1 when the Admin API refuses, or a connection test fails.
";

const COMMON: &[Spec] = &[
    Spec {
        name: "c",
        bool: false,
        usage: "the bootstrap config file, or a directory of them, akit was started with, whose admin says where its Admin API is (akit.json when none is given); give -c again for more, which are merged",
    },
    Spec {
        name: "timeout",
        bool: false,
        usage: "how long akit sync waits for the Admin API (default 1m30s)",
    },
    Spec {
        name: "ca",
        bool: false,
        usage: "with admin.cert_file, a PEM file with the CAs the Admin API's certificate is verified with",
    },
    Spec {
        name: "server-name",
        bool: false,
        usage: "with admin.cert_file, the name the Admin API's certificate is verified for",
    },
    Spec {
        name: "cert",
        bool: false,
        usage: "with admin.client_ca_file, a PEM file with the client certificate akit sync presents",
    },
    Spec {
        name: "key",
        bool: false,
        usage: "the private key of -cert",
    },
    Spec {
        name: "json",
        bool: true,
        usage: "print the Admin API's answer as JSON",
    },
];

const SNAPSHOT: &[Spec] = &[Spec {
    name: "confirm",
    bool: true,
    usage: "read the source again although the sinks have its records",
}];

const CHECKPOINT: &[Spec] = &[
    Spec {
        name: "confirm",
        bool: true,
        usage: "set or reset the checkpoint although that skips or replays records",
    },
    Spec {
        name: "set",
        bool: false,
        usage: "the position to set, JSON in the source's own form, as akit sync checkpoint shows it",
    },
    Spec {
        name: "reset",
        bool: true,
        usage: "remove the checkpoint: the source starts where its params say",
    },
];

const DRY_RUN: &[Spec] = &[
    Spec {
        name: "limit",
        bool: false,
        usage: "how many source records to read (10 when 0, at most 1000)",
    },
    Spec {
        name: "wait",
        bool: false,
        usage: "how long to wait for them (5s when 0, at most 1m0s)",
    },
    Spec {
        name: "from-start",
        bool: true,
        usage: "read from where the source starts, not from the checkpoint",
    },
];

const DEAD_LETTERS: &[Spec] = &[
    Spec {
        name: "after",
        bool: false,
        usage: "list the dead letters after this id",
    },
    Spec {
        name: "limit",
        bool: false,
        usage: "how many to list (100 when 0, at most 1000)",
    },
    Spec {
        name: "replay",
        bool: true,
        usage: "replay the dead letters named, or every one with -all",
    },
    Spec {
        name: "drop",
        bool: true,
        usage: "drop the dead letters named, or every one with -all",
    },
    Spec {
        name: "all",
        bool: true,
        usage: "with -replay or -drop, every dead letter",
    },
];

/// The commands this module runs.
pub(crate) const COMMANDS: &[&str] = &[
    "status",
    "pause",
    "resume",
    "snapshot",
    "checkpoint",
    "test",
    "dry-run",
    "dead-letters",
];

fn usage_error(cmd: &str, msg: &str) -> ExitCode {
    eprintln!("akit sync {cmd}: {msg}");
    ExitCode::from(2)
}

/// Percent-encodes a path segment.
fn enc(s: &str) -> String {
    let mut out = String::new();
    for c in s.bytes() {
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(c));
        } else {
            let _ = write!(out, "%{c:02X}");
        }
    }
    out
}

/// `akit sync <cmd>` of the Admin API's.
pub(crate) fn run(cmd: &str, args: &[String]) -> ExitCode {
    let specs: Vec<Spec> = match cmd {
        "snapshot" => [COMMON, SNAPSHOT].concat(),
        "checkpoint" => [COMMON, CHECKPOINT].concat(),
        "dry-run" => [COMMON, DRY_RUN].concat(),
        "dead-letters" => [COMMON, DEAD_LETTERS].concat(),
        _ => COMMON.to_vec(),
    };
    let (given, mut names) = match flags::parse_args(&format!("sync {cmd}"), args, &specs) {
        Ok((f, n)) => (Given(f), n),
        Err(u) => {
            eprintln!("{}", u.0);
            return ExitCode::from(2);
        }
    };
    let flag = |n: &str| given.0.iter().any(|(k, _)| *k == n);
    let on = |n: &str| given.get(n) == "true";
    // dead-letters: the names after the pipeline's are the letters' ids.
    let mut ids: Vec<u64> = Vec::new();
    if cmd == "dead-letters" && names.len() > 1 {
        for a in names.split_off(1) {
            match a.parse() {
                Ok(id) => ids.push(id),
                Err(_) => return usage_error(cmd, &format!("{a:?} is not a dead letter's id")),
            }
        }
    }
    let (replay, drop_letters, all) = (on("replay"), on("drop"), on("all"));
    if replay && drop_letters {
        return usage_error(cmd, "give -replay or -drop, not both");
    }
    if (replay || drop_letters) && all == !ids.is_empty() {
        return usage_error(cmd, "name the dead letters by their ids, or give -all");
    }
    if !replay && !drop_letters && (all || !ids.is_empty()) {
        return usage_error(cmd, "ids and -all go with -replay or -drop");
    }
    let after = match given.get("after") {
        "" => 0u64,
        a => match a.parse::<u64>() {
            Ok(n) => n,
            Err(_) => return usage_error(cmd, &format!("invalid value {a:?} for flag -after")),
        },
    };
    let set = given.get("set").to_owned();
    if names.len() > 1 || (names.is_empty() && cmd != "status") {
        return usage_error(cmd, "name one pipeline");
    }
    if flag("set") && on("reset") {
        return usage_error(cmd, "give -set or -reset, not both");
    }
    if flag("set") && akit_config::value::parse(&set).is_err() {
        return usage_error(cmd, &format!("-set {set} is not JSON"));
    }
    let limit = match given.get("limit") {
        "" => 0u64,
        l => match l.parse::<u64>() {
            Ok(n) => n,
            Err(_) => return usage_error(cmd, &format!("invalid value {l:?} for flag -limit")),
        },
    };
    let wait = match given.get("wait") {
        "" => Duration::ZERO,
        w => match flags::parse_duration(w) {
            Some(d) => d,
            None => return usage_error(cmd, &format!("invalid value {w:?} for flag -wait")),
        },
    };
    let timeout = match given.get("timeout") {
        "" => Duration::from_secs(90),
        t => match flags::parse_duration(t) {
            Some(d) => d,
            None => return usage_error(cmd, &format!("invalid value {t:?} for flag -timeout")),
        },
    };
    let paths = crate::config_paths(&given.0);
    let api = match Api::new(&paths, &given, timeout) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("akit sync: {e}");
            return ExitCode::from(2);
        }
    };
    let mut path = "/sync/pipelines".to_owned();
    if let Some(n) = names.first() {
        path.push('/');
        path.push_str(&enc(n));
    }
    let mut method = Method::Get;
    let mut body: Option<String> = None;
    match cmd {
        "pause" | "resume" => {
            method = Method::Post;
            body = Some(format!("{{\"action\":\"{cmd}\"}}"));
        }
        "snapshot" => {
            method = Method::Post;
            body = Some(format!(
                "{{\"action\":\"snapshot\",\"confirm\":{}}}",
                on("confirm")
            ));
        }
        "checkpoint" => {
            path.push_str("/checkpoint");
            if flag("set") {
                method = Method::Put;
                body = Some(format!(
                    "{{\"position\":{},\"confirm\":{}}}",
                    set.trim(),
                    on("confirm")
                ));
            } else if on("reset") {
                method = Method::Delete;
                if on("confirm") {
                    path.push_str("?confirm=1");
                }
            }
        }
        "test" => {
            method = Method::Post;
            path.push_str("/test");
        }
        "dead-letters" => {
            path.push_str("/dead-letters");
            let mut q: Vec<String> = Vec::new();
            if replay {
                method = Method::Post;
                path.push_str("/replay");
                let list: Vec<String> = ids.iter().map(u64::to_string).collect();
                body = Some(format!("{{\"ids\":[{}],\"all\":{all}}}", list.join(",")));
            } else if drop_letters {
                method = Method::Delete;
                if all {
                    q.push("all=1".into());
                }
                q.extend(ids.iter().map(|id| format!("id={id}")));
            } else {
                if after > 0 {
                    q.push(format!("after={after}"));
                }
                if limit > 0 {
                    q.push(format!("limit={limit}"));
                }
            }
            if !q.is_empty() {
                path.push('?');
                path.push_str(&q.join("&"));
            }
        }
        "dry-run" => {
            method = Method::Post;
            path.push_str("/dry-run");
            let mut b = format!("{{\"limit\":{limit}");
            if !wait.is_zero() {
                b.push_str(",\"timeout\":");
                write_string(&mut b, &akit_config::duration::format(wait));
            }
            if on("from-start") {
                b.push_str(",\"from\":\"start\"");
            }
            b.push('}');
            body = Some(b);
        }
        _ => {}
    }
    let res = api.call(method, &path, body);
    api.close();
    let (status, out) = match res {
        Ok(r) => r,
        Err(e) => {
            eprintln!("akit sync {cmd}: {e}");
            return ExitCode::FAILURE;
        }
    };
    if status != 200 {
        let msg = akit_config::value::parse(&out)
            .ok()
            .and_then(|v| match v.get("error") {
                Some(Value::String(s)) => Some(s.clone()),
                _ => None,
            })
            .unwrap_or_else(|| out.trim().to_owned());
        let hint = if status == 409 {
            "; give -confirm to go ahead"
        } else {
            ""
        };
        eprintln!("akit sync {cmd}: the Admin API answered {status}: {msg}{hint}");
        return ExitCode::FAILURE;
    }
    if on("json") {
        print!("{out}");
        return ExitCode::SUCCESS;
    }
    let v = akit_config::value::parse(&out).unwrap_or(Value::Null);
    let (text, err, ok) = print(cmd, &v);
    print!("{text}");
    if !err.is_empty() {
        eprint!("{err}");
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `v` as compact JSON, as Go prints a `json.RawMessage` the Admin API compacted.
fn compact(v: &Value) -> String {
    let mut b = String::new();
    write_compact(&mut b, v);
    b
}

fn write_compact(b: &mut String, v: &Value) {
    match v {
        Value::Null => b.push_str("null"),
        Value::Bool(t) => b.push_str(if *t { "true" } else { "false" }),
        Value::Number(n) => b.push_str(n),
        Value::String(s) => write_string(b, s),
        Value::Array(a) => {
            b.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                write_compact(b, x);
            }
            b.push(']');
        }
        Value::Object(m) => {
            b.push('{');
            for (i, (k, x)) in m.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                write_string(b, k);
                b.push(':');
                write_compact(b, x);
            }
            b.push('}');
        }
    }
}

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn n(v: &Value, k: &str) -> f64 {
    match v.get(k) {
        Some(Value::Number(n)) => n.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// A count member, as written.
fn i(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::Number(n)) => n.clone(),
        _ => "0".to_owned(),
    }
}

fn b(v: &Value, k: &str) -> bool {
    matches!(v.get(k), Some(Value::Bool(true)))
}

/// A time as Go's `Format(time.RFC3339)` writes one decoded from its JSON: the fraction dropped.
fn rfc3339(t: &str) -> String {
    match (t.find('.'), t.rfind(['Z', '+', '-'])) {
        (Some(dot), Some(zone)) if zone > dot => format!(
            "{}{}",
            t.get(..dot).unwrap_or_default(),
            t.get(zone..).unwrap_or_default()
        ),
        _ => t.to_owned(),
    }
}

/// A lag in seconds as fit's `lagText`: Go's duration, to the millisecond; `-` for none.
fn lag_text(sec: f64) -> String {
    if sec == 0.0 || !sec.is_finite() || sec < 0.0 {
        return "-".to_owned();
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ms = (sec * 1000.0).round() as u64;
    akit_config::duration::format(Duration::from_millis(ms))
}

/// What printing `cmd`'s answer `v` writes to stdout and to stderr, and whether the command
/// succeeded (fit's `printSync`).
pub(crate) fn print(cmd: &str, v: &Value) -> (String, String, bool) {
    let mut out = String::new();
    let mut err = String::new();
    let mut ok = true;
    match cmd {
        "status" => match v.get("pipelines") {
            Some(Value::Array(ps)) => out.push_str(&status_table(ps)),
            _ => out.push_str(&status_text(v)),
        },
        "pause" | "resume" | "snapshot" => out.push_str(&status_text(v)),
        "checkpoint" => match v.get("checkpoint") {
            Some(c @ Value::Object(_)) => {
                let pos = c.get("position").map_or_else(String::new, compact);
                let _ = writeln!(out, "position {pos}\nsaved    {}", rfc3339(&s(c, "saved")));
                if let Some(j @ Value::Object(_)) = c.get("job") {
                    let _ = writeln!(
                        out,
                        "job      {} read, {} written, {} failed",
                        i(j, "read"),
                        i(j, "written"),
                        i(j, "failed")
                    );
                }
            }
            _ if !s(v, "state").is_empty() => {
                let _ = writeln!(
                    out,
                    "the checkpoint is removed; the pipeline is {}",
                    s(v, "state")
                );
            }
            _ => out.push_str("no checkpoint yet\n"),
        },
        "dead-letters" => {
            if v.get("dropped").is_some() {
                let _ = writeln!(out, "{} dead letters dropped", i(v, "dropped"));
            } else if let Some(st @ Value::Object(_)) = v.get("store") {
                let mut rows = vec![vec![
                    "ID".into(),
                    "SAVED".into(),
                    "AT".into(),
                    "ATTEMPTS".into(),
                    "ERROR".into(),
                ]];
                if let Some(Value::Array(ls)) = v.get("letters") {
                    for l in ls {
                        rows.push(vec![
                            i(l, "id"),
                            rfc3339(&s(l, "saved")),
                            s(l, "at"),
                            i(l, "attempts"),
                            s(l, "error").trim().to_owned(),
                        ]);
                        rows.push(vec![
                            String::new(),
                            l.get("record").map_or_else(String::new, compact),
                        ]);
                    }
                }
                out.push_str(&table(&rows));
                let more = if b(v, "more") {
                    "; more after the last, with -after"
                } else {
                    ""
                };
                let _ = writeln!(
                    out,
                    "{} dead letters kept ({} of {} bytes, at most {}) in {}{more}",
                    i(st, "kept"),
                    i(st, "bytes"),
                    i(st, "max_bytes"),
                    i(st, "max_records"),
                    s(st, "path")
                );
            } else {
                let n = match v.get("replayed") {
                    Some(Value::Array(a)) => a.len(),
                    _ => 0,
                };
                let _ = writeln!(out, "{n} dead letters replayed and dropped");
                if let Some(Value::Array(fs)) = v.get("failed") {
                    for f in fs {
                        let _ = writeln!(err, "dead letter {} kept: {}", i(f, "id"), s(f, "error"));
                    }
                    ok = fs.is_empty();
                }
            }
        }
        "test" => {
            let mut rows = vec![vec!["PART".into(), "MODULE".into(), "RESULT".into()]];
            if let Some(Value::Array(rs)) = v.get("results") {
                for r in rs {
                    let res = if !b(r, "tested") {
                        format!("not tested: {}", s(r, "error"))
                    } else if !b(r, "ok") {
                        format!("failed: {}", s(r, "error"))
                    } else {
                        "ok".to_owned()
                    };
                    rows.push(vec![s(r, "part"), s(r, "module"), res]);
                    if let Some(Value::Array(ws)) = r.get("warnings") {
                        for w in ws {
                            if let Value::String(w) = w {
                                rows.push(vec![
                                    String::new(),
                                    String::new(),
                                    format!("warning: {w}"),
                                ]);
                            }
                        }
                    }
                }
            }
            out.push_str(&table(&rows));
            if !b(v, "ok") {
                err.push_str("akit sync test: a connection test failed\n");
                ok = false;
            }
        }
        "dry-run" => {
            let recs = match v.get("records") {
                Some(Value::Array(rs)) => rs.as_slice(),
                _ => &[],
            };
            for r in recs {
                let input = r.get("in").map_or_else(String::new, compact);
                let _ = writeln!(out, "in   {input}");
                if !s(r, "error").is_empty() {
                    let _ = writeln!(out, "  error {}", s(r, "error"));
                }
                if let Some(Value::Array(os)) = r.get("out") {
                    for o in os {
                        let _ = writeln!(out, "  out {}", compact(o));
                    }
                }
            }
            let mut end = format!("{} records read", recs.len());
            if b(v, "ended") {
                end.push_str(", to the source's end");
            } else if b(v, "timed_out") {
                end.push_str(", all there were before the wait ended");
            }
            let _ = writeln!(out, "{end}");
            if !s(v, "source_error").is_empty() {
                let _ = writeln!(
                    err,
                    "akit sync dry-run: the source failed: {}",
                    s(v, "source_error")
                );
                ok = false;
            }
        }
        _ => {}
    }
    (out, err, ok)
}

/// Every pipeline's state, a line each (fit's `printSyncTable`).
fn status_table(ps: &[Value]) -> String {
    if ps.is_empty() {
        return "no pipeline runs\n".to_owned();
    }
    let mut rows = vec![
        [
            "PIPELINE", "STATE", "READ", "ACKED", "FAILED", "RATE/S", "LAG", "QUEUE", "ERRORS",
        ]
        .iter()
        .map(|c| (*c).to_owned())
        .collect::<Vec<_>>(),
    ];
    for p in ps {
        let queue = p
            .get("queue")
            .map_or_else(|| "0".to_owned(), |q| i(q, "records"));
        rows.push(vec![
            s(p, "name"),
            s(p, "state"),
            i(p, "read"),
            i(p, "acknowledged"),
            i(p, "failed"),
            format!("{:.1}", n(p, "throughput")),
            lag_text(n(p, "lag_seconds")),
            queue,
            i(p, "errors"),
        ]);
    }
    table(&rows)
}

/// One pipeline's state in full (fit's `printSyncStatus`).
fn status_text(v: &Value) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "pipeline   {}\nstate      {}",
        s(v, "name"),
        s(v, "state")
    );
    if let Some(c) = v.get("checkpoint") {
        let _ = writeln!(out, "checkpoint {}", compact(c));
    }
    let _ = writeln!(
        out,
        "records    {} read, {} acknowledged, {} failed, {:.1}/s",
        i(v, "read"),
        i(v, "acknowledged"),
        i(v, "failed"),
        n(v, "throughput")
    );
    if let Some(q) = v.get("queue") {
        let _ = writeln!(
            out,
            "queue      {} of {} records, {} of {} bytes",
            i(q, "records"),
            i(q, "max_records"),
            i(q, "bytes"),
            i(q, "max_bytes")
        );
    }
    if n(v, "lag_seconds") > 0.0 {
        let _ = writeln!(
            out,
            "lag        {}, last commit {}",
            lag_text(n(v, "lag_seconds")),
            rfc3339(&s(v, "last_commit"))
        );
    }
    if let Some(l @ Value::Object(_)) = v.get("source_lag") {
        let _ = writeln!(
            out,
            "behind     {} {}, as of {}",
            i(l, "behind"),
            s(l, "unit"),
            rfc3339(&s(l, "at"))
        );
    }
    if let Some(Value::Array(sinks)) = v.get("sinks") {
        for k in sinks {
            let _ = writeln!(
                out,
                "sink {:<5} {} records, {} bytes in {} batches; {} errors, {} retries, {} failed",
                s(k, "name"),
                i(k, "records"),
                i(k, "bytes"),
                i(k, "batches"),
                i(k, "errors"),
                i(k, "retries"),
                i(k, "failed")
            );
        }
    }
    if let Some(d @ Value::Object(_)) = v.get("dead_letters") {
        let _ = write!(
            out,
            "dead       {} written, {} not written, {} replayed",
            i(d, "written"),
            i(d, "not_written"),
            i(d, "replayed")
        );
        if let Some(st @ Value::Object(_)) = d.get("store") {
            let _ = write!(out, "; {} kept of {}", i(st, "kept"), i(st, "max_records"));
        }
        out.push('\n');
    }
    if let Some(j @ Value::Object(_)) = v.get("job") {
        let _ = write!(
            out,
            "job        {} read, {} written, {} failed",
            i(j, "read"),
            i(j, "written"),
            i(j, "failed")
        );
        if let Some(Value::Array(c)) = j.get("chunks") {
            if !c.is_empty() {
                let _ = write!(out, ", {} of {} chunks", i(j, "chunks_done"), c.len());
            }
        }
        if !s(j, "eta").is_empty() {
            let _ = write!(out, ", ETA {}", s(j, "eta"));
        }
        out.push('\n');
    }
    if !s(v, "next").is_empty() {
        let _ = writeln!(out, "next       {}", rfc3339(&s(v, "next")));
    }
    if n(v, "errors") > 0.0 || !s(v, "error").is_empty() {
        let _ = writeln!(
            out,
            "errors     {}, the last: {}",
            i(v, "errors"),
            s(v, "error").trim()
        );
    }
    out
}

#[cfg(test)]
mod tests;
