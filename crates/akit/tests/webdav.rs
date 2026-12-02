//! The `webdav` handler through the akit binary behind `basic_auth` (I219, fit's
//! `test/e2e/webdav_test.go`): large bodies by length and chunked over HTTP/1.1 and whole over
//! h2c, ranges, uploads past `max_upload_bytes`, a copy and a Depth-infinity PROPFIND; a slow
//! uploader and a slow downloader while PROPFINDs are answered; uploads, a download and a
//! PROPFIND cut midway; `user_dirs` behind `basic_auth`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use akio::Engine;
use akio_http::Method;
use akio_http::client::ClientRequest;
use akio_http::h2client::{H2Client, H2Options};

const USER: &str = "alice";
const PASSWORD: &str = "dav-e2e-password";

struct Akit(Child);

impl Drop for Akit {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("e2e-webdav-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn quote(p: &Path) -> String {
    format!("{:?}", p.to_str().unwrap())
}

/// akit serving `root` at `/dav` and `homes` with `user_dirs` at `/home`, both behind
/// `basic_auth`, as fit's `davFit`.
fn start(root: &Path) -> (Akit, SocketAddr, PathBuf) {
    let homes = root.with_file_name(format!(
        "{}-homes",
        root.file_name().unwrap().to_str().unwrap()
    ));
    let _ = std::fs::remove_dir_all(&homes);
    std::fs::create_dir_all(&homes).unwrap();
    let hash = akio_crypto::bcrypt::hash(PASSWORD.as_bytes(), 4).unwrap();
    let auth = format!(
        r#""middleware": [{{"module": "basic_auth", "params": {{"users": [{{"username": "{USER}", "password_hash": "{hash}"}}]}}}}]"#
    );
    let json = format!(
        r#"{{
  "limits": {{"max_body_bytes": 33554432}},
  "listeners": [{{"name": "web", "address": "127.0.0.1:0", "protocols": ["http/1.1", "h2c"]}}],
  "routes": [
    {{"match": {{"path": ["/dav", "/dav/*"]}}, {auth},
     "handler": {{"module": "webdav", "params": {{"root": {}, "max_upload_bytes": 16777216, "allow_propfind_infinity": true}}}}}},
    {{"match": {{"path": ["/home", "/home/*"]}}, {auth},
     "handler": {{"module": "webdav", "params": {{"root": {}, "user_dirs": true}}}}}}
  ]
}}"#,
        quote(root),
        quote(&homes)
    );
    let path = root.with_extension("json");
    std::fs::write(&path, json).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_akit"))
        .arg("run")
        .arg("-c")
        .arg(&path)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let akit = Akit(child);
    let mut lines = BufReader::new(stdout).lines();
    let addr = loop {
        let line = lines.next().unwrap().unwrap();
        if line.contains("listening") || line.contains("listener") {
            if let Some(a) = line.split(' ').find_map(|w| w.parse::<SocketAddr>().ok()) {
                break a;
            }
        }
    };
    std::thread::spawn(move || for _ in lines {});
    (akit, addr, homes)
}

fn auth() -> String {
    format!(
        "Basic {}",
        akio_crypto::base64::STANDARD.encode(format!("{USER}:{PASSWORD}").as_bytes())
    )
}

/// A raw HTTP/1.1 request on a connection of its own, its head sent with `extra` fields.
fn raw(addr: SocketAddr, method: &str, path: &str, extra: &str) -> TcpStream {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    s.set_write_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {}\r\nConnection: close\r\n{extra}\r\n",
        auth()
    )
    .unwrap();
    s
}

/// The status and body of the answer read to the connection's end (chunked bodies decoded).
fn answer(mut s: TcpStream) -> (u16, Vec<u8>) {
    let mut all = Vec::new();
    let _ = s.read_to_end(&mut all);
    let end = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no head in {:?}", String::from_utf8_lossy(&all)));
    let head = String::from_utf8_lossy(&all[..end]).to_ascii_lowercase();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let mut body = all[end + 4..].to_vec();
    if head.contains("transfer-encoding: chunked") {
        let mut out = Vec::new();
        let mut rest = &body[..];
        loop {
            let nl = rest.windows(2).position(|w| w == b"\r\n").unwrap();
            let n = usize::from_str_radix(
                std::str::from_utf8(&rest[..nl])
                    .unwrap()
                    .split(';')
                    .next()
                    .unwrap(),
                16,
            )
            .unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&rest[nl + 2..nl + 2 + n]);
            rest = &rest[nl + 2 + n + 2..];
        }
        body = out;
    }
    (status, body)
}

fn send(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra: &str,
    body: Option<&[u8]>,
    chunked: bool,
) -> (u16, Vec<u8>) {
    let mut extra = extra.to_owned();
    match body {
        Some(_) if chunked => extra.push_str("Transfer-Encoding: chunked\r\n"),
        Some(b) => extra.push_str(&format!("Content-Length: {}\r\n", b.len())),
        None => {}
    }
    let mut s = raw(addr, method, path, &extra);
    if let Some(b) = body {
        if chunked {
            for c in b.chunks(256 << 10) {
                if write!(s, "{:x}\r\n", c.len()).is_err() || s.write_all(c).is_err() {
                    break;
                }
                let _ = s.write_all(b"\r\n");
            }
            let _ = s.write_all(b"0\r\n\r\n");
        } else {
            let _ = s.write_all(b);
        }
    }
    answer(s)
}

fn random(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    akio_crypto::rand::fill_random(&mut b).unwrap();
    b
}

/// No upload temporary file is left under `root`.
fn no_temp(root: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut left = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if e.file_name().to_string_lossy().starts_with(".~akio-put-") {
                    left.push(p.clone());
                }
                if p.is_dir() {
                    stack.push(p);
                }
            }
        }
        if left.is_empty() {
            return;
        }
        assert!(Instant::now() < deadline, "temporary files left: {left:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// fit's TestWebDAVLargeBodies.
#[test]
fn large_bodies() {
    let root = dir("large");
    let (_akit, a, _) = start(&root);
    let big = random((12 << 20) + 5);
    // HTTP/1.1, by length then chunked.
    for chunked in [false, true] {
        let path = format!("/dav/big-{chunked}.bin");
        assert_eq!(send(a, "PUT", &path, "", Some(&big), chunked).0, 201);
        let (st, body) = send(a, "GET", &path, "", None, false);
        assert!(st == 200 && body == big, "GET: {st}, {} bytes", body.len());
        let (st, body) = send(
            a,
            "GET",
            &path,
            "Range: bytes=10485760-10485775\r\n",
            None,
            false,
        );
        assert!(
            st == 206 && body == big[10 << 20..(10 << 20) + 16],
            "range: {st}"
        );
        let over = vec![0u8; 17 << 20];
        assert_eq!(send(a, "PUT", &path, "", Some(&over), false).0, 413);
        assert_eq!(send(a, "PUT", &path, "", Some(&over), true).0, 413);
        let (st, body) = send(a, "GET", &path, "", None, false);
        assert!(st == 200 && body == big, "the target changed: {st}");
        let dest = format!("Destination: http://{a}{path}.copy\r\n");
        assert_eq!(send(a, "COPY", &path, &dest, None, false).0, 201);
        let (st, body) = send(a, "PROPFIND", "/dav/", "Depth: infinity\r\n", None, false);
        let want = format!("big-{chunked}.bin.copy");
        assert!(
            st == 207 && String::from_utf8_lossy(&body).contains(&want),
            "PROPFIND: {st}"
        );
    }
    // h2c, whole.
    let client = Engine::builder()
        .client_threads(1)
        .config({
            let mut v = akio::Config::default();
            v.shutdown_timeout = Duration::from_millis(200);
            v
        })
        .build()
        .unwrap();
    client.start().unwrap();
    let c = H2Client::dial_blocking(&client, a, None, H2Options::default()).unwrap();
    let url = format!("http://{a}/dav/big-h2c.bin");
    let put = c
        .send(
            ClientRequest::new(Method::Put, &url)
                .header("authorization", &auth())
                .body(big.clone())
                .timeout(Duration::from_secs(60)),
        )
        .wait()
        .unwrap();
    assert_eq!(put.status, 201);
    let got = c
        .send(
            ClientRequest::get(&url)
                .header("authorization", &auth())
                .timeout(Duration::from_secs(60)),
        )
        .wait()
        .unwrap();
    assert!(
        got.status == 200 && got.body == big,
        "h2c GET: {}",
        got.status
    );
    drop(c);
    client.shutdown();
    client.wait();
    no_temp(&root);
}

/// fit's TestWebDAVSlowClients: a slow upload and a slow download complete whole while
/// PROPFINDs are answered within 2 s.
#[test]
fn slow_clients() {
    let root = dir("slow");
    let (_akit, a, _) = start(&root);
    let big = random(8 << 20);
    std::fs::write(root.join("big.bin"), &big).unwrap();
    let upload = random(2 << 20);
    let up = {
        let upload = upload.clone();
        std::thread::spawn(move || {
            let mut s = raw(
                a,
                "PUT",
                "/dav/slow-up.bin",
                "Transfer-Encoding: chunked\r\n",
            );
            for c in upload.chunks(64 << 10) {
                write!(s, "{:x}\r\n", c.len()).unwrap();
                s.write_all(c).unwrap();
                s.write_all(b"\r\n").unwrap();
                std::thread::sleep(Duration::from_millis(20));
            }
            s.write_all(b"0\r\n\r\n").unwrap();
            answer(s).0
        })
    };
    let down = std::thread::spawn(move || {
        let mut s = raw(a, "GET", "/dav/big.bin", "");
        let mut got = Vec::new();
        let mut buf = vec![0u8; 64 << 10];
        for _ in 0..20 {
            let n = s.read(&mut buf).unwrap();
            got.extend_from_slice(&buf[..n]);
            std::thread::sleep(Duration::from_millis(20));
        }
        s.read_to_end(&mut got).unwrap();
        let end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        got.split_off(end + 4)
    });
    for i in 0..20 {
        let t = Instant::now();
        assert_eq!(
            send(a, "PROPFIND", "/dav/", "Depth: 1\r\n", None, false).0,
            207,
            "PROPFIND {i}"
        );
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "PROPFIND {i} took {:?}",
            t.elapsed()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(up.join().unwrap(), 201);
    assert!(down.join().unwrap() == big, "the slow download");
    assert!(std::fs::read(root.join("slow-up.bin")).unwrap() == upload);
    no_temp(&root);
}

/// fit's TestWebDAVCutConnections: uploads, a download and a PROPFIND cut midway leave the
/// target as it was and no temporary file, and akit goes on serving.
#[test]
fn cut_connections() {
    let root = dir("cut");
    let (_akit, a, _) = start(&root);
    std::fs::write(root.join("f.txt"), "the old content").unwrap();
    let big = random(8 << 20);
    std::fs::write(root.join("big.bin"), &big).unwrap();
    std::fs::create_dir(root.join("many")).unwrap();
    for i in 0..3000 {
        std::fs::write(root.join(format!("many/file-{i:04}.txt")), "").unwrap();
    }
    let mut s = raw(a, "PUT", "/dav/f.txt", "Content-Length: 8388608\r\n");
    let _ = s.write_all(&vec![0u8; 1 << 20]);
    std::thread::sleep(Duration::from_millis(50));
    drop(s);
    let mut s = raw(a, "PUT", "/dav/f.txt", "Transfer-Encoding: chunked\r\n");
    let _ = write!(s, "100000\r\n");
    let _ = s.write_all(&vec![0u8; 1 << 20]);
    let _ = s.write_all(b"\r\n");
    std::thread::sleep(Duration::from_millis(50));
    drop(s);
    no_temp(&root);
    assert_eq!(
        std::fs::read_to_string(root.join("f.txt")).unwrap(),
        "the old content"
    );
    for (method, path, extra) in [
        ("GET", "/dav/big.bin", ""),
        ("PROPFIND", "/dav/many/", "Depth: 1\r\n"),
    ] {
        let mut s = raw(a, method, path, extra);
        let mut buf = vec![0u8; 32 << 10];
        s.read_exact(&mut buf).unwrap();
        drop(s);
    }
    let (st, body) = send(a, "GET", "/dav/big.bin", "", None, false);
    assert!(st == 200 && body == big, "GET after the cuts: {st}");
    let (st, body) = send(a, "PROPFIND", "/dav/many/", "Depth: 1\r\n", None, false);
    let n = String::from_utf8_lossy(&body)
        .matches("<D:response>")
        .count();
    assert!(st == 207 && n == 3001, "PROPFIND after the cuts: {st}, {n}");
    assert_eq!(send(a, "PUT", "/dav/f.txt", "", Some(b"new"), false).0, 204);
}

/// fit's TestWebDAVUserDirsThroughFit: the user's directory made on their first request behind
/// `basic_auth`, and a request without credentials refused by the middleware.
#[test]
fn user_dirs_through_akit() {
    let root = dir("homes");
    let (_akit, a, homes) = start(&root);
    assert_eq!(
        send(a, "PUT", "/home/notes.txt", "", Some(b"mine"), false).0,
        201
    );
    assert_eq!(
        std::fs::read_to_string(homes.join(USER).join("notes.txt")).unwrap(),
        "mine"
    );
    let mut s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(
        s,
        "GET /home/notes.txt HTTP/1.1\r\nHost: {a}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    assert_eq!(answer(s).0, 401);
}

/// Runs a client with a deadline, in a home and directory of its own; its output and whether
/// it succeeded.
fn run_client(
    home: &Path,
    stdin: &str,
    bin: &str,
    env: &[(&str, &str)],
    args: &[&str],
) -> (String, bool) {
    use std::process::Command;
    let work = home.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .current_dir(&work)
        .env("HOME", home)
        .env("RCLONE_CONFIG", home.join("rclone.conf"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        if child.try_wait().unwrap().is_some() || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let out = child.wait_with_output().unwrap();
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    (s, out.status.success())
}

/// fit's TestWebDAVClients: litmus (every suite), rclone's webdav backend and cadaver,
/// scripted, against akit behind `basic_auth`, under a prefix and in a user's own directory.
/// Only with `AKIT_WEBDAV_CLIENTS=1` and the three on the `PATH`, as CI's `webdav-clients` job
/// sets up.
#[test]
fn real_clients() {
    if std::env::var("AKIT_WEBDAV_CLIENTS").as_deref() != Ok("1") {
        eprintln!(
            "set AKIT_WEBDAV_CLIENTS=1, with litmus, rclone and cadaver on the PATH, to run real clients"
        );
        return;
    }
    let root = dir("clients");
    let (_akit, a, _) = start(&root);
    let mut n = 0;
    let mut home = || {
        n += 1;
        dir(&format!("clients-home-{n}"))
    };
    for prefix in ["/dav", "/home"] {
        let base = format!("http://{a}{prefix}");
        // litmus, every suite.
        for suite in ["basic", "copymove", "props", "locks", "http"] {
            let (out, ok) = run_client(
                &home(),
                "",
                "litmus",
                &[("TESTS", suite)],
                &[&format!("{base}/"), USER, PASSWORD],
            );
            let summary = format!("summary for `{suite}'");
            assert!(
                ok && !out.contains("FAIL") && out.contains(&summary),
                "litmus {suite} at {prefix}:\n{out}"
            );
        }
        // rclone.
        let h = home();
        let (obscured, ok) = run_client(&h, "", "rclone", &[], &["obscure", PASSWORD]);
        assert!(ok, "rclone obscure: {obscured}");
        let src = h.join("src");
        let big = random((3 << 20) + 17);
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("a.txt", b"a".to_vec()),
            ("empty", Vec::new()),
            ("space name.txt", b"spaces".to_vec()),
            ("中文/名字.txt", b"unicode".to_vec()),
            ("sub/big.bin", big.clone()),
            ("sub/deep/50%.html", b"<p>percent</p>".to_vec()),
        ];
        for (name, data) in &files {
            let p = src.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        }
        let remote = format!(
            ":webdav,url='{base}/',user='{USER}',pass='{}':",
            obscured.trim()
        );
        let rc = |args: &[&str]| -> String {
            let mut all: Vec<&str> = args.to_vec();
            all.extend([
                "-q",
                "--retries=1",
                "--low-level-retries=1",
                "--timeout=30s",
                "--contimeout=10s",
            ]);
            let (out, ok) = run_client(&h, "", "rclone", &[], &all);
            assert!(ok, "rclone {}: {out}", args[0]);
            out
        };
        let dst = format!("{remote}dst");
        rc(&["copy", src.to_str().unwrap(), &dst]);
        rc(&["check", "--download", src.to_str().unwrap(), &dst]);
        let mut want: Vec<&str> = files.iter().map(|(n, _)| *n).collect();
        want.sort_unstable();
        let listed = rc(&["lsf", "-R", "--files-only", &dst]);
        let mut listed: Vec<&str> = listed.trim().lines().collect();
        listed.sort_unstable();
        assert_eq!(listed, want);
        rc(&[
            "copyto",
            &format!("{dst}/a.txt"),
            &format!("{dst}/a-copy.txt"),
        ]);
        rc(&[
            "moveto",
            &format!("{dst}/a.txt"),
            &format!("{dst}/moved/a.txt"),
        ]);
        rc(&[
            "move",
            &format!("{dst}/sub/deep"),
            &format!("{dst}/deep-moved"),
        ]);
        assert_eq!(
            rc(&["cat", &format!("{dst}/deep-moved/50%.html")]),
            "<p>percent</p>"
        );
        let got = h.join("big");
        rc(&[
            "copyto",
            &format!("{dst}/sub/big.bin"),
            got.to_str().unwrap(),
        ]);
        assert!(std::fs::read(&got).unwrap() == big, "the big file differs");
        rc(&["purge", &dst]);
        // cadaver, scripted.
        let h = home();
        std::fs::write(
            h.join(".netrc"),
            format!("machine {} login {USER} password {PASSWORD}\n", a.ip()),
        )
        .unwrap();
        let up = h.join("up.txt");
        std::fs::write(&up, "cadaver upload\n").unwrap();
        let down = h.join("down.txt");
        let script = [
            "mkcol cad".to_owned(),
            "cd cad".to_owned(),
            format!("put {} up.txt", up.display()),
            format!("get up.txt {}", down.display()),
            "propset up.txt color red".to_owned(),
            "propget up.txt color".to_owned(),
            "lock up.txt".to_owned(),
            "discover up.txt".to_owned(),
            "unlock up.txt".to_owned(),
            "copy up.txt copy.txt".to_owned(),
            "move copy.txt moved.txt".to_owned(),
            "propget moved.txt color".to_owned(),
            "rm up.txt".to_owned(),
            "cd ..".to_owned(),
            "rmcol cad".to_owned(),
            "quit".to_owned(),
        ]
        .join("\n")
            + "\n";
        let (out, ok) = run_client(&h, &script, "cadaver", &[], &[&format!("{base}/")]);
        assert!(ok, "cadaver: {out}");
        assert_eq!(
            std::fs::read_to_string(&down).unwrap(),
            "cadaver upload\n",
            "{out}"
        );
        for want in [
            "Creating `cad': succeeded.",
            "Locking `up.txt': succeeded.",
            "Unlocking `up.txt': succeeded.",
        ] {
            assert!(out.contains(want), "cadaver output lacks {want:?}:\n{out}");
        }
        assert!(
            out.matches("Value of color is: red").count() == 2 && !out.contains("failed"),
            "cadaver output:\n{out}"
        );
    }
}
