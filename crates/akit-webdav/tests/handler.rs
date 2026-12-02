//! The `webdav` handler (I216) through a listener, as fit's `handler/webdav` tests:
//! `TestProvisionErrors`, `TestServe`, `TestReadOnly`, `TestDotfilesDeny`, `TestLimits`, and
//! `TestOffloadRefuses` through a disk that holds the pool's workers.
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
use std::time::Duration;

use akio::{Backend, Engine, UringConfig};
use akit_runtime::{Env, GraphCell, HandlerParams, Registry, compile};

fn options() -> akit_listener::Options {
    let mut o = akit_listener::Options::default();
    o.backend = Some(match std::env::var("AKIO_TEST_BACKEND").as_deref() {
        Ok("uring") => Backend::IoUring({
            let mut v = UringConfig::default();
            v.strict = true;
            v
        }),
        _ => Backend::Epoll,
    });
    o.shutdown_timeout = Duration::from_secs(5);
    o
}

fn registry() -> Registry<HandlerParams> {
    Registry::new(&[akit_webdav::MODULES]).unwrap()
}

struct Server {
    engine: Engine,
    addr: SocketAddr,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.engine.shutdown();
        self.engine.wait();
    }
}

fn config(routes: &str) -> String {
    format!(r#"{{"listeners": [{{"name": "web", "address": "127.0.0.1:0"}}], "routes": {routes}}}"#)
}

fn serve_routes(routes: &str) -> Server {
    let json = config(routes);
    let mut config = akit_config::from_json(&json, None).unwrap_or_else(|e| panic!("{json}: {e}"));
    config.engine.event_loops = 2;
    let cell = GraphCell::new(compile(&config, &registry(), &Env::default()).unwrap());
    let engine = akit_listener::engine(&cell, &options()).unwrap();
    engine.start().unwrap();
    let addr = engine.local_addrs()[0];
    Server { engine, addr }
}

/// A server whose route matching `paths` (none: every path) goes to a `webdav` handler for
/// `root` with `extra` params.
fn serve(root: &Path, extra: &str, paths: &[&str]) -> Server {
    let matcher = if paths.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = paths.iter().map(|p| format!("{p:?}")).collect();
        format!(r#""match": {{"path": [{}]}}, "#, list.join(", "))
    };
    serve_routes(&format!(
        r#"[{{{matcher}"handler": {{"module": "webdav", "params": {{"root": {}{extra}}}}}}}]"#,
        quote(root)
    ))
}

fn quote(p: &Path) -> String {
    format!("{:?}", p.to_str().unwrap())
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

/// One request on a connection of its own, the response read to the connection's close.
fn request(
    addr: SocketAddr,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &[u8],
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
    // A server that answers before the body (413) may close before reading it all.
    let _ = s.write_all(body);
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

/// `request`, its status checked.
fn expect(
    addr: SocketAddr,
    status: u16,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Resp {
    let r = request(addr, method, target, headers, body.as_bytes());
    assert_eq!(r.status, status, "{method} {target}: body {:?}", r.text());
    r
}

/// A fresh directory under the target's test directory.
fn dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("webdav-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// The error a config's params give, from reading the config or compiling it.
fn config_error(params: &str) -> String {
    let json = config(&format!(
        r#"[{{"handler": {{"module": "webdav", "params": {params}}}}}]"#
    ));
    match akit_config::from_json(&json, None) {
        Err(e) => e.to_string(),
        Ok(c) => match compile(&c, &registry(), &Env::default()) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("{params} was taken"),
        },
    }
}

/// fit's TestProvisionErrors (`library`, I221's, not supported yet).
#[test]
fn provision_errors() {
    let d = dir("errors");
    let file = d.join("f");
    fs::write(&file, "").unwrap();
    let r = quote(&d);
    for (params, want) in [
        ("{}".to_owned(), "root"),
        (
            format!(r#"{{"root": {}}}"#, quote(&d.join("missing"))),
            "root",
        ),
        (
            format!(r#"{{"root": {}}}"#, quote(&file)),
            "not a directory",
        ),
        (
            format!(r#"{{"root": {r}, "prefix": "dav"}}"#),
            "does not start with /",
        ),
        (
            format!(r#"{{"root": {r}, "disk_io_timeout": "0s"}}"#),
            "more than 0",
        ),
        (
            format!(r#"{{"root": {r}, "dotfiles": "hide"}}"#),
            "dotfiles",
        ),
        (format!(r#"{{"root": {r}, "max_locks": -1}}"#), "max_locks"),
        (format!(r#"{{"root": {r}, "shared_locks": {{}}}}"#), "redis"),
        (
            format!(r#"{{"root": {r}, "shared_locks": {{"redis": {{"address": "nowhere"}}}}}}"#),
            "not a host and port",
        ),
        (
            format!(r#"{{"root": {r}, "shared_locks": {{"redis": {{"username": "u"}}}}}}"#),
            "password_file",
        ),
        (
            format!(r#"{{"root": {r}, "shared_locks": {{"redis": {{"ca_file": "x"}}}}}}"#),
            "needs tls",
        ),
        (
            format!(
                r#"{{"root": {r}, "shared_locks": {{"redis": {{"tls": true, "cert_file": "x"}}}}}}"#
            ),
            "cert_file needs key_file",
        ),
        (
            format!(
                r#"{{"root": {r}, "shared_locks": {{"redis": {{}}, "request_timeout": "0s"}}}}"#
            ),
            "more than 0",
        ),
        (
            format!(r#"{{"root": {r}, "library": "films"}}"#),
            "not supported yet",
        ),
    ] {
        let e = config_error(&params);
        assert!(e.contains(want), "{params}: {e}, want one about {want:?}");
    }
}

const LOCKINFO: &str = r#"<?xml version="1.0"?><D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>"#;

/// fit's TestServe: every method under the route's prefix, its disk work on the pool.
#[test]
fn serve_under_a_prefix() {
    let root = dir("serve");
    // A disk_io_timeout no other test uses, for a pool of this test's own.
    let srv = serve(&root, r#", "disk_io_timeout": "29s""#, &["/dav", "/dav/*"]);
    let a = srv.addr;
    let before = akit_webdav::pool_completed(Duration::from_secs(29));
    let r = expect(a, 200, "OPTIONS", "/dav/", &[], "");
    assert_eq!(r.header("dav"), Some("1, 2"));
    expect(a, 201, "MKCOL", "/dav/docs", &[], "");
    let big = "0123456789abcdef".repeat(1 << 16);
    expect(a, 201, "PUT", "/dav/docs/a.txt", &[], &big);
    assert_eq!(fs::read_to_string(root.join("docs/a.txt")).unwrap(), big);
    assert_eq!(
        expect(a, 200, "GET", "/dav/docs/a.txt", &[], "").text(),
        big
    );
    let body = expect(a, 207, "PROPFIND", "/dav/docs", &[("Depth", "1")], "").text();
    assert!(
        body.contains("<D:href>/dav/docs/a.txt</D:href>"),
        "PROPFIND hrefs lack the prefix: {body}"
    );
    let dest = format!("http://{a}/dav/docs/b.txt");
    expect(
        a,
        201,
        "COPY",
        "/dav/docs/a.txt",
        &[("Destination", &dest)],
        "",
    );
    expect(
        a,
        201,
        "MOVE",
        "/dav/docs/b.txt",
        &[("Destination", "/dav/c.txt")],
        "",
    );
    let lock = expect(a, 200, "LOCK", "/dav/c.txt", &[], LOCKINFO).text();
    assert!(lock.contains("<D:locktoken>"), "LOCK: {lock}");
    expect(a, 423, "DELETE", "/dav/c.txt", &[], "");
    expect(a, 204, "DELETE", "/dav/docs", &[], "");
    expect(a, 404, "GET", "/other", &[], "");
    // The handler's own names.
    expect(a, 403, "PUT", "/dav/.~akio-put-x", &[], "x");
    // Finder's files, with dotfiles allow.
    expect(a, 201, "PUT", "/dav/._c.txt", &[], "x");
    assert!(
        akit_webdav::pool_completed(Duration::from_secs(29)) > before,
        "no work ran on the pool"
    );
}

/// fit's TestReadOnly.
#[test]
fn read_only() {
    let root = dir("read-only");
    fs::write(root.join("f.txt"), "hi").unwrap();
    let srv = serve(&root, r#", "read_only": true"#, &[]);
    let a = srv.addr;
    let r = expect(a, 200, "OPTIONS", "/f.txt", &[], "");
    assert_eq!(r.header("dav"), Some("1"));
    expect(a, 200, "GET", "/f.txt", &[], "");
    expect(a, 207, "PROPFIND", "/", &[("Depth", "1")], "");
    for m in ["PUT", "DELETE", "MKCOL", "PROPPATCH", "LOCK"] {
        expect(a, 405, m, "/f.txt", &[], "x");
    }
    assert_eq!(fs::read_to_string(root.join("f.txt")).unwrap(), "hi");
}

/// fit's TestDotfilesDeny.
#[test]
fn dotfiles_deny() {
    let root = dir("dotfiles");
    for name in [".env", "f.txt"] {
        fs::write(root.join(name), "x").unwrap();
    }
    let srv = serve(&root, r#", "dotfiles": "deny""#, &[]);
    let a = srv.addr;
    expect(a, 404, "GET", "/.env", &[], "");
    expect(a, 404, "PUT", "/.git/config", &[], "x");
    expect(a, 403, "COPY", "/f.txt", &[("Destination", "/.f")], "");
    let body = expect(a, 207, "PROPFIND", "/", &[("Depth", "1")], "").text();
    assert!(
        !body.contains(".env") && body.contains("f.txt"),
        "PROPFIND: {body}"
    );
}

/// fit's TestLimits.
#[test]
fn limits() {
    let root = dir("limits");
    let srv = serve(
        &root,
        r#", "max_upload_bytes": 1000, "browse": false, "max_xml_bytes": 100"#,
        &[],
    );
    let a = srv.addr;
    expect(a, 201, "PUT", "/f", &[], &"a".repeat(1000));
    expect(a, 413, "PUT", "/f", &[], &"b".repeat(1001));
    assert_eq!(
        expect(a, 200, "GET", "/f", &[], "").text(),
        "a".repeat(1000)
    );
    expect(a, 403, "GET", "/", &[], "");
    expect(a, 207, "PROPFIND", "/", &[("Depth", "1")], "");
    let big = format!(
        r#"<D:propfind xmlns:D="DAV:"><D:prop>{}</D:prop></D:propfind>"#,
        "<D:getetag/>".repeat(20)
    );
    expect(a, 413, "PROPFIND", "/", &[("Depth", "0")], &big);
    // Depth infinity, which a PROPFIND with no Depth asks for, is refused without
    // allow_propfind_infinity.
    expect(a, 403, "PROPFIND", "/", &[], "");
}

/// A PROPFIND of a tree past `max_propfind_responses` ends with a 507 for the request's URL,
/// and `allow_propfind_infinity` lets the whole tree be listed.
#[test]
fn propfind_bounds() {
    let root = dir("propfind");
    fs::create_dir_all(root.join("a/b")).unwrap();
    for i in 0..5 {
        fs::write(root.join(format!("a/b/f{i}")), "x").unwrap();
    }
    let srv = serve(
        &root,
        r#", "allow_propfind_infinity": true, "max_propfind_responses": 4"#,
        &[],
    );
    let body = expect(srv.addr, 207, "PROPFIND", "/", &[], "").text();
    assert_eq!(body.matches("<D:response>").count(), 5, "{body}");
    assert!(body.contains("507"), "{body}");
}

/// fit's TestOffloadRefuses, through the handler: a lock past `max_locks` is 503 with
/// `Retry-After`, as is work the pool cannot take up (akio-webdav's own tests hold a pool's
/// workers; here the queue is the shared pool's, which other tests use).
#[test]
fn max_locks() {
    let root = dir("max-locks");
    let srv = serve(&root, r#", "max_locks": 2"#, &[]);
    let a = srv.addr;
    for f in ["/a", "/b"] {
        expect(a, 201, "LOCK", f, &[], LOCKINFO);
    }
    let r = expect(a, 503, "LOCK", "/c", &[], LOCKINFO);
    assert!(r.header("retry-after").is_some());
}
