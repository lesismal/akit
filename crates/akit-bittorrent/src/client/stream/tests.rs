//! fit's `handler/btstream` tests, ported (I155): a range asked while its pieces are missing,
//! answered once a seeder comes; the answers of a downloaded torrent (paths, indexes, the
//! largest file, ranges, 416, HEAD, conditions, what is not found); the role not running; a
//! client cut while its stream waits and while it streams; `max_streams`; `read_timeout`; a
//! torrent added by magnet link on the fly, its linger and `max_temporary`,
//! `max_temporary_bytes`; the units (`parseRange`, `noneMatch`, the types).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use akio_bittorrent::metainfo::{Builder, MetaInfo};
use akit_config::bittorrent::BtStream as Params;

use super::super::tests::{ANY, Env, data, tmp, wait_for};
use super::super::{AddRequest, ApiError, Source};
use super::{content_type, none_match, parse_range};

/// A torrent of a show: `show/ep1.mp4` (`size` bytes) and `notes.txt`, with its bytes.
struct Content {
    mi: MetaInfo,
    id: String,
    video: Vec<u8>,
    notes: Vec<u8>,
}

fn content(size: usize, piece: u32, seed: u32) -> Content {
    let video = data(size, seed);
    let notes = b"notes of the show\n".to_vec();
    let mi = Builder::new("show")
        .piece_length(piece)
        .build_files(&[
            (vec!["ep1.mp4".to_owned()], video.clone()),
            (vec!["notes.txt".to_owned()], notes.clone()),
        ])
        .unwrap();
    let mi = MetaInfo::parse(&mi.to_bytes()).unwrap();
    Content {
        id: super::super::hex(&mi.info_hash.0),
        mi,
        video,
        notes,
    }
}

/// A seeder role of `c`: where it listens.
fn seeder(name: &str, c: &Content) -> (Env, SocketAddr) {
    let env = Env::start_in(tmp(name), ANY, "");
    let root = env.downloads().join("show");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("ep1.mp4"), &c.video).unwrap();
    std::fs::write(root.join("notes.txt"), &c.notes).unwrap();
    let api = env.api();
    let id = api
        .add(Source::Torrent(c.mi.to_bytes()), AddRequest::default())
        .unwrap()
        .id;
    wait_for("the seeder's check", 20, || {
        api.get(&id).is_ok_and(|s| s.state == "seeding")
    });
    let addr = api.listen_addr().unwrap();
    (env, addr)
}

/// A role and a listener serving `bt_stream` with `params` on its engine.
struct Fixture {
    env: Env,
    http: SocketAddr,
}

fn fixture(name: &str, params: &Params) -> Fixture {
    let env = Env::start_in(tmp(name), ANY, "");
    let id = env
        .engine
        .add_listener(
            akio::Listener::tcp(SocketAddr::from(([127, 0, 0, 1], 0))).serve(akio_http::serve(
                super::service(
                    akit_runtime::upstream::EngineSlot::with(Arc::clone(&env.engine)),
                    params,
                ),
            )),
        )
        .unwrap();
    let http = env
        .engine
        .listeners()
        .into_iter()
        .find(|l| l.id == id)
        .unwrap()
        .local_addr;
    Fixture { env, http }
}

/// An answer: its status, header fields (lower-case names) and body.
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Sends a request, `extra` header lines, and reads its answer to the connection's close.
fn send(addr: SocketAddr, method: &str, target: &str, extra: &[(&str, &str)]) -> Answer {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut req = format!("{method} {target} HTTP/1.1\r\nHost: t\r\nConnection: close\r\n");
    for (k, v) in extra {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let at = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let head = String::from_utf8_lossy(&out[..at]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap()[9..12].parse().unwrap();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    Answer {
        status,
        headers,
        body: out[at..].to_vec(),
    }
}

/// A request left open: its connection.
fn open(addr: SocketAddr, target: &str, extra: &str) -> TcpStream {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    write!(s, "GET {target} HTTP/1.1\r\nHost: t\r\n{extra}\r\n").unwrap();
    s
}

fn magnet_path(c: &Content, file: &str, peer: SocketAddr) -> String {
    let mut m = c.mi.magnet();
    m.peers = vec![peer];
    let link = m.to_string();
    let escaped: String = link
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("/bt/{}/{file}?magnet={escaped}", c.id)
}

/// fit's `TestRangeWhileDownloading`: a range of a file whose pieces the role has not got waits,
/// and is answered once a seeder comes and the pieces arrive.
#[test]
fn a_range_while_downloading() {
    let c = content((1 << 20) + 777, 32 << 10, 201);
    let f = fixture("bts-range", &Params::default());
    let api = f.env.api();
    api.add(Source::Torrent(c.mi.to_bytes()), AddRequest::default())
        .unwrap();
    let (from, to) = (700_000usize, 800_000usize);
    let http = f.http;
    let target = format!("/bt/{}/show/ep1.mp4", c.id);
    let range = format!("bytes={from}-{to}");
    let got = std::thread::spawn(move || send(http, "GET", &target, &[("Range", &range)]));
    wait_for("the stream to wait for its pieces", 20, || {
        api.streams_of(&c.id) == 1
    });
    assert!(!got.is_finished(), "answered with no piece downloaded");
    let (_seed, peer) = seeder("bts-range-seed", &c);
    api.torrent(&c.id).unwrap().unwrap().add_peers(&[peer]);
    let r = got.join().unwrap();
    assert_eq!(r.status, 206, "{}", String::from_utf8_lossy(&r.body));
    assert_eq!(
        r.header("content-range"),
        Some(format!("bytes {from}-{to}/{}", c.video.len()).as_str())
    );
    assert_eq!(r.header("content-type"), Some("video/mp4"));
    assert_eq!(r.header("accept-ranges"), Some("bytes"));
    assert!(r.body == c.video[from..=to], "{} bytes", r.body.len());
    wait_for("the stream to end", 20, || api.streams_of(&c.id) == 0);
}

/// fit's `TestServing`: a downloaded torrent's files by path, index and as the largest, ranges,
/// 416, HEAD, conditions, and what is not found; fit's `TestRoleNotRunning`.
#[test]
fn serving() {
    let c = content(300_000, 32 << 10, 203);
    let (_seed, peer) = seeder("bts-serve-seed", &c);
    let p = Params {
        cache_control: "public, max-age=60".into(),
        cors: "*".into(),
        ..Params::default()
    };
    let mut f = fixture("bts-serve", &p);
    let api = f.env.api();
    api.add(
        Source::Torrent(c.mi.to_bytes()),
        AddRequest {
            peers: vec![peer],
            ..AddRequest::default()
        },
    )
    .unwrap();
    wait_for("the download", 60, || {
        api.get(&c.id).is_ok_and(|s| s.complete)
    });
    let base = format!("/bt/{}/", c.id);
    let get = |path: &str, extra: &[(&str, &str)]| send(f.http, "GET", path, extra);
    let r = get(&format!("{base}show/ep1.mp4"), &[]);
    assert_eq!(r.status, 200);
    assert!(r.body == c.video);
    let len = c.video.len().to_string();
    assert_eq!(r.header("content-length"), Some(len.as_str()));
    assert_eq!(r.header("cache-control"), Some("public, max-age=60"));
    assert_eq!(r.header("access-control-allow-origin"), Some("*"));
    let etag = r.header("etag").unwrap().to_owned();
    let notes =
        c.mi.info
            .files
            .iter()
            .position(|f| f.path == ["notes.txt"])
            .unwrap();
    let r = get(&format!("{base}{notes}"), &[]);
    assert_eq!((r.status, r.body.clone()), (200, c.notes.clone()));
    assert_eq!(r.header("content-type"), Some("text/plain; charset=utf-8"));
    assert!(get(&base, &[]).body == c.video, "the largest file");
    assert!(
        get(&format!("/bt/{}", c.id), &[]).body == c.video,
        "the largest file"
    );
    let ep = format!("{base}show/ep1.mp4");
    let r = get(&ep, &[("Range", "bytes=-100")]);
    assert_eq!(r.status, 206);
    assert!(r.body == c.video[c.video.len() - 100..]);
    let r = get(&ep, &[("Range", "bytes=299990-")]);
    assert_eq!(r.status, 206);
    assert!(r.body == c.video[299_990..]);
    let r = get(&ep, &[("Range", "bytes=300000-")]);
    assert_eq!(r.status, 416);
    assert_eq!(r.header("content-range"), Some("bytes */300000"));
    let r = send(f.http, "HEAD", &ep, &[]);
    assert_eq!(r.status, 200);
    assert!(r.body.is_empty());
    assert_eq!(r.header("content-length"), Some(len.as_str()));
    let r = send(f.http, "HEAD", &ep, &[("Range", "bytes=10-19")]);
    assert_eq!((r.status, r.header("content-length")), (206, Some("10")));
    assert_eq!(get(&ep, &[("If-None-Match", &etag)]).status, 304);
    // An If-Range of another version asks for the whole file.
    let r = get(&ep, &[("Range", "bytes=0-9"), ("If-Range", "\"other\"")]);
    assert_eq!(r.status, 200);
    let r = get(&ep, &[("Range", "bytes=0-9"), ("If-Range", &etag)]);
    assert_eq!((r.status, r.body.clone()), (206, c.video[..10].to_vec()));
    // Several ranges are answered with the whole file.
    assert_eq!(get(&ep, &[("Range", "bytes=0-9,20-29")]).status, 200);
    assert_eq!(get(&format!("{base}show/nope.mp4"), &[]).status, 404);
    assert_eq!(get(&format!("{base}99"), &[]).status, 404);
    assert_eq!(get(&format!("/bt/{}x/0", &c.id[..39]), &[]).status, 404);
    let other = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(get(&format!("/bt/{other}/0"), &[]).status, 404);
    assert_eq!(send(f.http, "POST", &format!("{base}0"), &[]).status, 405);
    // A magnet link with magnet off.
    assert_eq!(get(&magnet_path(&c, "0", peer), &[]).status, 403);
    // The role stopped.
    f.env.roles.stop(Duration::ZERO);
    assert_eq!(get(&format!("/bt/{other}/0"), &[]).status, 503);
}

/// fit's `TestCutConnection` and `TestMaxStreams`: a client cut while its stream waits for pieces
/// ends the stream, its slot and hold given back; past `max_streams` a request is answered 503
/// with `Retry-After`, and a slot is taken again once a stream ends.
#[test]
fn cut_connections_and_max_streams() {
    let c = content(1 << 20, 64 << 10, 205);
    let f = fixture(
        "bts-cut",
        &Params {
            max_streams: 1,
            ..Params::default()
        },
    );
    let api = f.env.api();
    api.add(Source::Torrent(c.mi.to_bytes()), AddRequest::default())
        .unwrap();
    let path = format!("/bt/{}/show/ep1.mp4", c.id);
    let conn = open(f.http, &path, "Range: bytes=500000-\r\n");
    wait_for("the stream to wait for its pieces", 20, || {
        api.streams_of(&c.id) == 1
    });
    let r = send(f.http, "GET", &path, &[]);
    assert_eq!(r.status, 503);
    assert!(r.header("retry-after").is_some());
    drop(conn);
    wait_for("the waiting stream to end", 20, || {
        api.streams_of(&c.id) == 0
    });
    let conn = open(f.http, &path, "");
    wait_for("a stream again", 20, || api.streams_of(&c.id) == 1);
    drop(conn);
    wait_for("the stream to end", 20, || api.streams_of(&c.id) == 0);
}

/// fit's `TestReadTimeout` and a client cut while its body streams: a piece no peer has is
/// answered 504 past `read_timeout`; a client that goes part way through ends its stream.
#[test]
fn read_timeout_and_a_cut_while_streaming() {
    let c = content(4 << 20, 64 << 10, 207);
    let f = fixture(
        "bts-timeout",
        &Params {
            read_timeout: Duration::from_millis(200),
            ..Params::default()
        },
    );
    let api = f.env.api();
    api.add(Source::Torrent(c.mi.to_bytes()), AddRequest::default())
        .unwrap();
    let path = format!("/bt/{}/show/ep1.mp4", c.id);
    assert_eq!(send(f.http, "GET", &path, &[]).status, 504);
    wait_for("the stream to end", 20, || api.streams_of(&c.id) == 0);
    let (_seed, peer) = seeder("bts-timeout-seed", &c);
    api.torrent(&c.id).unwrap().unwrap().add_peers(&[peer]);
    wait_for("the download", 60, || {
        api.get(&c.id).is_ok_and(|s| s.complete)
    });
    // A client that reads 100 KiB of 4 MiB and goes.
    let mut conn = open(f.http, &path, "");
    let mut buf = vec![0u8; 100 << 10];
    conn.read_exact(&mut buf).unwrap();
    drop(conn);
    wait_for("the streaming stream to end", 20, || {
        api.streams_of(&c.id) == 0
    });
}

/// fit's `TestTemporaryLifecycle` and `TestTemporaryBytes`: a torrent added by magnet link on the
/// fly is temporary and downloads only the file streamed; `max_temporary` holds another; once
/// its last stream ended and its linger passed, it is removed with its data, and asked again it
/// is added again; past `max_temporary_bytes` it is refused 507 and removed.
#[test]
fn temporary_torrents() {
    let c = content(600_000, 32 << 10, 209);
    let other = content(200_000, 32 << 10, 211);
    let (_seed, peer) = seeder("bts-temp-seed", &c);
    let f = fixture(
        "bts-temp",
        &Params {
            magnet: true,
            max_temporary: 1,
            temporary_ttl: Duration::from_secs(3600),
            ..Params::default()
        },
    );
    let api = f.env.api();
    // A magnet link of another torrent than the path's.
    let wrong = format!(
        "/bt/{}/0?{}",
        c.id,
        magnet_path(&other, "0", peer).split_once('?').unwrap().1
    );
    assert_eq!(send(f.http, "GET", &wrong, &[]).status, 400);
    let r = send(f.http, "GET", &magnet_path(&c, "show/ep1.mp4", peer), &[]);
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    assert!(r.body == c.video, "{} bytes", r.body.len());
    let s = api.get(&c.id).unwrap();
    assert!(s.temporary, "{s:?}");
    for x in api.files(&c.id).unwrap() {
        let want = if x.path == "ep1.mp4" { 4 } else { 0 };
        assert_eq!(x.priority, want, "{}", x.path);
    }
    assert!(f.env.downloads().join("show/ep1.mp4").exists());
    // max_temporary is 1: another is held off while this one lingers.
    let r = send(f.http, "GET", &magnet_path(&other, "0", peer), &[]);
    assert_eq!(r.status, 503);
    assert!(r.header("retry-after").is_some());
    // A short linger: once its last stream ended, removed with its data.
    let g = fixture(
        "bts-temp-ttl",
        &Params {
            magnet: true,
            temporary_ttl: Duration::from_millis(50),
            ..Params::default()
        },
    );
    let gapi = g.env.api();
    let r = send(
        g.http,
        "GET",
        &magnet_path(&c, "show/ep1.mp4", peer),
        &[("Range", "bytes=0-9")],
    );
    assert_eq!((r.status, r.body.clone()), (206, c.video[..10].to_vec()));
    let video = g.env.downloads().join("show/ep1.mp4");
    wait_for("the temporary torrent removed", 20, || {
        matches!(gapi.get(&c.id), Err(ApiError::NotFound))
    });
    assert!(!video.exists(), "its data is left");
    // Asked again, it is added again.
    let r = send(
        g.http,
        "GET",
        &magnet_path(&c, "show/ep1.mp4", peer),
        &[("Range", "bytes=0-9")],
    );
    assert_eq!((r.status, r.body.clone()), (206, c.video[..10].to_vec()));
    wait_for("removed again", 20, || {
        matches!(gapi.get(&c.id), Err(ApiError::NotFound))
    });
    // Past max_temporary_bytes: refused and removed.
    let f2 = fixture(
        "bts-temp-bytes",
        &Params {
            magnet: true,
            max_temporary_bytes: 1024,
            ..Params::default()
        },
    );
    let r = send(f2.http, "GET", &magnet_path(&c, "show/ep1.mp4", peer), &[]);
    assert_eq!(r.status, 507);
    assert!(matches!(f2.env.api().get(&c.id), Err(ApiError::NotFound)));
}

/// fit's `TestParseRange` and `TestNoneMatchAndTypes`.
#[test]
fn units() {
    for (h, size, want) in [
        ("", 100, Some((0, 100, false))),
        ("bytes=0-9", 100, Some((0, 10, true))),
        ("bytes=90-", 100, Some((90, 10, true))),
        ("bytes=90-500", 100, Some((90, 10, true))),
        ("bytes=-10", 100, Some((90, 10, true))),
        ("bytes=-500", 100, Some((0, 100, true))),
        ("bytes=-0", 100, None),
        ("bytes=100-", 100, None),
        ("bytes=0-", 0, None),
        ("bytes=-5", 0, None),
        ("bytes=9-0", 100, Some((0, 100, false))),
        ("bytes=a-b", 100, Some((0, 100, false))),
        ("bytes=-x", 100, Some((0, 100, false))),
        ("bytes=0-x", 100, Some((0, 100, false))),
        ("bytes=5", 100, Some((0, 100, false))),
        ("items=0-9", 100, Some((0, 100, false))),
        ("bytes=0-1,5-6", 100, Some((0, 100, false))),
    ] {
        assert_eq!(parse_range(h, size), want, "{h:?} of {size}");
    }
    assert!(none_match(r#""a", W/"b""#, r#""b""#));
    assert!(none_match("*", r#""x""#));
    assert!(!none_match(r#""a""#, r#""b""#));
    assert!(!none_match("", r#""b""#));
    for (p, want) in [
        ("a/b.MKV", "video/x-matroska"),
        ("x.srt", "application/x-subrip"),
        ("y", "application/octet-stream"),
        ("z.bin", "application/octet-stream"),
    ] {
        assert_eq!(content_type(p), want, "{p}");
    }
}
