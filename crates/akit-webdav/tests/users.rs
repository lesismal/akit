//! Users (I217), as fit's `handler/webdav` `users_test.go` and `routeauth_test.go`: the handler
//! served behind a stand-in for a middleware that names the user from `X-Test-User` (fit's
//! `asUser`), and once behind `basic_auth` itself.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use akio::{Backend, Config, Engine, Listener, UringConfig};
use akio_http::{BodyMode, Context, Request, serve};
use akit_runtime::{Env, Handler, HandlerParams, Modules, Registry};

fn backend() -> Backend {
    match std::env::var("AKIO_TEST_BACKEND").as_deref() {
        Ok("uring") => Backend::IoUring({
            let mut v = UringConfig::default();
            v.strict = true;
            v
        }),
        _ => Backend::Epoll,
    }
}

/// fit's `asUser`: the user named by `X-Test-User`, as a middleware that authenticated it.
struct AsUser(Arc<dyn Handler>);

impl akio_http::Service for AsUser {
    fn call(&self, ctx: &mut Context) {
        let u = ctx.req().headers.get("x-test-user").map(str::to_owned);
        if let Some(u) = u {
            akit_runtime::set_user(ctx, &u);
        }
        self.0.call(ctx);
    }

    fn body_mode(&self, req: &Request) -> BodyMode {
        self.0.body_mode(req)
    }
}

struct Server {
    engine: Engine,
    addr: SocketAddr,
    _modules: Modules,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.engine.shutdown();
        self.engine.wait();
    }
}

/// The handler a `webdav` route with `params` makes, for a route matching `paths`.
fn load(params: &str, paths: &[&str]) -> Result<(Arc<dyn Handler>, Modules), String> {
    let matcher = if paths.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = paths.iter().map(|p| format!("{p:?}")).collect();
        format!(r#""match": {{"path": [{}]}}, "#, list.join(", "))
    };
    let json = format!(
        r#"{{"listeners": [{{"name": "web", "address": "127.0.0.1:0"}}], "routes": [{{{matcher}"handler": {{"module": "webdav", "params": {params}}}}}]}}"#
    );
    let config = akit_config::from_json(&json, None).map_err(|e| e.to_string())?;
    let registry: Registry<HandlerParams> = Registry::new(&[akit_webdav::MODULES]).unwrap();
    let mut modules = Modules::default();
    let h = registry
        .handler(
            "webdav",
            &config.routes[0].handler,
            &Env::default(),
            &mut modules,
        )
        .map_err(|e| e.to_string())?;
    Ok((h, modules))
}

fn start(params: &str, paths: &[&str]) -> Server {
    let (h, modules) = load(params, paths).unwrap();
    let engine = Engine::builder()
        .config({
            let mut v = Config::default();
            v.shutdown_timeout = Duration::from_millis(500);
            v
        })
        .listen(
            Listener::tcp("127.0.0.1:0".parse().unwrap())
                .backend(backend())
                .threads(2)
                .serve(serve(AsUser(h))),
        )
        .build()
        .unwrap();
    engine.start().unwrap();
    let addr = engine.local_addrs()[0];
    Server {
        engine,
        addr,
        _modules: modules,
    }
}

fn quote(p: &Path) -> String {
    format!("{:?}", p.to_str().unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("webdav-users-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[derive(Debug)]
struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Resp {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn request(
    addr: SocketAddr,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut req = format!(
        "{method} {target} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (n, v) in headers {
        req.push_str(&format!("{n}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let _ = s.write_all(body.as_bytes());
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no response head in {:?}", String::from_utf8_lossy(&raw)));
    let head = std::str::from_utf8(&raw[..end]).unwrap();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .map(|l| {
            let (n, v) = l.split_once(':').unwrap();
            (n.to_owned(), v.trim().to_owned())
        })
        .collect();
    Resp {
        status,
        headers,
        body: raw[end + 4..].to_vec(),
    }
}

/// A request as `user` (`""`: no user), with more fields, its status checked.
fn expect(
    a: SocketAddr,
    status: u16,
    method: &str,
    target: &str,
    user: &str,
    more: &[(&str, &str)],
    body: &str,
) -> Resp {
    let mut h: Vec<(&str, &str)> = more.to_vec();
    if !user.is_empty() {
        h.push(("X-Test-User", user));
    }
    let r = request(a, method, target, &h, body);
    assert_eq!(
        r.status,
        status,
        "{method} {target} as {user:?} {more:?}: {}",
        r.text()
    );
    r
}

const LOCK: &str = r#"<?xml version="1.0"?><D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>"#;

fn token(r: &Resp) -> String {
    let h = r.header("lock-token").unwrap();
    h.trim_start_matches('<').trim_end_matches('>').to_owned()
}

/// fit's TestUserDirs.
#[test]
fn user_dirs() {
    let root = dir("dirs");
    let srv = start(
        &format!(r#"{{"root": {}, "user_dirs": true}}"#, quote(&root)),
        &["/dav", "/dav/*"],
    );
    let a = srv.addr;
    expect(a, 207, "PROPFIND", "/dav/", "alice", &[("Depth", "1")], "");
    assert!(root.join("alice").is_dir());
    expect(a, 201, "PUT", "/dav/f.txt", "alice", &[], "alice's");
    expect(a, 201, "PUT", "/dav/f.txt", "bob", &[], "bob's");
    assert_eq!(
        expect(a, 200, "GET", "/dav/f.txt", "alice", &[], "").text(),
        "alice's"
    );
    assert_eq!(fs::read_to_string(root.join("bob/f.txt")).unwrap(), "bob's");
    let body = expect(a, 207, "PROPFIND", "/dav/", "bob", &[("Depth", "1")], "").text();
    assert!(
        body.contains("<D:href>/dav/f.txt</D:href>") && !body.contains("alice"),
        "bob's PROPFIND: {body}"
    );
    // fit's listener makes the path /alice/f.txt, outside the route (404); served here without
    // akit's listener, akio-webdav refuses the `..` itself (403). Either way not alice's file.
    expect(a, 403, "GET", "/dav/../alice/f.txt", "bob", &[], "");
    expect(a, 403, "DELETE", "/dav/", "bob", &[], "");

    let alice_token = token(&expect(a, 200, "LOCK", "/dav/f.txt", "alice", &[], LOCK));
    expect(a, 423, "PUT", "/dav/f.txt", "alice", &[], "x");
    expect(a, 204, "PUT", "/dav/f.txt", "bob", &[], "bob's again");
    let body = expect(
        a,
        207,
        "PROPFIND",
        "/dav/f.txt",
        "bob",
        &[("Depth", "0")],
        "",
    )
    .text();
    assert!(
        !body.contains(&alice_token),
        "bob sees alice's lock: {body}"
    );
    let unlock = format!("<{alice_token}>");
    expect(
        a,
        409,
        "UNLOCK",
        "/dav/f.txt",
        "bob",
        &[("Lock-Token", &unlock)],
        "",
    );
    let bob_token = token(&expect(a, 200, "LOCK", "/dav/f.txt", "bob", &[], LOCK));
    let iff = format!("(<{alice_token}>)");
    expect(a, 204, "PUT", "/dav/f.txt", "alice", &[("If", &iff)], "x");
    let iff = format!("(<{bob_token}>)");
    expect(a, 412, "PUT", "/dav/f.txt", "alice", &[("If", &iff)], "y");
    expect(
        a,
        204,
        "UNLOCK",
        "/dav/f.txt",
        "alice",
        &[("Lock-Token", &unlock)],
        "",
    );
    let unlock = format!("<{bob_token}>");
    expect(
        a,
        204,
        "UNLOCK",
        "/dav/f.txt",
        "bob",
        &[("Lock-Token", &unlock)],
        "",
    );

    expect(a, 403, "PROPFIND", "/dav/", "", &[("Depth", "0")], "");
    for u in [".x", "a:b", "a\\b", "trail.", "NUL", "con.txt"] {
        expect(a, 403, "PROPFIND", "/dav/", u, &[("Depth", "0")], "");
    }
    expect(a, 403, "GET", "/dav/f.txt", "Alice", &[], "");
    let mut names: Vec<String> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["alice", "bob"]);
}

/// fit's TestUserDirsNotADirectory.
#[test]
fn user_dirs_not_a_directory() {
    let root = dir("not-a-dir");
    fs::write(root.join("carol"), "c").unwrap();
    let srv = start(
        &format!(r#"{{"root": {}, "user_dirs": true}}"#, quote(&root)),
        &[],
    );
    expect(
        srv.addr,
        500,
        "PROPFIND",
        "/",
        "carol",
        &[("Depth", "0")],
        "",
    );
    assert_eq!(fs::read_to_string(root.join("carol")).unwrap(), "c");
}

/// fit's TestUserLists.
#[test]
fn user_lists() {
    for dirs in [false, true] {
        let root = dir(&format!("lists-{dirs}"));
        let mut params = format!(
            r#"{{"root": {}, "write_users": ["alice", "bob"], "read_only_users": ["guest"]"#,
            quote(&root)
        );
        if dirs {
            params.push_str(r#", "user_dirs": true"#);
        }
        params.push('}');
        let srv = start(&params, &[]);
        let a = srv.addr;
        expect(a, 201, "PUT", "/f.txt", "alice", &[], "a");
        // bob's own directory with user_dirs.
        expect(
            a,
            if dirs { 201 } else { 204 },
            "PUT",
            "/f.txt",
            "bob",
            &[],
            "b",
        );
        for u in ["guest", "carol"] {
            let r = expect(a, 200, "OPTIONS", "/", u, &[], "");
            assert_eq!(r.header("dav"), Some("1"), "user_dirs={dirs}: {u}'s DAV");
            expect(a, 405, "PUT", "/f.txt", u, &[], "x");
            expect(a, 405, "LOCK", "/f.txt", u, &[], LOCK);
            expect(a, 207, "PROPFIND", "/", u, &[("Depth", "1")], "");
        }
        if !dirs {
            expect(a, 405, "DELETE", "/f.txt", "", &[], "");
            assert_eq!(expect(a, 200, "GET", "/f.txt", "", &[], "").text(), "b");
        }
    }
    let root = dir("lists-ro");
    let srv = start(
        &format!(
            r#"{{"root": {}, "read_only_users": ["guest"]}}"#,
            quote(&root)
        ),
        &[],
    );
    let a = srv.addr;
    expect(a, 201, "PUT", "/f.txt", "", &[], "a");
    expect(a, 204, "PUT", "/f.txt", "carol", &[], "c");
    expect(a, 405, "PUT", "/f.txt", "guest", &[], "g");
}

/// fit's TestUserListErrors.
#[test]
fn user_list_errors() {
    let root = quote(&dir("list-errors"));
    for (params, want) in [
        (
            format!(r#"{{"root": {root}, "write_users": ["a", ""]}}"#),
            "write_users[1]: empty user",
        ),
        (
            format!(r#"{{"root": {root}, "read_only_users": [""]}}"#),
            "read_only_users[0]: empty user",
        ),
        (
            format!(r#"{{"root": {root}, "write_users": ["a"], "read_only_users": ["a"]}}"#),
            r#"write_users[0]: "a" is in read_only_users too"#,
        ),
    ] {
        let e = load(&params, &[]).err().unwrap_or_default();
        assert!(e.contains(want), "{params}: {e:?}, want {want:?}");
    }
}

/// fit's TestPrincipal.
#[test]
fn principal() {
    let root = dir("principal");
    let srv = start(&format!(r#"{{"root": {}}}"#, quote(&root)), &[]);
    let a = srv.addr;
    expect(a, 201, "PUT", "/f.txt", "alice", &[], "a");
    let r = expect(a, 200, "LOCK", "/f.txt", "alice", &[], LOCK);
    assert!(r.text().contains("lockdiscovery"));
    let t = token(&r);
    let unlock = format!("<{t}>");
    expect(
        a,
        403,
        "UNLOCK",
        "/f.txt",
        "bob",
        &[("Lock-Token", &unlock)],
        "",
    );
    let iff = format!("(<{t}>)");
    expect(a, 423, "PUT", "/f.txt", "bob", &[("If", &iff)], "b");
    expect(a, 204, "PUT", "/f.txt", "alice", &[("If", &iff)], "a2");
}

/// fit's TestRouteAuthenticationWarning: a webdav anyone may change, or one with users, on a
/// route no middleware authenticates, is warned of; with `basic_auth` or `read_only`, not.
#[test]
fn route_authentication_warning() {
    let root = quote(&dir("warning"));
    let doc = |route: &str| {
        format!(
            r#"{{"listeners": [{{"name": "web", "address": "127.0.0.1:0"}}], "routes": [{route}]}}"#
        )
    };
    let warnings = |route: &str| -> Vec<String> {
        let c = akit_config::from_json(&doc(route), None).unwrap();
        c.warnings.0.iter().map(ToString::to_string).collect()
    };
    let route = format!(r#"{{"handler": {{"module": "webdav", "params": {{"root": {root}}}}}}}"#);
    let w = warnings(&route);
    assert_eq!(w.len(), 1, "{w:?}");
    // At the module's name, as fit places it, not at the route.
    let col = doc(&route).find(r#""webdav""#).unwrap() + 1;
    assert!(
        w[0].starts_with(&format!("1:{col}: routes[0].handler.module: "))
            && w[0].contains("warning: http.handlers.webdav lets anyone who reaches it change the files it serves (read_only would not), and no middleware of its route authenticates: put jwt, basic_auth, forward_auth or client_cert before it"),
        "{w:?}"
    );
    let w = warnings(&format!(
        r#"{{"handler": {{"module": "webdav", "params": {{"root": {root}, "read_only": true, "user_dirs": true}}}}}}"#
    ));
    assert!(w.len() == 1 && w[0].contains("has user_dirs"), "{w:?}");
    assert!(
        warnings(&format!(
            r#"{{"handler": {{"module": "webdav", "params": {{"root": {root}, "read_only": true}}}}}}"#
        ))
        .is_empty()
    );
    let hash = "$2a$04$abcdefghijklmnopqrstuuJ8Q9bVq8Wv0wL1jVq2lJp6g4l5c3K6m";
    assert!(
        warnings(&format!(
            r#"{{"middleware": [{{"module": "basic_auth", "params": {{"users": [{{"username": "a", "password_hash": "{hash}"}}]}}}}], "handler": {{"module": "webdav", "params": {{"root": {root}}}}}}}"#
        ))
        .is_empty()
    );
}
