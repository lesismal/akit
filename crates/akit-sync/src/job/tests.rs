//! The job's parts alone (I174): fit's `TestRanges`, the job's position resumed and refused, the
//! lanes, the ETA, and fit's `internal/cron` `TestNext` in time zones, with a daylight saving
//! change skipped and repeated.

use super::*;
use crate::value::{Field, Value};

/// fit's `TestRanges`.
#[test]
fn ranges() {
    let done = [true, true, true, false, true, false, true, true];
    let mut s = String::new();
    append_ranges(&mut s, &done);
    assert_eq!(s, "0-2,4,6-7");
    assert_eq!(count_ranges(&s), 6);
    let mut s = String::new();
    append_ranges(&mut s, &[false, false]);
    assert_eq!(s, "");
    assert_eq!(count_ranges(""), 0);
    for bad in ["x", "3-1", "1,-2", "0-200000"] {
        let mut seen = Vec::new();
        for_ranges(bad, |i| seen.push(i));
        assert_eq!(seen.last(), Some(&None), "{bad}");
    }
}

fn state(n: usize) -> ChunkState {
    ChunkState {
        done: vec![false; n],
        at: BTreeMap::new(),
        next: 0,
        since: 0,
    }
}

/// fit's `TestRanges`' resume: a position naming chunks past the plan, or not a position, is
/// refused; one within it is taken.
#[test]
fn resume_position() {
    for bad in [
        r#"{"done":"0-5"}"#,
        r#"{"done":"x"}"#,
        r#"{"done":"", "at":[{"chunk":9,"from":{}}]}"#,
        "[",
        r#"{"done":3}"#,
        r#"{"at":[{"chunk":"1"}]}"#,
    ] {
        assert!(resume(&mut state(3), bad, 3).is_err(), "{bad} resumed");
    }
    let mut st = state(4);
    resume(
        &mut st,
        r#"{"DONE":"0,2","at":[{"chunk":1,"from":{"n": 7}}]}"#,
        4,
    )
    .unwrap();
    assert_eq!(st.done, vec![true, false, true, false]);
    assert_eq!(st.at.get(&1).map(String::as_str), Some(r#"{"n":7}"#));
    assert_eq!(
        position(&st),
        r#"{"done":"0,2","at":[{"chunk":1,"from":{"n":7}}]}"#
    );
    assert_eq!(done_of(&position(&st)).as_deref(), Some("0,2"));
    assert_eq!(done_of("[]"), None);
}

/// A key always goes to the same writer, a record without one by its sequence.
#[test]
fn lanes() {
    let mut buf = String::new();
    let rec = |id: i64| Record {
        key: Value::Map(vec![Field::new("id", Value::Int(id))]),
        ..Record::default()
    };
    for id in 0..100 {
        let a = lane_of(&rec(id), 1, 4, &mut buf);
        assert!(a < 4);
        assert_eq!(a, lane_of(&rec(id), 99, 4, &mut buf));
    }
    let keyless = Record::default();
    assert_eq!(lane_of(&keyless, 7, 4, &mut buf), 3);
    assert_eq!(lane_of(&rec(5), 7, 1, &mut buf), 0);
    // FNV-1a of `{"id":0}`, the key's canonical JSON, as fit's laneOf hashes it.
    let mut h: u64 = 14_695_981_039_346_656_037;
    let mut doc = String::new();
    rec(0).key.append_json(&mut doc).unwrap();
    for c in doc.bytes() {
        h = (h ^ u64::from(c)).wrapping_mul(1_099_511_628_211);
    }
    assert_eq!(
        lane_of(&rec(0), 0, 7, &mut buf),
        usize::try_from(h % 7).unwrap()
    );
}

#[test]
fn eta_as_go_writes_it() {
    assert_eq!(eta(90, 1.0), "1m30s");
    assert_eq!(eta(7201, 1.0), "2h0m1s");
    assert_eq!(eta(1, 4.0), "0s");
    assert_eq!(eta(0, 1.0), "");
    assert_eq!(eta(10, 0.0), "");
    assert_eq!(eta(10, f64::NAN), "");
}

#[test]
fn time_of_instants() {
    let t = SystemTime::UNIX_EPOCH + Duration::new(5, 7);
    assert_eq!(time_of(t), Time::utc(5, 7));
    let before = SystemTime::UNIX_EPOCH - Duration::new(1, 500);
    assert_eq!(time_of(before), Time::utc(-2, 999_999_500));
}

/// fit's `internal/cron` `TestNext`, the zones' cases: New York's wall clock, a time its spring
/// change skips (the day skipped) and one its autumn change repeats (run once).
#[test]
fn cron_next_in_zones() {
    use akit_config::sync::cron::parse;
    let Ok(ny) = akit_observe::Zone::load("America/New_York") else {
        return; // no zoneinfo here, as fit's test skips
    };
    let off = |t: i64| ny.offset(t);
    let at = |y: i64, m: u32, d: u32, h: i64, mi: i64| {
        akit_observe::time::days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60
    };
    let from = at(2026, 11, 8, 10, 7) + 30;
    for (spec, from, want) in [
        ("0 9 * * *", from, at(2026, 11, 8, 14, 0)),
        // 2027-03-14 02:30 does not exist in New York: the day is skipped.
        ("30 2 * * *", at(2027, 3, 13, 12, 0), at(2027, 3, 15, 6, 30)),
        // 2026-11-01 01:30 happens twice in New York: once.
        ("30 1 * * *", at(2026, 11, 1, 5, 31), at(2026, 11, 2, 6, 30)),
    ] {
        assert_eq!(parse(spec).unwrap().next(from, &off), Some(want), "{spec}");
    }
}
