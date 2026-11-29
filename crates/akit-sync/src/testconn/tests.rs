//! The test connectors: `generate`'s records byte for byte fit's, and fit's `TestMemoryFull`.

use super::*;

/// What fit's `GenerateRecord("", n, 20, 3).MarshalJSON()` writes, and its `Size()`.
#[test]
fn generate_as_fit() {
    for (n, want, size) in [
        (
            0,
            r#"{"source":"generate","namespace":"generate.records","op":"insert","key":{"map":{"id":{"int":0}}},"after":{"map":{"id":{"int":0},"name":"record-0","count":{"uint":0},"score":{"float":0},"price":{"decimal":"0.00"},"even":true,"blob":{"bytes":"AAD/"},"at":{"time":"2023-11-14T22:13:20Z"},"day":{"date":"2026-01-01"},"doc":{"json":{"n":0}},"tags":["a",{"int":0}],"none":null}},"commit_time":"2023-11-14T22:13:20Z","tx":{"id":"tx-0","first":true},"position":{"n":1}}"#,
            841,
        ),
        (
            5,
            r#"{"source":"generate","namespace":"generate.records","op":"update","key":{"map":{"id":{"int":5}}},"before":{"map":{"id":{"int":5}}},"after":{"map":{"id":{"int":5},"name":"record-5","count":{"uint":15},"score":{"float":1.25},"price":{"decimal":"5.05"},"even":false,"blob":{"bytes":"BQD/"},"at":{"time":"2023-11-14T22:13:25.005Z"},"day":{"date":"2026-01-06"},"doc":{"json":{"n":5}},"tags":["a",{"int":5}],"none":null}},"commit_time":"2023-11-14T22:13:25Z","tx":{"id":"tx-1","last":true},"position":{"n":6}}"#,
            875,
        ),
        (
            6,
            r#"{"source":"generate","namespace":"generate.records","op":"delete","key":{"map":{"id":{"int":6}}},"before":{"map":{"id":{"int":6},"name":"record-6","count":{"uint":18},"score":{"float":1.5},"price":{"decimal":"6.06"},"even":true,"blob":{"bytes":"BgD/"},"at":{"time":"2023-11-14T22:13:26.006Z"},"day":{"date":"2026-01-07"},"doc":{"json":{"n":6}},"tags":["a",{"int":6}],"none":null}},"commit_time":"2023-11-14T22:13:26Z","tx":{"id":"tx-2","first":true},"position":{"n":7}}"#,
            841,
        ),
        (
            13,
            r#"{"source":"generate","namespace":"generate.records","op":"delete","key":{"map":{"id":{"int":13}}},"before":{"map":{"id":{"int":13},"name":"record-13","count":{"uint":39},"score":{"float":3.25},"price":{"decimal":"13.13"},"even":false,"blob":{"bytes":"DQD/"},"at":{"time":"2023-11-14T22:13:33.013Z"},"day":{"date":"2026-01-14"},"doc":{"json":{"n":13}},"tags":["a",{"int":3}],"none":null}},"commit_time":"2023-11-14T22:13:33Z","tx":{"id":"tx-4"},"position":{"n":14}}"#,
            845,
        ),
    ] {
        let r = generate_record("", n, 20, 3);
        assert_eq!(r.to_json().unwrap(), want, "record {n}");
        assert_eq!(r.size(), size, "record {n}");
        let back = Record::from_json(want).unwrap();
        assert_eq!(
            (&back.key, &back.after, &back.before),
            (&r.key, &r.after, &r.before)
        );
    }
    assert_eq!(generate_record("", 1, 0, 1).size(), 837);
}

/// The position `generate` resumes from, read as fit reads it.
#[test]
fn generate_position() {
    assert_eq!(position_n(r#"{"n":7}"#).unwrap(), 7);
    assert_eq!(position_n(r#"{"N":7}"#).unwrap(), 7);
    assert_eq!(position_n("{}").unwrap(), 0);
    assert!(position_n(r#"{"n":"x"}"#).is_err());
    assert!(position_n("[1]").is_err());
}

/// fit's `TestMemoryFull`: a write past `max_records` keeps what fits and names the first
/// record that did not.
#[test]
fn memory_full() {
    let name = format!("memory-full-{}", std::process::id());
    let s = memory_store(&name);
    let m = Memory::of(&akit_config::sync::Memory {
        store: name,
        max_records: 3,
    });
    let batch = vec![
        Arc::new(generate_record("", 0, 0, 1)),
        Arc::new(generate_record("", 1, 0, 1)),
    ];
    m.write(&Ctx::new(), &batch).unwrap();
    let e = m.write(&Ctx::new(), &batch).unwrap_err();
    assert_eq!(e.index, Some(1), "{e}");
    assert_eq!(s.len(), 3);
    s.reset();
}
