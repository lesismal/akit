//! fit's `config/sync_test.go`, ported (I170). `job` is fit's I167, refused here as not
//! supported yet.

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
        // fit's I167 and its connectors akit has not yet: not supported yet.
        (
            format!(
                r#"[{{"name": "a", "mode": "once", "job": {{}}, "source": {{"module": "g"}}, "sinks": [{SINK}]}}]"#
            ),
            "sync.pipelines[0].job: not supported yet",
        ),
        (
            format!(r#"[{{"name": "a", "source": {{"module": "mysql"}}, "sinks": [{SINK}]}}]"#),
            r#"sync.pipelines[0].source.module: not supported yet: the "mysql" source"#,
        ),
        (
            r#"[{"name": "a", "source": {"module": "g"}, "sinks": [{"name": "m", "sink": {"module": "kafka"}}]}]"#.into(),
            r#"sync.pipelines[0].sinks[0].sink.module: not supported yet: the "kafka" sink"#,
        ),
        (
            format!(
                r#"[{{"name": "a", "source": {{"module": "g"}}, "transforms": [{{"module": "embed"}}], "sinks": [{SINK}]}}]"#
            ),
            r#"sync.pipelines[0].transforms[0].module: not supported yet: the "embed" transform"#,
        ),
        (
            format!(
                r#"[{{"name": "a", "source": {{"module": "generate", "params": {{"chunk_records": 5}}}}, "sinks": [{SINK}]}}]"#
            ),
            r#"sync.pipelines[0].source.params.chunk_records: not supported yet: the "generate" source's chunk_records"#,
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
