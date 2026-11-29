//! fit's `sync/binary_test.go`, ported (I172): the binary form round-trips every kind and part,
//! a record a plugin hands back takes the parts it left as they were, and what is not the form
//! is refused, never a panic.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::sync::Arc;

use super::*;
use crate::json::tests::every_kind;

fn f(name: &str, v: Value) -> Field {
    Field::new(name, v)
}

fn map(fields: Vec<Field>) -> Value {
    Value::Map(fields)
}

/// Records of every kind and part the binary form holds (fit's `binaryRecords`).
fn binary_records() -> Vec<Record> {
    let full = Record {
        source: "mysql".into(),
        namespace: "shop.orders".into(),
        op: Some(Op::Update),
        key: map(vec![f("id", Value::Int(7))]),
        before: map(vec![f("id", Value::Int(7))]),
        after: every_kind(),
        // An instant 5h30 west of UTC, with nanoseconds.
        commit_time: Some(Time {
            secs: 1_794_222_000 + 5 * 3600 + 1800,
            nanos: 5,
            offset: -(5 * 3600 + 1800),
        }),
        tx: Tx {
            id: "gtid:1".into(),
            first: true,
            last: true,
        },
        position: Some(r#"{"file":"b.1","pos":4}"#.into()),
        ..Record::default()
    };
    vec![
        full,
        Record::default(),
        Record {
            op: Some(Op::Message),
            after: Value::String("a line".into()),
            tx: Tx {
                last: true,
                ..Tx::default()
            },
            ..Record::default()
        },
        Record {
            key: Value::Array(vec![]),
            after: map(vec![]),
            commit_time: Some(Time::utc(0, 0)),
            ..Record::default()
        },
    ]
}

fn batch(recs: &[Record]) -> Vec<u8> {
    let refs: Vec<&Record> = recs.iter().collect();
    let mut b = Vec::new();
    append_batch(&mut b, &refs);
    b
}

fn js(r: &Record) -> String {
    r.to_json().unwrap()
}

/// fit's `TestBinaryRoundTrip`.
#[test]
fn binary_round_trip() {
    let input = binary_records();
    let b = batch(&input);
    let out = parse_batch(&b).unwrap();
    assert_eq!(out.len(), input.len());
    for (i, (a, b)) in input.iter().zip(&out).enumerate() {
        assert_eq!(js(b), js(a), "record {i}");
        assert_eq!(a, b, "record {i} differs");
    }
    // Written again, the same bytes; a BinaryBatch writes them too.
    assert_eq!(batch(&out), b, "written again, other bytes");
    let arcs: Vec<Arc<Record>> = input.iter().cloned().map(Arc::new).collect();
    let mut bb = BinaryBatch::default();
    bb.reset(&arcs);
    assert_eq!(bb.buf, b, "a BinaryBatch writes other bytes");
    // The time's offset is kept.
    let Value::Time(t) = &out[0].after.fields()[12].value else {
        panic!("not a time")
    };
    assert_eq!(t.offset, 8 * 3600);
    let Value::Time(t) = &out[0].after.fields()[13].value else {
        panic!("not a time")
    };
    assert_eq!(t.offset, 0);
}

/// fit's `TestBinaryRecordOf`: a record handed back takes the parts it left as they were from
/// the batch's record, and reads the others.
#[test]
fn binary_record_of() {
    let input: Vec<Arc<Record>> = binary_records().into_iter().map(Arc::new).collect();
    let mut bb = BinaryBatch::default();
    bb.reset(&input);
    let same = (*input[0]).clone();
    let mut changed = (*input[0]).clone();
    changed.namespace = "orders".into();
    changed.after = map(vec![f("id", Value::Int(8))]);
    if let Some(t) = &mut changed.commit_time {
        t.secs += 1;
    }
    changed.position = Some(r#"{"pos":5}"#.into());
    let mut emitted = Vec::new();
    for (i, r) in [&same, &changed, &same].into_iter().enumerate() {
        append_uvarint(&mut emitted, i as u64);
        append_record(&mut emitted, r);
    }
    let mut r = BinaryReader::new(&emitted);
    let mut got = Vec::new();
    while r.more() {
        let u = r.uvarint().unwrap();
        // The third is read as of record 2 of the batch, which it is not.
        got.push(r.record_of(Some(&bb), [0, 0, 2][u as usize]).unwrap());
    }
    assert_eq!(got.len(), 3);
    assert_eq!(got[1].namespace, "orders");
    assert_eq!(got[1].commit_time, changed.commit_time);
    assert_eq!(got[1].position.as_deref(), Some(r#"{"pos":5}"#));
    for (i, want) in [&same, &changed, &same].into_iter().enumerate() {
        assert_eq!(js(&got[i]), js(want), "record {i}");
    }
    bb.clear();
    assert!(
        bb.recs.is_empty() && bb.buf.is_empty(),
        "clear kept the records"
    );
}

fn s(x: &str) -> Vec<u8> {
    let mut b = Vec::new();
    append_str(&mut b, x.as_bytes());
    b
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// fit's `TestBinaryRefused`.
#[test]
fn binary_refused() {
    let good = batch(&binary_records());
    for n in 0..good.len() {
        assert!(parse_batch(&good[..n]).is_err(), "cut to {n} bytes, read");
    }
    let mut more = good.clone();
    more.push(0);
    assert_eq!(parse_batch(&more).unwrap_err(), "more after the batch");

    let rec = |parts: &[&[u8]]| cat(&[&[1], &cat(parts)]);
    let null = [TAG];
    let head = rec(&[&[1, 0], &s(""), &s("")]);
    let tail = cat(&[&s(""), &s(""), &s("")]);
    let value = |v: &[u8]| cat(&[&head, &null, &null, v, &tail]);
    let container = |tag: u8, body: &[u8]| {
        let mut b = vec![tag];
        b.extend_from_slice(&(body.len() as u32).to_le_bytes());
        b.extend_from_slice(body);
        b
    };
    let k = |kind: Kind| TAG + kind as u8;
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (rec(&[&[9, 0], &[0; 10]]), "op 9 is not an operation"),
        (rec(&[&[1, 4], &[0; 10]]), "flags 0x4"),
        (value(&[0x0F]), "a value's tag 0xf"),
        (value(&[0x1D]), "a value's tag 0x1d"),
        (value(&[k(Kind::Bool), 2]), "a bool of 2"),
        (value(&[k(Kind::Float)]), "cut short"),
        (
            value(&cat(&[&[k(Kind::Json)], &s("{")])),
            "a json value that is not JSON",
        ),
        (
            value(&[k(Kind::Time), 0, 0x80, 0x94, 0xeb, 0xdc, 0x03, 0]),
            "a time out of range",
        ),
        (
            value(&[k(Kind::Time), 0, 0, 0x80, 0xa3, 0x15]),
            "a time out of range",
        ),
        (value(&[k(Kind::Date), 0, 13, 1]), "the date 0-13-1"),
        (value(&[k(Kind::Date), 0]), "the date"),
        (
            value(&cat(&[&[CANONICAL], &s(r#"{"int":1"#)])),
            "a value in canonical JSON",
        ),
        (value(&container(k(Kind::Array), &[2, TAG])), "tag 0x0"),
        (
            value(&container(k(Kind::Array), &[1, TAG, TAG])),
            "a array's length is not what it holds",
        ),
        (value(&container(k(Kind::Array), &[1, 0x0F])), "tag 0xf"),
        (value(&[k(Kind::Array), 1, 0]), ""),
        (
            value(&container(k(Kind::Array), &[])),
            "length is not what it holds",
        ),
        (
            value(&container(k(Kind::Map), &[])),
            "length is not what it holds",
        ),
        (value(&[k(Kind::Array), 9, 0, 0, 0]), "cut short"),
        (
            value(&container(k(Kind::Map), &[2, 1, b'a', TAG, 1, b'a', TAG])),
            r#""a" is there twice"#,
        ),
        (
            value(&container(k(Kind::Map), &[1, 1, b'a', 0x0F])),
            "a: a value's tag 0xf",
        ),
        (value(&container(k(Kind::Map), &[1, 5, b'a'])), "cut short"),
        (
            rec(&[
                &[1, 0],
                &s(""),
                &s(""),
                &null,
                &null,
                &null,
                &s("yesterday"),
            ]),
            "commit_time",
        ),
        (
            rec(&[
                &[1, 0],
                &s(""),
                &s(""),
                &null,
                &null,
                &null,
                &s(""),
                &s(""),
                &s("{"),
            ]),
            "position: not JSON",
        ),
        (
            vec![0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02],
            "past 64 bits",
        ),
        // akit's strings are UTF-8: a source that is not is refused (fit keeps Go's bytes).
        (rec(&[&[1, 0], &[1, 0xff], &[0; 10]]), "source is not UTF-8"),
    ];
    for (data, want) in cases {
        let e = parse_batch(&data).unwrap_err();
        assert!(e.contains(want), "{data:x?}: {e}, want {want:?}");
    }
    // Nested deeper than a value may be.
    let mut deep = vec![TAG];
    for _ in 0..=MAX_DEPTH {
        deep = container(k(Kind::Array), &cat(&[&[1], &deep]));
    }
    let e = parse_batch(&value(&deep)).unwrap_err();
    assert!(e.contains("nested too deep"), "{e}");
    // Many fields and long arrays.
    let many: Vec<Field> = (0..512)
        .map(|i| f(&"f".repeat(i), Value::Int(i as i64)))
        .collect();
    let big = Record {
        after: map(many),
        before: Value::Array(vec![Value::Null; 64]),
        ..Record::default()
    };
    let out = parse_batch(&batch(&[big.clone(), big.clone()])).unwrap();
    assert_eq!(out[1].after, big.after);
    assert_eq!(out[1].before, big.before);
    // A name twice among many fields is found too.
    let mut twice: Vec<Field> = (0..40).map(|i| f(&format!("f{i}"), Value::Null)).collect();
    twice.push(f("f3", Value::Null));
    let e = parse_batch(&batch(&[Record {
        after: map(twice),
        ..Record::default()
    }]))
    .unwrap_err();
    assert!(e.contains(r#""f3" is there twice"#), "{e}");
}

/// fit's `TestBinaryValuesCutShort`.
#[test]
fn binary_values_cut_short() {
    for fl in every_kind().fields() {
        let mut b = Vec::new();
        append_value(&mut b, &fl.value);
        for n in 0..b.len() {
            let mut r = BinaryReader::new(&b[..n]);
            assert!(r.value(0).is_err(), "{} cut to {n} bytes: read", fl.name);
        }
    }
    let mut r = BinaryReader::new(&[CANONICAL, 4, b'n']);
    assert!(r.value(0).is_err(), "canonical JSON cut short");
    for tag in [TAG + Kind::Array as u8, TAG + Kind::Map as u8] {
        let mut r = BinaryReader::new(&[tag, 0, 0, 0, 0]);
        assert!(r.value(0).is_err(), "{tag:#x} without its count");
    }
}

/// fit's `TestBinaryCanonical`.
#[test]
fn binary_canonical() {
    let mut b = Vec::new();
    append_uvarint(&mut b, 1);
    b.extend_from_slice(&[1, 0]);
    b.extend(s(""));
    b.extend(s(""));
    b.extend_from_slice(&[TAG, TAG, CANONICAL]);
    b.extend(s(r#"{"map":{"price":{"decimal":"1.20"}}}"#));
    b.extend(s(""));
    b.extend(s(""));
    b.extend(s(""));
    let out = parse_batch(&b).unwrap();
    assert_eq!(
        out[0].after.get("price"),
        Some(&Value::Decimal("1.20".into()))
    );
}

/// fit's form, byte for byte: a record of the tests' written as fit writes it.
#[test]
fn binary_is_fits() {
    let r = Record {
        op: Some(Op::Insert),
        namespace: "n".into(),
        key: map(vec![f("id", Value::Int(-2))]),
        after: Value::Array(vec![Value::Bool(true), Value::Uint(300)]),
        ..Record::default()
    };
    let mut b = Vec::new();
    append_record(&mut b, &r);
    #[rustfmt::skip]
    let want = [
        1, 0, 0, 1, b'n',
        0x1C, 6, 0, 0, 0, 1, 2, b'i', b'd', 0x12, 3,
        0x10,
        0x1B, 6, 0, 0, 0, 2, 0x11, 1, 0x13, 0xac, 0x02,
        0, 0, 0,
    ];
    assert_eq!(b, want);
}
