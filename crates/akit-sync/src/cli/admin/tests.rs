//! What `akit sync` prints of the Admin API's answers (fit's `cli/syncadmin_test.go`'s printing).

use super::*;

fn v(s: &str) -> Value {
    akit_config::value::parse(s).unwrap()
}

#[test]
fn status_printed() {
    let (out, err, ok) = print(
        "status",
        &v(
            r#"{"pipelines": [{"name": "p", "state": "running", "errors": 2, "queue": {"records": 3, "bytes": 9, "max_records": 10, "max_bytes": 99},
            "read": 7, "acknowledged": 4, "failed": 1, "throughput": 2.25, "lag_seconds": 1.2344, "read_bytes": 70}]}"#,
        ),
    );
    assert!(ok && err.is_empty());
    assert_eq!(
        out,
        "PIPELINE  STATE    READ  ACKED  FAILED  RATE/S  LAG     QUEUE  ERRORS\n\
         p         running  7     4      1       2.2     1.234s  3      2\n"
    );
    assert_eq!(
        print("status", &v(r#"{"pipelines": []}"#)).0,
        "no pipeline runs\n"
    );
    let (out, _, _) = print(
        "status",
        &v(
            r#"{"name": "p", "state": "paused", "paused": true, "error": "sink m: refused ", "errors": 2,
            "job": {"read": 5, "written": 4, "failed": 1, "chunks": [{}, {}], "chunks_done": 1, "eta": "1m0s"},
            "next": "2026-12-01T10:00:00.5Z", "queue": {"records": 0, "bytes": 0, "max_records": 10, "max_bytes": 99},
            "read": 5, "acknowledged": 5, "failed": 1, "throughput": 0, "last_commit": "2026-12-01T09:00:00.123Z",
            "lag_seconds": 0.5, "read_bytes": 50, "source_lag": {"behind": 12, "unit": "bytes", "at": "2026-12-01T09:00:01.9Z"},
            "checkpoint": {"n": 5}}"#,
        ),
    );
    assert_eq!(
        out,
        "pipeline   p\nstate      paused\ncheckpoint {\"n\":5}\n\
         records    5 read, 5 acknowledged, 1 failed, 0.0/s\n\
         queue      0 of 10 records, 0 of 99 bytes\n\
         lag        500ms, last commit 2026-12-01T09:00:00Z\n\
         behind     12 bytes, as of 2026-12-01T09:00:01Z\n\
         job        5 read, 4 written, 1 failed, 1 of 2 chunks, ETA 1m0s\n\
         next       2026-12-01T10:00:00Z\n\
         errors     2, the last: sink m: refused\n"
    );
}

#[test]
fn checkpoint_test_and_dry_run_printed() {
    let (out, _, _) = print(
        "checkpoint",
        &v(
            r#"{"checkpoint": {"version": 1, "pipeline": "p", "position": {"n": 100}, "saved": "2026-12-01T09:00:00.25Z",
            "job": {"read": 100, "written": 99, "failed": 1}}}"#,
        ),
    );
    assert_eq!(
        out,
        "position {\"n\":100}\nsaved    2026-12-01T09:00:00Z\njob      100 read, 99 written, 1 failed\n"
    );
    assert_eq!(
        print("checkpoint", &v(r#"{"checkpoint": null}"#)).0,
        "no checkpoint yet\n"
    );
    assert_eq!(
        print("checkpoint", &v(r#"{"name": "p", "state": "starting"}"#)).0,
        "the checkpoint is removed; the pipeline is starting\n"
    );
    let (out, err, ok) = print(
        "test",
        &v(
            r#"{"ok": false, "results": [{"part": "source", "module": "mysql", "tested": true, "ok": false, "error": "refused", "took_ms": 1},
            {"part": "sink m", "module": "memory", "tested": true, "ok": true, "warnings": ["w1"], "took_ms": 0},
            {"part": "sink u", "module": "x", "tested": false, "ok": false, "error": "no test", "took_ms": 0}]}"#,
        ),
    );
    assert!(
        !ok && err == "akit sync test: a connection test failed\n",
        "{err}"
    );
    assert_eq!(
        out,
        "PART    MODULE  RESULT\nsource  mysql   failed: refused\nsink m  memory  ok\n                warning: w1\nsink u  x       not tested: no test\n"
    );
    let (out, err, ok) = print(
        "dry-run",
        &v(
            r#"{"records": [{"in": {"a": 1}, "out": [{"a": 2}, {"a": 3}]}, {"in": {"a": 4}, "out": [], "error": "transform 0 (x): no"}],
            "ended": true}"#,
        ),
    );
    assert!(ok && err.is_empty());
    assert_eq!(
        out,
        "in   {\"a\":1}\n  out {\"a\":2}\n  out {\"a\":3}\nin   {\"a\":4}\n  error transform 0 (x): no\n2 records read, to the source's end\n"
    );
    let (out, err, ok) = print(
        "dry-run",
        &v(r#"{"records": [], "timed_out": true, "source_error": "boom"}"#),
    );
    assert!(!ok && err.contains("the source failed: boom"));
    assert_eq!(
        out,
        "0 records read, all there were before the wait ended\n"
    );
    assert_eq!(enc("a b/c"), "a%20b%2Fc");
    assert_eq!(rfc3339("2026-12-01T09:00:00Z"), "2026-12-01T09:00:00Z");
    assert_eq!(lag_text(0.0), "-");
}

/// `akit sync dead-letters`' answers, as fit's `printDeadLetters`, and the status's sinks and
/// dead letters (I196).
#[test]
fn dead_letters_printed() {
    let (out, err, ok) = print(
        "dead-letters",
        &v(
            r#"{"letters": [{"id": 2, "saved": "2026-12-01T09:00:00.5Z", "error": "a bad row ", "at": "sink m", "attempts": 3,
            "record": {"op": "insert"}}], "store": {"path": "/s/p.dead_letters.jsonl", "kept": 4, "bytes": 99, "max_records": 10000,
            "max_bytes": 67108864, "dropped": 0}, "more": true}"#,
        ),
    );
    assert!(ok && err.is_empty());
    assert_eq!(
        out,
        "ID  SAVED                 AT      ATTEMPTS  ERROR\n\
         2   2026-12-01T09:00:00Z  sink m  3         a bad row\n\
         \x20   {\"op\":\"insert\"}\n\
         4 dead letters kept (99 of 67108864 bytes, at most 10000) in /s/p.dead_letters.jsonl; more after the last, with -after\n"
    );
    let (out, err, ok) = print(
        "dead-letters",
        &v(r#"{"replayed": [1, 3], "failed": [{"id": 2, "error": "sink m: down"}], "status": {}}"#),
    );
    assert_eq!(out, "2 dead letters replayed and dropped\n");
    assert_eq!(err, "dead letter 2 kept: sink m: down\n");
    assert!(!ok);
    let (out, _, ok) = print("dead-letters", &v(r#"{"replayed": [], "status": {}}"#));
    assert!(ok && out == "0 dead letters replayed and dropped\n");
    assert_eq!(
        print("dead-letters", &v(r#"{"dropped": 3}"#)).0,
        "3 dead letters dropped\n"
    );
    let (out, _, _) = print(
        "status",
        &v(
            r#"{"name": "p", "state": "running", "errors": 0, "queue": {"records": 0, "bytes": 0, "max_records": 10, "max_bytes": 99},
            "read": 1, "acknowledged": 1, "failed": 0, "throughput": 0, "read_bytes": 9,
            "sinks": [{"name": "m", "records": 1, "bytes": 9, "batches": 2, "errors": 1, "retries": 1, "failed": 0}],
            "dead_letters": {"written": 1, "not_written": 0, "replayed": 0, "store": {"kept": 1, "max_records": 10000}}}"#,
        ),
    );
    assert!(
        out.contains("\nsink m     1 records, 9 bytes in 2 batches; 1 errors, 1 retries, 0 failed\ndead       1 written, 0 not written, 0 replayed; 1 kept of 10000\n"),
        "{out}"
    );
}
