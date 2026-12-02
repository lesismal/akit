//! `shared_locks` (I220), as fit's `handler/webdav` `redislocks_test.go`: two handlers on one
//! directory through one Redis, as two instances would be, and Redis paused. They need Docker
//! (a `redis:7-alpine` container of their own) and are skipped without it.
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
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("webdav-shared-{name}"));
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

/// A Redis in a container of the test's own, removed when dropped; `None` without Docker.
struct Redis {
    id: String,
    addr: String,
}

impl Drop for Redis {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker")
            .args(["rm", "-f", &self.id])
            .output();
    }
}

fn docker(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("docker")
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn redis() -> Option<Redis> {
    let id = docker(&[
        "run",
        "-d",
        "--rm",
        "-p",
        "127.0.0.1::6379",
        "redis:7-alpine",
    ])?;
    let port = docker(&["port", &id, "6379/tcp"])?;
    let addr = port.lines().next()?.trim().to_owned();
    let r = Redis { id, addr };
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while docker(&["exec", &r.id, "redis-cli", "ping"]).as_deref() != Some("PONG") {
        if std::time::Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Some(r)
}

fn shared(root: &Path, r: &Redis, name: &str) -> String {
    format!(
        r#"{{"root": {}, "shared_locks": {{"name": "{name}", "redis": {{"address": "{}"}}, "request_timeout": "1s"}}}}"#,
        quote(root),
        r.addr
    )
}

/// fit's TestSharedLocksAcrossInstances: two handlers on one directory through one Redis (two
/// roots naming the directory, as two instances' mounts would): 423 through the other, the
/// holder's token only, lockdiscovery, UNLOCK 403 and 204, a deep collection lock, DELETE dropping
/// it for both, the Admin API listing and removing the other's.
#[test]
fn shared_locks_across_instances() {
    let Some(r) = redis() else {
        eprintln!("no Docker: skipped");
        return;
    };
    let dir1 = dir("across");
    let dir2 = dir1.with_file_name("webdav-shared-across-mount");
    let _ = fs::remove_file(&dir2);
    std::os::unix::fs::symlink(&dir1, &dir2).unwrap();
    let one = start(&shared(&dir1, &r, "team"), &[]);
    let two = start(&shared(&dir2, &r, "team"), &[]);
    let (a, b) = (one.addr, two.addr);
    expect(a, 201, "PUT", "/f.txt", "alice", &[], "a");
    let t = token(&expect(a, 200, "LOCK", "/f.txt", "alice", &[], LOCK));
    expect(b, 423, "PUT", "/f.txt", "alice", &[], "x");
    let iff = format!("(<{t}>)");
    expect(b, 423, "PUT", "/f.txt", "bob", &[("If", &iff)], "x");
    expect(b, 204, "PUT", "/f.txt", "alice", &[("If", &iff)], "x");
    let body = expect(b, 207, "PROPFIND", "/f.txt", "bob", &[("Depth", "0")], "").text();
    assert!(body.contains(&t), "lockdiscovery: {body}");
    let unlock = format!("<{t}>");
    expect(
        b,
        403,
        "UNLOCK",
        "/f.txt",
        "bob",
        &[("Lock-Token", &unlock)],
        "",
    );
    expect(
        b,
        204,
        "UNLOCK",
        "/f.txt",
        "alice",
        &[("Lock-Token", &unlock)],
        "",
    );
    expect(a, 204, "PUT", "/f.txt", "bob", &[], "y");
    // A deep lock on a collection guards its members through the other.
    expect(a, 201, "MKCOL", "/d", "alice", &[], "");
    expect(a, 201, "PUT", "/d/m.txt", "alice", &[], "m");
    let deep = token(&expect(a, 200, "LOCK", "/d", "alice", &[], LOCK));
    expect(b, 423, "PUT", "/d/m.txt", "alice", &[], "x");
    expect(b, 423, "DELETE", "/d", "alice", &[], "");
    let iff = format!("(<{deep}>)");
    expect(b, 204, "DELETE", "/d", "alice", &[("If", &iff)], "");
    expect(a, 201, "MKCOL", "/d", "alice", &[], "");
    // The Admin API lists every instance's locks and removes the other's.
    let t2 = token(&expect(b, 200, "LOCK", "/f.txt", "bob", &[], LOCK));
    let shares = akit_webdav_admin("GET", "/webdav");
    assert!(shares.contains("\"locks_in\":\"redis\""), "{shares}");
    let locks = akit_webdav_admin("GET", &format!("/webdav/locks?root={}", dir1.display()));
    assert!(locks.contains(&t2), "{locks}");
    akit_webdav_admin("DELETE", &format!("/webdav/locks/{t2}"));
    expect(a, 204, "PUT", "/f.txt", "alice", &[], "z");
    let _ = fs::remove_file(&dir2);
}

/// One request of the Admin API's `/webdav` endpoints, its body.
fn akit_webdav_admin(method: &str, path: &str) -> String {
    let engine = Engine::builder()
        .listen(
            Listener::tcp("127.0.0.1:0".parse().unwrap())
                .backend(backend())
                .threads(1)
                .serve(serve(|ctx: &mut Context| {
                    if !akit_webdav::serve_admin(ctx) {
                        ctx.respond(akio_http::Response::new(404));
                    }
                })),
        )
        .build()
        .unwrap();
    engine.start().unwrap();
    let r = request(engine.local_addrs()[0], method, path, &[], "");
    engine.shutdown();
    engine.wait();
    assert!(r.status < 300, "{method} {path}: {} {}", r.status, r.text());
    r.text()
}

/// fit's TestSharedLocksRedisDown: with Redis paused, changes, LOCK and UNLOCK are 503 with
/// `Retry-After` within the timeout, GET and PROPFIND served; the lock holds once Redis is back.
#[test]
fn shared_locks_redis_down() {
    let Some(r) = redis() else {
        eprintln!("no Docker: skipped");
        return;
    };
    let root = dir("down");
    let srv = start(&shared(&root, &r, "down"), &[]);
    let a = srv.addr;
    expect(a, 201, "PUT", "/f.txt", "alice", &[], "a");
    let t = token(&expect(a, 200, "LOCK", "/f.txt", "alice", &[], LOCK));
    docker(&["pause", &r.id]).unwrap();
    let unlock = format!("<{t}>");
    for (m, h, body) in [
        ("PUT", vec![], "x"),
        ("LOCK", vec![], LOCK),
        ("UNLOCK", vec![("Lock-Token", unlock.as_str())], ""),
        ("DELETE", vec![], ""),
    ] {
        let started = std::time::Instant::now();
        let resp = expect(a, 503, m, "/f.txt", "alice", &h, body);
        assert!(resp.header("retry-after").is_some(), "{m}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{m} took {:?}",
            started.elapsed()
        );
    }
    assert_eq!(
        expect(a, 200, "GET", "/f.txt", "alice", &[], "").text(),
        "a"
    );
    expect(a, 207, "PROPFIND", "/f.txt", "alice", &[("Depth", "0")], "");
    docker(&["unpause", &r.id]).unwrap();
    // Past the back-off, the lock is still held.
    std::thread::sleep(Duration::from_millis(1200));
    expect(a, 423, "PUT", "/f.txt", "alice", &[], "x");
    let iff = format!("(<{t}>)");
    expect(a, 204, "PUT", "/f.txt", "alice", &[("If", &iff)], "x");
}
