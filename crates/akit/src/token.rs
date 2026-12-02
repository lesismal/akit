//! `akit token` (I100), as fit's `fit token` (`cli/token.go`): the link tokens a running akit's
//! listeners issue, which the tunnel's nodes and proxies and the LLM mesh's peers link with,
//! managed through its Admin API (`/tokens`, fit's decision 035).
//!
//! The command reads the bootstrap config's `admin` to find the API: its address (a Unix socket
//! too), its token from `token_file`, and TLS when it has `cert_file`. Requests go out on akio's
//! HTTP client, on an engine of the command's own, and are waited for here, off any I/O thread.

use std::process::ExitCode;
use std::time::Duration;

use akio_http::Method;
use akit_config::value::{Value, write_string};
use akit_module::adminclient::{Api, Given, parse_rfc3339};

use crate::flags::{self, Spec};

const USAGE: &str = "Usage: akit token <list|create|expiry|revoke> [flags]

Manage the link tokens a running akit's listeners issue, which the tunnel's
nodes and proxies and the LLM mesh's peers link with in place of a shared
password, through its Admin API. The roles that issue them are tunnel.hub,
llm.hub, llm.node and llm.proxy.

\takit token list   [-role R]                    the tokens, their expiry, last use,
\t                                               members and links
\takit token create -role R -name N [-note T] [-ttl 30d | -expires TIME]
\t                                               issue one: the token is printed on
\t                                               standard output, this once
\takit token expiry -role R -id ID (-ttl 30d | -expires TIME | -never)
\takit token revoke -role R -id ID               its links close at once

Every command takes -c, -timeout, -ca, -server-name, -cert, -key and -json.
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
        usage: "how long akit token waits for the Admin API (default 1m0s)",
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
        usage: "with admin.client_ca_file, a PEM file with the client certificate akit token presents",
    },
    Spec {
        name: "key",
        bool: false,
        usage: "the private key of -cert",
    },
    Spec {
        name: "role",
        bool: false,
        usage: "the role whose listener issues the tokens: tunnel.hub, llm.hub, llm.node or llm.proxy",
    },
    Spec {
        name: "id",
        bool: false,
        usage: "the token's ID, 16 hex digits, as akit token list shows it",
    },
    Spec {
        name: "json",
        bool: true,
        usage: "print the Admin API's answer as JSON",
    },
];

const CREATE: &[Spec] = &[
    Spec {
        name: "name",
        bool: false,
        usage: "what the token is for, as the pages list it (required)",
    },
    Spec {
        name: "note",
        bool: false,
        usage: "anything else about the token",
    },
];

const EXPIRY: &[Spec] = &[
    Spec {
        name: "ttl",
        bool: false,
        usage: "how long the token is good for, from now: a duration, as 720h, or days, as 30d",
    },
    Spec {
        name: "expires",
        bool: false,
        usage: "when the token expires, as RFC 3339, as 2027-01-01T00:00:00Z",
    },
];

const NEVER: &[Spec] = &[Spec {
    name: "never",
    bool: true,
    usage: "the token never expires",
}];

fn usage_error(cmd: &str, msg: &str) -> ExitCode {
    eprintln!("akit token {cmd}: {msg}");
    ExitCode::from(2)
}

/// `akit token <cmd> [flags]`.
pub(crate) fn token(args: &[String]) -> ExitCode {
    let Some((cmd, rest)) = args.split_first() else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    let cmd = cmd.as_str();
    if matches!(cmd, "-h" | "-help" | "--help" | "help") {
        eprint!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let specs: Vec<Spec> = match cmd {
        "create" => [COMMON, CREATE, EXPIRY].concat(),
        "expiry" => [COMMON, EXPIRY, NEVER].concat(),
        "list" | "revoke" => COMMON.to_vec(),
        other => {
            eprint!("akit token: unknown command {other:?}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let given = match flags::parse(&format!("token {cmd}"), rest, &specs) {
        Ok(f) => Given(f),
        Err(u) => {
            eprintln!("{}", u.0);
            return ExitCode::from(2);
        }
    };
    let (role, id, name) = (given.get("role"), given.get("id"), given.get("name"));
    let (ttl, expires) = (given.get("ttl"), given.get("expires"));
    let never = given.get("never") == "true";
    let problem = match () {
        () if cmd != "list" && role.is_empty() => Some("-role is required"),
        () if matches!(cmd, "expiry" | "revoke") && id.is_empty() => Some("-id is required"),
        () if cmd == "create" && name.trim().is_empty() => Some("-name is required"),
        () if !ttl.is_empty() && !expires.is_empty() => Some("give -ttl or -expires, not both"),
        () if cmd == "expiry" && ttl.is_empty() && expires.is_empty() && !never => {
            Some("give -ttl, -expires or -never")
        }
        () if cmd == "expiry" && never && (!ttl.is_empty() || !expires.is_empty()) => {
            Some("-never takes no -ttl or -expires")
        }
        () => None,
    };
    if let Some(p) = problem {
        return usage_error(cmd, p);
    }
    if !ttl.is_empty() {
        if let Err(e) = akit_roles::linktoken::parse_ttl(ttl) {
            return usage_error(cmd, &e);
        }
    }
    let expires_at = if expires.is_empty() {
        0
    } else {
        match parse_rfc3339(expires) {
            Some(t) => t,
            None => {
                return usage_error(
                    cmd,
                    &format!(
                        "-expires {expires:?} is not an RFC 3339 time, as 2027-01-01T00:00:00Z"
                    ),
                );
            }
        }
    };
    let timeout = match given.get("timeout") {
        "" => Duration::from_secs(60),
        t => match flags::parse_duration(t) {
            Some(d) => d,
            None => return usage_error(cmd, &format!("invalid value {t:?} for flag -timeout")),
        },
    };
    let enc = |s: &str| s.replace('%', "%25").replace('/', "%2F");
    let (method, path, body) = match cmd {
        "list" if role.is_empty() => (Method::Get, "/tokens".to_owned(), None),
        "list" => (Method::Get, format!("/tokens/{}", enc(role)), None),
        "create" => {
            let mut b = String::from("{\"name\":");
            write_string(&mut b, name);
            for (k, v) in [("note", given.get("note")), ("ttl", ttl)] {
                if !v.is_empty() {
                    b.push_str(&format!(",\"{k}\":"));
                    write_string(&mut b, v);
                }
            }
            if expires_at != 0 {
                b.push_str(&format!(",\"expires_at\":{expires_at}"));
            }
            b.push('}');
            (Method::Post, format!("/tokens/{}", enc(role)), Some(b))
        }
        "expiry" => {
            let mut b = String::from("{");
            if !ttl.is_empty() {
                b.push_str("\"ttl\":");
                write_string(&mut b, ttl);
            } else if expires_at != 0 {
                b.push_str(&format!("\"expires_at\":{expires_at}"));
            }
            b.push('}');
            (
                Method::Patch,
                format!("/tokens/{}/{}", enc(role), enc(id)),
                Some(b),
            )
        }
        _ => (
            Method::Delete,
            format!("/tokens/{}/{}", enc(role), enc(id)),
            None,
        ),
    };
    let paths = crate::config_paths(&given.0);
    let api = match Api::new(&paths, &given, timeout) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("akit token: {e}");
            return ExitCode::from(2);
        }
    };
    let out = api.call(method, &path, body);
    api.close();
    let (status, out) = match out {
        Ok(r) => r,
        Err(e) => {
            eprintln!("akit token {cmd}: {e}");
            return ExitCode::from(1);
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
        eprintln!("akit token {cmd}: the Admin API answered {status}: {msg}");
        return ExitCode::from(1);
    }
    if given.get("json") == "true" {
        print!("{out}");
        return ExitCode::SUCCESS;
    }
    print_answer(cmd, role, &out)
}

/// Prints an answer as fit's `printToken` does.
fn print_answer(cmd: &str, role: &str, out: &str) -> ExitCode {
    let Ok(v) = akit_config::value::parse(out) else {
        eprintln!("akit token {cmd}: the Admin API's answer is not JSON: {out}");
        return ExitCode::from(1);
    };
    let s = |v: &Value, k: &str| match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let n = |v: &Value, k: &str| match v.get(k) {
        Some(Value::Number(n)) => n.parse::<i64>().unwrap_or(0),
        _ => 0,
    };
    match cmd {
        "create" => {
            let token = s(&v, "token");
            if token.is_empty() {
                eprintln!("akit token create: the Admin API's answer is not a token: {out}");
                return ExitCode::from(1);
            }
            println!("{token}");
            eprintln!(
                "akit token create: {role} issued token {} ({:?}), {}; it is shown this once: give it to the member as its token",
                s(&v, "id"),
                s(&v, "name"),
                akit_roles::linktoken::expires_text(n(&v, "expires_at"))
            );
        }
        "expiry" => println!(
            "{role}: token {} now {}",
            s(&v, "id"),
            akit_roles::linktoken::expires_text(n(&v, "expires_at"))
        ),
        "revoke" => println!("{role}: token revoked; its links are closed"),
        _ => {
            let mut lists: Vec<(String, Vec<Value>)> = Vec::new();
            match (v.get("roles"), v.get("tokens")) {
                (Some(Value::Object(roles)), _) => {
                    for (r, l) in roles {
                        if let Value::Array(items) = l {
                            lists.push((r.clone(), items.clone()));
                        }
                    }
                }
                (_, Some(Value::Array(items))) => lists.push((role.to_owned(), items.clone())),
                _ => {}
            }
            if lists.iter().all(|(_, l)| l.is_empty()) {
                println!("no tokens");
            }
            for (r, items) in lists {
                for t in items {
                    let members = match t.get("members") {
                        Some(Value::Array(m)) => m
                            .iter()
                            .filter_map(|m| match m {
                                Value::String(s) => Some(s.as_str()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join(","),
                        _ => String::new(),
                    };
                    let links = match t.get("links") {
                        Some(Value::Array(l)) => l.len(),
                        _ => 0,
                    };
                    let last = match n(&t, "last_used") {
                        0 => "never".to_owned(),
                        at => akit_roles::linktoken::rfc3339(at),
                    };
                    println!(
                        "{r}\t{}\t{}\t{}\tlast used {last}\tmembers {}\tlinks {links}",
                        s(&t, "id"),
                        s(&t, "name"),
                        akit_roles::linktoken::expires_text(n(&t, "expires_at")),
                        if members.is_empty() { "-" } else { &members },
                    );
                }
            }
        }
    }
    ExitCode::SUCCESS
}
