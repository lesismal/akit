//! The MCP server's tests, fit's `assistant/mcp` tests: a client of either revision against the
//! server, as the console serves it, on the Admin API's stand-in, with tokens made on the MCP
//! page; and tools that wait for their gate, or for their call to end.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines
)]

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::Duration;

use akio::{Config as EngineConfig, Engine, Listener};
use akio_http::Context;
use akit_config::assistant::Level;
use akit_config::value::{Value, parse};
use akit_roles::pages::Module;

use super::rpc::{
    CODE_HEADER_MISMATCH, CODE_INVALID_PARAMS, CODE_INVALID_REQUEST,
    CODE_LEGACY_RESOURCE_NOT_FOUND, CODE_METHOD_NOT_FOUND, CODE_UNSUPPORTED_VERSION, HEADER_METHOD,
    HEADER_NAME, HEADER_SESSION, HEADER_VERSION, META_PROTOCOL_VERSION, META_SERVER_INFO,
    VERSION_MODERN, header_value,
};
use super::tokens::{SECTION as TOKENS_SECTION, TOKEN_PREFIX, Tokens, hash_of};
use super::{Live, PATH, docs, effective};
use crate::registry::{Call, Kind, Tool};
use crate::testkit::{self, Fake, Logs, Mem, SECRET, arr, dechunk, s};
use crate::{Assistant, Options};

#[path = "../../../akit-listener/tests/support/stall.rs"]
mod stall;

// --- Tools that wait ---

/// The gates of the waiting tools, by the key a call names in its argument `gate`: whether it
/// is open, the tools started, and the calls given up on.
#[derive(Default)]
struct Gates {
    open: HashSet<String>,
    started: HashMap<String, usize>,
    cancelled: HashMap<String, u32>,
}

static GATES: LazyLock<Mutex<Gates>> = LazyLock::new(Mutex::default);
static GATES_CHANGED: Condvar = Condvar::new();

/// Wakes the waiting tools, as a call ends: those whose call was given up on return.
pub(crate) fn wake() {
    let _g = GATES.lock().unwrap();
    GATES_CHANGED.notify_all();
}

fn wait_gates(what: &str, cond: impl Fn(&Gates) -> bool) {
    let g = GATES.lock().unwrap();
    let (_g, t) = GATES_CHANGED
        .wait_timeout_while(g, Duration::from_secs(30), |g| !cond(g))
        .unwrap();
    assert!(!t.timed_out(), "{what}: not by 30s");
}

fn open_gate(key: &str) {
    GATES.lock().unwrap().open.insert(key.to_owned());
    GATES_CHANGED.notify_all();
}

fn started(g: &Gates, key: &str) -> usize {
    g.started.get(key).copied().unwrap_or(0)
}

fn cancelled(g: &Gates, key: &str) -> u32 {
    g.cancelled.get(key).copied().unwrap_or(0)
}

fn slow(c: &Call<'_>, name: &str) -> Result<String, String> {
    let key = c.str("gate")?;
    let mut g = GATES.lock().unwrap();
    *g.started.entry(key.clone()).or_default() += 1;
    GATES_CHANGED.notify_all();
    loop {
        if g.open.contains(&key) {
            return Ok(format!("{name} done"));
        }
        if c.expired() {
            *g.cancelled.entry(key).or_default() += 1;
            GATES_CHANGED.notify_all();
            return Err("given up on".to_owned());
        }
        g = GATES_CHANGED.wait(g).unwrap();
    }
}

/// What a client that reads nothing may take of a result before the engine's writes stall: the
/// engine's socket's send buffer grown to the kernel's ceiling (its receive side carries
/// nothing), the client's own pinned small, and the HTTP framing, generously
/// ([`stall::ceilings`]).
fn stall_bound() -> usize {
    stall::ceilings().0 + stall::PINNED + (1 << 20)
}

/// The result of `big_read`: 12 MiB, or twice [`stall_bound`] where the kernel's buffers may
/// grow further (36 MiB with gpu51's 16 MiB ceiling).
fn big() -> usize {
    static B: LazyLock<usize> = LazyLock::new(|| stall::payload(stall_bound(), 1 << 20, 12 << 20));
    *B
}

/// Settings whose `max_tool_result_bytes` takes [`big`] whole.
fn big_settings() -> String {
    settings(
        "{}",
        &format!(r#", "limits": {{"max_tool_result_bytes": {}}}"#, 2 * big()),
    )
}

fn gated_tools() -> Vec<Tool> {
    const OBJ: &str = r#"{"type":"object","properties":{"gate":{"type":"string"}}}"#;
    let tool = |name, group, level, run| Tool {
        name,
        group,
        level,
        description: "a test's",
        parameters: OBJ,
        max_bytes: 0,
        kind: Kind::Pool,
        enabled: None,
        run: Some(run),
    };
    vec![
        tool("slow_read", "test", Level::Read, |c| slow(c, "slow_read")),
        tool("slow_propose", "test", Level::Propose, |c| {
            slow(c, "slow_propose")
        }),
        tool("big_read", "test", Level::Read, |_| Ok("x".repeat(big()))),
        tool("panic_read", "test", Level::Read, |_| panic!("boom")),
        tool("page_read", "page", Level::Read, |_| Ok(String::new())),
    ]
}

// --- The fixture ---

/// The assistant's settings' members after its provider: ada applies, bob reads, and the MCP
/// server's `mcp`, with `extra` after.
fn settings(mcp: &str, extra: &str) -> String {
    format!(
        r#", "users": [{{"username": "ada", "level": "apply"}}, {{"username": "bob", "level": "read"}}], "mcp": {mcp}{extra}"#
    )
}

/// An assistant with an MCP server on the Admin API's stand-in, served over HTTP as the console
/// serves it: `/mcp` outside the session, the module's API at `/api/m/ai/` for the user named by
/// `X-Test-User`.
struct F {
    a: Assistant,
    addr: SocketAddr,
    logs: Logs,
    /// The connections closed.
    closed: Arc<(Mutex<u64>, Condvar)>,
    http: Engine,
}

impl Drop for F {
    fn drop(&mut self) {
        self.http.shutdown();
        self.http.wait();
    }
}

/// What changes the assistant's options before it starts.
type Tune = Box<dyn FnOnce(&mut Options)>;

/// What [`start_with`] is given beyond the settings.
#[derive(Default)]
struct With {
    store: Option<Arc<Mem>>,
    /// The engine's bound on a peer that reads nothing.
    write_timeout: Option<Duration>,
    tune: Option<Tune>,
}

fn start(extra: &str, store: Option<Arc<Mem>>) -> F {
    start_with(
        extra,
        With {
            store,
            ..With::default()
        },
    )
}

fn start_with(extra: &str, w: With) -> F {
    let logs = Logs::default();
    let mut o = testkit::options(
        "http://127.0.0.1:9",
        extra,
        Fake::new(&testkit::base()),
        w.store,
        &logs,
    );
    if let Some(t) = w.tune {
        t(&mut o);
    }
    let a = Assistant::build(o, gated_tools());
    let m = a.clone();
    let service = akio_http::serve(move |ctx: &mut Context| {
        if ctx.path() == PATH {
            m.serve_outside(ctx, PATH);
            return;
        }
        let user = ctx.header("X-Test-User").unwrap_or("ada").to_owned();
        let path = ctx
            .path()
            .strip_prefix("/api/m/ai")
            .unwrap_or("")
            .to_owned();
        m.serve(ctx, &user, &path);
    });
    let closed: Arc<(Mutex<u64>, Condvar)> = Arc::default();
    let c2 = Arc::clone(&closed);
    let mut cfg = EngineConfig::default();
    if w.write_timeout.is_some() {
        cfg.write_timeout = w.write_timeout;
    }
    let http = Engine::builder()
        .config(cfg)
        .io_threads(1)
        .listen(
            Listener::tcp("127.0.0.1:0".parse().unwrap())
                .threads(1)
                .on_close(move |_| {
                    *c2.0.lock().unwrap() += 1;
                    c2.1.notify_all();
                })
                .serve(service),
        )
        .build()
        .unwrap();
    http.start().unwrap();
    let addr = http.local_addrs()[0];
    F {
        a,
        addr,
        logs,
        closed,
        http,
    }
}

/// An answer of `/mcp`.
#[derive(Debug)]
struct Answer {
    status: u16,
    head: String,
    body: String,
    sse: bool,
    msg: Value,
    comments: usize,
}

impl Default for Answer {
    fn default() -> Answer {
        Answer {
            status: 0,
            head: String::new(),
            body: String::new(),
            sse: false,
            msg: Value::Null,
            comments: 0,
        }
    }
}

impl Answer {
    fn header(&self, name: &str) -> String {
        let want = format!("{}:", name.to_ascii_lowercase());
        self.head
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with(&want))
            .map(|l| l[want.len()..].trim().to_owned())
            .unwrap_or_default()
    }

    fn result(&self) -> Value {
        self.msg.get("result").cloned().unwrap_or(Value::Null)
    }

    fn code(&self) -> i64 {
        self.msg
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|c| match c {
                Value::Number(n) => n.parse().ok(),
                _ => None,
            })
            .unwrap_or(0)
    }

    /// A `tools/call` result's `isError`.
    fn is_error(&self) -> Option<bool> {
        match self.result().get("isError") {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    /// A `tools/call` result's text, its blocks joined.
    fn text(&self) -> String {
        arr(&self.result(), "content")
            .iter()
            .map(|c| s(c, "text").to_owned())
            .collect()
    }

    fn tools(&self) -> Vec<String> {
        arr(&self.result(), "tools")
            .iter()
            .map(|t| s(t, "name").to_owned())
            .collect()
    }
}

/// A request of the modern revision: its body and the headers a client sets, `params` a JSON
/// object.
fn modern_request(method: &str, params: &str) -> (String, Vec<(String, String)>) {
    let meta = format!(
        r#""_meta":{{"{META_PROTOCOL_VERSION}":"{VERSION_MODERN}","io.modelcontextprotocol/clientInfo":{{"name":"test","version":"1"}},"io.modelcontextprotocol/clientCapabilities":{{}}}}"#
    );
    let p = params.trim();
    let params = if p == "{}" || p.is_empty() {
        format!("{{{meta}}}")
    } else {
        format!("{{{meta},{}", &p[1..])
    };
    let body = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#);
    let mut h = vec![
        (HEADER_VERSION.to_owned(), VERSION_MODERN.to_owned()),
        (HEADER_METHOD.to_owned(), method.to_owned()),
    ];
    let v = parse(&params).unwrap();
    for k in ["name", "uri"] {
        if let Some(Value::String(n)) = v.get(k) {
            h.push((HEADER_NAME.to_owned(), n.clone()));
        }
    }
    (body, h)
}

/// The request `method` to `/mcp` with the token `tok`, `headers` set over a client's (one
/// empty removed).
fn request(method: &str, tok: &str, body: &str, headers: &[(String, String)]) -> String {
    let mut hs: Vec<(String, String)> = vec![
        ("Content-Type".into(), "application/json".into()),
        (
            "Accept".into(),
            "application/json, text/event-stream".into(),
        ),
    ];
    if !tok.is_empty() {
        hs.push(("Authorization".into(), format!("Bearer {tok}")));
    }
    for (k, v) in headers {
        hs.retain(|(x, _)| !x.eq_ignore_ascii_case(k));
        if !v.is_empty() {
            hs.push((k.clone(), v.clone()));
        }
    }
    let mut req = format!(
        "{method} {PATH} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in hs {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    req
}

fn answer_of(raw: &[u8]) -> Answer {
    let t = String::from_utf8_lossy(raw).into_owned();
    let Some((head, body)) = t.split_once("\r\n\r\n") else {
        return Answer {
            body: t,
            ..Answer::default()
        };
    };
    let mut a = Answer {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        head: head.to_owned(),
        ..Answer::default()
    };
    let body = if a
        .header("Transfer-Encoding")
        .eq_ignore_ascii_case("chunked")
    {
        dechunk(body)
    } else {
        body.to_owned()
    };
    if a.header("Content-Type").starts_with("text/event-stream") {
        a.sse = true;
        for l in body.lines() {
            if l.starts_with(':') {
                a.comments += 1;
            } else if let Some(d) = l.strip_prefix("data: ") {
                d.clone_into(&mut a.body);
            }
        }
    } else {
        a.body = body;
    }
    a.msg = parse(&a.body).unwrap_or(Value::Null);
    a
}

impl F {
    fn log_text(&self) -> String {
        self.logs.lock().unwrap().join("\n")
    }

    fn send(&self, method: &str, tok: &str, body: &str, headers: &[(String, String)]) -> Answer {
        let mut st = TcpStream::connect(self.addr).unwrap();
        st.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        st.write_all(request(method, tok, body, headers).as_bytes())
            .unwrap();
        let mut raw = Vec::new();
        let _ = st.read_to_end(&mut raw);
        answer_of(&raw)
    }

    fn post(&self, tok: &str, body: &str, headers: &[(&str, &str)]) -> Answer {
        let h: Vec<(String, String)> = headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        self.send("POST", tok, body, &h)
    }

    fn modern(&self, tok: &str, method: &str, params: &str) -> Answer {
        let (body, h) = modern_request(method, params);
        self.send("POST", tok, &body, &h)
    }

    /// A call whose stream has opened, on a connection of its own, which the caller reads or
    /// drops.
    fn open_call(&self, tok: &str, params: &str) -> TcpStream {
        let (body, h) = modern_request("tools/call", params);
        let mut st = TcpStream::connect(self.addr).unwrap();
        st.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        st.write_all(request("POST", tok, &body, &h).as_bytes())
            .unwrap();
        let mut got = Vec::new();
        let mut b = [0u8; 1024];
        while !String::from_utf8_lossy(&got).contains("waiting for the tool") {
            let n = st.read(&mut b).unwrap();
            assert!(n > 0, "{}", String::from_utf8_lossy(&got));
            got.extend_from_slice(&b[..n]);
        }
        st
    }

    /// Opens a session of `version` with `tok`: its ID.
    fn legacy(&self, tok: &str, version: &str) -> String {
        let a = self.post(
            tok,
            &format!(
                r#"{{"jsonrpc":"2.0","id":0,"method":"initialize","params":{{"protocolVersion":"{version}","capabilities":{{}},"clientInfo":{{"name":"old","version":"1"}}}}}}"#
            ),
            &[],
        );
        let sid = a.header(HEADER_SESSION);
        assert!(a.status == 200 && !sid.is_empty(), "initialize: {a:?}");
        sid
    }

    fn in_session(&self, tok: &str, sid: &str, v: &str, method: &str, params: &str) -> Answer {
        let params = if params.is_empty() { "{}" } else { params };
        self.post(
            tok,
            &format!(r#"{{"jsonrpc":"2.0","id":7,"method":"{method}","params":{params}}}"#),
            &[(HEADER_SESSION, sid), (HEADER_VERSION, v)],
        )
    }

    /// The module's API as `user`.
    fn page(&self, user: &str, method: &str, path: &str, body: &str) -> (u16, String) {
        let mut st = TcpStream::connect(self.addr).unwrap();
        st.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        write!(
            st,
            "{method} /api/m/ai/api{path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nX-Test-User: {user}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut raw = Vec::new();
        let _ = st.read_to_end(&mut raw);
        let a = answer_of(&raw);
        (a.status, a.body)
    }

    fn token_as(&self, user: &str, body: &str) -> String {
        let (status, out) = self.page(user, "POST", "/mcp/tokens", body);
        assert_eq!(status, 200, "POST token: {out}");
        s(&parse(&out).unwrap(), "token").to_owned()
    }

    /// A token of ada's named `name` at `level`.
    fn token(&self, name: &str, level: &str) -> String {
        self.token_as(
            "ada",
            &format!(r#"{{"name":"{name}","level":"{level}","days":30}}"#),
        )
    }

    /// The audit log's entries of outside calls, the latest first.
    fn tool_entries(&self) -> Vec<Value> {
        let (status, body) = self.page("ada", "GET", "/audit?kind=tool", "");
        assert_eq!(status, 200, "{body}");
        arr(&parse(&body).unwrap(), "entries").to_vec()
    }

    /// Waits up to 30s for `cond` of the tokens' state.
    fn wait_live(&self, what: &str, cond: impl Fn(&HashMap<String, Live>) -> bool) {
        let st = &self.a.0.mcp;
        let g = super::lock(&st.live);
        let (_g, t) = st
            .changed
            .wait_timeout_while(g, Duration::from_secs(30), |l| !cond(l))
            .unwrap();
        assert!(!t.timed_out(), "{what}: not by 30s");
    }

    fn wait_inflight(&self, tok: &str, n: u64) {
        let id = id_of(tok);
        self.wait_live(&format!("{n} requests under way"), |l| {
            l.get(&id).map_or(0, |x| x.inflight) == n
        });
    }

    /// Waits up to 30s for `n` connections closed in all.
    fn wait_closed(&self, n: u64) {
        let g = self.closed.0.lock().unwrap();
        let (_g, t) = self
            .closed
            .1
            .wait_timeout_while(g, Duration::from_secs(30), |c| *c < n)
            .unwrap();
        assert!(!t.timed_out(), "{n} connections closed: not by 30s");
    }

    /// Saves the assistant's settings with the members `extra` after its provider.
    fn put_settings(&self, extra: &str) {
        let (_, cur) = self.page("ada", "GET", "/settings", "");
        let version = s(&parse(&cur).unwrap(), "version").to_owned();
        let body = format!(
            r#"{{"settings": {{"providers": [{{"name": "local", "kind": "openai_compatible", "base_url": "http://127.0.0.1:9/v1", "models": [{{"name": "m"}}]}}]{extra}}}, "keys": {{}}, "version": "{version}"}}"#
        );
        let (status, out) = self.page("ada", "PUT", "/settings", &body);
        assert_eq!(status, 200, "PUT settings: {out}");
    }
}

fn id_of(tok: &str) -> String {
    tok.trim_start_matches(TOKEN_PREFIX)
        .split('_')
        .next()
        .unwrap()
        .to_owned()
}

/// `config_propose`'s call, the upstream's address set to `addr`.
fn propose_params(addr: &str) -> String {
    format!(
        r#"{{"name":"config_propose","arguments":{{"summary":"answer {addr}","ops":[{{"op":"replace","path":"/upstreams/0/addresses/0","value":"{addr}:9000"}}]}}}}"#
    )
}

fn slow_params(tool: &str, gate: &str) -> String {
    format!(r#"{{"name":"{tool}","arguments":{{"gate":"{gate}"}}}}"#)
}

fn no_secret(what: &str, text: &str) {
    for sec in [SECRET, "127.0.0.1:2019"] {
        assert!(!text.contains(sec), "{what} holds the secret {sec}");
    }
}

// --- The tests ---

/// fit's `TestModern`: a client of the stateless revision discovers the server, lists the tools,
/// prompts and resources, reads the config and the status, calls a tool over SSE, and no secret
/// reaches it; every call is in the audit log, with its source and token.
#[test]
fn modern() {
    let f = start(&settings("{}", ""), Some(Arc::default()));
    let tok = f.token("laptop", "read");

    let d = f.modern(&tok, "server/discover", "{}");
    assert_eq!(d.status, 200, "{d:?}");
    assert_eq!(s(&d.result(), "resultType"), "complete");
    assert!(
        d.body.contains(VERSION_MODERN) && d.body.contains(r#""tools":{}"#),
        "{d:?}"
    );
    assert!(
        d.body.contains(META_SERVER_INFO) && d.body.contains(r#""name":"akit""#),
        "{d:?}"
    );
    assert_eq!(d.header("Content-Type"), "application/json");
    assert_eq!(d.header(HEADER_SESSION), "");

    let l = f.modern(&tok, "tools/list", "{}");
    let names = l.tools();
    for n in ["config_get", "status_get", "slow_read"] {
        assert!(names.iter().any(|x| x == n), "{n}: {names:?}");
    }
    for n in ["config_propose", "ask_user", "page_read", "slow_propose"] {
        assert!(!names.iter().any(|x| x == n), "{n}: {names:?}");
    }
    assert!(
        l.body.contains(r#""ttlMs":0"#) && l.body.contains(r#""cacheScope":"private""#),
        "{}",
        l.body
    );
    assert!(l.body.contains(r#""readOnlyHint":true"#), "{}", l.body);

    let c = f.modern(
        &tok,
        "tools/call",
        r#"{"name":"config_get","arguments":{}}"#,
    );
    assert!(c.status == 200 && c.sse && c.comments > 0, "{c:?}");
    assert_eq!(c.is_error(), Some(false), "{c:?}");
    assert!(c.text().contains(r#""routes""#), "{c:?}");
    no_secret("config_get", &c.body);
    let st = f.modern(&tok, "tools/call", r#"{"name":"status_get"}"#);
    assert_eq!(st.is_error(), Some(false), "{st:?}");

    let pl = f.modern(&tok, "prompts/list", "{}");
    assert!(pl.body.contains(r#""name":"explain""#), "{}", pl.body);
    let pg = f.modern(&tok, "prompts/get", r#"{"name":"explain"}"#);
    assert!(
        pg.body.contains(r#"skill name=\"explain\""#) && pg.body.contains(r#""role":"user""#),
        "{}",
        pg.body
    );

    let rl = f.modern(&tok, "resources/list", "{}");
    for uri in [
        "akit://config/base",
        "akit://config/effective",
        "akit://status",
        "akit://versions",
        "akit://schema",
        docs::DOCS_URI,
        "akit://docs/reference/routes",
    ] {
        assert!(
            rl.body.contains(&format!("\"{uri}\"")),
            "{uri}: {}",
            rl.body
        );
    }
    let tl = f.modern(&tok, "resources/templates/list", "{}");
    for u in [
        "akit://schema/{path}",
        "akit://versions/{n}",
        "akit://docs/reference/{chapter}",
    ] {
        assert!(tl.body.contains(u), "{u}: {}", tl.body);
    }
    for uri in [
        "akit://config/base",
        "akit://config/effective",
        "akit://versions/1",
        "akit://status",
        "akit://versions",
    ] {
        let r = f.modern(&tok, "resources/read", &format!(r#"{{"uri":"{uri}"}}"#));
        assert!(
            r.status == 200 && r.code() == 0 && r.body.contains(r#""contents""#),
            "{uri}: {r:?}"
        );
        no_secret(uri, &r.body);
    }
    let r = f.modern(
        &tok,
        "resources/read",
        r#"{"uri":"akit://schema/admin.console"}"#,
    );
    assert!(r.body.contains("users"), "{}", r.body);
    let r = f.modern(
        &tok,
        "resources/read",
        r#"{"uri":"akit://docs/reference/listeners"}"#,
    );
    assert!(
        r.body.contains("## Listeners") && !r.body.contains("## Routes"),
        "the chapter listeners"
    );
    for uri in [
        "akit://versions/9",
        "akit://nothing",
        "akit://versions/x",
        "akit://docs/reference/nothing",
    ] {
        let r = f.modern(&tok, "resources/read", &format!(r#"{{"uri":"{uri}"}}"#));
        assert_eq!(r.code(), CODE_INVALID_PARAMS, "{uri}: {}", r.body);
    }

    let entries = f.tool_entries();
    assert!(entries.len() >= 5, "{entries:?}");
    for e in &entries {
        assert!(
            s(e, "source") == "mcp" && s(e, "token") == "laptop" && s(e, "user") == "ada",
            "{e:?}"
        );
    }
}

/// fit's `TestModernChecks`: the modern revision's headers are checked against its body, an
/// unknown version is refused with the versions served, an unknown method is a 404, and what is
/// not one JSON-RPC message is refused.
#[test]
fn modern_checks() {
    let f = start(&settings("{}", ""), None);
    let tok = f.token("t", "read");
    let (body, h) = modern_request("tools/call", r#"{"name":"status_get"}"#);
    let with = |k: &str, v: &str| -> Vec<(String, String)> {
        let mut hh: Vec<(String, String)> = h.iter().filter(|(x, _)| x != k).cloned().collect();
        hh.push((k.to_owned(), v.to_owned()));
        hh
    };
    for (name, k, v) in [
        ("no version", HEADER_VERSION, ""),
        ("another version", HEADER_VERSION, "2025-11-25"),
        ("no method", HEADER_METHOD, ""),
        ("another method", HEADER_METHOD, "tools/list"),
        ("no name", HEADER_NAME, ""),
        ("another name", HEADER_NAME, "config_get"),
        ("bad base64", HEADER_NAME, "=?base64?!!!?="),
    ] {
        let a = f.send("POST", &tok, &body, &with(k, v));
        assert!(
            a.status == 400 && a.code() == CODE_HEADER_MISMATCH,
            "{name}: {a:?}"
        );
    }
    let a = f.send(
        "POST",
        &tok,
        &body,
        &with(HEADER_NAME, "=?base64?c3RhdHVzX2dldA==?="),
    );
    assert!(
        a.status == 200 && a.is_error() == Some(false),
        "a Base64 name: {a:?}"
    );

    let old = body.replacen(VERSION_MODERN, "1900-01-01", 1);
    let a = f.post(
        &tok,
        &old,
        &[
            (HEADER_VERSION, "1900-01-01"),
            (HEADER_METHOD, "tools/call"),
            (HEADER_NAME, "status_get"),
        ],
    );
    assert!(
        a.status == 400
            && a.code() == CODE_UNSUPPORTED_VERSION
            && a.body.contains(r#""supported":["2026-07-28","2025-11-25""#)
            && a.body.contains(r#""requested":"1900-01-01""#),
        "{a:?}"
    );
    for m in [
        "ping",
        "subscriptions/listen",
        "logging/setLevel",
        "nothing",
    ] {
        let a = f.modern(&tok, m, "{}");
        assert!(
            a.status == 404 && a.code() == CODE_METHOD_NOT_FOUND,
            "{m}: {a:?}"
        );
    }
    let a = f.modern(&tok, "tools/call", r#"{"name":"nothing"}"#);
    assert_eq!(a.code(), CODE_INVALID_PARAMS, "{a:?}");
    let a = f.post(
        &tok,
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{}}"#,
        &[],
    );
    assert!(
        a.status == 202 && a.body.is_empty(),
        "a notification: {a:?}"
    );
    let a = f.post(
        &tok,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        &[],
    );
    assert!(
        a.status == 400 && a.code() == CODE_INVALID_REQUEST,
        "no session: {a:?}"
    );
    for (name, body, headers, status) in [
        (
            "a batch",
            r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
            vec![],
            400,
        ),
        ("not JSON", "{", vec![], 400),
        (
            "not 2.0",
            r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#,
            vec![],
            400,
        ),
        (
            "not JSON type",
            "{}",
            vec![("Content-Type", "text/plain")],
            415,
        ),
        ("no accept", "{}", vec![("Accept", "text/html")], 406),
        (
            "bad params",
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":[1]}"#,
            vec![],
            200,
        ),
    ] {
        let a = f.post(&tok, body, &headers);
        assert_eq!(a.status, status, "{name}: {a:?}");
    }
    let a = f.send("GET", &tok, "", &[]);
    assert!(
        a.status == 405 && a.header("Allow") == "POST, DELETE",
        "GET: {a:?}"
    );
    assert_eq!(f.send("DELETE", &tok, "", &[]).status, 405);
    assert_eq!(f.send("PUT", &tok, "", &[]).status, 405);
    let mut hh = h.clone();
    hh.push(("Accept".into(), "application/json".into()));
    let a = f.send("POST", &tok, &body, &hh);
    assert!(
        !a.sse && a.status == 200 && a.is_error() == Some(false),
        "JSON only: {a:?}"
    );
}

/// fit's `TestLegacy`: a client of the revisions before 2026-07-28 opens a session with
/// initialize, uses it, and ends it; the sessions are bounded per token, and a session is the
/// token's own.
#[test]
fn legacy() {
    let f = start(&settings(r#"{"max_sessions": 2}"#, ""), None);
    let tok = f.token("old", "read");
    let sid = f.legacy(&tok, "2025-06-18");
    let a = f.in_session(&tok, &sid, "2025-06-18", "tools/list", "");
    assert!(
        a.status == 200
            && a.tools().iter().any(|t| t == "config_get")
            && a.result().get("resultType").is_none(),
        "{a:?}"
    );
    let a = f.post(
        &tok,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        &[(HEADER_SESSION, &sid)],
    );
    assert_eq!(a.status, 202);
    let a = f.in_session(&tok, &sid, "2025-06-18", "ping", "");
    assert!(
        a.status == 200 && a.body == r#"{"jsonrpc":"2.0","id":7,"result":{}}"#,
        "ping: {a:?}"
    );
    assert_eq!(
        f.in_session(&tok, &sid, "2025-11-25", "ping", "").status,
        400
    );
    let a = f.in_session(&tok, &sid, "2025-06-18", "server/discover", "");
    assert!(
        a.status == 200 && a.code() == CODE_METHOD_NOT_FOUND,
        "{a:?}"
    );
    let a = f.in_session(
        &tok,
        &sid,
        "2025-06-18",
        "resources/read",
        r#"{"uri":"akit://nothing"}"#,
    );
    assert_eq!(a.code(), CODE_LEGACY_RESOURCE_NOT_FOUND, "{a:?}");
    let a = f.in_session(
        &tok,
        &sid,
        "2025-06-18",
        "tools/call",
        r#"{"name":"status_get"}"#,
    );
    assert_eq!(a.is_error(), Some(false), "{a:?}");
    let a = f.post(
        &tok,
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
        &[],
    );
    assert!(
        a.body.contains(r#""protocolVersion":"2025-11-25""#) && a.body.contains(r#""serverInfo""#),
        "{a:?}"
    );
    // A third session ends the one used least recently: the first.
    let third = f.legacy(&tok, "2025-11-25");
    assert_eq!(
        f.in_session(&tok, &sid, "2025-06-18", "ping", "").status,
        404
    );
    let other = f.token("other", "read");
    assert_eq!(
        f.in_session(&other, &third, "2025-11-25", "ping", "")
            .status,
        404
    );
    let del = [(HEADER_SESSION.to_owned(), third.clone())];
    assert_eq!(f.send("DELETE", &tok, "", &del).status, 204);
    assert_eq!(f.send("DELETE", &tok, "", &del).status, 404);
    assert_eq!(
        f.in_session(&tok, &third, "2025-11-25", "ping", "").status,
        404
    );
    // The modern revision ignores a session's header.
    let (body, mut h) = modern_request("tools/list", "{}");
    h.push((HEADER_SESSION.into(), "whatever".into()));
    assert_eq!(f.send("POST", &tok, &body, &h).status, 200);
}

/// The session a third ends is the one used least recently, whatever the clock says: two uses
/// in one millisecond, or a clock set back, do not reorder them.
#[test]
fn legacy_sessions_end_in_the_order_of_use() {
    let f = start(&settings(r#"{"max_sessions": 2}"#, ""), None);
    let tok = f.token("old", "read");
    let first = f.legacy(&tok, "2025-06-18");
    assert_eq!(
        f.in_session(&tok, &first, "2025-06-18", "ping", "").status,
        200
    );
    // The clock goes back a minute: the second session's last use reads earlier than the
    // first's.
    f.a.0.mcp.skew.store(-60_000, Ordering::SeqCst);
    let second = f.legacy(&tok, "2025-06-18");
    let _third = f.legacy(&tok, "2025-06-18");
    assert_eq!(
        f.in_session(&tok, &first, "2025-06-18", "ping", "").status,
        404
    );
    assert_eq!(
        f.in_session(&tok, &second, "2025-06-18", "ping", "").status,
        200
    );
}

/// fit's `TestPropose`: a propose token's `config_propose` adds steps to its one pending
/// proposal, kept in a conversation of its user's, which the console lists; the result links to
/// the console and applies nothing. A read token gets no propose tools; calls made at once take
/// their steps one at a time; the conversation is the token's across a restart.
#[test]
fn propose() {
    let store: Arc<Mem> = Arc::default();
    let f = start(&settings("{}", ""), Some(Arc::clone(&store)));
    f.a.console_url(Some("http://127.0.0.1:9000/"));
    let read = f.token("reader", "read");
    let names = f.modern(&read, "tools/list", "{}").tools();
    assert!(!names.iter().any(|n| n.ends_with("_propose")), "{names:?}");
    let a = f.modern(&read, "tools/call", &propose_params("10.0.0.1"));
    assert_eq!(a.code(), CODE_INVALID_PARAMS, "{a:?}");

    let tok = f.token("agent", "propose");
    let names = f.modern(&tok, "tools/list", "{}").tools();
    for n in [
        "config_propose",
        "reconcile_propose",
        "rollback_propose",
        "cache_purge_propose",
        "skill_load",
    ] {
        assert!(names.iter().any(|x| x == n), "{n}: {names:?}");
    }
    for n in ["ask_user", "page_read"] {
        assert!(!names.iter().any(|x| x == n), "{n}: {names:?}");
        let a = f.modern(&tok, "tools/call", &format!(r#"{{"name":"{n}"}}"#));
        assert_eq!(a.code(), CODE_INVALID_PARAMS, "{n}: {a:?}");
    }
    let a = f.modern(&tok, "tools/call", &propose_params("10.0.0.8"));
    let text = a.text();
    assert_eq!(a.is_error(), Some(false), "{a:?}");
    assert!(
        text.contains("http://127.0.0.1:9000/#/ai/proposals")
            && text.contains("No tool applies it"),
        "{text}"
    );
    no_secret("a proposal's diff", &a.body);
    let (_, body) = f.page("ada", "GET", "/proposals", "");
    let list = parse(&body).unwrap();
    let ps = arr(&list, "proposals");
    assert!(
        ps.len() == 1 && s(&ps[0], "title") == "MCP: agent" && arr(&ps[0], "steps").len() == 1,
        "{body}"
    );
    let conv = s(&ps[0], "conversation").to_owned();

    // Three steps at once: each joins the one proposal.
    std::thread::scope(|sc| {
        for i in 0..3 {
            let (f, tok) = (&f, &tok);
            sc.spawn(move || {
                let a = f.modern(tok, "tools/call", &propose_params(&format!("10.0.1.{i}")));
                assert_eq!(a.is_error(), Some(false), "step {i}: {a:?}");
            });
        }
    });
    let (_, body) = f.page("ada", "GET", &format!("/proposals/{conv}"), "");
    assert_eq!(
        body.matches(r#""tool":"config_propose""#).count(),
        4,
        "{body}"
    );

    // The conversation is the token's from now on, across a restart.
    f.a.settle();
    let g = start(&settings("{}", ""), Some(Arc::clone(&store)));
    let a = g.modern(&tok, "tools/call", &propose_params("10.0.0.5"));
    assert_eq!(a.is_error(), Some(false), "{a:?}");
    let (_, body) = g.page("ada", "GET", "/proposals", "");
    assert!(
        body.matches(&format!(r#""conversation":"{conv}""#)).count() == 1
            && body.matches(r#""tool":"config_propose""#).count() == 5,
        "after a restart: {body}"
    );
    // A wrong step is the call's error, added to nothing.
    let a = g.modern(
        &tok,
        "tools/call",
        r#"{"name":"config_propose","arguments":{"summary":"admin","members":{"admin":{}}}}"#,
    );
    assert!(
        a.is_error() == Some(true) && a.text().contains("admin"),
        "{a:?}"
    );
    let entries = g.tool_entries();
    let found = entries.iter().any(|e| {
        s(e, "token") == "agent"
            && e.get("proposal").is_some_and(|p| *p != Value::Null)
            && s(e, "conversation") == conv
    });
    assert!(found, "{entries:?}");
}

/// fit's `TestBounds`: a token's request bytes and requests at once are bounded; a stream the
/// client cuts gives its call up, and a propose call it held adds no step; a tool that panics
/// fails its call; the token's count of requests under way comes back to 0 each time.
#[test]
fn bounds() {
    let gate = "bounds";
    let f = start(
        &settings(
            r#"{"max_calls_per_minute": 1000, "max_concurrent_calls": 2, "max_request_bytes": 4096}"#,
            "",
        ),
        None,
    );
    let tok = f.token("b", "propose");
    let pad = "p".repeat(5000);
    let a = f.modern(
        &tok,
        "tools/call",
        &format!(r#"{{"name":"status_get","arguments":{{"pad":"{pad}"}}}}"#),
    );
    assert_eq!(a.status, 413, "{a:?}");

    // Two slow calls hold both; a third request is refused.
    let c1 = f.open_call(&tok, &slow_params("slow_read", gate));
    let c2 = f.open_call(&tok, &slow_params("slow_read", gate));
    wait_gates("two slow calls", |g| started(g, gate) == 2);
    let a = f.modern(&tok, "tools/list", "{}");
    assert!(
        a.status == 429 && !a.header("Retry-After").is_empty(),
        "past max_concurrent_calls: {a:?}"
    );
    // The clients cut their streams: the calls are given up on.
    drop((c1, c2));
    wait_gates("the cut calls' end", |g| cancelled(g, gate) == 2);
    f.wait_inflight(&tok, 0);

    // A propose call waits for the token's one before it; cut while it waits, it adds no step
    // once its turn comes.
    let pgate = "bounds-propose";
    let mut held = f.open_call(&tok, &slow_params("slow_propose", pgate));
    wait_gates("the propose call's start", |g| started(g, pgate) == 1);
    let late = f.open_call(&tok, &propose_params("10.9.9.9"));
    f.wait_inflight(&tok, 2);
    drop(late);
    f.wait_inflight(&tok, 1);
    open_gate(pgate);
    let mut rest = String::new();
    let _ = held.read_to_string(&mut rest);
    assert!(rest.contains("slow_propose done"), "{rest}");
    let id = id_of(&tok);
    f.wait_live("the token's propose calls' end", |l| {
        l.get(&id)
            .is_some_and(|x| !x.proposing && x.queue.is_empty() && x.inflight == 0)
    });
    let (_, body) = f.page("ada", "GET", "/proposals", "");
    assert!(!body.contains("10.9.9.9"), "{body}");

    // A tool that panics fails its call, and a page tool is not served.
    let a = f.modern(&tok, "tools/call", r#"{"name":"panic_read"}"#);
    assert!(
        a.is_error() == Some(true) && a.text().contains("boom"),
        "{a:?}"
    );
    let a = f.modern(&tok, "tools/call", r#"{"name":"page_read"}"#);
    assert_eq!(a.code(), CODE_INVALID_PARAMS, "{a:?}");
    // A request leaves its token's count once answered, as its guard drops after the answer is
    // written: the client may read the answer first.
    f.wait_inflight(&tok, 0);
}

/// fit's `TestTimeoutAndStall`: a call past its bound is answered as failed, after the pings the
/// stream had meanwhile, and the tool is told.
#[test]
fn timeout() {
    let gate = "timeout";
    let f = start(&settings("{}", ""), None);
    f.a.0.mcp.set_bounds(
        Duration::from_millis(300),
        Duration::from_millis(50),
        Duration::from_millis(300),
    );
    let tok = f.token("s", "read");
    let a = f.modern(&tok, "tools/call", &slow_params("slow_read", gate));
    assert!(
        a.is_error() == Some(true) && a.text().contains("longer than") && a.comments >= 2,
        "{a:?}"
    );
    wait_gates("the slow call's end", |g| cancelled(g, gate) == 1);
    f.wait_inflight(&tok, 0);
}

/// Sends `big_read`'s call over a connection of its own that reads nothing, and returns it once
/// the call has ended, its result handed to the connection.
fn big_call(f: &F, tok: &str) -> TcpStream {
    let (body, h) = modern_request("tools/call", r#"{"name":"big_read"}"#);
    let mut st = TcpStream::connect(f.addr).unwrap();
    stall::small(&st);
    st.write_all(request("POST", tok, &body, &h).as_bytes())
        .unwrap();
    // Admitted, then ended.
    let id = id_of(tok);
    f.wait_live("the call's admission", |l| l.contains_key(&id));
    f.wait_inflight(tok, 0);
    let e = f.tool_entries();
    assert!(
        e.first()
            .is_some_and(|e| s(&arr(e, "calls")[0], "tool") == "big_read"),
        "{e:?}"
    );
    st
}

/// fit's `TestStall`: a client that takes nothing of a large result has its connection cut once
/// nothing could be written for the engine's bound: it reads what the kernels held, within
/// [`stall_bound`], then the end of the connection, never the whole result.
#[test]
fn stall() {
    let f = start_with(
        &big_settings(),
        With {
            write_timeout: Some(Duration::from_millis(300)),
            ..With::default()
        },
    );
    let tok = f.token("s", "read");
    let mut st = big_call(&f, &tok);
    // The token's request and the audit log's read closed theirs: then the call's.
    f.wait_closed(3);
    st.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut raw = Vec::new();
    let r = st.read_to_end(&mut raw);
    let timed_out = r.as_ref().is_err_and(|e| {
        matches!(
            e.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        )
    });
    assert!(
        raw.len() <= stall_bound() && !timed_out,
        "a client that took nothing read {} of {} bytes, then {r:?}; want at most {}",
        raw.len(),
        big(),
        stall_bound()
    );
}

/// fit's `TestLateReader`: a client that reads its large result after the call ended gets all of
/// it.
#[test]
fn late_reader() {
    let f = start(&big_settings(), None);
    let tok = f.token("s", "read");
    let mut st = big_call(&f, &tok);
    st.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut raw = Vec::new();
    st.read_to_end(&mut raw).unwrap();
    let a = answer_of(&raw);
    assert_eq!(
        a.text().len(),
        big(),
        "a late reader read {} bytes",
        raw.len()
    );
}

/// fit's `TestRates`: past its requests a minute, a token is answered 429 until its share comes
/// back.
#[test]
fn rates() {
    let f = start(&settings(r#"{"max_calls_per_minute": 2}"#, ""), None);
    let tok = f.token("r", "read");
    assert_eq!(f.modern(&tok, "tools/list", "{}").status, 200);
    assert_eq!(f.modern(&tok, "tools/list", "{}").status, 200);
    let a = f.modern(&tok, "tools/list", "{}");
    assert!(a.status == 429 && a.header("Retry-After") == "30", "{a:?}");
    f.a.0.mcp.skew(Duration::from_secs(60));
    assert_eq!(f.modern(&tok, "tools/list", "{}").status, 200);
}

/// fit's `TestDocs`: the reference built in, whole.
#[test]
fn reference() {
    let f = start(&settings("{}", ""), None);
    let tok = f.token("d", "read");
    let a = f.modern(
        &tok,
        "resources/read",
        &format!(r#"{{"uri":"{}"}}"#, docs::DOCS_URI),
    );
    assert!(
        a.code() == 0 && a.body.contains("# Config reference"),
        "the reference"
    );
    assert_eq!(docs::anchor("Media auth: the_x-y!"), "media-auth-the_x-y");
}

/// fit's `TestPrompts`: a prompt's arguments are a skill's inputs, checked.
#[test]
fn prompts() {
    let f = start(&settings("{}", ""), Some(Arc::default()));
    let tok = f.token("p", "read");
    let skill = "---\nname: needs-one\ntitle: Needs one\ndescription: Takes a route.\ntools: [config_get, config_propose]\ninputs:\n  - name: route\n    description: A route.\n    required: true\n  - name: note\n    description: A note.\n---\nExplain the route.\n";
    let src = crate::json::Obj::new().str("source", skill).end();
    let (status, out) = f.page("ada", "POST", "/skills", &src);
    assert_eq!(status, 200, "{out}");
    let a = f.modern(
        &tok,
        "prompts/get",
        r#"{"name":"needs-one","arguments":{"route":"the value"}}"#,
    );
    assert!(
        a.body.contains("the value") && a.body.contains("may not: config_propose"),
        "{a:?}"
    );
    for (what, params) in [
        ("unknown prompt", r#"{"name":"nothing"}"#.to_owned()),
        (
            "unknown arg",
            r#"{"name":"needs-one","arguments":{"route":"r","nothing":"x"}}"#.to_owned(),
        ),
        (
            "long arg",
            format!(
                r#"{{"name":"needs-one","arguments":{{"route":"{}"}}}}"#,
                "x".repeat(super::MAX_PROMPT_ARG + 1)
            ),
        ),
        (
            "not strings",
            r#"{"name":"needs-one","arguments":{"route":1}}"#.to_owned(),
        ),
        ("required left out", r#"{"name":"needs-one"}"#.to_owned()),
    ] {
        let a = f.modern(&tok, "prompts/get", &params);
        assert_eq!(a.code(), CODE_INVALID_PARAMS, "{what}: {a:?}");
    }
    let a = f.modern(&tok, "prompts/get", r#"{"name":"needs-one"}"#);
    assert!(a.body.contains("needs the argument route"), "{a:?}");
}

/// fit's `TestMore`: a page request that is not JSON, a user whose assistant is off, a request
/// without Accept, a legacy session past its idle time, and a store that cannot keep the token's
/// conversation.
#[test]
fn more() {
    let store: Arc<Mem> = Arc::default();
    let f = start(
        r#", "users": [{"username": "ada", "level": "apply"}], "default_level": "off", "mcp": {"session_idle_timeout": "1m"}"#,
        Some(Arc::clone(&store)),
    );
    assert_eq!(f.page("ada", "POST", "/mcp/tokens", "{").0, 400);
    let (status, out) = f.page("bob", "POST", "/mcp/tokens", r#"{"name":"c","days":1}"#);
    assert_eq!(status, 403, "{out}");
    let tok = f.token("m", "propose");

    let (body, h) = modern_request("tools/list", "{}");
    let mut hh = h.clone();
    hh.push(("Accept".into(), String::new()));
    let a = f.send("POST", &tok, &body, &hh);
    assert!(a.status == 200 && !a.sse, "no Accept: {a:?}");

    let sid = f.legacy(&tok, "2025-11-25");
    let other = f.legacy(&tok, "2025-11-25");
    f.a.0.mcp.skew(Duration::from_secs(120));
    assert_eq!(
        f.in_session(&tok, &sid, "2025-11-25", "ping", "").status,
        404
    );
    f.legacy(&tok, "2025-11-25");
    {
        let live = super::lock(&f.a.0.mcp.live);
        let n: usize = live.values().map(|l| l.sessions.len()).sum();
        let kept = live[&id_of(&tok)].sessions.contains_key(&other);
        assert!(n == 1 && !kept, "{n} sessions, the idle one kept: {kept}");
    }

    store.fail.store(true, Ordering::SeqCst);
    let a = f.modern(&tok, "tools/call", &propose_params("10.0.0.2"));
    assert_eq!(a.is_error(), Some(false), "{a:?}");
    f.a.settle();
    assert!(
        f.log_text().contains("kept in memory only"),
        "{}",
        f.log_text()
    );
    store.fail.store(false, Ordering::SeqCst);
}

/// fit's `TestRefused`: a request without a token, with a wrong, revoked or expired one, from an
/// address the settings or the token do not allow, of a user who is no longer one or whose
/// assistant is off, is refused; and the server answers nothing while `mcp` is not set.
#[test]
fn refused() {
    let store: Arc<Mem> = Arc::default();
    let f = start(&settings("{}", ""), Some(Arc::clone(&store)));
    let tok = f.token("t", "read");
    assert_eq!(f.modern(&tok, "tools/list", "{}").status, 200);
    let wrong = format!("{}xx", &tok[..tok.len() - 2]);
    for (name, raw) in [
        ("none", String::new()),
        ("garbage", "abc".to_owned()),
        ("no secret", "akitmcp_abc".to_owned()),
        ("wrong secret", wrong.clone()),
        (
            "unknown",
            format!("akitmcp_0011223344556677_{}", "a".repeat(43)),
        ),
    ] {
        let a = f.modern(&raw, "tools/list", "{}");
        assert!(
            a.status == 401 && a.header("WWW-Authenticate") == r#"Bearer realm="akit""#,
            "{name}: {a:?}"
        );
        if raw == wrong {
            assert!(a.body.contains("not valid"), "{a:?}");
        }
    }

    // A user no longer the console's: the same store, without ada.
    f.a.settle();
    let g = start_with(
        &settings("{}", ""),
        With {
            store: Some(Arc::clone(&store)),
            tune: Some(Box::new(|o: &mut Options| {
                if let Some(c) = o.console.as_mut() {
                    c.users.retain(|u| u.username != "ada");
                }
            })),
            ..With::default()
        },
    );
    let a = g.modern(&tok, "tools/list", "{}");
    assert!(
        a.status == 401 && a.body.contains("no longer a console user"),
        "{a:?}"
    );
    drop(g);

    f.a.0.mcp.skew(Duration::from_secs(31 * 86_400));
    let a = f.modern(&tok, "tools/list", "{}");
    assert!(a.status == 401 && a.body.contains("expired"), "{a:?}");
    f.a.0.mcp.skew.store(0, Ordering::SeqCst);

    let far = f.token_as(
        "ada",
        r#"{"name":"far","days":1,"allow":["10.1.2.3","192.168.0.0/16"]}"#,
    );
    assert_eq!(f.modern(&far, "tools/list", "{}").status, 403);
    let near = f.token_as(
        "ada",
        r#"{"name":"near","days":1,"allow":["127.0.0.0/8","::1"]}"#,
    );
    assert_eq!(f.modern(&near, "tools/list", "{}").status, 200);

    let (_, body) = f.page("ada", "GET", "/mcp", "");
    let v = parse(&body).unwrap();
    let id = arr(&v, "tokens")
        .iter()
        .find(|t| s(t, "name") == "t")
        .map(|t| s(t, "id").to_owned())
        .unwrap();
    let (status, out) = f.page("ada", "DELETE", &format!("/mcp/tokens/{id}"), "");
    assert_eq!(status, 200, "{out}");
    assert_eq!(f.modern(&tok, "tools/list", "{}").status, 401);

    // The settings change: the server's addresses, then a level of off, then no MCP at all, each
    // checked on the next request.
    f.put_settings(&settings(r#"{"allow":["10.0.0.0/8"]}"#, ""));
    let a = f.modern(&near, "tools/list", "{}");
    assert!(a.status == 403 && a.body.contains("allow"), "{a:?}");
    f.put_settings(r#", "users": [{"username": "ada", "level": "off"}], "mcp": {}"#);
    let a = f.modern(&near, "tools/list", "{}");
    assert!(a.status == 403 && a.body.contains("off"), "{a:?}");
    f.put_settings(r#", "users": [{"username": "ada", "level": "apply"}]"#);
    assert_eq!(f.modern(&near, "tools/list", "{}").status, 404);
    let (_, body) = f.page("ada", "GET", "/mcp", "");
    assert!(body.contains(r#""enabled":false"#), "{body}");
}

/// fit's `TestTokensPage`: tokens are made, listed and revoked on the MCP page, within their
/// bounds; a user sees their own, one who applies everyone's; the store keeps only a hash, and
/// the tokens across a restart.
#[test]
fn tokens_page() {
    let store: Arc<Mem> = Arc::default();
    let f = start(
        &settings(r#"{"max_tokens_per_user":2,"max_token_days":30}"#, ""),
        Some(Arc::clone(&store)),
    );
    let many = format!(
        r#"{{"name":"x","days":1,"allow":[{}"::1"]}}"#,
        r#""::1","#.repeat(16)
    );
    let long = format!(r#"{{"name":"{}","days":1}}"#, "n".repeat(65));
    for body in [
        r#"{"name":"","days":1}"#,
        r#"{"name":"x\u0001","days":1}"#,
        r#"{"name":"x","level":"apply","days":1}"#,
        r#"{"name":"x","days":0}"#,
        r#"{"name":"x","days":31}"#,
        r#"{"name":"x","days":1,"allow":["nowhere"]}"#,
        &many,
        &long,
    ] {
        let (status, out) = f.page("ada", "POST", "/mcp/tokens", body);
        assert_eq!(status, 400, "{body}: {out}");
    }
    let raw = f.token("one", "propose");
    assert_eq!(
        f.page("ada", "POST", "/mcp/tokens", r#"{"name":"one","days":1}"#)
            .0,
        409
    );
    f.token("two", "read");
    assert_eq!(
        f.page("ada", "POST", "/mcp/tokens", r#"{"name":"three","days":1}"#)
            .0,
        409
    );
    let sec = String::from_utf8(store.sec.lock().unwrap()[TOKENS_SECTION].clone()).unwrap();
    let secret = raw
        .trim_start_matches(TOKEN_PREFIX)
        .split_once('_')
        .unwrap()
        .1;
    assert!(
        !sec.contains(secret) && sec.contains(&hash_of(secret)),
        "the store keeps {sec}"
    );

    // bob, whose level is read, makes read tokens only, and sees his own.
    let (status, out) = f.page(
        "bob",
        "POST",
        "/mcp/tokens",
        r#"{"name":"b","level":"propose","days":1}"#,
    );
    assert_eq!(status, 403, "{out}");
    let bob_tok = f.token_as("bob", r#"{"name":"b","days":1}"#);
    let (_, body) = f.page("bob", "GET", "/mcp", "");
    let bv = parse(&body).unwrap();
    let toks = arr(&bv, "tokens");
    assert!(
        toks.len() == 1
            && s(&toks[0], "name") == "b"
            && !testkit::b(&bv, "all")
            && !body.contains("hash")
            && !body.contains(&bob_tok),
        "bob's page: {body}"
    );
    assert!(
        s(&bv, "endpoint").ends_with("/mcp")
            && testkit::b(&bv, "enabled")
            && testkit::b(&bv, "store")
            && testkit::n(bv.get("settings").unwrap(), "max_tokens_per_user") == 2,
        "bob's page: {body}"
    );
    let (_, body) = f.page("ada", "GET", "/mcp", "");
    let av = parse(&body).unwrap();
    assert!(
        arr(&av, "tokens").len() == 3 && testkit::b(&av, "all"),
        "{body}"
    );
    let find = |name: &str| {
        arr(&av, "tokens")
            .iter()
            .find(|t| s(t, "name") == name)
            .cloned()
            .unwrap()
    };
    let one = find("one");
    assert_eq!(s(&one, "effective"), "propose");
    let (ada_id, bob_id) = (s(&one, "id").to_owned(), s(&find("b"), "id").to_owned());
    assert_eq!(
        f.page("bob", "DELETE", &format!("/mcp/tokens/{ada_id}"), "")
            .0,
        404
    );
    assert_eq!(
        f.page("ada", "DELETE", &format!("/mcp/tokens/{bob_id}"), "")
            .0,
        200
    );
    assert_eq!(f.modern(&bob_tok, "tools/list", "{}").status, 401);

    // A restart: the tokens the store keeps still work.
    let g = start(&settings("{}", ""), Some(Arc::clone(&store)));
    let a = g.modern(&raw, "tools/list", "{}");
    assert!(
        a.status == 200 && a.tools().iter().any(|t| t == "config_propose"),
        "{a:?}"
    );

    // A store that cannot be written: no token is made, and a revoke says it holds until a
    // restart.
    store.fail.store(true, Ordering::SeqCst);
    assert_eq!(
        g.page("ada", "POST", "/mcp/tokens", r#"{"name":"later","days":1}"#)
            .0,
        500
    );
    let (status, out) = g.page("ada", "DELETE", &format!("/mcp/tokens/{ada_id}"), "");
    assert!(status == 500 && out.contains("restarts"), "{out}");
    assert_eq!(g.modern(&raw, "tools/list", "{}").status, 401);
    store.fail.store(false, Ordering::SeqCst);
    let (_, body) = g.page("ada", "GET", "/mcp", "");
    assert!(!body.contains(r#""later""#), "{body}");

    // A section that does not load is left, and said so.
    let bad: Arc<Mem> = Arc::default();
    bad.sec
        .lock()
        .unwrap()
        .insert(TOKENS_SECTION.to_owned(), b"{".to_vec());
    let h = start(&settings("{}", ""), Some(bad));
    assert!(h.a.0.mcp.tokens.view("", true).is_empty());
    assert!(h.log_text().contains("do not load"), "{}", h.log_text());
}

/// fit's `TestTokensWithoutStore`: without a store, tokens last until akit restarts, and the
/// page says so; an expired token stays listed a while, then a write drops it.
#[test]
fn tokens_without_store() {
    let f = start(&settings("{}", ""), None);
    let raw = f.token("mem", "read");
    assert_eq!(f.modern(&raw, "tools/list", "{}").status, 200);
    let (_, body) = f.page("ada", "GET", "/mcp", "");
    assert!(
        body.contains(r#""store":false"#) && body.contains(r#""last_addr":"127.0.0.1""#),
        "{body}"
    );
    f.a.0.mcp.skew(Duration::from_secs(31 * 86_400));
    let (_, body) = f.page("ada", "GET", "/mcp", "");
    assert!(body.contains(r#""expired":true"#), "{body}");

    let now = crate::conv::now_ms();
    let sec = format!(
        r#"{{"tokens":[{{"id":"a","user":"ada","name":"a","level":"read","hash":"h","created":1,"expires":{}}},{{"id":"b","user":"ada","name":"b","level":"read","hash":"h","created":1,"expires":{}}}]}}"#,
        now - 8 * 86_400_000,
        now - 3_600_000
    );
    let ts = Tokens::read(sec.as_bytes()).unwrap();
    let mut out = String::new();
    ts.write(now, |d| {
        out = String::from_utf8(d.to_vec()).unwrap();
        Ok(())
    })
    .unwrap();
    assert!(
        !out.contains(r#""id":"a""#) && out.contains(r#""id":"b""#),
        "{out}"
    );
}

/// fit's `TestEffective`: a token's level within its user's, at most propose; a header's value
/// as the client mirrored it.
#[test]
fn levels_and_headers() {
    for (token, user, want) in [
        (Level::Read, Level::Apply, Level::Read),
        (Level::Propose, Level::Apply, Level::Propose),
        (Level::Propose, Level::Edit, Level::Edit),
        (Level::Propose, Level::Read, Level::Read),
        (Level::Read, Level::Off, Level::Off),
    ] {
        assert_eq!(effective(token, user), want, "{token:?} {user:?}");
    }
    for (v, want) in [
        ("plain", "plain"),
        ("=?base64?aGk=?=", "hi"),
        ("=?base64?open", "=?base64?open"),
    ] {
        assert_eq!(header_value(v).as_deref(), Some(want));
    }
}
