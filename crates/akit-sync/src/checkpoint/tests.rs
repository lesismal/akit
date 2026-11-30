//! The checkpoint file: fit's bytes, and fit's `TestCheckpointFile`'s store part.

use super::*;

/// What fit's `json.MarshalIndent(Checkpoint{...}, "", "  ")` and a newline write, byte for
/// byte (fit's `store.save`).
#[test]
fn fit_bytes() {
    let saved = Time::utc(1_795_939_200, 123_456_789);
    assert_eq!(
        format(
            "orders",
            Some(r#"{"n":3,"s":"<a&b>","l":[1,{}],"e":[]}"#),
            None,
            (None, None),
            &saved
        ),
        "{\n  \"version\": 1,\n  \"pipeline\": \"orders\",\n  \"position\": {\n    \"n\": 3,\n    \"s\": \"\\u003ca\\u0026b\\u003e\",\n    \"l\": [\n      1,\n      {}\n    ],\n    \"e\": []\n  },\n  \"saved\": \"2026-11-29T08:00:00.123456789Z\"\n}\n"
    );
    assert_eq!(
        format(
            "p",
            None,
            None,
            (Some("abc"), None),
            &Time::utc(1_795_939_200, 0)
        ),
        "{\n  \"version\": 1,\n  \"pipeline\": \"p\",\n  \"saved\": \"2026-11-29T08:00:00Z\",\n  \"lineage\": \"abc\"\n}\n"
    );
    // What fit writes, akit reads; fit's later members are ignored.
    let l = read(
        r#"{"version": 1, "pipeline": "p", "position": {"n": 3}, "saved": "2026-11-29T08:00:00Z",
           "job": {"started": "2026-11-29T08:00:00Z"}, "lineage": "abc", "wrote": {"n": 2}}"#,
    )
    .unwrap();
    assert_eq!(l.position.as_deref(), Some(r#"{"n":3}"#));
    assert_eq!(l.lineage.as_deref(), Some("abc"));
    assert_eq!(l.wrote.as_deref(), Some(r#"{"n":2}"#));
    // And what akit writes of it, fit reads: wrote last, compacted.
    assert_eq!(
        format(
            "p",
            Some(r#"{"n": 3}"#),
            None,
            (Some("abc"), Some(r#"{"n": 2}"#)),
            &Time::utc(1_795_939_200, 0)
        ),
        "{\n  \"version\": 1,\n  \"pipeline\": \"p\",\n  \"position\": {\n    \"n\": 3\n  },\n  \"saved\": \"2026-11-29T08:00:00Z\",\n  \"lineage\": \"abc\",\n  \"wrote\": {\n    \"n\": 2\n  }\n}\n"
    );
    assert_eq!(new_lineage().len(), 32);
    assert_ne!(new_lineage(), new_lineage());
    assert_eq!(
        read(r#"{"version": 1, "position": null}"#)
            .unwrap()
            .position,
        None
    );
}

/// fit's `TestCheckpointFile`: none at first, one saved and read back, the temporary files a
/// crash left removed, a file of a later version or that does not parse refused.
#[test]
fn checkpoint_file() {
    let base = std::env::temp_dir().join(format!(
        "akit-sync-ckpt-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let dir = base.join("state");
    let mut s = Store::new(&dir.to_string_lossy(), "p");
    assert_eq!(s.load().unwrap(), Loaded::default());
    s.save(Some(r#"{"n":3}"#), None, &|| false).unwrap();
    fs::write(dir.join(".p.json.tmp-123"), "half").unwrap();
    assert_eq!(s.load().unwrap().position.as_deref(), Some(r#"{"n":3}"#));
    let left: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".p.json.tmp-"))
        .collect();
    assert!(left.is_empty(), "{left:?} left");
    // A crash after the temporary file is written leaves it, and the old checkpoint whole.
    assert!(matches!(
        s.save(Some(r#"{"n":4}"#), None, &|| true),
        Err(SaveError::Crashed)
    ));
    assert_eq!(s.load().unwrap().position.as_deref(), Some(r#"{"n":3}"#));
    for bad in [
        r#"{"version": 2, "position": 1}"#,
        "{",
        r#"{"version": 0}"#,
        "[]",
    ] {
        fs::write(s.path(), bad).unwrap();
        assert!(s.load().is_err(), "{bad}: no error");
    }
    fs::write(s.path(), r#"{"version": 0}"#).unwrap();
    assert!(s.load().unwrap_err().contains("version 0"));
    let _ = fs::remove_dir_all(&base);
}

/// A job's progress, `job` (I174, fit's I167), as fit's `json.MarshalIndent` writes it, byte for
/// byte (the bytes are Go's, from a program of fit's types), and read back.
#[test]
fn fit_job_bytes() {
    use crate::connector::Chunk;
    let saved = Time::utc(1_795_939_200, 123_456_789);
    let job = Progress {
        started: Time::utc(1_795_939_100, 0),
        finished: None,
        read: 35,
        written: 33,
        failed: 2,
        rows: 40,
        eta: "1m30s".into(),
        chunks_done: 3,
        chunks: vec![
            Chunk {
                namespace: "t<1>".into(),
                lo: Some("0".into()),
                hi: Some("10".into()),
                rows: 10,
            },
            Chunk {
                lo: Some(r#" "a&b" "#.into()),
                ..Chunk::default()
            },
            Chunk::default(),
            Chunk {
                hi: Some(r#"[1, {"k": "v"}]"#.into()),
                rows: 20,
                ..Chunk::default()
            },
        ],
    };
    let got = format(
        "copy",
        Some(r#"{"done":"0-1,3","at":[{"chunk":2,"from":{"n":25}}]}"#),
        Some(&job),
        (Some("abc"), None),
        &saved,
    );
    assert_eq!(
        got,
        "{\n  \"version\": 1,\n  \"pipeline\": \"copy\",\n  \"position\": {\n    \"done\": \"0-1,3\",\n    \"at\": [\n      {\n        \"chunk\": 2,\n        \"from\": {\n          \"n\": 25\n        }\n      }\n    ]\n  },\n  \"saved\": \"2026-11-29T08:00:00.123456789Z\",\n  \"job\": {\n    \"started\": \"2026-11-29T07:58:20Z\",\n    \"read\": 35,\n    \"written\": 33,\n    \"failed\": 2,\n    \"rows\": 40,\n    \"eta\": \"1m30s\",\n    \"chunks_done\": 3,\n    \"chunks\": [\n      {\n        \"namespace\": \"t\\u003c1\\u003e\",\n        \"lo\": 0,\n        \"hi\": 10,\n        \"rows\": 10\n      },\n      {\n        \"lo\": \"a\\u0026b\"\n      },\n      {},\n      {\n        \"hi\": [\n          1,\n          {\n            \"k\": \"v\"\n          }\n        ],\n        \"rows\": 20\n      }\n    ]\n  },\n  \"lineage\": \"abc\"\n}\n"
    );
    // Read back: the raw bounds compacted, as Go's appendCompact keeps them.
    let l = read(&got).unwrap();
    let back = l.job.unwrap();
    assert_eq!(
        back.chunks.get(1).and_then(|c| c.lo.as_deref()),
        Some(r#""a\u0026b""#)
    );
    assert_eq!(
        back.chunks.get(3).and_then(|c| c.hi.as_deref()),
        Some(r#"[1,{"k":"v"}]"#)
    );
    assert_eq!(
        (
            back.read,
            back.written,
            back.failed,
            back.rows,
            back.chunks_done
        ),
        (35, 33, 2, 40, 3)
    );
    assert_eq!((back.eta.as_str(), back.started), ("1m30s", job.started));
    assert_eq!(l.lineage.as_deref(), Some("abc"));
    let finished = Progress {
        started: Time::utc(1_795_939_100, 0),
        finished: Some(Time::utc(1_795_939_300, 5_000)),
        ..Progress::default()
    };
    let got = format("p", None, Some(&finished), (None, None), &saved);
    assert_eq!(
        got,
        "{\n  \"version\": 1,\n  \"pipeline\": \"p\",\n  \"saved\": \"2026-11-29T08:00:00.123456789Z\",\n  \"job\": {\n    \"started\": \"2026-11-29T07:58:20Z\",\n    \"finished\": \"2026-11-29T08:01:40.000005Z\",\n    \"read\": 0,\n    \"written\": 0,\n    \"failed\": 0\n  }\n}\n"
    );
    assert_eq!(read(&got).unwrap().job, Some(finished));
    // fit's names in any case, members unknown ignored; a job of the wrong form refused.
    let l = read(
        r#"{"version": 1, "JOB": {"Started": "2026-11-29T07:58:20Z", "READ": 3, "x": [1], "Chunks": [{"Lo": 1, "ROWS": 2}]}}"#,
    )
    .unwrap();
    let j = l.job.unwrap();
    assert_eq!((j.read, j.chunks.len()), (3, 1));
    for bad in [
        r#"{"version": 1, "job": []}"#,
        r#"{"version": 1, "job": {"read": "3"}}"#,
        r#"{"version": 1, "job": {"read": 1.5}}"#,
        r#"{"version": 1, "job": {"started": "yesterday"}}"#,
        r#"{"version": 1, "job": {"chunks": [1]}}"#,
        r#"{"version": 1, "job": {"chunks_done": -1}}"#,
    ] {
        assert!(read(bad).is_err(), "{bad} read");
    }
}
