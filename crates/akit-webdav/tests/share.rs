//! Shares (I218), as fit's `handler/webdav` `share_test.go`: a root's locks and counters kept
//! across reloads and seen by every handler of it, and the Admin API's `/webdav` endpoints and
//! metrics.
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
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("webdav-share-{name}"));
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

/// The Admin API's `/webdav` endpoints, served alone.
struct AdminApi(Engine, SocketAddr);

impl Drop for AdminApi {
    fn drop(&mut self) {
        self.0.shutdown();
        self.0.wait();
    }
}

fn admin() -> AdminApi {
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
    let a = engine.local_addrs()[0];
    AdminApi(engine, a)
}

fn root_json(root: &Path) -> String {
    let mut s = String::new();
    for c in root.to_str().unwrap().chars() {
        if c == '"' || c == '\\' {
            s.push('\\');
        }
        s.push(c);
    }
    format!("\"root\":\"{s}\"")
}

/// fit's TestShareAcrossReload: a lock taken under one config holds under the next, the bound
/// follows the latest, the share goes with the last handler.
#[test]
fn share_across_reload() {
    let root = dir("reload");
    let params = |max: usize| format!(r#"{{"root": {}, "max_locks": {max}}}"#, quote(&root));
    let first = start(&params(5), &[]);
    let a = first.addr;
    let t = token(&expect(a, 201, "LOCK", "/f.txt", "", &[], LOCK));
    // A dead property, kept by the share too.
    let prop = r#"<D:propertyupdate xmlns:D="DAV:"><D:set><D:prop><x:color xmlns:x="urn:x">red</x:color></D:prop></D:set></D:propertyupdate>"#;
    let iff = format!("(<{t}>)");
    expect(a, 207, "PROPPATCH", "/f.txt", "", &[("If", &iff)], prop);
    // The next config's handler, while the first's still serves (a reload's overlap).
    let second = start(&params(1), &[]);
    let b = second.addr;
    expect(b, 423, "PUT", "/f.txt", "", &[], "x");
    expect(b, 204, "PUT", "/f.txt", "", &[("If", &iff)], "x");
    let find =
        r#"<D:propfind xmlns:D="DAV:"><D:prop><x:color xmlns:x="urn:x"/></D:prop></D:propfind>"#;
    let r = expect(b, 207, "PROPFIND", "/f.txt", "", &[("Depth", "0")], find);
    assert!(r.text().contains("red"), "{}", r.text());
    drop(first);
    // The latest config's max_locks, 1: the one held fills it.
    expect(b, 503, "LOCK", "/g.txt", "", &[], LOCK);
    let api = admin();
    let shares = request(api.1, "GET", "/webdav", &[], "").text();
    assert!(shares.contains(&root_json(&root)), "{shares}");
    assert!(shares.contains("\"handlers\":1"), "{shares}");
    drop(second);
    let shares = request(api.1, "GET", "/webdav", &[], "").text();
    assert!(!shares.contains(&root_json(&root)), "{shares}");
}

/// fit's TestAdminEndpoints: the shares, their locks, a lock removed, and the metrics.
#[test]
fn admin_endpoints() {
    let root = dir("admin");
    let srv = start(&format!(r#"{{"root": {}}}"#, quote(&root)), &[]);
    let a = srv.addr;
    expect(a, 201, "PUT", "/a.txt", "alice", &[], "12345");
    expect(a, 200, "GET", "/a.txt", "alice", &[], "");
    let t = token(&expect(a, 200, "LOCK", "/a.txt", "alice", &[], LOCK));
    let api = admin();
    let shares = request(api.1, "GET", "/webdav", &[], "");
    assert_eq!(shares.status, 200);
    let body = shares.text();
    let i = body.find(&root_json(&root)).expect("the share");
    let mine = &body[i..];
    for want in [
        "\"locks_in\":\"memory\"",
        "\"locks\":1",
        "\"max_locks\":10000",
        "\"PUT\":1",
        "\"GET\":1",
        "\"LOCK\":1",
        "\"uploaded_bytes\":5",
        "\"downloaded_bytes\":5",
        "\"puts\":1",
        "\"puts_failed\":0",
    ] {
        assert!(mine.contains(want), "{want} in {mine}");
    }
    let q = format!("/webdav/locks?root={}", root.to_str().unwrap());
    let locks = request(api.1, "GET", &q, &[], "").text();
    assert!(
        locks.contains(&t)
            && locks.contains("\"path\":\"/a.txt\"")
            && locks.contains("\"principal\":\"alice\"")
            && locks.contains("\"depth\":\"infinity\"")
            && locks.contains("\"scope\":\"exclusive\"")
            && locks.contains("\"expires\":"),
        "{locks}"
    );
    let mut metrics = Vec::new();
    akit_webdav::write_metrics(&mut metrics);
    let m = String::from_utf8(metrics).unwrap();
    let r = root.to_str().unwrap();
    for want in [
        format!("fit_webdav_requests_total{{root=\"{r}\",method=\"PUT\"}} 1"),
        format!("fit_webdav_bytes_total{{root=\"{r}\",direction=\"upload\"}} 5"),
        format!("fit_webdav_puts_total{{root=\"{r}\",result=\"ok\"}} 1"),
        format!("fit_webdav_locks{{root=\"{r}\"}} 1"),
        format!("fit_webdav_overloaded_total{{root=\"{r}\"}} 0"),
        "fit_webdav_pool_queued{disk_io_timeout=\"30s\"}".to_owned(),
    ] {
        assert!(m.contains(&want), "{want} in {m}");
    }
    let del = format!("/webdav/locks/{t}");
    assert_eq!(request(api.1, "DELETE", &del, &[], "").status, 204);
    assert_eq!(request(api.1, "DELETE", &del, &[], "").status, 404);
    expect(a, 204, "PUT", "/a.txt", "bob", &[], "x");
}
