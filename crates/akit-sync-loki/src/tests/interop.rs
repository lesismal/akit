//! fit's interop tests of the loki sink (`test/sync/obs_test.go`'s `TestLokiPush` and
//! `TestLokiFilesAcrossKills`), against a real Loki: `grafana/loki:3.5.5`, its single-binary
//! config without authentication, as fit's `test/sync/obs.sh` starts it.
//!
//! They are `#[ignore]`d, and run with `cargo test -p akit-sync-loki -- --ignored` when
//! `AKIT_SYNC_LOKI_URL` names the server (`http://127.0.0.1:3100`); without it they are skipped,
//! unless `AKIT_SYNC_INTEROP=required`, which fails instead. Each test pushes streams of a job of
//! its own. Loki's single binary stores a push before it answers it, so what a test pushed is
//! there to query once its writes return; the query is still asked again until a deadline, in
//! case it is not.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

use akio_http::Method;
use akit_config::sync::LogConn;
use akit_sync::{
    Ctx, Field, Op, Options, Point, Record, Registry, Time, Value, parse_plain, run_pipeline,
};

use super::load;
use crate::rest::{Conn, Request};

fn base() -> Option<String> {
    match std::env::var("AKIT_SYNC_LOKI_URL") {
        Ok(u) if !u.is_empty() => Some(u.trim_end_matches('/').to_owned()),
        _ => {
            assert!(
                std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
                "AKIT_SYNC_LOKI_URL is not set"
            );
            eprintln!(
                "skipped: AKIT_SYNC_LOKI_URL is not set (fit's test/sync/obs.sh starts Loki)"
            );
            None
        }
    }
}

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

/// `s` escaped as a URL's query value.
fn query_escape(s: &str) -> String {
    let mut b = String::new();
    for c in s.bytes() {
        if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) {
            b.push(char::from(c));
        } else {
            b.push_str(&format!("%{c:02X}"));
        }
    }
    b
}

/// The lines of the streams `selector` names, in time order, of the last day (fit's
/// `lokiLines`).
fn lines(base: &str, selector: &str) -> Vec<String> {
    let c = Conn::new(
        &LogConn {
            urls: vec![base.to_owned()],
            timeout: Duration::from_secs(30),
            ..LogConn::default()
        },
        Vec::new(),
        None,
    )
    .unwrap();
    let now = i64::try_from(nanos()).unwrap();
    let path = format!(
        "/loki/api/v1/query_range?query={}&limit=5000&direction=forward&start={}&end={}",
        query_escape(selector),
        now - 24 * 3600 * 1_000_000_000,
        now + 3600 * 1_000_000_000
    );
    let r = c
        .send(
            &Ctx::new(),
            &Request {
                method: Method::Get,
                path,
                headers: Vec::new(),
                body: Vec::new(),
            },
        )
        .unwrap();
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let v = parse_plain(std::str::from_utf8(&r.body).unwrap()).unwrap();
    let mut out = Vec::new();
    for st in v.get("data").unwrap().get("result").unwrap().elems() {
        for val in st.get("values").unwrap().elems() {
            out.push(val.elems()[1].text().to_owned());
        }
    }
    out
}

/// The selector's lines once they are `n` or more, or a minute passed (fit's `waitLines`).
fn wait_lines(base: &str, selector: &str, n: usize) -> Vec<String> {
    let until = Instant::now() + Duration::from_secs(60);
    let ctx = Ctx::new();
    loop {
        let got = lines(base, selector);
        if got.len() >= n || Instant::now() > until {
            return got;
        }
        let _ = ctx.sleep(Duration::from_millis(200));
    }
}

fn write_all(s: &crate::LokiSink, recs: &[Arc<Record>], n: usize) {
    for chunk in recs.chunks(n) {
        akit_sync::Sink::write(s, &Ctx::new(), chunk).unwrap();
    }
}

/// fit's `TestLokiPush`: lines pushed in both encodings, with structured metadata, and again:
/// Loki keeps each once, the lines with their times; the connection test pushes a stream
/// without entries, which Loki takes and stores nothing of.
#[test]
#[ignore = "needs a Loki: AKIT_SYNC_LOKI_URL"]
fn loki_push() {
    let Some(base) = base() else { return };
    for enc in ["protobuf", "json"] {
        let job = format!("akit-{enc}-{}", nanos());
        let s = load(&format!(
            r#"{{"urls": [{base:?}], "encoding": "{enc}", "labels": {{"job": "{job}", "level": "{{level}}"}}, "structured_metadata": {{"user": "{{user}}"}}}}"#
        ))
        .unwrap();
        s.test(&Ctx::new()).unwrap();
        let now = Time::now();
        let start = now.secs - 60;
        let recs: Vec<Arc<Record>> = (0..300i64)
            .map(|i| {
                Arc::new(rec! {
                    source: "test".into(),
                    namespace: "app".into(),
                    op: Some(Op::Message),
                    commit_time: Some(Time::utc(start, u32::try_from(i).unwrap() * 1_000_000)),
                    position: Some(format!(r#"{{"n":{}}}"#, i + 1)),
                    after: Value::map(vec![
                        Field::new("line", Value::String(format!("line {i} \"quoted\" ü"))),
                        Field::new(
                            "level",
                            Value::String(["info", "warn", "error"][(i % 3) as usize].into()),
                        ),
                        Field::new("user", Value::String(format!("u{}", i % 7))),
                    ]),
                })
            })
            .collect();
        write_all(&s, &recs, 70);
        write_all(&s, &recs[100..], 33); // a replay
        let sel = format!(r#"{{job="{job}"}}"#);
        let got = wait_lines(&base, &sel, 300);
        assert_eq!(got.len(), 300, "{enc}: {} lines", got.len());
        // Each level is a stream, its lines in time order.
        assert!(got.iter().any(|l| l == r#"line 0 "quoted" ü"#), "{got:?}");
        let warn = lines(
            &base,
            &format!(r#"{{job="{job}", level="warn"}} | user="u1""#),
        );
        assert_eq!(warn.len(), 15, "{enc}: warn lines of u1");
    }
}

/// A small generator of the seeded random choices.
struct Rand(u64);

impl Rand {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Runs the pipeline killed at a random point up to `rounds` times, then to its end (fit's
/// `runKilled`); returns how many times it was killed.
fn run_killed(cfg: &akit_config::sync::Sync, reg: &dyn Fn() -> Registry, rnd: &mut Rand) -> usize {
    let mut kills = 0;
    for round in 0..8 {
        let at = if round == 0 {
            Point::Emitted
        } else {
            Point::ALL[rnd.below(Point::ALL.len() as u64) as usize]
        };
        let nth = if matches!(at, Point::CheckpointWritten | Point::CheckpointSaved) {
            1 + rnd.below(3) as u32
        } else {
            1 + rnd.below(500) as u32
        };
        let seen = Arc::new(AtomicU32::new(0));
        let st = run_pipeline(
            cfg,
            "p",
            Options {
                registry: reg(),
                crash: Some(Arc::new(move |_, p| {
                    p == at && seen.fetch_add(1, Ordering::AcqRel) + 1 == nth
                })),
                ..Options::default()
            },
            &Ctx::new(),
        )
        .unwrap();
        match st.state {
            "killed" => kills += 1,
            "finished" => return kills,
            _ => panic!("the pipeline is {}: {st:?}", st.state),
        }
    }
    let st = run_pipeline(
        cfg,
        "p",
        Options {
            registry: reg(),
            ..Options::default()
        },
        &Ctx::new(),
    )
    .unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    kills
}

/// fit's `writeLogFiles`: `n` numbered lines in `files` files of `dir`.
pub(crate) fn write_log_files(
    dir: &std::path::Path,
    files: usize,
    n: usize,
    tag: &str,
) -> std::collections::BTreeSet<String> {
    let mut want = std::collections::BTreeSet::new();
    let mut bodies = vec![String::new(); files];
    for i in 0..n {
        let l = format!("{tag} line {i:06} level={}", ["info", "warn"][i % 2]);
        bodies[i % files].push_str(&l);
        bodies[i % files].push('\n');
        want.insert(l);
    }
    for (i, b) in bodies.iter().enumerate() {
        std::fs::write(dir.join(format!("app-{i}.log")), b).unwrap();
    }
    want
}

/// fit's `TestLokiFilesAcrossKills`: log files copied to Loki by the file source, the pipeline
/// killed at random points and started again: every line reaches Loki (a line written again at
/// another time is Loki's twice, so the lines' distinct texts are counted).
#[test]
#[ignore = "needs a Loki: AKIT_SYNC_LOKI_URL"]
fn loki_files_across_kills() {
    let Some(base) = base() else { return };
    let seed = u64::try_from(nanos() % u128::from(u64::MAX)).unwrap() | 1;
    eprintln!("seed {seed}");
    let mut rnd = Rand(seed);
    let dir = std::env::temp_dir().join(format!("akit-loki-kills-{}", nanos()));
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    let job = format!("akit-files-{}", nanos());
    let want = write_log_files(&dir.join("logs"), 3, 3000, &job);
    let enc = ["protobuf", "json"][rnd.below(2) as usize];
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
		"source": {{"module": "file", "params": {{"paths": [{:?}]}}}},
		"sinks": [{{"name": "loki", "batch": {{"max_records": {}, "max_wait": "1ms"}},
			"sink": {{"module": "loki", "params": {{"urls": [{base:?}], "encoding": "{enc}", "labels": {{"job": "{job}"}}}}}}}}]}}]}}}}"#,
        dir.join("state"),
        dir.join("logs").join("*.log"),
        1 + rnd.below(200),
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let reg = || akit_sync_file_registry(crate::register(Registry::standard()));
    let kills = run_killed(c.sync.as_ref().unwrap(), &reg, &mut rnd);
    let sel = format!(r#"{{job="{job}"}}"#);
    let until = Instant::now() + Duration::from_secs(60);
    let ctx = Ctx::new();
    let (mut got, mut seen) = (Vec::new(), std::collections::BTreeSet::new());
    while seen.len() < want.len() && Instant::now() < until {
        got = wait_lines(&base, &sel, want.len());
        seen.clear();
        for l in &got {
            assert!(want.contains(l), "a line not written: {l:?}");
            seen.insert(l.clone());
        }
        if seen.len() < want.len() {
            let _ = ctx.sleep(Duration::from_millis(200));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(seen.len(), want.len(), "lines in Loki");
    eprintln!(
        "{} lines as {} across {kills} kills ({enc})",
        want.len(),
        got.len()
    );
}

/// The registry with the file source added.
fn akit_sync_file_registry(r: Registry) -> Registry {
    akit_sync_file::register(r)
}
