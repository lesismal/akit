//! `akit sync` through the Admin API of an `akit run` whose sync role runs (I195, fit's
//! `admin/sync_test.go` and `cli/syncadmin_test.go`): a stream's state, a pause and a resume, its
//! checkpoint shown, refused without -confirm and set, a connection test, a dry run, a snapshot;
//! a pipeline's config tested and dry run through `POST /sync/test` and `/sync/dry-run`; and the
//! refusals, a pipeline the role does not run and a bad command line.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Akit(Child);

impl Drop for Akit {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `akit run -c path`, once it prints that its Admin API is up.
fn run(path: &Path) -> Akit {
    let mut child = Command::new(env!("CARGO_BIN_EXE_akit"))
        .args(["run", "-shutdown-timeout", "2s", "-c"])
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let out = BufReader::new(child.stdout.take().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in out.lines() {
            let Ok(line) = line else { break };
            if line.starts_with("akit: admin API on") {
                let _ = tx.send(());
            }
        }
    });
    rx.recv_timeout(Duration::from_secs(20))
        .expect("akit run did not start");
    Akit(child)
}

fn akit_sync(cfg: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_akit"))
        .arg("sync")
        .args(args)
        .arg("-c")
        .arg(cfg)
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A request to the Admin API on its Unix socket: the status and the body.
fn call(sock: &Path, method: &str, path: &str, body: &str) -> (u16, String) {
    let mut s = UnixStream::connect(sock).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: t\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text
        .get(9..12)
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("{text}"));
    let body = text.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    // A chunked body's size lines, if any, are left in; the tests look for substrings.
    (status, body.to_owned())
}

/// The `n` of a generate pipeline's checkpoint as `akit sync checkpoint` prints it.
fn printed_n(out: &str) -> u64 {
    out.split("\"n\":")
        .nth(1)
        .and_then(|r| r.split('}').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("{out}"))
}

#[test]
fn akit_sync_through_the_admin_api() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sync-admin");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sock = std::env::temp_dir().join(format!("akit-sync-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&sock);
    let out_file = dir.join("out.jsonl");
    let path = dir.join("akit.json");
    std::fs::write(
        &path,
        format!(
            r#"{{"admin": {{"address": "unix/{}"}},
                "sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "checkpoint_interval": "10ms",
                    "source": {{"module": "generate", "params": {{"interval": "2ms"}}}},
                    "sinks": [{{"name": "f", "sink": {{"module": "file", "params": {{"path": {:?}}}}}, "batch": {{"max_wait": "5ms"}}}}]}}]}}}}"#,
            sock.display(),
            dir.join("state").to_str().unwrap(),
            out_file.to_str().unwrap()
        ),
    )
    .unwrap();
    let akit = run(&path);

    // The state, every pipeline's and one's.
    wait_for("records", || {
        let (_, out, _) = akit_sync(&path, &["status", "p", "-json"]);
        out.contains("\"checkpoint\":{\"n\":")
    });
    let (code, out, err) = akit_sync(&path, &["status"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("PIPELINE  STATE  "), "{out}");
    assert!(out.contains("\np         running  "), "{out}");
    let (code, out, err) = akit_sync(&path, &["status", "p"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.starts_with("pipeline   p\nstate      running\ncheckpoint {\"n\":"),
        "{out}"
    );
    assert!(
        out.contains("\nqueue      ") && out.contains(" of 10000 records"),
        "{out}"
    );

    // Pause: the source is held, what it read written, and the checkpoint covers it.
    let (code, out, err) = akit_sync(&path, &["pause", "p"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("state      paused\n"), "{out}");
    let mut held = u64::MAX;
    wait_for("the paused pipeline's checkpoint to settle", || {
        std::thread::sleep(Duration::from_millis(100));
        let n = printed_n(&akit_sync(&path, &["checkpoint", "p"]).1);
        let same = n == held;
        held = n;
        same
    });
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(printed_n(&akit_sync(&path, &["checkpoint", "p"]).1), held);
    let (code, out, _) = akit_sync(&path, &["resume", "p"]);
    assert_eq!(code, 0);
    assert!(out.contains("state      running\n"), "{out}");
    wait_for("records after the resume", || {
        printed_n(&akit_sync(&path, &["checkpoint", "p"]).1) > held
    });

    // The checkpoint: another position needs -confirm.
    let (code, _, err) = akit_sync(&path, &["checkpoint", "-set", r#"{"n": 5}"#, "p"]);
    assert_eq!(code, 1);
    assert!(
        err.contains("the Admin API answered 409: it would skip or replay records")
            && err.ends_with("; give -confirm to go ahead\n"),
        "{err}"
    );
    let (code, out, err) = akit_sync(
        &path,
        &["checkpoint", "-set", r#"{"n": 5}"#, "-confirm", "p"],
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("position {\"n\":"), "{out}");
    let (code, _, err) = akit_sync(&path, &["checkpoint", "-set", "x", "p"]);
    assert_eq!(code, 2, "{err}");

    // The connections, and a dry run that writes nothing.
    let (code, out, err) = akit_sync(&path, &["test", "p"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.starts_with("PART    MODULE    RESULT\nsource  generate  ok\n"),
        "{out}"
    );
    let (code, out, err) = akit_sync(&path, &["dry-run", "-limit", "3", "-from-start", "p"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.starts_with("in   {") && out.ends_with("3 records read\n"),
        "{out}"
    );

    // A snapshot needs -confirm while there is a checkpoint.
    let (code, _, _) = akit_sync(&path, &["snapshot", "p"]);
    assert_eq!(code, 1);
    let (code, out, err) = akit_sync(&path, &["snapshot", "-confirm", "p"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("pipeline   p\n"), "{out}");

    // A pipeline's config, not applied, tested and dry run.
    let cfg = r#"{"pipeline": {"name": "q", "source": {"module": "generate", "params": {"records": 2}},
        "sinks": [{"name": "m", "sink": {"module": "stdout"}}]}}"#;
    let (status, body) = call(&sock, "POST", "/sync/test", cfg);
    assert_eq!(status, 200, "{body}");
    assert!(
        body.contains(
            r#"{"ok":true,"results":[{"part":"source","module":"generate","tested":true,"ok":true"#
        ),
        "{body}"
    );
    let (status, body) = call(&sock, "POST", "/sync/dry-run", cfg);
    assert_eq!(status, 200, "{body}");
    assert!(body.contains(r#""ended":true"#), "{body}");
    let (status, body) = call(
        &sock,
        "POST",
        "/sync/dry-run",
        r#"{"pipeline": {"name": "bad name"}}"#,
    );
    assert_eq!(status, 400, "{body}");
    let (status, _) = call(&sock, "POST", "/sync/test", "{}");
    assert_eq!(status, 400);
    let (status, _) = call(&sock, "GET", "/sync/test", "");
    assert_eq!(status, 405);
    let (status, _) = call(&sock, "POST", "/sync/pipelines/p", r#"{"action": "stop"}"#);
    assert_eq!(status, 400);

    // Refusals.
    let (code, _, err) = akit_sync(&path, &["pause", "none"]);
    assert_eq!(code, 1);
    assert!(err.contains("the Admin API answered 404"), "{err}");
    let (code, _, _) = akit_sync(&path, &["pause"]);
    assert_eq!(code, 2);
    let (code, _, _) = akit_sync(&path, &["checkpoint", "-set", "{}", "-reset", "p"]);
    assert_eq!(code, 2);
    drop(akit);
    let _ = std::fs::remove_file(&sock);
    let _ = std::fs::remove_dir_all(&dir);
}

/// I196 (fit's I189): a pipeline's dead letters through `akit sync dead-letters` and the Admin
/// API: listed in pages, replayed (still failing: kept, exit 1), dropped by id and all; the
/// status's sinks and dead letters; a pipeline that keeps none refused with 404; the metrics.
#[test]
fn akit_sync_dead_letters() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sync-dead-letters");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sock = std::env::temp_dir().join(format!("akit-sync-dl-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&sock);
    let path = dir.join("akit.json");
    // The cast of name, "record-N", to an integer fails every record.
    std::fs::write(
        &path,
        format!(
            r#"{{"admin": {{"address": "unix/{}"}},
                "sync": {{"state_dir": {:?}, "pipelines": [
                  {{"name": "p", "on_error": "dead_letter",
                    "source": {{"module": "generate", "params": {{"records": 3}}}},
                    "transforms": [{{"module": "cast", "params": {{"fields": {{"name": "int"}}}}}}],
                    "sinks": [{{"name": "f", "sink": {{"module": "file", "params": {{"path": {:?}}}}}, "batch": {{"max_wait": "5ms"}}}}],
                    "dead_letter": {{"name": "dl", "sink": {{"module": "dead_letters"}}}}}},
                  {{"name": "q", "source": {{"module": "generate", "params": {{"records": 1}}}},
                    "sinks": [{{"name": "s", "sink": {{"module": "stdout"}}}}]}}]}}}}"#,
            sock.display(),
            dir.join("state").to_str().unwrap(),
            dir.join("out.jsonl").to_str().unwrap()
        ),
    )
    .unwrap();
    let akit = run(&path);
    wait_for("the dead letters", || {
        akit_sync(&path, &["status", "p"])
            .1
            .contains("dead       3 written")
    });
    let (code, out, err) = akit_sync(&path, &["status", "p"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains(
            "\nsink f     0 records, 0 bytes in 0 batches; 0 errors, 0 retries, 0 failed\n"
        ) && out.contains("\ndead       3 written, 0 not written, 0 replayed; 3 kept of 10000\n"),
        "{out}"
    );
    let (code, out, err) = akit_sync(&path, &["dead-letters", "p"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.starts_with("ID  SAVED")
            && out.contains("transform 0 (cast)")
            && out.contains("3 dead letters kept ("),
        "{out}"
    );
    let (status, body) = call(&sock, "GET", "/sync/pipelines/p/dead-letters?limit=1", "");
    assert_eq!(status, 200, "{body}");
    assert!(
        body.contains(r#"{"letters":[{"id":1,"saved":""#) && body.contains(r#""more":true"#),
        "{body}"
    );
    let (code, out, err) = akit_sync(&path, &["dead-letters", "-after", "2", "p"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\n3 ") && !out.contains("\n1 "), "{out}");
    // Still failing: kept.
    let (code, out, err) = akit_sync(&path, &["dead-letters", "-replay", "p", "1"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out == "0 dead letters replayed and dropped\n"
            && err.contains("dead letter 1 kept: transform 0 (cast)"),
        "{out}{err}"
    );
    let (code, out, err) = akit_sync(&path, &["dead-letters", "-drop", "p", "1"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "1 dead letters dropped\n");
    let (code, out, err) = akit_sync(&path, &["dead-letters", "-drop", "-all", "p"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "2 dead letters dropped\n");
    // Refusals.
    let (code, _, err) = akit_sync(&path, &["dead-letters", "q"]);
    assert_eq!(code, 1);
    assert!(err.contains("the Admin API answered 404"), "{err}");
    for bad in [
        &["dead-letters", "-replay", "-drop", "-all", "p"][..],
        &["dead-letters", "-replay", "p"],
        &["dead-letters", "p", "1"],
        &["dead-letters", "-drop", "p", "x"],
    ] {
        assert_eq!(akit_sync(&path, bad).0, 2, "{bad:?}");
    }
    let (status, _) = call(&sock, "DELETE", "/sync/pipelines/p/dead-letters", "");
    assert_eq!(status, 400);
    let (status, _) = call(&sock, "POST", "/sync/pipelines/p/dead-letters/replay", "{}");
    assert_eq!(status, 400);
    let (status, _) = call(&sock, "GET", "/sync/pipelines/p/dead-letters?limit=0", "");
    assert_eq!(status, 400);
    // The metrics.
    let (status, body) = call(&sock, "GET", "/metrics", "");
    assert_eq!(status, 200);
    assert!(
        body.contains(r#"akit_sync_dead_letters_total{pipeline="p",result="written"} 3"#)
            && body.contains(r#"akit_sync_dead_letters_kept{pipeline="p"} 0"#),
        "{body}"
    );
    drop(akit);
    let _ = std::fs::remove_file(&sock);
    let _ = std::fs::remove_dir_all(&dir);
}
