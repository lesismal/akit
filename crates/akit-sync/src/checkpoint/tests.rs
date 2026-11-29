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
            &saved
        ),
        "{\n  \"version\": 1,\n  \"pipeline\": \"orders\",\n  \"position\": {\n    \"n\": 3,\n    \"s\": \"\\u003ca\\u0026b\\u003e\",\n    \"l\": [\n      1,\n      {}\n    ],\n    \"e\": []\n  },\n  \"saved\": \"2026-11-29T08:00:00.123456789Z\"\n}\n"
    );
    assert_eq!(
        format("p", None, Some("abc"), &Time::utc(1_795_939_200, 0)),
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
    s.save(Some(r#"{"n":3}"#), &|| false).unwrap();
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
        s.save(Some(r#"{"n":4}"#), &|| true),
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
