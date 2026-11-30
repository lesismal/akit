//! fit's interop tests of the otlp_logs sink (`test/sync/obs_test.go`'s `TestOTLPExport` and
//! `TestOTLPFilesAcrossKills`), against the OpenTelemetry Collector
//! (`otel/opentelemetry-collector-contrib:0.137.0`, OTLP/HTTP in, every request written as OTLP
//! JSON to a file, fit's `test/sync/otelcol/config.yaml`), as fit's `test/sync/obs.sh` starts it.
//!
//! They are `#[ignore]`d, and run with `cargo test -p akit-sync-otlp -- --ignored` when
//! `AKIT_SYNC_OTLP_URL` names the Collector (`http://127.0.0.1:4318`) and `AKIT_SYNC_OTLP_FILE`
//! the file it writes; without them they are skipped, unless `AKIT_SYNC_INTEROP=required`,
//! which fails instead. Each test exports under a `service.name` of its own. The Collector
//! writes its file on a flush interval (100 ms), so the file is read again until a deadline.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

use akit_sync::{
    Ctx, Field, Op, Options, Point, Record, Registry, Sink as _, Time, Value, parse_plain,
    run_pipeline,
};

use super::load;

fn env_pair() -> Option<(String, String)> {
    let v = |k: &str| std::env::var(k).unwrap_or_default();
    let (url, file) = (v("AKIT_SYNC_OTLP_URL"), v("AKIT_SYNC_OTLP_FILE"));
    if url.is_empty() || file.is_empty() {
        assert!(
            std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
            "AKIT_SYNC_OTLP_URL or AKIT_SYNC_OTLP_FILE is not set"
        );
        eprintln!(
            "skipped: AKIT_SYNC_OTLP_URL and AKIT_SYNC_OTLP_FILE are not set (fit's test/sync/obs.sh starts the Collector)"
        );
        return None;
    }
    Some((url.trim_end_matches('/').to_owned(), file))
}

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

/// The bodies of the log records the Collector's file holds whose resource's `service.name` is
/// `service`, with their attributes and severity text (fit's `otlpRecords`).
fn records(file: &str, service: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let data = std::fs::read_to_string(file).unwrap_or_default();
    let mut out = BTreeMap::new();
    for line in data.lines().filter(|l| !l.is_empty()) {
        let Ok(req) = parse_plain(line) else {
            continue; // a line being written
        };
        let kvs = |v: Option<&Value>| -> BTreeMap<String, String> {
            v.map(Value::elems)
                .unwrap_or_default()
                .iter()
                .map(|kv| {
                    (
                        kv.get("key").map_or("", Value::text).to_owned(),
                        kv.get("value")
                            .and_then(|x| x.get("stringValue"))
                            .map_or("", Value::text)
                            .to_owned(),
                    )
                })
                .collect()
        };
        for rl in req
            .get("resourceLogs")
            .map(Value::elems)
            .unwrap_or_default()
        {
            let res = kvs(rl.get("resource").and_then(|r| r.get("attributes")));
            if res.get("service.name").map(String::as_str) != Some(service) {
                continue;
            }
            for sl in rl.get("scopeLogs").map(Value::elems).unwrap_or_default() {
                for r in sl.get("logRecords").map(Value::elems).unwrap_or_default() {
                    let mut attrs = kvs(r.get("attributes"));
                    attrs.insert(
                        "severity".into(),
                        r.get("severityText").map_or("", Value::text).to_owned(),
                    );
                    let body = r
                        .get("body")
                        .and_then(|b| b.get("stringValue"))
                        .map_or("", Value::text)
                        .to_owned();
                    out.insert(body, attrs);
                }
            }
        }
    }
    out
}

/// The records once they are `n` or more, or 30 seconds passed.
fn wait_records(file: &str, service: &str, n: usize) -> BTreeMap<String, BTreeMap<String, String>> {
    let until = Instant::now() + Duration::from_secs(30);
    let ctx = Ctx::new();
    loop {
        let got = records(file, service);
        if got.len() >= n || Instant::now() > until {
            return got;
        }
        let _ = ctx.sleep(Duration::from_millis(200));
    }
}

/// fit's `TestOTLPExport`: log records exported in both encodings to the Collector, which
/// writes them to its file as it took them; the connection test exports an empty request.
#[test]
#[ignore = "needs an OpenTelemetry Collector: AKIT_SYNC_OTLP_URL, AKIT_SYNC_OTLP_FILE"]
fn otlp_export() {
    let Some((base, file)) = env_pair() else {
        return;
    };
    for enc in ["protobuf", "json"] {
        let service = format!("akit-{enc}-{}", nanos());
        let s = load(&format!(
            r#"{{"urls": [{base:?}], "encoding": "{enc}", "service_name": "{service}", "severity_field": "level", "attributes": {{"user": "{{user}}"}}}}"#
        ))
        .unwrap();
        s.test(&Ctx::new()).unwrap();
        let recs: Vec<Arc<Record>> = (0..200)
            .map(|i| {
                Arc::new(rec! {
                    source: "test".into(),
                    namespace: "app".into(),
                    op: Some(Op::Message),
                    commit_time: Some(Time::now()),
                    after: Value::map(vec![
                        Field::new("line", Value::String(format!("record {i}"))),
                        Field::new("level", Value::String("WARN".into())),
                        Field::new("user", Value::String(format!("u{i}"))),
                    ]),
                })
            })
            .collect();
        for chunk in recs.chunks(64) {
            s.write(&Ctx::new(), chunk).unwrap();
        }
        let got = wait_records(&file, &service, 200);
        assert_eq!(got.len(), 200, "{enc}");
        let a = &got["record 7"];
        assert_eq!(a["user"], "u7");
        assert_eq!(a["severity"], "WARN");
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

/// fit's `TestOTLPFilesAcrossKills`: log files copied to the Collector by the file source, the
/// pipeline killed at random points and started again: every line reaches it.
#[test]
#[ignore = "needs an OpenTelemetry Collector: AKIT_SYNC_OTLP_URL, AKIT_SYNC_OTLP_FILE"]
fn otlp_files_across_kills() {
    let Some((base, file)) = env_pair() else {
        return;
    };
    let seed = u64::try_from(nanos() % u128::from(u64::MAX)).unwrap() | 1;
    eprintln!("seed {seed}");
    let mut rnd = Rand(seed);
    let dir = std::env::temp_dir().join(format!("akit-otlp-kills-{}", nanos()));
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    let service = format!("akit-files-{}", nanos());
    let mut want = BTreeSet::new();
    let mut bodies = [String::new(), String::new()];
    for i in 0..3000usize {
        let l = format!("{service} line {i:06} level={}", ["info", "warn"][i % 2]);
        bodies[i % 2].push_str(&l);
        bodies[i % 2].push('\n');
        want.insert(l);
    }
    for (i, b) in bodies.iter().enumerate() {
        std::fs::write(dir.join("logs").join(format!("app-{i}.log")), b).unwrap();
    }
    let enc = ["protobuf", "json"][rnd.below(2) as usize];
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once", "on_error": "stop", "checkpoint_interval": "1ms",
		"source": {{"module": "file", "params": {{"paths": [{:?}]}}}},
		"sinks": [{{"name": "otlp", "batch": {{"max_records": {}, "max_wait": "1ms"}},
			"sink": {{"module": "otlp_logs", "params": {{"urls": [{base:?}], "encoding": "{enc}", "service_name": "{service}"}}}}}}]}}]}}}}"#,
        dir.join("state"),
        dir.join("logs").join("*.log"),
        1 + rnd.below(200),
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let cfg = c.sync.as_ref().unwrap();
    let reg = || akit_sync_file::register(crate::register(Registry::standard()));
    let mut kills = 0;
    let mut finished = false;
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
            "finished" => {
                finished = true;
                break;
            }
            _ => panic!("the pipeline is {}: {st:?}", st.state),
        }
    }
    if !finished {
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
    }
    let got = wait_records(&file, &service, want.len());
    let _ = std::fs::remove_dir_all(&dir);
    for l in got.keys() {
        assert!(want.contains(l), "a line not written: {l:?}");
    }
    assert_eq!(got.len(), want.len(), "lines exported");
    eprintln!("{} lines across {kills} kills ({enc})", want.len());
}
