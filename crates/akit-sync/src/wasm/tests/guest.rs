//! fit's `plugin/wasm/sync_test.go`, ported: fit's test plugin as a transform, a codec, a
//! source and a sink, in pipelines too, in both forms.

use std::sync::Arc;
use std::time::Duration;

use akit_config::sync as conf;

use super::support::{
    PagedApi, TempDir, each_form, guest, ids, js, key_id, mem_sink, mem_store, params, records,
    run_job_again, run_once, sync_config,
};
use crate::wasm::host::{Target, allowed};
use crate::wasm::pool::OFFER;
use crate::wasm::{WasmCodec, WasmSink, WasmSource, WasmTransform};
use crate::{BatchTransform, Codec, Record, Transform};

fn transform(c: &str, f: impl FnOnce(&mut conf::WasmTransform)) -> WasmTransform {
    let mut t = conf::WasmTransform {
        path: guest(),
        config: c.to_owned(),
        ..conf::WasmTransform::default()
    };
    f(&mut t);
    WasmTransform::new(&t).unwrap()
}

/// Runs `in` through `t`: what it emitted, as (index, record), and what it failed.
fn apply(
    t: &mut WasmTransform,
    input: &[Arc<Record>],
) -> (Vec<(usize, Arc<Record>)>, Vec<(usize, String)>) {
    let mut out = Vec::new();
    let mut fails = Vec::new();
    t.apply_batch(input, &mut |i, o| out.push((i, o)), &mut |i, e| {
        fails.push((i, e));
    })
    .unwrap();
    (out, fails)
}

/// fit's `TestSyncTransform`: a transform plugin drops, changes and splits records, in order,
/// whether a batch is one call or several on several instances; every part and value crosses
/// unchanged both ways; a record the plugin refuses fails alone.
#[test]
fn sync_transform() {
    each_form(|form| {
        for (batch, instances) in [(0, 0), (3, 3)] {
            let mut t = transform(r#"{"mode":"transform","fail":-1}"#, |t| {
                t.batch_records = batch;
                t.instances = instances;
            });
            assert_eq!(t.form(), OFFER.with(std::cell::Cell::get), "{form}");
            let input = records(0, 12);
            let (out, fails) = apply(&mut t, &input);
            assert!(fails.is_empty(), "{form}: {fails:?}");
            let got: Vec<String> = out
                .iter()
                .map(|(i, o)| {
                    assert_eq!(key_id(o), key_id(&input[*i]), "emitted as another's");
                    let seen = o.after.get("seen").is_some_and(crate::Value::as_bool);
                    format!("{}:{}:{seen}", key_id(o), o.namespace)
                })
                .collect();
            // An id%5 of 0 drops the record, 1 splits it, and the rest change its row (6, a
            // delete, is split: it has no row after).
            let want = "1:shop.orders:false 1:shop.orders.copy:false 2:shop.orders:true 3:shop.orders:true 4:shop.orders:true \
                6:shop.orders:false 6:shop.orders.copy:false 7:shop.orders:true 8:shop.orders:true 9:shop.orders:true \
                11:shop.orders:false 11:shop.orders.copy:false";
            assert_eq!(got.join(" "), want, "{form}, {batch} {instances}");
            assert_eq!(
                js(&input[2]),
                js(&crate::testconn::generate_record("shop.orders", 2, 0, 1)),
                "the source's record changed"
            );
        }
        // Every part and value type crosses unchanged, both ways.
        let mut t = transform(r#"{"mode":"route","fail":-1}"#, |_| {});
        let mut input: Vec<Record> = records(0, 14).iter().map(|r| (**r).clone()).collect();
        input[3].tx = crate::Tx {
            id: "tx \"7\"\n".into(),
            first: true,
            last: false,
        };
        input[4].namespace = "shop.ördérs\t\u{1}".into();
        let input: Vec<Arc<Record>> = input.into_iter().map(Arc::new).collect();
        let (out, fails) = apply(&mut t, &input);
        assert!(fails.is_empty(), "{form}: {fails:?}");
        assert_eq!(out.len(), 14);
        for (i, o) in out {
            let mut want = js(&input[i]);
            if input[i].namespace == "shop.orders" {
                want = want.replacen(r#""namespace":"shop.orders""#, r#""namespace":"orders""#, 1);
            }
            assert_eq!(js(&o), want, "{form}");
        }
        // A record the plugin refuses fails alone; apply takes one record.
        let mut t = transform(r#"{"mode":"refuse","fail":3}"#, |_| {});
        let (out, fails) = apply(&mut t, &records(2, 5));
        assert_eq!(out.len(), 2, "{form}");
        assert_eq!(fails.len(), 1);
        assert_eq!(fails[0].0, 1);
        assert!(fails[0].1.contains("record 3 refused"), "{}", fails[0].1);
        let e = t.apply(records(3, 4).remove(0), &mut |_| {}).unwrap_err();
        assert!(e.contains("refused"), "{e}");
    });
}

/// fit's `TestSyncTransformFailures`: a call that runs past its timeout, asks for more memory
/// than it may have, traps or reaches for HTTP fails each record of its batch, and the instance
/// it stopped is made again.
#[test]
fn sync_transform_failures() {
    each_form(|form| {
        for (mode, want) in [
            ("loop", "past its timeout"),
            ("grow", ""),
            ("trap", ""),
            ("http", "may make HTTP requests"),
        ] {
            let mut t = transform(&format!(r#"{{"mode":{mode:?},"fail":4}}"#), |t| {
                t.instances = 1;
                t.timeout = Duration::from_millis(200);
                t.max_memory_bytes = 64 << 20;
            });
            let (out, fails) = apply(&mut t, &records(2, 6));
            assert_eq!(fails.len(), 4, "{form} {mode}: {fails:?}");
            assert!(out.is_empty(), "{form} {mode}");
            for (_, e) in &fails {
                assert!(e.contains(want), "{form} {mode}: {e}");
            }
            let (out, fails) = apply(&mut t, &records(5, 8));
            assert!(fails.is_empty(), "{form} {mode}, again: {fails:?}");
            assert_eq!(out.len(), 3, "{form} {mode}, again");
        }
    });
}

/// fit's `TestSyncLoadErrors` and `TestSyncConnectorLoadErrors`: a plugin that is not there,
/// or exports nothing of what the module calls, is not loaded.
#[test]
fn sync_load_errors() {
    let e = WasmTransform::new(&conf::WasmTransform {
        path: "nope.wasm".into(),
        ..conf::WasmTransform::default()
    })
    .unwrap_err();
    assert!(e.contains("nope.wasm"), "{e}");
    let dir = TempDir::new();
    // Exports no sync call.
    let bare = dir.file(
        "bare.wasm",
        &akit_plugin::encode::Module {
            pages: 1,
            ..akit_plugin::encode::Module::default()
        }
        .encode(),
    );
    let e = WasmSink::new(
        &conf::WasmSink {
            path: bare.clone(),
            ..conf::WasmSink::default()
        },
        None,
    )
    .unwrap_err();
    assert!(e.contains("does not export akit_sync_write"), "{e}");
    let e = WasmCodec::new(&conf::WasmCodec {
        path: bare,
        ..conf::WasmCodec::default()
    })
    .unwrap_err();
    assert!(e.contains("akit_sync_decode"), "{e}");
    let e = WasmSource::new(
        &conf::WasmSource {
            path: dir.path().join("nope.wasm").to_string_lossy().into_owned(),
            ..conf::WasmSource::default()
        },
        None,
    )
    .unwrap_err();
    assert!(e.contains("nope.wasm"), "{e}");
}

/// fit's `TestSyncCodec`: reads a line format of the plugin's own from a file, and writes the
/// records back the same.
#[test]
fn sync_codec() {
    each_form(|form| {
        let c = WasmCodec::new(&conf::WasmCodec {
            path: guest(),
            ..conf::WasmCodec::default()
        })
        .unwrap();
        let dir = TempDir::new();
        const LINES: &str = "1|apple|1.20\n2|pear|0.95\n3|plum|12.00\n";
        let file = dir.file("prices.txt", LINES.as_bytes());
        let data = std::fs::read(file).unwrap();
        let mut recs = Vec::new();
        c.decode(&data, &mut |r| recs.push(Arc::new(r))).unwrap();
        assert_eq!(recs.len(), 3, "{form}");
        assert_eq!(
            js(&recs[1]),
            r#"{"namespace":"lines","op":"insert","key":{"map":{"id":{"int":2}}},"after":{"map":{"id":{"int":2},"name":"pear","price":{"decimal":"0.95"}}}}"#,
            "{form}"
        );
        let mut out = b"#\n".to_vec();
        c.encode(&mut out, &recs).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("#\n{LINES}"),
            "{form}"
        );
        let e = c.decode(b"not a line", &mut |_| {}).unwrap_err();
        assert!(e.contains("is not id|name|price"), "{form}: {e}");
    });
}

/// fit's `TestSyncConnectors`: reads a paged HTTP API through a source plugin into a sink plugin,
/// which posts it back, and a memory sink; then, run again, goes on from the checkpoint, reading
/// only what is new.
#[test]
fn sync_connectors() {
    each_form(|form| {
        let api = Arc::new(PagedApi::default());
        api.add(&["a", "b", "c", "d", "e"]);
        let srv = api.serve();
        let (store, sname) = mem_store("connectors");
        let dir = TempDir::new();
        let source_conf = format!(r#"{{"url":{:?}}}"#, srv.url("/items"));
        let sink_conf = format!(r#"{{"url":{:?}}}"#, srv.url("/sink"));
        let pipeline = format!(
            r#"{{"name": "p", "mode": "once",
                "source": {{"module": "wasm", "params": {}}},
                "sinks": [{}, {{"name": "api", "sink": {{"module": "wasm", "params": {}}}}}]}}"#,
            params(&source_conf, r#""allow_hosts": ["127.0.0.1"]"#),
            mem_sink(&sname),
            params(
                &sink_conf,
                &format!(r#""allow_hosts": [{:?}]"#, srv.addr.to_string())
            ),
        );
        let cfg = sync_config(&dir.s(), &pipeline);
        let st = run_once(&cfg);
        assert_eq!(st.state, "finished", "{form}: {st:?}");
        assert_eq!(st.checkpoint.as_deref(), Some(r#"{"after":5}"#), "{form}");
        assert_eq!(ids(&store.records()), "1 2 3 4 5", "{form}");
        assert_eq!(api.posted(), 5, "{form}");
        api.add(&["f", "g", "h"]);
        // A finished job runs again when asked (akit sync run, or a schedule), as a new job
        // going on from where the last ended (I174); restarted, the runtime keeps it finished.
        let st = run_once(&cfg);
        assert_eq!(st.state, "finished", "{form}: {st:?}");
        assert_eq!(api.posted(), 5, "{form}");
        let st = run_job_again(&cfg);
        assert_eq!(st.state, "finished", "{form}: {st:?}");
        assert_eq!(st.checkpoint.as_deref(), Some(r#"{"after":8}"#), "{form}");
        assert_eq!(ids(&store.records()), "1 2 3 4 5 6 7 8", "{form}");
        assert_eq!(api.posted(), 8, "{form}");
        assert_eq!(
            js(&store.records()[6]),
            r#"{"source":"wasm","namespace":"api.items","op":"insert","key":{"map":{"id":{"int":7}}},"after":{"map":{"id":{"int":7},"name":"g"}},"position":{"after":7}}"#,
            "{form}"
        );
        // What the sink posted is each record's canonical JSON.
        let posted = api.posted.lock().unwrap().clone();
        assert!(
            posted[0].contains(r#""namespace":"api.items""#),
            "{form}: {}",
            posted[0]
        );
    });
}

/// fit's `TestSyncTransformInAPipeline`: a transform plugin in a pipeline to its end, its
/// checkpoint past every record.
#[test]
fn sync_transform_in_a_pipeline() {
    each_form(|form| {
        let (store, sname) = mem_store("pipeline");
        let dir = TempDir::new();
        let pipeline = format!(
            r#"{{"name": "p", "mode": "once",
                "source": {{"module": "generate", "params": {{"records": 20, "tx_size": 3}}}},
                "transforms": [{{"module": "wasm", "params": {}}}],
                "sinks": [{}]}}"#,
            params(r#"{"mode":"transform","fail":-1}"#, r#""batch_records": 4"#),
            mem_sink(&sname),
        );
        let st = run_once(&sync_config(&dir.s(), &pipeline));
        assert_eq!(st.state, "finished", "{form}: {st:?}");
        assert_eq!(st.checkpoint.as_deref(), Some(r#"{"n":20}"#), "{form}");
        assert_eq!(
            ids(&store.records()),
            "1 1 2 3 4 6 6 7 8 9 11 11 12 13 14 16 16 17 18 19",
            "{form}"
        );
    });
}

/// fit's `TestSyncFailuresKeepTheCheckpoint`: a plugin past its time or its memory, or calling
/// a host not allowed, fails its batch, which stops the pipeline with on_error stop, and the
/// checkpoint stays before it.
#[test]
fn sync_failures_keep_the_checkpoint() {
    each_form(|form| {
        let api = Arc::new(PagedApi::default());
        let srv = api.serve();
        for (name, transform, sink, want) in [
            (
                "time",
                Some(r#"{"mode":"loop","fail":30}"#),
                None,
                "past its timeout",
            ),
            ("memory", Some(r#"{"mode":"grow","fail":30}"#), None, ""),
            (
                "host",
                None,
                Some(format!(r#"{{"url":{:?}}}"#, srv.url("/sink"))),
                "not in allow_hosts",
            ),
        ] {
            let (store, sname) = mem_store(name);
            let dir = TempDir::new();
            let mut sinks = mem_sink(&sname);
            if let Some(s) = &sink {
                sinks.push_str(&format!(
                    r#", {{"name": "api", "sink": {{"module": "wasm", "params": {}}}}}"#,
                    params(s, r#""allow_hosts": ["example.com"]"#)
                ));
            }
            let transforms = transform.map_or(String::new(), |t| {
                format!(
                    r#""transforms": [{{"module": "wasm", "params": {}}}],"#,
                    params(
                        t,
                        r#""timeout": "200ms", "max_memory_bytes": 67108864, "batch_records": 8"#
                    )
                )
            });
            let pipeline = format!(
                r#"{{"name": "p", "mode": "once", "retry": {{"max_attempts": 1}},
                    "source": {{"module": "generate", "params": {{"records": 60}}}},
                    {transforms}
                    "sinks": [{sinks}]}}"#
            );
            let st = run_once(&sync_config(&dir.s(), &pipeline));
            assert_eq!(st.state, "stopped", "{form} {name}: {st:?}");
            assert!(
                st.error.as_deref().unwrap_or_default().contains(want),
                "{form} {name}: {st:?}"
            );
            let n: u64 = st
                .checkpoint
                .as_deref()
                .and_then(|p| p.strip_prefix("{\"n\":")?.strip_suffix('}')?.parse().ok())
                .unwrap_or(0);
            let limit = if sink.is_some() { 0 } else { 30 };
            assert!(
                n <= limit,
                "{form} {name}: the checkpoint is at {n}, past {limit}"
            );
            if transform.is_some() {
                for r in store.records() {
                    assert!(
                        key_id(&r) < 30,
                        "{form} {name}: record {} written",
                        key_id(&r)
                    );
                }
            }
        }
    });
}

/// fit's `TestAllowedHosts`.
#[test]
fn allowed_hosts() {
    let allow: Vec<String> = [
        "api.example.com",
        "127.0.0.1:8080",
        "*.example.org",
        "[::1]",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    for (raw, want) in [
        ("https://api.example.com/x", true),
        ("http://API.example.com:81/", true),
        ("http://example.com/", false),
        ("http://127.0.0.1:8080/", true),
        ("http://127.0.0.1/", false),
        ("http://a.b.example.org/", true),
        ("http://example.org/", false),
        ("http://[::1]:9/", true),
    ] {
        let t = Target::parse(raw).unwrap();
        assert_eq!(allowed(&allow, &t), want, "{raw}");
    }
    for bad in [
        "ftp://example.com/",
        "http:///x",
        "http://user@example.com/",
        "http://example.com:x/",
        "example.com",
    ] {
        assert!(Target::parse(bad).is_none(), "{bad}");
    }
}
