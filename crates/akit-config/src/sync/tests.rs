//! fit's `config/sync_test.go`, ported (I170; `job` and `chunk_records`, fit's I167, with I174).

use super::*;
use crate::from_json;

const HEAD: &str = r#"{"sync": {"state_dir": "/var/lib/fit/sync", "pipelines": "#;
const SINK: &str = r#"{"name": "m", "sink": {"module": "memory"}}"#;

fn load(doc: &str) -> Result<crate::Config, String> {
    from_json(&format!("{HEAD}{doc}}}}}"), None).map_err(|e| e.to_string())
}

/// fit's `TestSync`.
#[test]
fn sync() {
    let c = load(&format!(
        r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{SINK}]}},
		{{"name": "b", "mode": "once", "on_error": "dead_letter", "checkpoint_interval": "1s",
		 "source": {{"module": "generate"}}, "transforms": [{{"module": "x"}}],
		 "sinks": [{{"name": "m", "sink": {{"module": "memory"}}, "batch": {{"max_records": 3, "max_bytes": 100, "max_wait": "5ms"}}}}],
		 "dead_letter": {{"name": "dl", "sink": {{"module": "memory"}}}},
		 "queue": {{"max_records": 7, "max_bytes": 900}}, "retry": {{"max_attempts": 2, "backoff": "1s", "max_backoff": "3s"}}}}]"#
    ))
    .unwrap();
    // A config of sync alone has no listeners, and needs none.
    assert!(c.listeners.is_empty());
    let s = c.sync.as_ref().unwrap();
    assert_eq!(s.state_dir, "/var/lib/fit/sync");
    let (a, b) = (&s.pipelines[0], &s.pipelines[1]);
    assert!(!a.once());
    assert_eq!(a.on_error, OnError::Stop);
    assert_eq!(a.interval(), DEFAULT_CHECKPOINT);
    assert_eq!(
        (a.records(), a.bytes(), a.attempts()),
        (
            DEFAULT_QUEUE_RECORDS,
            DEFAULT_QUEUE_BYTES,
            DEFAULT_MAX_ATTEMPTS
        )
    );
    assert_eq!(a.backoff(1), DEFAULT_BACKOFF);
    assert_eq!(a.backoff(100), DEFAULT_MAX_BACKOFF);
    assert_eq!(
        (a.sinks[0].records(), a.sinks[0].bytes(), a.sinks[0].wait()),
        (
            DEFAULT_BATCH_RECORDS,
            DEFAULT_BATCH_BYTES,
            DEFAULT_BATCH_WAIT
        )
    );
    // The job's defaults (fit's I167).
    assert_eq!(a.parallel(), DEFAULT_MAX_PARALLEL);
    assert_eq!(b.schedule(), Ok(None));
    let mut j = b.clone();
    j.job = Some(Job {
        max_parallel: 9,
        schedule: "@daily".into(),
        time_zone: "Asia/Shanghai".into(),
    });
    let (sched, tz) = j.schedule().unwrap().unwrap();
    assert_eq!((j.parallel(), tz), (9, "Asia/Shanghai"));
    assert_eq!(sched, cron::parse("0 0 * * *").unwrap());
    if let Some(job) = j.job.as_mut() {
        job.time_zone = String::new();
        job.max_parallel = 1000;
    }
    assert_eq!(j.schedule().unwrap().unwrap().1, "UTC");
    assert_eq!(j.parallel(), MAX_PARALLEL);
    assert!(b.once());
    assert_eq!(b.on_error, OnError::DeadLetter);
    assert_eq!(b.interval(), Duration::from_secs(1));
    assert_eq!((b.records(), b.bytes(), b.attempts()), (7, 900, 2));
    assert_eq!(b.backoff(1), Duration::from_secs(1));
    assert_eq!(b.backoff(2), Duration::from_secs(2));
    assert_eq!(b.backoff(3), Duration::from_secs(3));
    assert_eq!(
        (b.sinks[0].records(), b.sinks[0].bytes(), b.sinks[0].wait()),
        (3, 100, Duration::from_millis(5))
    );
    assert_eq!(b.transforms[0].name(), "x");
    assert_eq!(b.dead_letter.as_ref().unwrap().name, "dl");
    assert!(matches!(b.sinks[0].sink, SinkModule::Memory(_)));

    let bad: &[(String, &str)] = &[
        (
            format!(r#"[{{"name": "-a", "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#),
            "not a valid name",
        ),
        (
            format!(
                r#"[{{"name": "a", "source": {{"module": "g"}}, "sinks": [{SINK}]}}, {{"name": "a", "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            r#"another pipeline is already named "a""#,
        ),
        (
            format!(r#"[{{"name": "a", "source": {{"module": ""}}, "sinks": [{SINK}]}}]"#),
            "the module name is empty",
        ),
        (
            format!(
                r#"[{{"name": "a", "source": {{"module": "g"}}, "transforms": [{{"module": ""}}], "sinks": [{SINK}]}}]"#
            ),
            "transforms[0].module: the module name is empty",
        ),
        (
            r#"[{"name": "a", "source": {"module": "g"}, "sinks": []}]"#.into(),
            "at least one sink",
        ),
        (
            r#"[{"name": "a", "source": {"module": "g"}}]"#.into(),
            "sinks",
        ),
        (
            format!(r#"[{{"name": "a", "source": {{"module": "g"}}, "sinks": [{SINK},{SINK}]}}]"#),
            r#"another sink of pipeline "a" is already named "m""#,
        ),
        (
            r#"[{"name": "a", "source": {"module": "g"}, "sinks": [{"name": "m n", "sink": {"module": "memory"}}]}]"#.into(),
            "not a valid name",
        ),
        (
            r#"[{"name": "a", "source": {"module": "g"}, "sinks": [{"name": "m", "sink": {"module": ""}}]}]"#.into(),
            "the module name is empty",
        ),
        (
            format!(
                r#"[{{"name": "a", "on_error": "dead_letter", "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "needs a dead_letter sink",
        ),
        (
            format!(
                r#"[{{"name": "a", "dead_letter": {{"name": "dl", "sink": {{"module": "memory"}}}}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "only with on_error dead_letter",
        ),
        (
            format!(
                r#"[{{"name": "a", "on_error": "dead_letter", "dead_letter": {SINK}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "already named",
        ),
        (
            format!(
                r#"[{{"name": "a", "mode": "batch", "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "mode",
        ),
        (
            format!(
                r#"[{{"name": "a", "retry": {{"backoff": "2s", "max_backoff": "1s"}}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "shorter than backoff",
        ),
        (
            format!(
                r#"[{{"name": "a", "retry": {{"max_attempts": 1001}}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "max_attempts",
        ),
        (
            format!(
                r#"[{{"name": "a", "source": {{"module": "generate", "params": {{"tx_size": 100001}}}}, "sinks": [{SINK}]}}]"#
            ),
            "tx_size",
        ),
        (
            format!(
                r#"[{{"name": "a", "source": {{"module": "generate", "params": {{"recs": 1}}}}, "sinks": [{SINK}]}}]"#
            ),
            "recs: unknown field",
        ),
        (
            r#"[{"name": "a", "source": {"module": "generate"}, "sinks": [{"name": "m", "sink": {"module": "stdout", "params": {"x": 1}}}]}]"#.into(),
            "x: unknown field",
        ),
        // fit's I167's checks.
        (
            format!(
                r#"[{{"name": "a", "job": {{}}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "sync.pipelines[0].job: job is for pipelines of mode once",
        ),
        (
            format!(
                r#"[{{"name": "a", "mode": "once", "job": {{"schedule": "* * *"}}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            r#"job.schedule: "* * *" has 3 fields"#,
        ),
        (
            format!(
                r#"[{{"name": "a", "mode": "once", "job": {{"schedule": "@reboot"}}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "not a descriptor",
        ),
        (
            format!(
                r#"[{{"name": "a", "mode": "once", "job": {{"time_zone": "../etc"}}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "not a time zone",
        ),
        (
            format!(
                r#"[{{"name": "a", "mode": "once", "job": {{"max_parallel": 257}}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "max_parallel",
        ),
        (
            format!(
                r#"[{{"name": "a", "mode": "once", "job": {{"parallel": 2}}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "parallel: unknown field",
        ),
        (
            format!(
                r#"[{{"name": "a", "source": {{"module": "generate", "params": {{"chunk_records": -1}}}}, "sinks": [{SINK}]}}]"#
            ),
            "chunk_records",
        ),
        (
            format!(
                r#"[{{"name": "a", "source": {{"module": "g"}}, "transforms": [{{"module": "embed"}}], "sinks": [{SINK}]}}]"#
            ),
            // I212: embed is read; with no url, it needs llm.proxy.
            r#"sync.pipelines[0].transforms[0].params.model: missing"#,
        ),
    ];
    for (doc, want) in bad {
        match load(doc) {
            Ok(_) => panic!("{doc}: loads, want {want:?}"),
            Err(e) => assert!(e.contains(want), "{doc}: {e}, want {want:?}"),
        }
    }
    let e = from_json(r#"{"sync": {"state_dir": " "}}"#, None).unwrap_err();
    assert!(e.to_string().contains("state_dir may not be empty"), "{e}");
    let e = from_json(r#"{"sync": {}}"#, None).unwrap_err();
    assert!(e.to_string().contains("state_dir"), "{e}");
}

/// A module akit-config does not know is kept, with its params, for the registry.
#[test]
fn other_modules_kept() {
    let c = load(
        r#"[{"name": "a", "source": {"module": "flaky", "params": {"records": 5}},
		"transforms": [{"module": "test", "params": {"drop": 3}}],
		"sinks": [{"name": "m", "sink": {"module": "mine", "params": {"a": [1]}}},
		          {"name": "o", "sink": {"module": "stdout"}},
		          {"name": "n", "sink": {"module": "memory", "params": {"store": "s", "max_records": 9}}}]}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::Module(src) = &p.source else {
        panic!("{:?}", p.source)
    };
    assert_eq!(src.name, "flaky");
    assert!(src.params.as_ref().unwrap().get("records").is_some());
    assert_eq!(p.transforms[0].name(), "test");
    assert_eq!(p.sinks[0].sink.name(), "mine");
    assert_eq!(p.sinks[1].sink, SinkModule::Stdout);
    assert_eq!(
        p.sinks[2].sink,
        SinkModule::Memory(Memory {
            store: "s".into(),
            max_records: 9
        })
    );
}

/// The built-in transforms (I171): their params read with types, and fit's chain check at the
/// key's `fields`.
#[test]
fn builtin_transforms() {
    let c = load(&format!(
        r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{SINK}], "transforms": [
		{{"module": "filter", "params": {{"ops": ["insert"], "where": [{{"field": "id", "in": ["1", "2"]}}], "action": "drop"}}}},
		{{"module": "route", "params": {{"map": {{"a.b": "c"}}, "rules": [{{"match": "a.*", "to": "x_{{last}}"}}], "unmatched": "drop"}}}},
		{{"module": "key", "params": {{"fields": ["id", "b"], "format": "join"}}}},
		{{"module": "fields", "params": {{"nest": [{{"into": "m", "fields": ["a"]}}], "rename": {{"b": "c"}}, "set": {{"z": {{"int": 1}}, "y": null}}}}}},
		{{"module": "cast", "params": {{"fields": {{"id": "string"}}}}}},
		{{"module": "mask", "params": {{"fields": ["c"], "with": "sha256"}}}},
		{{"module": "envelope", "params": {{"shape": "pair", "meta": {{"tx_id": "t", "op": "o"}}, "deletes": "rewrite"}}}}]}}]"#
    ))
    .unwrap();
    let ts = &c.sync.as_ref().unwrap().pipelines[0].transforms;
    let names: Vec<&str> = ts.iter().map(Transform::name).collect();
    assert_eq!(
        names,
        [
            "filter", "route", "key", "fields", "cast", "mask", "envelope"
        ]
    );
    let Transform::Filter(f) = &ts[0] else {
        panic!()
    };
    assert!(f.drop);
    assert_eq!(f.ops, ["insert"]);
    assert_eq!(f.conditions[0].test, Test::In(vec!["1".into(), "2".into()]));
    let Transform::Route(r) = &ts[1] else {
        panic!()
    };
    assert!(r.drop_unmatched);
    assert_eq!(
        r.rules[0].template,
        [TplPart::Text("x_".into()), TplPart::Last]
    );
    let Transform::Key(k) = &ts[2] else { panic!() };
    assert_eq!((k.format, k.separator.as_str()), (KeyFormat::Join, ":"));
    let Transform::Fields(f) = &ts[3] else {
        panic!()
    };
    let set: Vec<&str> = f.set.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(set, ["y", "z"]);
    assert!(ts[3].removes("a") && ts[3].removes("b") && !ts[3].removes("c"));
    let Transform::Envelope(e) = &ts[6] else {
        panic!()
    };
    assert_eq!(
        e.meta,
        [("op".into(), "o".into()), ("tx_id".into(), "t".into())]
    );
    assert!(ts[6].removes("id"));

    let e = load(&format!(
        r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{SINK}], "transforms": [
		{{"module": "fields", "params": {{"drop": ["id"]}}}}, {{"module": "key", "params": {{"fields": ["id"]}}}}]}}]"#
    ))
    .unwrap_err();
    assert!(
        e.contains(r#"sync.pipelines[0].transforms[1].params.fields: the key's field "id" is gone after transform 0 (fields)"#),
        "{e}"
    );
    let e = load(&format!(
        r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{SINK}], "transforms": [{{"module": "key"}}]}}]"#
    ))
    .unwrap_err();
    assert!(
        e.contains("sync.pipelines[0].transforms[0].params.fields: missing required field"),
        "{e}"
    );
}

/// The `wasm` transform, source and sink (I172, fit's `SyncTransform`, `SyncSource` and
/// `SyncSink`): their params read with fit's defaults and bounds, and fit's checks.
#[test]
fn wasm_modules() {
    let c = load(
        r#"[{"name": "a",
		"source": {"module": "wasm", "params": {"path": "s.wasm", "config": "c", "allow_hosts": ["api.example.com", "*.example.org:8080"], "poll_interval": "2s"}},
		"transforms": [{"module": "wasm", "params": {"path": "t.wasm", "instances": 3, "batch_records": 64, "timeout": "200ms", "max_memory_bytes": 67108864}},
		               {"module": "wasm", "params": {"path": "u.wasm"}}],
		"sinks": [{"name": "w", "sink": {"module": "wasm", "params": {"path": "k.wasm", "max_response_bytes": 1024}}}]}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::Wasm(s) = &p.source else {
        panic!("{:?}", p.source)
    };
    assert_eq!(p.source.name(), "wasm");
    assert_eq!((s.path.as_str(), s.config.as_str()), ("s.wasm", "c"));
    assert_eq!(s.allow_hosts, ["api.example.com", "*.example.org:8080"]);
    assert_eq!(s.poll_interval(), Duration::from_secs(2));
    assert_eq!(s.timeout(), DEFAULT_WASM_CONNECTOR_TIMEOUT);
    assert_eq!(
        (
            s.max_memory_bytes(),
            s.max_output_bytes(),
            s.max_response_bytes()
        ),
        (
            128 << 20,
            DEFAULT_WASM_MAX_OUTPUT_BYTES,
            DEFAULT_WASM_MAX_RESPONSE_BYTES
        )
    );
    let Transform::Wasm(t) = &p.transforms[0] else {
        panic!("{:?}", p.transforms[0])
    };
    assert_eq!(
        (
            t.instances(),
            t.batch_records(),
            t.timeout(),
            t.max_memory_bytes()
        ),
        (3, 64, Duration::from_millis(200), 64 << 20)
    );
    let Transform::Wasm(u) = &p.transforms[1] else {
        panic!("{:?}", p.transforms[1])
    };
    assert!((1..=DEFAULT_WASM_SYNC_INSTANCES).contains(&u.instances()));
    assert_eq!(
        (u.batch_records(), u.timeout(), u.max_output_bytes()),
        (
            DEFAULT_WASM_BATCH_RECORDS,
            DEFAULT_WASM_SYNC_TIMEOUT,
            DEFAULT_WASM_MAX_OUTPUT_BYTES
        )
    );
    assert_eq!(p.transforms[1].name(), "wasm");
    assert!(!p.transforms[1].removes("id"));
    let SinkModule::Wasm(k) = &p.sinks[0].sink else {
        panic!("{:?}", p.sinks[0].sink)
    };
    assert_eq!(p.sinks[0].sink.name(), "wasm");
    assert_eq!(
        (k.path.as_str(), k.max_response_bytes(), k.timeout()),
        ("k.wasm", 1024, DEFAULT_WASM_CONNECTOR_TIMEOUT)
    );
    assert!(k.allow_hosts.is_empty());

    let src = |params: &str| {
        format!(
            r#"[{{"name": "a", "source": {{"module": "wasm", "params": {params}}}, "sinks": [{SINK}]}}]"#
        )
    };
    let tr = |params: &str| {
        format!(
            r#"[{{"name": "a", "source": {{"module": "generate"}}, "transforms": [{{"module": "wasm", "params": {params}}}], "sinks": [{SINK}]}}]"#
        )
    };
    for (doc, want) in [
        (
            src(r#"{"path": "s.wasm", "allow_hosts": ["example.com", "*"]}"#),
            r#"sync.pipelines[0].source.params.allow_hosts[1]: "*" names no host"#,
        ),
        (
            src(r#"{"path": "s.wasm", "allow_hosts": [""]}"#),
            r#"allow_hosts[0]: "" names no host"#,
        ),
        (
            src(r#"{"path": "s.wasm", "max_output_bytes": 4294967297}"#),
            "max_output_bytes: is more than 4 GiB",
        ),
        (
            src("{}"),
            "sync.pipelines[0].source.params.path: missing required field",
        ),
        (
            r#"[{"name": "a", "source": {"module": "wasm"}, "sinks": [{"name": "m", "sink": {"module": "memory"}}]}]"#.into(),
            "sync.pipelines[0].source.params.path: missing required field",
        ),
        (tr(r#"{"path": ""}"#), "the plugin's path is empty"),
        (tr(r#"{"path": "t.wasm", "instances": 17}"#), "instances"),
        (
            tr(r#"{"path": "t.wasm", "batch_records": 100001}"#),
            "batch_records",
        ),
        (
            tr(r#"{"path": "t.wasm", "allow_hosts": ["x"]}"#),
            "allow_hosts: unknown field",
        ),
        (tr(r#"{"path": "t.wasm", "timeout": "soon"}"#), "timeout"),
        (
            r#"[{"name": "a", "source": {"module": "generate"}, "sinks": [{"name": "w", "sink": {"module": "wasm", "params": {"path": "k.wasm", "max_output_bytes": 1}}}]}]"#.into(),
            "max_output_bytes: unknown field",
        ),
    ] {
        match load(&doc) {
            Ok(_) => panic!("{doc}: loads, want {want:?}"),
            Err(e) => assert!(e.contains(want), "{doc}: {e}, want {want:?}"),
        }
    }
}

/// The `file` source and sink and their `codec` (I173, fit's `syncfile.Source`, `Sink` and the
/// codecs of `sync/codec.go`): params read with fit's defaults and bounds, and fit's checks.
#[test]
fn file_modules() {
    let c = load(
        r#"[{"name": "a",
		"source": {"module": "file", "params": {"paths": ["/var/log/*.log", "/x/a.log"], "scan_interval": "1s", "max_line_bytes": 16,
		  "multiline": {"start": "^\\d"}, "codec": {"module": "csv", "params": {"columns": ["a"], "comma": ";"}}}},
		"sinks": [{"name": "f", "sink": {"module": "file", "params": {"path": "/out.log", "template": "{$op} {a}{{", "rotate": {"max_bytes": 10}, "time_zone": "utc"}}},
		          {"name": "g", "sink": {"module": "file", "params": {"path": "/g.log", "codec": {"module": "wasm", "params": {"path": "c.wasm", "timeout": "2s"}}}}},
		          {"name": "h", "sink": {"module": "file", "params": {"path": "/h.log", "codec": {"module": "mine", "params": {"x": 1}}}}}]}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::File(s) = &p.source else {
        panic!("{:?}", p.source)
    };
    assert_eq!(p.source.name(), "file");
    assert_eq!(s.paths, ["/var/log/*.log", "/x/a.log"]);
    assert_eq!(s.scan_interval(), Duration::from_secs(1));
    assert_eq!(s.poll_interval(), DEFAULT_FILE_POLL_INTERVAL);
    assert_eq!(s.close_after(), DEFAULT_FILE_CLOSE_AFTER);
    assert_eq!(s.max_line_bytes(), 16);
    assert_eq!(
        (s.max_open_files(), s.max_files(), s.fingerprint_bytes()),
        (
            DEFAULT_FILE_MAX_OPEN_FILES,
            DEFAULT_FILE_MAX_FILES,
            DEFAULT_FILE_FINGERPRINT_BYTES
        )
    );
    let m = s.multiline.as_ref().unwrap();
    assert_eq!((m.start.as_str(), m.max_lines()), ("^\\d", 500));
    assert_eq!(
        s.codec,
        Some(Codec::Csv(CsvCodec {
            columns: vec!["a".into()],
            comma: ';'
        }))
    );
    let SinkModule::File(f) = &p.sinks[0].sink else {
        panic!("{:?}", p.sinks[0].sink)
    };
    assert_eq!(p.sinks[0].sink.name(), "file");
    assert_eq!(
        f.template,
        [
            FilePart::Op,
            FilePart::Text(" ".into()),
            FilePart::Field("a".into()),
            FilePart::Text("{".into())
        ]
    );
    assert_eq!(f.rotate.as_ref().unwrap().max_bytes, Some(10));
    assert_eq!(f.time_zone, "utc");
    let SinkModule::File(g) = &p.sinks[1].sink else {
        panic!()
    };
    let Some(Codec::Wasm(w)) = &g.codec else {
        panic!("{:?}", g.codec)
    };
    assert_eq!(
        (w.path.as_str(), w.timeout()),
        ("c.wasm", Duration::from_secs(2))
    );
    let SinkModule::File(h) = &p.sinks[2].sink else {
        panic!()
    };
    assert_eq!(h.codec.as_ref().unwrap().name(), "mine");

    let src = |params: &str| {
        format!(
            r#"[{{"name": "a", "source": {{"module": "file", "params": {params}}}, "sinks": [{{"name": "m", "sink": {{"module": "memory"}}}}]}}]"#
        )
    };
    let sk = |params: &str| {
        format!(
            r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{{"name": "f", "sink": {{"module": "file", "params": {params}}}}}]}}]"#
        )
    };
    for (doc, want) in [
        (src("{}"), "params.paths: missing required field"),
        (src(r#"{"paths": []}"#), "paths names no file"),
        (src(r#"{"paths": ["[x"]}"#), "is not a path or a glob"),
        (
            src(r#"{"paths": ["a"], "max_line_bytes": 67108865}"#),
            "max_line_bytes",
        ),
        (
            src(r#"{"paths": ["a"], "max_open_files": 65537}"#),
            "max_open_files",
        ),
        (
            src(r#"{"paths": ["a"], "max_files": 10000001}"#),
            "max_files",
        ),
        (
            src(r#"{"paths": ["a"], "fingerprint_bytes": 65537}"#),
            "fingerprint_bytes",
        ),
        (
            src(r#"{"paths": ["a"], "multiline": {}}"#),
            "multiline.start: missing required field",
        ),
        (
            src(r#"{"paths": ["a"], "multiline": {"start": "("}}"#),
            "multiline.start",
        ),
        (
            src(r#"{"paths": ["a"], "multiline": {"start": "a", "max_lines": 100001}}"#),
            "max_lines",
        ),
        (src(r#"{"paths": ["a"], "nope": 1}"#), "nope: unknown field"),
        (
            src(r#"{"paths": ["a"], "codec": {"module": "debezium", "params": {"x": 1}}}"#),
            "x: unknown field",
        ),
        (
            src(
                r#"{"paths": ["a"], "codec": {"module": "canal_json", "params": {"time_zone": "../x"}}}"#,
            ),
            "is not a time zone",
        ),
        (
            src(r#"{"paths": ["a"], "codec": {"module": "json", "params": {"form": "x"}}}"#),
            "\"x\" is not one of \"plain\", \"record\"",
        ),
        (
            src(r#"{"paths": ["a"], "codec": {"module": "csv", "params": {"comma": "\""}}}"#),
            "is not one character other than a quote or a line break",
        ),
        (
            src(r#"{"paths": ["a"], "codec": {"module": "line", "params": {"form": "x"}}}"#),
            "form: unknown field",
        ),
        (
            src(r#"{"paths": ["a"], "codec": {"module": "wasm"}}"#),
            "codec.params.path: missing required field",
        ),
        (sk("{}"), "params.path: missing required field"),
        (sk(r#"{"path": " "}"#), "the path is empty"),
        (sk(r#"{"path": "x", "template": "{"}"#), "is not closed"),
        (
            sk(r#"{"path": "x", "template": "{$nope}"}"#),
            "names nothing",
        ),
        (
            sk(r#"{"path": "x", "template": "{a}", "codec": {"module": "line"}}"#),
            "a template and a codec cannot both make the lines",
        ),
        (
            sk(r#"{"path": "x", "rotate": {"interval": "10ms"}}"#),
            "too short",
        ),
    ] {
        match load(&doc) {
            Ok(_) => panic!("{doc}: loads, want {want:?}"),
            Err(e) => assert!(e.contains(want), "{doc}: {e}, want {want:?}"),
        }
    }
}

/// `job` and `chunk_records` read (I174, fit's I167).
#[test]
fn job() {
    let c = load(&format!(
        r#"[{{"name": "a", "mode": "once", "job": {{"max_parallel": 8, "schedule": "*/5 3 * * mon-fri", "time_zone": "Local"}},
		 "source": {{"module": "generate", "params": {{"records": 100, "chunk_records": 10}}}}, "sinks": [{SINK}]}}]"#
    ))
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    assert_eq!(
        p.job,
        Some(Job {
            max_parallel: 8,
            schedule: "*/5 3 * * mon-fri".into(),
            time_zone: "Local".into(),
        })
    );
    assert_eq!(p.parallel(), 8);
    assert_eq!(p.schedule().unwrap().unwrap().1, "Local");
    let Source::Generate(g) = &p.source else {
        panic!("{:?}", p.source)
    };
    assert_eq!((g.records, g.chunk_records), (100, 10));
}

/// The sink `elasticsearch`'s params (I175, fit's I168).
#[test]
fn elasticsearch_sink() {
    let sk = |params: &str| {
        format!(
            r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{{"name": "es", "sink": {{"module": "elasticsearch", "params": {params}}}}}]}}]"#
        )
    };
    let c = load(&sk(
        r#"{"urls": ["https://es1:9200/", "http://es2:9200"], "username": "elastic", "password_env": "ES_PW",
        "ca_file": "ca.pem", "cert_file": "c.pem", "key_file": "c.key", "server_name": "es", "timeout": "5s",
        "index": "logs-{namespace}-{yyyy.MM.dd}{{", "time_zone": "Asia/Shanghai", "action": "create",
        "routing": "tenant", "pipeline": "p1", "max_request_bytes": 1024}"#,
    ))
    .unwrap();
    let SinkModule::Elasticsearch(e) = &c.sync.as_ref().unwrap().pipelines[0].sinks[0].sink else {
        panic!("not elasticsearch");
    };
    assert_eq!(e.urls, ["https://es1:9200", "http://es2:9200"]);
    assert_eq!(
        (
            e.username.as_str(),
            e.password_env.as_str(),
            e.server_name.as_str()
        ),
        ("elastic", "ES_PW", "es")
    );
    assert_eq!(e.timeout(), Duration::from_secs(5));
    assert_eq!(e.max_request_bytes(), 1024);
    assert_eq!(e.action, EsAction::Create);
    assert_eq!(
        e.index,
        [
            EsIndexPart::Text("logs-".into()),
            EsIndexPart::Namespace,
            EsIndexPart::Text("-".into()),
            EsIndexPart::Date(vec![
                EsDate::Year,
                EsDate::Sep(b'.'),
                EsDate::Month,
                EsDate::Sep(b'.'),
                EsDate::Day
            ]),
            EsIndexPart::Text("{".into()),
        ]
    );
    assert_eq!(SinkModule::Elasticsearch(e.clone()).name(), "elasticsearch");
    let c = load(&sk(r#"{"urls": ["http://x"]}"#)).unwrap();
    let SinkModule::Elasticsearch(e) = &c.sync.as_ref().unwrap().pipelines[0].sinks[0].sink else {
        panic!("not elasticsearch");
    };
    assert_eq!(e.index, [EsIndexPart::Namespace]);
    assert_eq!(e.action, EsAction::Index);
    assert_eq!(
        (e.timeout(), e.max_request_bytes()),
        (DEFAULT_ES_TIMEOUT, DEFAULT_ES_MAX_REQUEST_BYTES)
    );
    for (doc, want) in [
        (sk("{}"), "params.urls: missing required field"),
        (sk(r#"{"urls": []}"#), "no URLs"),
        (
            sk(r#"{"urls": ["ftp://x"]}"#),
            "urls[0]: \"ftp://x\" is not an http or https URL",
        ),
        (
            sk(r#"{"urls": ["http://"]}"#),
            "is not an http or https URL",
        ),
        (
            sk(r##"{"urls": ["http://x#a"]}"##),
            "is not an http or https URL",
        ),
        (
            sk(r#"{"urls": ["http://x"], "username": "u"}"#),
            "username and password_env go together",
        ),
        (
            sk(r#"{"urls": ["http://x"], "password_env": "P"}"#),
            "username and password_env go together",
        ),
        (
            sk(
                r#"{"urls": ["http://x"], "username": "u", "password_env": "P", "api_key_env": "K"}"#,
            ),
            "an API key or a username, not both",
        ),
        (
            sk(r#"{"urls": ["http://x"], "api_key_env": "1X"}"#),
            "is not an environment variable's name",
        ),
        (
            sk(r#"{"urls": ["http://x"], "username": "a\nb", "password_env": "P"}"#),
            "a username has no ':' or line breaks",
        ),
        (
            sk(r#"{"urls": ["http://x"], "key_file": "k"}"#),
            "cert_file and key_file go together",
        ),
        (
            sk(r#"{"urls": ["http://x"], "index": "{x}"}"#),
            "is neither {namespace} nor a date",
        ),
        (
            sk(r#"{"urls": ["http://x"], "index": "{namespace"}"#),
            "is not closed",
        ),
        (
            sk(r#"{"urls": ["http://x"], "action": "update"}"#),
            "\"update\" is not one of \"index\", \"create\"",
        ),
        (
            sk(r#"{"urls": ["http://x"], "time_zone": "not a zone"}"#),
            "is not a time zone",
        ),
        (
            sk(r#"{"urls": ["http://x"], "max_request_bytes": -1}"#),
            "max_request_bytes",
        ),
        (
            sk(r#"{"urls": ["http://x"], "insecure": true}"#),
            "insecure: unknown field",
        ),
    ] {
        match load(&doc) {
            Ok(_) => panic!("{doc}: loads, want {want:?}"),
            Err(e) => assert!(e.contains(want), "{doc}: {e}, want {want:?}"),
        }
    }
}

/// The source `elasticsearch`'s params (I176, fit's I169: its `Provision`'s checks and the
/// part of `TestSourceErrors` that loads params).
#[test]
fn elasticsearch_source() {
    let src = |params: &str| {
        format!(
            r#"[{{"name": "a", "source": {{"module": "elasticsearch", "params": {params}}}, "sinks": [{SINK}]}}]"#
        )
    };
    let get = |doc: &str| -> ElasticsearchSource {
        let c = load(doc).unwrap();
        let Source::Elasticsearch(e) = &c.sync.as_ref().unwrap().pipelines[0].source else {
            panic!("not elasticsearch");
        };
        e.clone()
    };
    let e = get(&src(
        r#"{"urls": ["https://es1:9200/"], "username": "elastic", "password_env": "ES_PW",
        "ca_file": "ca.pem", "cert_file": "c.pem", "key_file": "c.key", "server_name": "es", "timeout": "5s",
        "index": "logs-*,other", "cursor": "updated_at", "snapshot": "cursor", "deleted_field": "gone",
        "poll_interval": "1s", "delay": "0s", "page_size": 10000, "max_page_bytes": 1024, "keep_alive": "1m",
        "chunk_documents": 50}"#,
    ));
    assert_eq!(e.urls, ["https://es1:9200"]);
    assert_eq!(
        (
            e.username.as_str(),
            e.password_env.as_str(),
            e.index.as_str(),
            e.cursor.as_str(),
            e.deleted_field.as_str()
        ),
        ("elastic", "ES_PW", "logs-*,other", "updated_at", "gone")
    );
    assert_eq!(e.snapshot, EsSnapshot::Cursor);
    assert_eq!(
        (
            e.timeout(),
            e.poll_interval(),
            e.delay(),
            e.keep_alive(),
            e.page_size(),
            e.max_page_bytes(),
            e.chunk_documents()
        ),
        (
            Duration::from_secs(5),
            Duration::from_secs(1),
            Duration::ZERO,
            Duration::from_secs(60),
            10_000,
            1024,
            50
        )
    );
    assert_eq!(Source::Elasticsearch(e).name(), "elasticsearch");
    let e = get(&src(r#"{"urls": ["http://x"], "index": "i"}"#));
    assert_eq!(e.snapshot, EsSnapshot::Pit);
    assert_eq!(
        (
            e.timeout(),
            e.poll_interval(),
            e.delay(),
            e.keep_alive(),
            e.page_size(),
            e.max_page_bytes(),
            e.chunk_documents()
        ),
        (
            DEFAULT_ES_TIMEOUT,
            DEFAULT_ES_POLL_INTERVAL,
            DEFAULT_ES_DELAY,
            DEFAULT_ES_KEEP_ALIVE,
            DEFAULT_ES_PAGE_SIZE,
            DEFAULT_ES_MAX_PAGE_BYTES,
            DEFAULT_ES_CHUNK_DOCUMENTS
        )
    );
    assert_eq!(
        get(&src(
            r#"{"urls": ["http://x"], "index": "i", "cursor": "n", "snapshot": "none"}"#
        ))
        .snapshot,
        EsSnapshot::None
    );
    for (doc, want) in [
        (src("{}"), "params.urls: missing required field"),
        (
            src(r#"{"urls": ["http://x"]}"#),
            "params.index: missing required field",
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "a/b"}"#),
            r#""a/b" is not an index name or pattern"#,
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "_all"}"#),
            "is not an index name or pattern",
        ),
        (
            src(r#"{"urls": ["http://x"], "index": ""}"#),
            "is not an index name or pattern",
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "i", "snapshot": "cursor"}"#),
            r#"snapshot "cursor" needs a cursor"#,
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "i", "snapshot": "none"}"#),
            r#"snapshot "none" needs a cursor"#,
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "i", "snapshot": "scroll"}"#),
            r#""scroll" is not one of"#,
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "i", "cursor": "_id"}"#),
            r#""_id" is not a field of the documents"#,
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "i", "cursor": "a,b"}"#),
            "is not a field of the documents",
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "i", "page_size": 10001}"#),
            "page_size",
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "i", "max_page_bytes": -1}"#),
            "max_page_bytes",
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "i", "delay": "-1s"}"#),
            "is negative",
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "i", "username": "u"}"#),
            "username and password_env go together",
        ),
        (
            src(r#"{"urls": ["http://x"], "index": "i", "query": {}}"#),
            "query: unknown field",
        ),
    ] {
        match load(&doc) {
            Ok(_) => panic!("{doc}: loads, want {want:?}"),
            Err(e) => assert!(e.contains(want), "{doc}: {e}, want {want:?}"),
        }
    }
}

/// The source and sink `mongo` (I189, I190, I190b): one set of connection params, fit's
/// `ConnParams`, and each side's own.
#[test]
fn mongo_modules() {
    let c = load(
        r#"[{"name": "a",
		"source": {"module": "mongo", "params": {"uri": "mongodb://u@h1,h2/?replicaSet=rs", "password_env": "MONGO_PW",
		  "database": "shop", "collections": ["orders"], "full_document": "whenAvailable", "snapshot": "never",
		  "batch_size": 50, "max_await": "2s", "chunk_documents": 10, "max_conns": 8}},
		"sinks": [{"name": "m", "sink": {"module": "mongo", "params": {"hosts": ["db1", "db2:27018"], "username": "w",
		  "password_env": "W_PW", "tls": true, "ca_file": "/ca.pem", "server_name": "db.test", "write_concern": "majority",
		  "journal": true, "write_timeout": "5s", "max_request_bytes": 1024, "timeout": "30s"}}}]}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::Mongo(s) = &p.source else {
        panic!("{:?}", p.source)
    };
    assert_eq!(p.source.name(), "mongo");
    assert_eq!(s.conn.uri, "mongodb://u@h1,h2/?replicaSet=rs");
    assert_eq!(s.conn.password_env, "MONGO_PW");
    assert_eq!(s.conn.max_conns, 8);
    assert_eq!(
        (s.database.as_str(), s.collections.as_slice()),
        ("shop", &["orders".to_owned()][..])
    );
    assert_eq!((s.full_document(), s.before()), ("whenAvailable", "off"));
    assert!(!s.snapshot_initial());
    assert_eq!(
        (s.batch_size(), s.max_await(), s.chunk_documents()),
        (50, Duration::from_secs(2), 10)
    );
    let SinkModule::Mongo(k) = &p.sinks[0].sink else {
        panic!("{:?}", p.sinks[0].sink)
    };
    assert_eq!(p.sinks[0].sink.name(), "mongo");
    assert_eq!(k.conn.hosts, ["db1", "db2:27018"]);
    assert!(k.conn.tls);
    assert_eq!(
        (k.conn.ca_file.as_str(), k.conn.server_name.as_str()),
        ("/ca.pem", "db.test")
    );
    assert_eq!(k.conn.timeout, Duration::from_secs(30));
    assert_eq!((k.write_concern.as_str(), k.journal), ("majority", true));
    assert_eq!(
        (k.write_timeout, k.max_request_bytes()),
        (Duration::from_secs(5), 1024)
    );
    // Defaults.
    let c = load(r#"[{"name": "a", "source": {"module": "mongo", "params": {"hosts": ["h"]}}, "sinks": [{"name": "m", "sink": {"module": "mongo", "params": {"hosts": ["h"]}}}]}]"#).unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::Mongo(s) = &p.source else {
        panic!()
    };
    assert_eq!(
        (s.full_document(), s.before(), s.snapshot_initial()),
        ("updateLookup", "off", true)
    );
    assert_eq!(
        (s.batch_size(), s.max_await(), s.chunk_documents()),
        (
            DEFAULT_MONGO_BATCH_SIZE,
            DEFAULT_MONGO_MAX_AWAIT,
            DEFAULT_MONGO_CHUNK_DOCUMENTS
        )
    );
    let SinkModule::Mongo(k) = &p.sinks[0].sink else {
        panic!()
    };
    assert_eq!(k.max_request_bytes(), DEFAULT_MONGO_REQUEST_BYTES);
    // What is refused.
    for (params, want) in [
        (r#"{}"#, "the servers are needed: uri or hosts"),
        (r#"{"uri": "mongodb://h", "hosts": ["h"]}"#, "set one"),
        (r#"{"hosts": ["a,b"]}"#, "is not a host or host:port"),
        (
            r#"{"hosts": ["h"], "username": "u"}"#,
            "username needs password_env",
        ),
        (
            r#"{"hosts": ["h"], "username": "u", "password_env": "1X"}"#,
            "is not an environment variable's name",
        ),
        (r#"{"hosts": ["h"], "ca_file": "/ca"}"#, "ca_file needs tls"),
        (
            r#"{"hosts": ["h"], "tls": true, "key_file": "/k"}"#,
            "key_file needs cert_file",
        ),
        (
            r#"{"hosts": ["h"], "collections": ["c"]}"#,
            "collections needs database",
        ),
        (
            r#"{"hosts": ["h"], "full_document": "x"}"#,
            "is not one of updateLookup",
        ),
        (
            r#"{"hosts": ["h"], "snapshot": "always"}"#,
            "is not one of initial, never",
        ),
        (r#"{"hosts": ["h"], "batch_size": 100001}"#, "batch_size"),
        (r#"{"hosts": ["h"], "max_conns": 1001}"#, "max_conns"),
        (r#"{"hosts": ["h"], "nope": 1}"#, "nope"),
    ] {
        let e = load(&format!(r#"[{{"name": "a", "source": {{"module": "mongo", "params": {params}}}, "sinks": [{SINK}]}}]"#)).unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
    for (params, want) in [
        (
            r#"{"hosts": ["h"], "write_concern": "0"}"#,
            "cannot be checkpointed",
        ),
        (
            r#"{"hosts": ["h"], "max_request_bytes": 41943041}"#,
            "max_request_bytes",
        ),
        (r#"{"hosts": ["h"], "batch_size": 5}"#, "batch_size"),
    ] {
        let e = load(&format!(r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{{"name": "m", "sink": {{"module": "mongo", "params": {params}}}}}]}}]"#)).unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
}

/// The source and sink `mssql` (I206 to I208): the shared connection params with `auth`, and
/// each side's own.
#[test]
fn mssql_modules() {
    let c = load(
        r#"[{"name": "a",
		"source": {"module": "mssql", "params": {"address": "db:1433", "username": "sa", "password_env": "MSSQL_PW",
		  "database": "shop", "encrypt": "strict", "ca_file": "/ca.pem", "tables": ["dbo.*"], "exclude": ["dbo.tmp_*"],
		  "keys": {"dbo.log": ["id", "at"]}, "mode": "change_tracking", "snapshot": "always", "batch_size": 10,
		  "poll_interval": "2s", "window_transactions": 5, "window_rows": 50}},
		"sinks": [{"name": "m", "sink": {"module": "mssql", "params": {"username": "u", "auth": {"method": "kerberos", "realm": "EX.TEST",
		  "kdc": ["kdc1"], "keytab_file": "/k.keytab"}, "table": "dbo.{namespace}", "upsert": "update_insert",
		  "identity_insert": true, "transactions": "batch", "ddl": "stop", "checkpoint": "sink", "bulk_rows": 7}}}]}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::Mssql(s) = &p.source else {
        panic!("{:?}", p.source)
    };
    assert_eq!(p.source.name(), "mssql");
    assert_eq!(
        (s.conn.address(), s.conn.encrypt),
        ("db:1433", MssqlEncrypt::Strict)
    );
    assert_eq!(s.conn.timeout(), DEFAULT_MSSQL_TIMEOUT);
    assert_eq!(
        (s.tables.as_slice(), s.exclude.as_slice()),
        (&["dbo.*".to_owned()][..], &["dbo.tmp_*".to_owned()][..])
    );
    assert_eq!(s.keys["dbo.log"], ["id", "at"]);
    assert!(s.change_tracking());
    assert_eq!(
        (s.snapshot(), s.batch_size(), s.poll_interval()),
        ("always", 10, Duration::from_secs(2))
    );
    assert_eq!((s.window_transactions(), s.window_rows()), (5, 50));
    let SinkModule::Mssql(k) = &p.sinks[0].sink else {
        panic!("{:?}", p.sinks[0].sink)
    };
    assert_eq!(k.conn.address(), DEFAULT_MSSQL_ADDRESS);
    let a = k.conn.auth.as_ref().unwrap();
    assert_eq!(
        (a.method.as_str(), a.realm.as_str(), a.kdc.as_slice()),
        ("kerberos", "EX.TEST", &["kdc1".to_owned()][..])
    );
    assert_eq!(k.table(), "dbo.{namespace}");
    assert!(
        !k.merge()
            && k.identity_insert
            && k.batch_transactions()
            && k.ddl_stops()
            && k.checkpoint_in_sink()
    );
    assert_eq!(
        (k.checkpoint_table(), k.bulk_rows()),
        (DEFAULT_MSSQL_CHECKPOINT_TABLE, 7)
    );
    for (params, want) in [
        (
            r#"{"username": "u", "password_env": "P"}"#,
            "database is needed",
        ),
        (
            r#"{"database": "d", "password_env": "P"}"#,
            "username is needed",
        ),
        (
            r#"{"database": "d", "username": "u"}"#,
            "needs password_env",
        ),
        (
            r#"{"database": "d", "username": "u", "password_env": "P", "encrypt": "maybe"}"#,
            "is not one of on, strict, off",
        ),
        (
            r#"{"database": "d", "username": "u", "password_env": "P", "encrypt": "off", "ca_file": "/c"}"#,
            "ca_file needs encrypt on or strict",
        ),
        (
            r#"{"database": "d", "username": "u", "password_env": "P", "mode": "logs"}"#,
            "is not one of cdc",
        ),
        (
            r#"{"database": "d", "username": "u", "password_env": "P", "keys": {"t": []}}"#,
            "a key names its columns",
        ),
        (
            r#"{"database": "d", "auth": {"method": "entra"}}"#,
            "entra takes one of",
        ),
        (
            r#"{"database": "d", "auth": {"method": "entra", "client_secret_env": "S"}}"#,
            "needs tenant_id and client_id",
        ),
        (
            r#"{"database": "d", "password_env": "P", "auth": {"method": "entra", "token_env": "T"}}"#,
            "entra takes no password_env",
        ),
        (
            r#"{"database": "d", "encrypt": "off", "auth": {"method": "entra", "token_env": "T"}}"#,
            "not sent with encrypt off",
        ),
        (
            r#"{"database": "d", "auth": {"method": "ntlm"}}"#,
            "ntlm needs username",
        ),
        (
            r#"{"database": "d", "username": "u", "auth": {"method": "ntlm", "realm": "R"}}"#,
            "realm is not a param of method ntlm",
        ),
        (
            r#"{"database": "d", "username": "u", "auth": {"method": "basic"}}"#,
            "is not one of entra, kerberos, ntlm",
        ),
    ] {
        let e = load(&format!(r#"[{{"name": "a", "source": {{"module": "mssql", "params": {params}}}, "sinks": [{SINK}]}}]"#)).unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
}

/// The sink `mysql` (I183): the connection's params with `database`, its own, their defaults,
/// and the checks fit makes when it provisions the sink; `tls_rsa` refused as the source's.
#[test]
fn mysql_sink() {
    let c = load(
        r#"[{"name": "a", "source": {"module": "generate"},
		"sinks": [{"name": "m", "sink": {"module": "mysql", "params": {"address": "db:3307", "username": "w",
		  "password_env": "MYSQL_PW", "database": "shop", "tls": true, "ca_file": "/ca.pem", "server_name": "db",
		  "timeout": "30s", "table": "copy.{$namespace}", "transactions": "batch", "ddl": "stop",
		  "checkpoint": "sink", "checkpoint_table": "ck", "max_transaction_bytes": 1000}}}],
		"on_error": "dead_letter", "dead_letter": {"name": "dl", "sink": {"module": "mysql", "params": {"username": "d"}}}}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let SinkModule::Mysql(k) = &p.sinks[0].sink else {
        panic!("{:?}", p.sinks[0].sink)
    };
    assert_eq!(p.sinks[0].sink.name(), "mysql");
    assert_eq!(
        (k.conn.address(), k.conn.database.as_str(), k.conn.timeout()),
        ("db:3307", "shop", Duration::from_secs(30))
    );
    assert_eq!(k.table(), "copy.{$namespace}");
    assert!(k.batch_transactions() && k.ddl_stops() && k.checkpoint_in_sink());
    assert_eq!(
        (
            k.checkpoint_table(),
            k.max_transaction_bytes(false),
            k.max_transaction_bytes(true)
        ),
        ("ck", 1000, 1000)
    );
    let d = p.dead_letter.as_ref().unwrap();
    let SinkModule::Mysql(k) = &d.sink else {
        panic!("{:?}", d.sink)
    };
    assert_eq!(
        (k.conn.address(), k.conn.timeout(), k.table()),
        (
            DEFAULT_MYSQL_ADDRESS,
            DEFAULT_MYSQL_TIMEOUT,
            DEFAULT_MYSQL_TABLE
        )
    );
    assert!(!k.batch_transactions() && !k.ddl_stops() && !k.checkpoint_in_sink());
    assert_eq!(
        (
            k.checkpoint_table(),
            k.max_transaction_bytes(false),
            k.max_transaction_bytes(true)
        ),
        (
            DEFAULT_MYSQL_CHECKPOINT_TABLE,
            DEFAULT_MYSQL_TRANSACTION_BYTES,
            DEFAULT_TIDB_TRANSACTION_BYTES
        )
    );
    let ok = r#""username": "u""#;
    for (params, want) in [
        ("{}".to_owned(), "username is required"),
        (
            format!(r#"{{{ok}, "password_env": "a-b"}}"#),
            "is not an environment variable's name",
        ),
        (format!(r#"{{{ok}, "ca_file": "/c"}}"#), "ca_file needs tls"),
        (format!(r#"{{{ok}, "tls_rsa": true}}"#), "tls_rsa needs tls"),
        (
            format!(r#"{{{ok}, "tls": true, "tls_rsa": true}}"#),
            "RSA key exchange is not offered",
        ),
        (
            format!(r#"{{{ok}, "tls": true, "cert_file": "/c"}}"#),
            "cert_file and key_file go together",
        ),
        (format!(r#"{{{ok}, "table": "{{db}}.t"}}"#), "brace"),
        (
            format!(r#"{{{ok}, "transactions": "none"}}"#),
            "is not one of source, batch",
        ),
        (
            format!(r#"{{{ok}, "ddl": "apply"}}"#),
            "is not one of report, stop",
        ),
        (
            format!(r#"{{{ok}, "checkpoint": "db"}}"#),
            "is not one of file, sink",
        ),
        (
            format!(r#"{{{ok}, "checkpoint": "sink"}}"#),
            "_akit_sync_checkpoints names no database, and database is not set",
        ),
        (
            format!(r#"{{{ok}, "max_transaction_bytes": -1}}"#),
            "max_transaction_bytes",
        ),
        (format!(r#"{{{ok}, "server_id": 1}}"#), "server_id"),
    ] {
        let e = load(&format!(
            r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{{"name": "m", "sink": {{"module": "mysql", "params": {params}}}}}]}}]"#
        ))
        .unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
    // A checkpoint table naming its database needs no database.
    load(&format!(
        r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{{"name": "m", "sink": {{"module": "mysql",
		"params": {{{ok}, "checkpoint": "sink", "checkpoint_table": "meta.ck"}}}}}}]}}]"#
    ))
    .unwrap();
}

/// The source `mysql` (I181, I182): the connection's params, the replica's, the snapshot's, and
/// the checks fit makes when it provisions the source; `tls_rsa` refused.
#[test]
fn mysql_source() {
    let c = load(
        r#"[{"name": "a",
		"source": {"module": "mysql", "params": {"address": "db:3307", "username": "repl", "password_env": "MYSQL_PW",
		  "tls": true, "ca_file": "/ca.pem", "cert_file": "/c.pem", "key_file": "/k.pem", "server_name": "db",
		  "server_public_key_file": "/rsa.pem", "timeout": "30s", "server_id": 4101, "tables": ["shop.*", "crm.users"],
		  "exclude": ["shop.tmp_*"], "keys": {"shop.log": ["id", "at"]}, "heartbeat": "5s", "snapshot": "never",
		  "batch_size": 10, "chunk_rows": 500}},
		"sinks": [{"name": "m", "sink": {"module": "memory"}}]}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::Mysql(s) = &p.source else {
        panic!("{:?}", p.source)
    };
    assert_eq!(p.source.name(), "mysql");
    assert_eq!(
        (s.conn.address(), s.conn.username.as_str(), s.conn.tls),
        ("db:3307", "repl", true)
    );
    assert_eq!(
        (s.conn.timeout(), s.heartbeat(), s.server_id),
        (Duration::from_secs(30), Duration::from_secs(5), 4101)
    );
    assert_eq!(s.tables, ["shop.*", "crm.users"]);
    assert_eq!(s.exclude, ["shop.tmp_*"]);
    assert_eq!(s.keys["shop.log"], ["id", "at"]);
    assert_eq!(
        (s.snapshot(), s.batch_size(), s.chunk_rows()),
        ("never", 10, 500)
    );
    let d = load(
        r#"[{"name": "a", "source": {"module": "mysql", "params": {"username": "u", "server_id": 1, "snapshot": "never"}},
		"sinks": [{"name": "m", "sink": {"module": "memory"}}]}]"#,
    )
    .unwrap();
    let Source::Mysql(s) = &d.sync.as_ref().unwrap().pipelines[0].source else {
        panic!()
    };
    assert_eq!(
        (s.conn.address(), s.conn.timeout(), s.heartbeat()),
        (
            DEFAULT_MYSQL_ADDRESS,
            DEFAULT_MYSQL_TIMEOUT,
            DEFAULT_MYSQL_HEARTBEAT
        )
    );
    assert_eq!(
        (s.batch_size(), s.chunk_rows()),
        (DEFAULT_MYSQL_BATCH_SIZE, DEFAULT_MYSQL_CHUNK_ROWS)
    );
    // The snapshot (I182): initial when left out, always, never.
    for (params, want) in [
        (r#"{"username": "u", "server_id": 1}"#, "initial"),
        (
            r#"{"username": "u", "server_id": 1, "snapshot": "always", "batch_size": 100000}"#,
            "always",
        ),
    ] {
        let d = load(&format!(
            r#"[{{"name": "a", "source": {{"module": "mysql", "params": {params}}}, "sinks": [{SINK}]}}]"#
        ))
        .unwrap();
        let Source::Mysql(s) = &d.sync.as_ref().unwrap().pipelines[0].source else {
            panic!()
        };
        assert_eq!(s.snapshot(), want);
    }
    let ok = r#""username": "u", "server_id": 1, "snapshot": "never""#;
    for (params, want) in [
        (
            r#"{"server_id": 1, "snapshot": "never"}"#.to_owned(),
            "username is required",
        ),
        (
            r#"{"username": "u", "snapshot": "never"}"#.to_owned(),
            "server_id is required",
        ),
        (
            r#"{"username": "u", "server_id": 0, "snapshot": "never"}"#.to_owned(),
            "server_id may not be 0",
        ),
        (
            r#"{"username": "u", "server_id": 4294967296, "snapshot": "never"}"#.to_owned(),
            "server_id",
        ),
        (
            format!(r#"{{{ok}, "tables": ["nodot"]}}"#),
            "is not a db.table glob",
        ),
        (
            format!(r#"{{{ok}, "exclude": ["a.[b"]}}"#),
            "is not a db.table glob",
        ),
        (
            format!(r#"{{{ok}, "tables": ["a.b.c"]}}"#),
            "is not a db.table glob",
        ),
        (
            format!(r#"{{{ok}, "keys": {{"t": ["a"]}}}}"#),
            "a key is a db.table and its columns",
        ),
        (
            format!(r#"{{{ok}, "keys": {{"a.t": []}}}}"#),
            "a key is a db.table and its columns",
        ),
        (
            format!(r#"{{{ok}, "heartbeat": "2m"}}"#),
            "is not below timeout",
        ),
        (
            format!(r#"{{{ok}, "heartbeat": "5s", "timeout": "5s"}}"#),
            "is not below timeout",
        ),
        (format!(r#"{{{ok}, "ca_file": "/c"}}"#), "ca_file needs tls"),
        (
            format!(r#"{{{ok}, "server_name": "x"}}"#),
            "server_name needs tls",
        ),
        (format!(r#"{{{ok}, "tls_rsa": true}}"#), "tls_rsa needs tls"),
        (
            format!(r#"{{{ok}, "tls": true, "tls_rsa": true}}"#),
            "RSA key exchange is not offered",
        ),
        (
            format!(r#"{{{ok}, "tls": true, "cert_file": "/c"}}"#),
            "cert_file and key_file go together",
        ),
        (
            format!(r#"{{{ok}, "password_env": "1x"}}"#),
            "is not an environment variable's name",
        ),
        (format!(r#"{{{ok}, "batch_size": 100001}}"#), "batch_size"),
        (format!(r#"{{{ok}, "database": "d"}}"#), "database"),
        (
            r#"{"username": "u", "server_id": 1, "snapshot": "sometimes"}"#.to_owned(),
            "is not one of initial, always, never",
        ),
    ] {
        let e = load(&format!(
            r#"[{{"name": "a", "source": {{"module": "mysql", "params": {params}}}, "sinks": [{SINK}]}}]"#
        ))
        .unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
}

/// The sink `postgres` (I187, fit's I180): the connection's params, `database` optional, and the
/// sink's own, with fit's defaults and checks.
#[test]
fn postgres_sink() {
    let c = load(
        r#"[{"name": "a", "source": {"module": "generate"},
		"sinks": [{"name": "pg", "sink": {"module": "postgres", "params": {"user": "u", "address": "db:5433",
		  "sslmode": "disable", "timeout": "5s", "table": "shop.{$namespace}", "key_columns": ["a", "b"],
		  "checkpoint": "sink", "checkpoint_table": "ops.ck", "copy": "always", "copy_min_rows": 7,
		  "max_statement_rows": 9}}}]}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let SinkModule::Postgres(k) = &p.sinks[0].sink else {
        panic!("{:?}", p.sinks[0].sink)
    };
    assert_eq!(p.sinks[0].sink.name(), "postgres");
    assert_eq!(
        (k.conn.address(), k.conn.sslmode(), k.conn.database.as_str()),
        ("db:5433", "disable", "")
    );
    assert_eq!(
        (k.timeout(), k.table(), k.key_columns.as_slice()),
        (
            Duration::from_secs(5),
            "shop.{$namespace}",
            &["a".to_owned(), "b".to_owned()][..]
        )
    );
    // checkpoint sink implies transactions source.
    assert!(k.checkpoint_in_sink() && k.source_transactions());
    assert_eq!(
        (k.checkpoint_table(), k.max_statement_rows()),
        ("ops.ck", 9)
    );
    assert!(k.copies(1));
    let d = PostgresSink::default();
    assert_eq!(
        (
            d.timeout(),
            d.table(),
            d.checkpoint_table(),
            d.max_statement_rows()
        ),
        (
            DEFAULT_POSTGRES_SINK_TIMEOUT,
            DEFAULT_POSTGRES_TABLE,
            DEFAULT_POSTGRES_CHECKPOINT_TABLE,
            DEFAULT_POSTGRES_MAX_STATEMENT_ROWS
        )
    );
    assert!(!d.source_transactions() && !d.copies(99) && d.copies(100));
    for (params, want) in [
        (r#"{}"#, "user"),
        (r#"{"user": "u", "table": "{table}"}"#, "brace"),
        (r#"{"user": "u", "key_columns": ["a", "a"]}"#, "named twice"),
        (r#"{"user": "u", "key_columns": [""]}"#, "without a name"),
        (
            r#"{"user": "u", "checkpoint": "sink", "transactions": "batch"}"#,
            "batch cannot go with checkpoint sink",
        ),
        (r#"{"user": "u", "transactions": "tx"}"#, "is not one of"),
        (r#"{"user": "u", "copy": "x"}"#, "is not one of"),
        (
            r#"{"user": "u", "max_statement_rows": 65536}"#,
            "max_statement_rows",
        ),
        (
            r#"{"user": "u", "checkpoint_table": ".a"}"#,
            "not a table's name",
        ),
        (r#"{"user": "u", "address": "a:b"}"#, "not a host and port"),
        (r#"{"user": "u", "replication": true}"#, "replication"),
    ] {
        let e = load(&format!(
            r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{{"name": "pg", "sink": {{"module": "postgres", "params": {params}}}}}]}}]"#
        ))
        .unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
}

/// The source and sink `pulsar` (I204, fit's I213): the shared connection params, and each
/// side's own, with fit's defaults and checks.
#[test]
fn pulsar_modules() {
    let c = load(
        r#"[{"name": "a",
		"source": {"module": "pulsar", "params": {"url": "pulsar+ssl://b1,b2:6651", "ca_file": "/ca.pem",
		  "cert_file": "/c.pem", "key_file": "/k.pem", "server_name": "pulsar.test", "token_env": "PULSAR_TOKEN",
		  "timeout": "5s", "topics": ["a", "t/n/b", "non-persistent://t/n/c"], "mode": "subscription",
		  "subscription": "sub", "subscription_type": "failover", "start": "latest", "codec": {"module": "json"},
		  "namespace": "ns", "metadata_field": "_meta", "tombstones": "skip", "receiver_queue": 50}},
		"sinks": [{"name": "m", "sink": {"module": "pulsar", "params": {"url": "pulsar://b", "topic": "x-{namespace}",
		  "codec": {"module": "json"}, "deletes": "encode", "producer_name": "me", "compression": "zstd",
		  "max_batch_bytes": 10, "max_batch_messages": 2, "dedup": "off"}}}]}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::Pulsar(s) = &p.source else {
        panic!("{:?}", p.source)
    };
    assert_eq!(p.source.name(), "pulsar");
    assert_eq!(s.conn.url, "pulsar+ssl://b1,b2:6651");
    assert!(s.conn.tls());
    assert_eq!(
        (
            s.conn.ca_file.as_str(),
            s.conn.cert_file.as_str(),
            s.conn.key_file.as_str(),
            s.conn.server_name.as_str(),
            s.conn.token_env.as_str()
        ),
        ("/ca.pem", "/c.pem", "/k.pem", "pulsar.test", "PULSAR_TOKEN")
    );
    assert_eq!(s.conn.timeout(), Duration::from_secs(5));
    assert_eq!(s.topics, ["a", "t/n/b", "non-persistent://t/n/c"]);
    assert!(s.mode_subscription && s.failover && s.start_latest && s.tombstones_skip);
    assert_eq!(
        (
            s.subscription.as_str(),
            s.namespace.as_str(),
            s.metadata_field.as_str()
        ),
        ("sub", "ns", "_meta")
    );
    assert!(matches!(s.codec, Some(Codec::Json(_))));
    assert_eq!(s.receiver_queue(), 50);
    let SinkModule::Pulsar(k) = &p.sinks[0].sink else {
        panic!("{:?}", p.sinks[0].sink)
    };
    assert_eq!(p.sinks[0].sink.name(), "pulsar");
    assert_eq!(
        (k.topic.as_str(), k.producer_name(), k.compression.as_str()),
        ("x-{namespace}", "me", "zstd")
    );
    assert!(k.deletes_encode && k.dedup_off);
    assert_eq!((k.max_batch_bytes(), k.max_batch_messages()), (10, 2));
    // Defaults.
    let c = load(r#"[{"name": "a", "source": {"module": "pulsar", "params": {"url": "pulsar://b", "topics": ["t"]}}, "sinks": [{"name": "m", "sink": {"module": "pulsar", "params": {"url": "pulsar://b"}}}]}]"#).unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::Pulsar(s) = &p.source else {
        panic!()
    };
    assert!(!s.mode_subscription && !s.failover && !s.start_latest && !s.tombstones_skip);
    assert!(!s.conn.tls());
    assert_eq!(s.conn.timeout(), DEFAULT_PULSAR_TIMEOUT);
    assert_eq!(s.receiver_queue(), DEFAULT_PULSAR_RECEIVER_QUEUE);
    let SinkModule::Pulsar(k) = &p.sinks[0].sink else {
        panic!()
    };
    assert_eq!(k.producer_name(), DEFAULT_PULSAR_PRODUCER_NAME);
    assert_eq!(
        (k.max_batch_bytes(), k.max_batch_messages()),
        (
            DEFAULT_PULSAR_MAX_BATCH_BYTES,
            DEFAULT_PULSAR_MAX_BATCH_MESSAGES
        )
    );
    assert!(k.topic.is_empty() && k.compression.is_empty() && !k.dedup_off && !k.deletes_encode);
    // What is refused (fit's TestProvision).
    for (params, want) in [
        (
            r#"{"url": "http://x", "topics": ["a"]}"#,
            "is not a pulsar://",
        ),
        (
            r#"{"url": "pulsar://", "topics": ["a"]}"#,
            "is not a pulsar://",
        ),
        (
            r#"{"url": "pulsar://u@a", "topics": ["a"]}"#,
            "is not a pulsar://",
        ),
        (r#"{"topics": ["a"]}"#, "url"),
        (r#"{"url": "pulsar://b", "topics": []}"#, "no topics"),
        (r#"{"url": "pulsar://b"}"#, "topics"),
        (
            r#"{"url": "pulsar://b", "topics": ["a", "a"]}"#,
            "named twice",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a", "public/default/a"]}"#,
            "named twice",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["bad topic"]}"#,
            "is not a topic's name",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a/b"]}"#,
            "is not a topic's name",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["http://a/b/c"]}"#,
            "is not a topic's name",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "token_env": "1bad"}"#,
            "is not an environment variable's name",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "ca_file": "/ca"}"#,
            "ca_file needs a pulsar+ssl:// url",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "server_name": "n"}"#,
            "server_name needs a pulsar+ssl:// url",
        ),
        (
            r#"{"url": "pulsar+ssl://b", "topics": ["a"], "cert_file": "/c"}"#,
            "cert_file and key_file go together",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "mode": "subscription"}"#,
            "mode subscription needs subscription",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "subscription": "s"}"#,
            "need mode subscription",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "subscription_type": "failover"}"#,
            "need mode subscription",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "mode": "x"}"#,
            "is not one of reader, subscription",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "mode": "subscription", "subscription": "s", "subscription_type": "shared"}"#,
            "is not one of exclusive, failover",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "start": "middle"}"#,
            "is not one of earliest, latest",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "tombstones": "keep"}"#,
            "is not one of delete, skip",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "receiver_queue": 100001}"#,
            "receiver_queue",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "receiver_queue": -1}"#,
            "receiver_queue",
        ),
        (
            r#"{"url": "pulsar://b", "topics": ["a"], "nope": 1}"#,
            "nope",
        ),
    ] {
        let e = load(&format!(r#"[{{"name": "a", "source": {{"module": "pulsar", "params": {params}}}, "sinks": [{SINK}]}}]"#)).unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
    for (params, want) in [
        (
            r#"{"url": "pulsar://b", "topic": "{other}"}"#,
            "something other than {namespace}",
        ),
        (
            r#"{"url": "pulsar://b", "topic": "bad topic"}"#,
            "is not a topic's name",
        ),
        (
            r#"{"url": "pulsar://b", "compression": "brotli"}"#,
            "is not one of none, lz4, zlib, zstd, snappy",
        ),
        (
            r#"{"url": "pulsar://b", "producer_name": "a b"}"#,
            "has a character other than",
        ),
        (
            r#"{"url": "pulsar://b", "producer_name": "a%20b"}"#,
            "has a character other than",
        ),
        (
            r#"{"url": "pulsar://b", "deletes": "drop"}"#,
            "is not one of tombstone, encode",
        ),
        (
            r#"{"url": "pulsar://b", "dedup": "on"}"#,
            "is not one of read_back, off",
        ),
        (
            r#"{"url": "pulsar://b", "max_batch_bytes": -1}"#,
            "max_batch_bytes",
        ),
        (r#"{"url": "pulsar://b", "topics": ["a"]}"#, "topics"),
    ] {
        let e = load(&format!(r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{{"name": "m", "sink": {{"module": "pulsar", "params": {params}}}}}]}}]"#)).unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
    // Names in full.
    assert_eq!(
        pulsar_full_topic("a").unwrap(),
        "persistent://public/default/a"
    );
    assert_eq!(
        pulsar_full_topic("non-persistent://x/y/c").unwrap(),
        "non-persistent://x/y/c"
    );
    assert!(pulsar_full_topic(&"a".repeat(256)).is_err());
    assert!(pulsar_full_topic("ÿ").is_err());
    assert!(valid_pulsar_name("a%20b", true) && !valid_pulsar_name("a%20b", false));
}

/// The source and the sink `mqtt` (I205): their params as fit's `TestProvision`,
/// `TestSinkProvision` and `TestWillAndAuthParams` read them, the defaults, and the checks fit
/// makes without the environment or the TLS files.
#[test]
fn mqtt_modules() {
    let c = load(
        r#"[{"name": "a",
		"source": {"module": "mqtt", "params": {"servers": ["b:1883"], "client_id": "c", "topics": ["a/#", "$share/g/x/+"],
		  "version": "3.1.1", "username": "u", "password_env": "MQTT_PW", "tls": true, "ca_file": "/ca.pem",
		  "cert_file": "/c.pem", "key_file": "/k.pem", "server_name": "k", "timeout": "5s", "keep_alive": "10s", "qos": 0,
		  "session_expiry": "1h", "receive_maximum": 10, "max_packet_size": 1000, "codec": {"module": "json"},
		  "namespace": "ns", "idle": "2s"}},
		"sinks": [{"name": "m", "sink": {"module": "mqtt", "params": {"servers": ["b:1"], "topic": "x/{namespace}/{key}",
		  "qos": 2, "retain": true, "message_expiry": "90s", "content_type": "c", "user_properties": {"b": "2", "a": "1"},
		  "max_inflight": 5, "auth_method": "SCRAM-SHA-512", "username": "u", "password_env": "MQTT_PW",
		  "will": {"topic": "fit/gone", "payload": "bye", "qos": 1, "retain": true, "delay": "1500ms",
		    "message_expiry": "1m", "content_type": "text/plain", "user_properties": {"k": "v"}}}}}]}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::Mqtt(s) = &p.source else {
        panic!("{:?}", p.source)
    };
    assert_eq!(p.source.name(), "mqtt");
    assert_eq!(s.topics, ["a/#", "$share/g/x/+"]);
    assert!(s.conn.v311 && s.conn.tls);
    assert_eq!(
        (
            s.conn.timeout(),
            s.conn.keep_alive(),
            s.conn.max_packet_size()
        ),
        (Duration::from_secs(5), Duration::from_secs(10), 1000)
    );
    assert_eq!(
        (s.qos(), s.session_expiry(), s.receive_maximum(), s.idle()),
        (0, Duration::from_secs(3600), 10, Duration::from_secs(2))
    );
    assert!(s.codec.is_some());
    let SinkModule::Mqtt(k) = &p.sinks[0].sink else {
        panic!("{:?}", p.sinks[0].sink)
    };
    assert_eq!(p.sinks[0].sink.name(), "mqtt");
    assert_eq!(
        (k.topic(), k.qos(), k.max_inflight()),
        ("x/{namespace}/{key}", 2, 5)
    );
    assert!(k.retain && k.codec.is_none());
    assert_eq!(k.user_properties.keys().collect::<Vec<_>>(), ["a", "b"]);
    let w = k.conn.will.as_ref().unwrap();
    assert_eq!(
        (
            w.topic.as_str(),
            w.payload.as_str(),
            w.qos,
            w.retain,
            w.delay
        ),
        ("fit/gone", "bye", 1, true, Duration::from_millis(1500))
    );
    assert_eq!(k.conn.auth_method, "SCRAM-SHA-512");

    // The defaults.
    let c = load(
        r#"[{"name": "a", "source": {"module": "mqtt", "params": {"servers": ["b:1883"], "client_id": "c", "topics": ["a"]}},
		"sinks": [{"name": "m", "sink": {"module": "mqtt", "params": {"servers": ["b:1"]}}}]}]"#,
    )
    .unwrap();
    let p = &c.sync.as_ref().unwrap().pipelines[0];
    let Source::Mqtt(s) = &p.source else { panic!() };
    assert!(!s.conn.v311 && !s.conn.tls);
    assert_eq!(
        (
            s.conn.timeout(),
            s.conn.keep_alive(),
            s.conn.max_packet_size()
        ),
        (
            DEFAULT_MQTT_TIMEOUT,
            DEFAULT_MQTT_KEEP_ALIVE,
            DEFAULT_MQTT_MAX_PACKET_SIZE
        )
    );
    assert_eq!(
        (s.qos(), s.session_expiry(), s.receive_maximum(), s.idle()),
        (
            1,
            DEFAULT_MQTT_SESSION_EXPIRY,
            DEFAULT_MQTT_RECEIVE_MAXIMUM,
            DEFAULT_MQTT_IDLE
        )
    );
    let SinkModule::Mqtt(k) = &p.sinks[0].sink else {
        panic!()
    };
    assert_eq!(
        (
            k.topic(),
            k.qos(),
            k.max_inflight(),
            k.conn.client_id.as_str()
        ),
        (DEFAULT_MQTT_TOPIC, 1, DEFAULT_MQTT_MAX_INFLIGHT, "")
    );
    // A version 5 password without a user name.
    load(
        r#"[{"name": "a", "source": {"module": "mqtt", "params": {"servers": ["b:1883"], "client_id": "c", "topics": ["a"], "password_env": "P"}},
		"sinks": [{"name": "m", "sink": {"module": "memory"}}]}]"#,
    )
    .unwrap();

    let base0 = r#""servers": ["b:1883"], "client_id": "c""#;
    let base = r#""servers": ["b:1883"], "client_id": "c", "topics": ["a/#"]"#;
    for (params, want) in [
        (
            r#""servers": ["nohost"], "client_id": "c", "topics": ["a"]"#,
            "not a host and port",
        ),
        (
            r#""servers": [], "client_id": "c", "topics": ["a"]"#,
            "no servers",
        ),
        (
            r#""servers": ["b:1"], "client_id": "", "topics": ["a"]"#,
            "no client ID",
        ),
        (r#""servers": ["b:1"], "topics": ["a"]"#, "client_id"),
        (
            r#""servers": ["b:1"], "client_id": "c", "topics": []"#,
            "no topics",
        ),
        (&format!(r#"{base0}, "topics": ["a", "a"]"#), "named twice"),
        (
            &format!(r#"{base0}, "topics": ["a/#/b"]"#),
            "not a topic filter",
        ),
        (&format!(r#"{base}, "keep_alive": "70000s""#), "past 65535s"),
        (
            &format!(r#"{base}, "password_env": "1bad""#),
            "environment variable",
        ),
        (
            &format!(r#"{base}, "password_env": "P", "version": "3.1.1""#),
            "only with a username",
        ),
        (
            &format!(r#"{base}, "version": "4""#),
            "is not one of 3.1.1, 5",
        ),
        (&format!(r#"{base}, "ca_file": "/c""#), "ca_file needs tls"),
        (
            &format!(r#"{base}, "tls": true, "cert_file": "/c""#),
            "go together",
        ),
        (&format!(r#"{base}, "qos": 3"#), "qos"),
        (
            &format!(r#"{base}, "receive_maximum": 65536"#),
            "receive_maximum",
        ),
        (
            &format!(r#"{base}, "max_packet_size": 268435456"#),
            "max_packet_size",
        ),
        (
            &format!(r#"{base}, "will": {{"topic": "a/+"}}"#),
            "wildcard",
        ),
        (&format!(r#"{base}, "will": {{}}"#), "topic"),
        (
            &format!(
                r#"{base}, "will": {{"topic": "a", "payload": "{}"}}"#,
                "x".repeat(70000)
            ),
            "past 65535",
        ),
        (
            &format!(r#"{base}, "will": {{"topic": "a", "qos": 3}}"#),
            "qos",
        ),
        (
            &format!(r#"{base}, "version": "3.1.1", "will": {{"topic": "a", "delay": "1s"}}"#),
            "delay needs version 5",
        ),
        (
            &format!(
                r#"{base}, "version": "3.1.1", "will": {{"topic": "a", "message_expiry": "1s"}}"#
            ),
            "message_expiry needs version 5",
        ),
        (
            &format!(
                r#"{base}, "version": "3.1.1", "will": {{"topic": "a", "content_type": "c"}}"#
            ),
            "content_type needs version 5",
        ),
        (
            &format!(
                r#"{base}, "version": "3.1.1", "will": {{"topic": "a", "user_properties": {{"k": "v"}}}}"#
            ),
            "user_properties needs version 5",
        ),
        (
            &format!(r#"{base}, "auth_method": "SCRAM-MD5", "username": "u", "password_env": "P""#),
            "is not one of SCRAM-SHA-1",
        ),
        (
            &format!(r#"{base}, "auth_method": "SCRAM-SHA-256", "username": "u""#),
            "needs a username and password_env",
        ),
        (
            &format!(r#"{base}, "auth_method": "SCRAM-SHA-256", "password_env": "P""#),
            "needs a username and password_env",
        ),
        (
            &format!(
                r#"{base}, "auth_method": "SCRAM-SHA-256", "username": "u", "password_env": "P", "version": "3.1.1""#
            ),
            "needs version 5",
        ),
        (&format!(r#"{base}, "nope": 1"#), "nope"),
    ] {
        let e = load(&format!(
            r#"[{{"name": "a", "source": {{"module": "mqtt", "params": {{{params}}}}}, "sinks": [{SINK}]}}]"#
        ))
        .unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
    for (params, want) in [
        (r#""topic": "{other}""#, "not a topic name"),
        (r#""topic": "a/+""#, "not a topic name"),
        (r#""topic": "{namespace}/#""#, "not a topic name"),
        (
            r#""version": "3.1.1", "message_expiry": "1m""#,
            "message_expiry needs version 5",
        ),
        (
            r#""version": "3.1.1", "content_type": "x""#,
            "content_type needs version 5",
        ),
        (
            r#""version": "3.1.1", "user_properties": {"a": "b"}"#,
            "user_properties needs version 5",
        ),
        (r#""max_inflight": 65536"#, "max_inflight"),
        (r#""qos": -1"#, "qos"),
        (
            r#""auth_method": "SCRAM-SHA-1""#,
            "needs a username and password_env",
        ),
    ] {
        let e = load(&format!(
            r#"[{{"name": "a", "source": {{"module": "generate"}}, "sinks": [{{"name": "q", "sink": {{"module": "mqtt", "params": {{"servers": ["b:1"], {params}}}}}}}]}}]"#
        ))
        .unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
    // An empty topic is the default's.
    load(
        r#"[{"name": "a", "source": {"module": "generate"}, "sinks": [{"name": "q", "sink": {"module": "mqtt", "params": {"servers": ["b:1"], "topic": ""}}}]}]"#,
    )
    .unwrap();
}

/// The source `tidb`'s params (I192b, fit's `sync/tidb` `TestErrors`' config cases) and the
/// change codecs' (fit's `canal_json` and `ticdc_simple` `time_zone`).
#[test]
fn tidb_source() {
    const K: &str = r#""kafka": {"brokers": ["b:9092"], "topics": ["cdc"]}"#;
    let tidb = |params: &str| {
        load(&format!(
            r#"[{{"name": "a", "source": {{"module": "tidb", "params": {{{params}}}}}, "sinks": [{SINK}]}}]"#
        ))
    };
    let c = tidb(&format!(
        r#""tables": ["d.t", "a.b.c"], "page_rows": 7, "protocol": "simple", "time_zone": "Asia/Shanghai",
        "address": "tidb:4000", "password_env": "TIDB_PW", "timeout": "5s", {K}"#
    ))
    .unwrap();
    let Source::Tidb(s) = &c.sync.as_ref().unwrap().pipelines[0].source else {
        panic!()
    };
    assert_eq!(s.tables, ["d.t", "a.b.c"]);
    assert_eq!(
        (s.page_rows(), s.simple(), s.snapshot()),
        (7, true, "initial")
    );
    assert_eq!(s.time_zone, "Asia/Shanghai");
    assert_eq!(s.conn().address, "tidb:4000");
    assert_eq!(s.conn().username, DEFAULT_TIDB_USERNAME);
    assert_eq!(s.timeout(), Duration::from_secs(5));
    assert_eq!(s.kafka.topics, ["cdc"]);
    let c = tidb(&format!(r#""snapshot": "never", {K}"#)).unwrap();
    let Source::Tidb(s) = &c.sync.as_ref().unwrap().pipelines[0].source else {
        panic!()
    };
    assert_eq!(
        (
            s.conn().address.as_str(),
            s.page_rows(),
            s.simple(),
            s.timeout()
        ),
        (
            DEFAULT_TIDB_ADDRESS,
            DEFAULT_TIDB_PAGE_ROWS,
            false,
            DEFAULT_MYSQL_TIMEOUT
        )
    );
    for (params, want) in [
        (format!(r#""tables": ["nodot"], {K}"#), "is not db.table"),
        (format!(r#""tables": [".t"], {K}"#), "is not db.table"),
        (format!(r#""tables": ["d.t", "d.t"], {K}"#), "named twice"),
        (format!(r#""snapshot": "initial", {K}"#), "snapshot initial needs tables"),
        (K.to_owned(), "snapshot initial needs tables"),
        (format!(r#""snapshot": "always", "tables": ["d.t"], {K}"#), "is not one of initial, never"),
        (format!(r#""protocol": "avro", "tables": ["d.t"], {K}"#), "is not one of canal-json, simple"),
        (format!(r#""page_rows": 100001, "tables": ["d.t"], {K}"#), "page_rows"),
        (format!(r#""time_zone": "/etc/x", "tables": ["d.t"], {K}"#), "is not a time zone"),
        (r#""tables": ["d.t"]"#.to_owned(), "kafka: missing required field"),
        (
            r#""tables": ["d.t"], "kafka": {"brokers": ["b:1"], "topics": ["c"], "codec": {"module": "raw"}}"#.to_owned(),
            "codec is protocol's to pick",
        ),
        (r#""tables": ["d.t"], "kafka": {"brokers": ["b:1"]}"#.to_owned(), "topics"),
        (format!(r#""tables": ["d.t"], "tls_rsa": true, {K}"#), "tls_rsa: unknown field"),
        (format!(r#""tables": ["d.t"], "ca_file": "x", {K}"#), "ca_file needs tls"),
        (format!(r#""tables": ["d.t"], "password_env": "1x", {K}"#), "environment variable"),
    ] {
        let e = tidb(&params).unwrap_err();
        assert!(e.contains(want), "{params}: {e}");
    }
    for codec in ["canal_json", "ticdc_simple"] {
        let c = load(&format!(
            r#"[{{"name": "a", "source": {{"module": "kafka", "params": {{"brokers": ["b:1"], "topics": ["t"],
            "codec": {{"module": "{codec}", "params": {{"time_zone": "Local"}}}}}}}}, "sinks": [{SINK}]}}]"#
        ))
        .unwrap();
        let Source::Kafka(k) = &c.sync.as_ref().unwrap().pipelines[0].source else {
            panic!()
        };
        let want = ZoneCodec {
            time_zone: "Local".into(),
        };
        match (codec, k.codec.as_ref().unwrap()) {
            ("canal_json", Codec::CanalJson(z)) | ("ticdc_simple", Codec::TicdcSimple(z)) => {
                assert_eq!(z, &want);
            }
            other => panic!("{other:?}"),
        }
        let e = load(&format!(
            r#"[{{"name": "a", "source": {{"module": "kafka", "params": {{"brokers": ["b:1"], "topics": ["t"],
            "codec": {{"module": "{codec}", "params": {{"zone": "UTC"}}}}}}}}, "sinks": [{SINK}]}}]"#
        ))
        .unwrap_err();
        assert!(e.contains("zone: unknown field"), "{e}");
    }
}
