//! fit's `sync/deadletters_test.go`'s tests of the sink and its file (`TestDeadLettersSink`,
//! `TestDeadLettersOnlyAsDeadLetter`, `TestDeadLettersWriteFails`), and the file's bytes as
//! fit's.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::testconn::generate_record;

/// A directory of the test's own, removed when it is dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-dl-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    fn s(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rec(n: u64) -> Arc<Record> {
    Arc::new(generate_record("", n, 0, 1))
}

fn conf(max_records: usize, max_bytes: u64, when_full: WhenFull, path: &str) -> Conf {
    Conf {
        path: path.to_owned(),
        max_records,
        max_bytes,
        when_full,
    }
}

fn ids(ls: &[Stored]) -> Vec<u64> {
    ls.iter().map(|l| l.id).collect()
}

/// fit's `TestDeadLettersSink`: the sink's file, its bounds, and what it refuses.
#[test]
fn dead_letters_sink() {
    let dir = TempDir::new();
    let ctx = Ctx::new();
    let d = DeadLetters::new(&conf(2, 0, WhenFull::Refuse, ""));
    assert!(d.write(&ctx, &[rec(0)]).is_err(), "an unbound sink wrote");
    d.bind(&dir.s(), "p");
    let e = d.write(&ctx, &[rec(0), rec(1), rec(2)]).unwrap_err();
    assert!(
        e.error.contains("the dead letters are full") && e.index == Some(2),
        "{e}"
    );
    let e = d.write(&ctx, &[rec(3)]).unwrap_err();
    assert!(
        e.error.contains("the dead letters are full") && !e.permanent,
        "{e}"
    );
    // A second sink of the same file shares it; its bounds are the last.
    let path = dir.0.join("p.dead_letters.jsonl");
    let d2 = DeadLetters::new(&conf(
        2,
        2000,
        WhenFull::DropOldest,
        &path.to_string_lossy(),
    ));
    d2.bind("elsewhere", "q");
    d2.write(&ctx, &[rec(4), rec(5), rec(6)]).unwrap();
    let st = d.status();
    assert_eq!((st.kept, st.dropped), (2, 3), "{st:?}");
    let big = Record {
        after: Value::String("x".repeat(3000)),
        ..Record::default()
    };
    let e = d2.write(&ctx, &[Arc::new(big)]).unwrap_err();
    assert!(e.permanent, "{e}");
    let bad = Record {
        position: Some("not JSON".into()),
        ..Record::default()
    };
    let e = d2.write(&ctx, &[Arc::new(bad)]).unwrap_err();
    assert!(e.permanent, "{e}");
    drop(d2);
    drop(d);

    // Read again: what was kept, a last line cut short dropped.
    let mut f = OpenOptions::new().append(true).open(&path).unwrap();
    f.write_all(br#"{"id": 99, "letter"#).unwrap();
    drop(f);
    let s = acquire(&path).unwrap();
    let (ls, _) = s.pick(None);
    assert_eq!(ids(&ls), [4, 5]);
    assert_eq!(lock(&s.inner).next, 6);
    // Compacted when the removed take more room than the kept.
    lock(&s.inner).slack = 0;
    assert_eq!(s.remove(&[4]).unwrap(), 1);
    let data = fs::read_to_string(&path).unwrap();
    assert!(
        data.matches('\n').count() == 1 && !data.contains("removed"),
        "{data}"
    );
    s.add(&[r#"{"op":"message"}"#.to_owned()]).unwrap();
    release(&s);
    drop(s);
    let s = acquire(&path).unwrap();
    assert_eq!(ids(&s.pick(None).0), [5, 6]);
    release(&s);
    drop(s);

    // A line broken in the middle is refused, and so the sink's writes.
    fs::write(&path, "{bad\n{\"removed\": [1]}\n").unwrap();
    assert!(acquire(&path).is_err(), "a broken file read");
    let d3 = DeadLetters::new(&Conf::default());
    d3.bind(&dir.s(), "p");
    assert!(d3.status().error.is_some());
    assert!(d3.write(&ctx, &[rec(0)]).is_err(), "wrote to a broken file");
    // Somewhere no file can be.
    assert!(acquire(&path.join("x").join("y")).is_err());
}

/// The file's lines are fit's: an added letter's and a removal's, read back by fit's reader.
#[test]
fn lines_as_fit_writes_them() {
    let t = json::parse_time("2026-12-01T08:00:00.123456789Z").unwrap();
    assert_eq!(
        letter_line(3, &t, r#"{"op":"message","after":"<a&b>"}"#),
        "{\"id\":3,\"saved\":\"2026-12-01T08:00:00.123456789Z\",\"letter\":{\"op\":\"message\",\"after\":\"\\u003ca\\u0026b\\u003e\"}}\n"
    );
    assert_eq!(removed_line(&[1, 2]), "{\"removed\":[1,2]}\n");
    // What fit writes, akit reads.
    match parse_line(r#"{"id":3,"saved":"2026-12-01T08:00:00Z","letter":{"op": "message"}}"#)
        .unwrap()
    {
        Line::Letter(l) => assert_eq!((l.id, l.doc.as_str()), (3, r#"{"op":"message"}"#)),
        _ => panic!("not a letter"),
    }
    assert!(matches!(
        parse_line(r#"{"removed":[4]}"#).unwrap(),
        Line::Removed(v) if v == [4]
    ));
}

/// A letter in a dead letter's form reads as one; another as the whole letter.
#[test]
fn letters_read() {
    let inner = generate_record("t", 7, 0, 1).to_json().unwrap();
    let r = Record {
        op: Some(crate::Op::Message),
        after: Value::Map(vec![
            crate::Field::new("error", Value::String("a bad row".into())),
            crate::Field::new("at", Value::String("sink m".into())),
            crate::Field::new("attempts", Value::Int(3)),
            crate::Field::new("record", Value::Json(inner.clone())),
        ]),
        ..Record::default()
    };
    let s = Stored {
        id: 1,
        saved: Time::utc(0, 0),
        doc: r.to_json().unwrap(),
        line: 0,
    };
    let (d, rec) = s.letter();
    assert_eq!(
        (d.error.as_str(), d.at.as_str(), d.attempts),
        ("a bad row", "sink m", 3)
    );
    assert_eq!(rec.unwrap().key, generate_record("t", 7, 0, 1).key);
    assert_eq!(d.record, inner);
    let s = Stored {
        doc: r#"{"op":"message","after":"not a letter"}"#.into(),
        ..s
    };
    let (d, rec) = s.letter();
    assert!(rec.is_none() && d.record == s.doc && d.error.is_empty());
}

/// fit's `TestDeadLettersWriteFails`: a file that cannot be written fails the add and the
/// removal, and keeps what it had.
#[test]
fn write_fails() {
    let dir = TempDir::new();
    let path = dir.0.join("d.jsonl");
    let s = acquire(&path).unwrap();
    s.add(&[r#"{"op":"message"}"#.to_owned()]).unwrap();
    // The file opened read-only in its place: writes fail.
    lock(&s.inner).f = File::open(&path).unwrap();
    assert!(s.add(&[r#"{"op":"message"}"#.to_owned()]).is_err());
    assert!(s.remove(&[1]).is_err());
    assert_eq!(s.remove(&[7]).unwrap(), 0);
    assert_eq!(s.status().kept, 1);
    release(&s);
}
