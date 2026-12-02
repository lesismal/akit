//! `library` (I221), as fit's `handler/webdav/library_test.go`: a media library served read-only
//! over WebDAV, on akit-media's test library.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use akio::Engine;
use akit_roles::host::Manager;
use akit_runtime::upstream::EngineSlot;
use akit_runtime::{Env, GraphCell, HandlerParams, Registry, compile};

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}

/// akit-media's test library, copied under the target's test directory as `name`.
fn copy_lib(name: &str) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("webdav-lib-{name}"));
    let _ = std::fs::remove_dir_all(&p);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../akit-media/tests/data/medialib/lib"),
        &p,
    );
    std::fs::canonicalize(p).unwrap()
}

struct Akit {
    engine: Arc<Engine>,
    roles: Manager,
    http: SocketAddr,
    _cell: GraphCell,
}

impl Drop for Akit {
    fn drop(&mut self) {
        self.roles.stop(Duration::ZERO);
        self.engine.shutdown();
    }
}

fn config(roots: &[&Path], params: &str) -> String {
    let roots: Vec<String> = roots
        .iter()
        .map(|r| format!("{:?}", r.to_str().unwrap()))
        .collect();
    format!(
        r#"{{"listeners": [{{"name": "web", "address": "127.0.0.1:0"}}],
          "media_library": [{{"name": "films", "roots": [{}]}}],
          "routes": [{{"match": {{"path": ["/media", "/media/*"]}}, "handler": {{"module": "webdav", "params": {{"library": "films"{params}}}}}}}]}}"#,
        roots.join(", ")
    )
}

/// akit serving `json`, its library role applied and scanned when `roles`.
fn start(json: &str, roles: bool) -> Akit {
    let config = akit_config::from_json(json, None).unwrap_or_else(|e| panic!("{json}: {e}"));
    let slot = EngineSlot::new();
    let registry: Registry<HandlerParams> = Registry::new(&[akit_webdav::MODULES]).unwrap();
    let cell = GraphCell::new(compile(&config, &registry, &Env::new(slot.clone())).unwrap());
    let engine =
        Arc::new(akit_listener::engine(&cell, &akit_listener::Options::default()).unwrap());
    engine.start().unwrap();
    assert!(slot.set(Arc::clone(&engine)));
    let http = engine.local_addrs()[0];
    let mut m = Manager::new(
        &[akit_media::library::MEDIA_LIBRARY],
        Arc::clone(&engine),
        None,
    );
    if roles {
        let errs = m.apply(&config);
        assert!(errs.is_empty(), "{errs:?}");
        scanned(&engine, 1);
    }
    Akit {
        engine,
        roles: m,
        http,
        _cell: cell,
    }
}

fn scanned(engine: &Arc<Engine>, scans: u64) {
    let l = akit_media::library::lookup(akit_media::library::key(engine), "films").unwrap();
    l.wait_status(Duration::from_secs(30), |st| {
        st.scans >= scans && !st.scanning
    })
    .expect("the library's scan");
}

fn rescan(engine: &Arc<Engine>) {
    let l = akit_media::library::lookup(akit_media::library::key(engine), "films").unwrap();
    let n = l.status().scans;
    l.rescan();
    scanned(engine, n + 1);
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

fn request(addr: SocketAddr, method: &str, target: &str, headers: &[(&str, &str)]) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut req = format!(
        "{method} {target} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: 0\r\n"
    );
    for (n, v) in headers {
        req.push_str(&format!("{n}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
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

/// fit's TestLibraryView: two roots merged; no sidecar, non-media file or broken item; GET,
/// Range, an ETag equal to PROPFIND's, 304; every change 405 and `DAV: 1`; a changed poster 404
/// until a rescan, then its new bytes; a removed directory gone after the next scan.
#[test]
fn library_view() {
    let one = copy_lib("one");
    let two = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("webdav-lib-two");
    let _ = std::fs::remove_dir_all(&two);
    std::fs::create_dir_all(two.join("extra")).unwrap();
    std::fs::copy(one.join("films/bbb.360p.mp4"), two.join("extra/more.mp4")).unwrap();
    // A path both roots hold is the first's.
    std::fs::create_dir_all(two.join("films")).unwrap();
    std::fs::write(two.join("films/bbb.mp4"), b"not the first root's").unwrap();
    let two = std::fs::canonicalize(two).unwrap();
    let a = start(&config(&[&one, &two], ""), true);
    let h = a.http;
    let list = request(h, "PROPFIND", "/media/", &[("Depth", "1")]).text();
    for want in ["/media/films/", "/media/clips/", "/media/extra/"] {
        assert!(list.contains(want), "{want} in {list}");
    }
    let films = request(h, "PROPFIND", "/media/films/", &[("Depth", "1")]);
    assert_eq!(films.status, 207);
    let films = films.text();
    for want in ["bbb.mp4", "bbb.jpg", "bbb.en.srt", "bbb.audio-fr.m4a"] {
        assert!(films.contains(want), "{want} in {films}");
    }
    assert!(!films.contains("sintel.json"), "a sidecar: {films}");
    assert!(
        !list.contains("notes.txt") && !list.contains("broken.mp4"),
        "{list}"
    );
    // GET, Range, ETag equal to PROPFIND's, 304.
    let g = request(h, "GET", "/media/films/bbb.mp4", &[]);
    assert_eq!(g.status, 200);
    assert_eq!(g.body, std::fs::read(one.join("films/bbb.mp4")).unwrap());
    let etag = g.header("etag").unwrap().to_owned();
    let p = request(h, "PROPFIND", "/media/films/bbb.mp4", &[("Depth", "0")]).text();
    assert!(
        p.contains(&etag.replace('"', "&quot;")) || p.contains(&etag),
        "{etag} in {p}"
    );
    let r = request(h, "GET", "/media/films/bbb.mp4", &[("Range", "bytes=0-9")]);
    assert_eq!((r.status, r.body.len()), (206, 10));
    let n = request(
        h,
        "GET",
        "/media/films/bbb.mp4",
        &[("If-None-Match", &etag)],
    );
    assert_eq!(n.status, 304);
    // Read-only.
    assert_eq!(
        request(h, "OPTIONS", "/media/", &[]).header("dav"),
        Some("1")
    );
    for m in ["PUT", "DELETE", "MKCOL", "LOCK", "PROPPATCH", "MOVE"] {
        assert_eq!(
            request(h, m, "/media/films/bbb.mp4", &[]).status,
            405,
            "{m}"
        );
    }
    // A poster changed since the scan: 404 until a rescan, then its new bytes.
    std::fs::write(one.join("films/bbb.jpg"), b"a new poster").unwrap();
    assert_eq!(request(h, "GET", "/media/films/bbb.jpg", &[]).status, 404);
    rescan(&a.engine);
    let g = request(h, "GET", "/media/films/bbb.jpg", &[]);
    assert_eq!((g.status, g.text().as_str()), (200, "a new poster"));
    // A removed directory, gone after the next scan.
    std::fs::remove_dir_all(two.join("extra")).unwrap();
    rescan(&a.engine);
    let list = request(h, "PROPFIND", "/media/", &[("Depth", "1")]).text();
    assert!(!list.contains("/media/extra/"), "{list}");
}

/// fit's TestLibraryNotReady: 503 with `Retry-After` before the library is loaded.
#[test]
fn library_not_ready() {
    let one = copy_lib("not-ready");
    let a = start(&config(&[&one], ""), false);
    let r = request(a.http, "PROPFIND", "/media/", &[("Depth", "1")]);
    assert_eq!(r.status, 503);
    assert_eq!(r.header("retry-after"), Some("1"));
}

/// fit's TestLibraryParams: what would write, lock or read the disk is refused with `library`.
#[test]
fn library_params() {
    let one = copy_lib("params");
    for (params, want) in [
        (r#", "root": "/tmp""#, "root"),
        (r#", "user_dirs": true"#, "user_dirs"),
        (r#", "write_users": ["a"]"#, "write_users"),
        (r#", "max_upload_bytes": 5"#, "max_upload_bytes"),
        (r#", "disk_io_timeout": "1s""#, "disk_io_timeout"),
    ] {
        let e = akit_config::from_json(&config(&[&one], params), None)
            .err()
            .unwrap_or_else(|| panic!("{params} taken"))
            .to_string();
        assert!(
            e.contains(want) && e.contains("does not apply with library"),
            "{params}: {e}"
        );
    }
    let nope = config(&[&one], "").replace(r#""library": "films""#, r#""library": "nope""#);
    let e = akit_config::from_json(&nope, None)
        .err()
        .unwrap()
        .to_string();
    assert!(
        e.contains("there is no media_library named \"nope\""),
        "{e}"
    );
}
