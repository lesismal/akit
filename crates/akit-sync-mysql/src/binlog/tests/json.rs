//! MySQL's binary JSON and partial JSON updates (fit's `TestJSON`, `TestPartialJSON` and
//! `TestJSONDiffRemoveKey`).

use super::super::json::{
    JNode, JSON_DIFF_INSERT, JSON_DIFF_REMOVE, JSON_DIFF_REPLACE, apply_diff, format_g, parse_json,
    parse_path,
};
use super::super::*;
use super::helpers::*;

fn packed_date_time(y: u64, mo: u64, d: u64, h: u64, mi: u64, s: u64, us: u64) -> u64 {
    let ymd = (y * 13 + mo) << 5 | d;
    let hms = h << 12 | mi << 6 | s;
    (ymd << 17 | hms) << 24 | us
}

#[test]
fn json() {
    let neg_time = (-(((1i64 << 12) | 2 << 6 | 3) << 24)) as u64;
    for (name, doc, want) in [
        (
            "object",
            jdoc(&J::Obj(vec![
                ("a", J::I16(-1)),
                ("bb", J::Str(b"x\"\\\n\r\t\x08\x0c\x01\xc3\xa9".to_vec())),
                ("c", J::Null),
                ("dd", J::Bool(false)),
            ])),
            r#"{"a": -1, "bb": "x\"\\\n\r\t\b\f\u0001é", "c": null, "dd": false}"#.to_owned(),
        ),
        (
            "array",
            jdoc(&J::Arr(vec![
                J::U16(65535),
                J::I32(-5),
                J::U32(5),
                J::I64(-7),
                J::U64(u64::MAX),
                J::F64(1.5),
                J::Arr(vec![]),
                J::Obj(vec![]),
            ])),
            "[65535, -5, 5, -7, 18446744073709551615, 1.5, [], {}]".to_owned(),
        ),
        (
            "large",
            jdoc(&J::Large(Box::new(J::Obj(vec![
                ("k", J::I32(-100_000)),
                ("u", J::U32(100_000)),
                ("s", js("v")),
            ])))),
            r#"{"k": -100000, "u": 100000, "s": "v"}"#.to_owned(),
        ),
        (
            "large array",
            jdoc(&J::Large(Box::new(J::Arr(vec![J::Bool(true), J::I16(3)])))),
            "[true, 3]".to_owned(),
        ),
        (
            "decimal",
            jdoc(&J::Opaque(TYPE_NEWDECIMAL, vec![5, 2, 0x80, 0x0c, 0x22])),
            "12.34".to_owned(),
        ),
        (
            "date",
            jdoc(&J::Opaque(
                TYPE_DATE,
                le(packed_date_time(2024, 2, 29, 0, 0, 0, 0), 8),
            )),
            r#""2024-02-29""#.to_owned(),
        ),
        (
            "datetime",
            jdoc(&J::Opaque(
                TYPE_DATETIME,
                le(packed_date_time(2024, 2, 29, 3, 4, 5, 500_000), 8),
            )),
            r#""2024-02-29 03:04:05.500000""#.to_owned(),
        ),
        (
            "time",
            jdoc(&J::Opaque(TYPE_TIME, le(neg_time, 8))),
            r#""-01:02:03.000000""#.to_owned(),
        ),
        (
            "blob",
            jdoc(&J::Opaque(TYPE_BLOB, vec![1, 2, 3])),
            r#""base64:type252:AQID""#.to_owned(),
        ),
        (
            "bad utf8",
            jdoc(&J::Str(vec![0xff])),
            "\"\u{fffd}\"".to_owned(),
        ),
        (
            "bad utf8 sequence",
            jdoc(&J::Str(vec![b'a', 0xe2, 0x82, b'b'])),
            "\"a\u{fffd}\u{fffd}b\"".to_owned(),
        ),
        (
            "long string",
            jdoc(&js(&"y".repeat(200))),
            format!("\"{}\"", "y".repeat(200)),
        ),
    ] {
        let n = parse_json(&doc);
        assert_eq!(n.map(|n| n.to_text()), Ok(want), "{name}");
    }
    let mut deep = jdoc(&J::Bool(true));
    for _ in 0..=100 {
        deep = jdoc(&J::Arr(vec![J::Raw(deep)]));
    }
    let shared = jdoc(&js(&"z".repeat(100)));
    // Every entry of an array at the same string: the text would grow past what the bytes can
    // mean.
    let n = 200u64;
    let mut big = cat(&[
        &[0x02],
        &le(n, 2),
        &le(4 + 3 * n + shared.len() as u64 - 1, 2),
    ]);
    for _ in 0..n {
        big = cat(&[&big, &[0x0c], &le(4 + 3 * n, 2)]);
    }
    big.extend_from_slice(&shared[1..]);
    for (name, doc) in [
        ("empty", vec![]),
        ("type", vec![0x33]),
        ("literal", vec![0x04, 9]),
        ("short", vec![0x05, 1]),
        ("short u16", vec![0x06, 1]),
        ("short i32", vec![0x07, 1]),
        ("short u32", vec![0x08, 1]),
        ("short i64", vec![0x09, 1]),
        ("short u64", vec![0x0a, 1]),
        ("short double", vec![0x0b, 1]),
        ("nan", cat(&[&[0x0b], &le(f64::NAN.to_bits(), 8)])),
        ("string", vec![0x0c, 5, b'a']),
        ("string length", vec![0x0c, 0x80, 0x80, 0x80, 0x80, 0x80, 1]),
        ("string length end", vec![0x0c, 0x80]),
        ("literal short", vec![0x04]),
        ("opaque", vec![0x0f]),
        ("opaque length", vec![0x0f, TYPE_BLOB, 9]),
        ("opaque decimal", jdoc(&J::Opaque(TYPE_NEWDECIMAL, vec![5]))),
        ("opaque date", jdoc(&J::Opaque(TYPE_DATE, vec![5]))),
        ("container", vec![0x02, 1]),
        ("count", cat(&[&[0x02], &le(9, 2), &le(4, 2)])),
        (
            "key",
            cat(&[
                &[0x00],
                &le(1, 2),
                &le(12, 2),
                &le(50, 2),
                &le(1, 2),
                &[0x04, 0, 0],
            ]),
        ),
        (
            "offset",
            cat(&[&[0x02], &le(1, 2), &le(7, 2), &[0x0c], &le(50, 2)]),
        ),
        (
            "inner",
            cat(&[&[0x02], &le(1, 2), &le(7, 2), &[0x04], &le(9, 2)]),
        ),
        ("deep", deep),
        ("budget", big),
    ] {
        assert!(parse_json(&doc).is_err(), "{name}");
    }
}

#[test]
fn format_float() {
    for (f, want) in [
        (1.5, "1.5"),
        (0.0, "0"),
        (-0.0, "-0"),
        (100.0, "100"),
        (123_456.0, "123456"),
        (1e6, "1e+06"),
        (1.234_567_8e8, "1.2345678e+08"),
        (1e21, "1e+21"),
        (0.0001, "0.0001"),
        (0.000_123, "0.000123"),
        (1.5e-7, "1.5e-07"),
        (-2.5e-300, "-2.5e-300"),
        (3.25, "3.25"),
    ] {
        assert_eq!(format_g(f), want, "{f}");
    }
}

fn diff(op: u8, path: &str, v: Option<J>) -> Vec<u8> {
    let mut b = cat(&[&[op], &lstr(path)]);
    if op != JSON_DIFF_REMOVE {
        b.extend(lbytes(&jdoc(&v.unwrap_or(J::Null))));
    }
    b
}

#[test]
fn partial_json() {
    let mut d = new_decoder();
    must(
        &mut d,
        &event(
            EventType::TABLE_MAP,
            &tm_body(8, "db", "js", &[TYPE_LONG, TYPE_JSON], &[4], &[]),
            true,
        ),
    );
    let before = jdoc(&J::Obj(vec![
        ("a", J::I16(1)),
        ("b", J::Arr(vec![J::Bool(true), J::Bool(false)])),
        ("c", js("x")),
        ("k y", J::I16(2)),
    ]));
    let diffs = cat(&[
        &diff(JSON_DIFF_REPLACE, "$.a", Some(J::I16(5))),
        &diff(JSON_DIFF_INSERT, "$.bb", Some(js("n"))),
        &diff(JSON_DIFF_REMOVE, "$.b[0]", None),
        &diff(JSON_DIFF_INSERT, "$.b[9]", Some(J::I16(3))),
        &diff(JSON_DIFF_REPLACE, r#"$."k y""#, Some(J::Arr(vec![]))),
        &diff(JSON_DIFF_INSERT, "$.b[0]", Some(J::Null)),
    ]);
    let head = cat(&[&[0], &le(1, 4), &le(before.len() as u64, 4), &before]);
    let row = |ds: &[u8]| cat(&[&head, &[1, 1], &[0], &le(1, 4), &le(ds.len() as u64, 4), ds]);
    let ev = event(
        EventType::PARTIAL_UPDATE_ROWS,
        &rows_body(8, true, true, 2, &row(&diffs)),
        true,
    );
    let r = body!(must(&mut d, &ev), Rows);
    assert_eq!(
        r.rows[0].after.as_ref().unwrap()[1].text(),
        r#"{"a": 5, "b": [null, false, 3], "c": "x", "bb": "n", "k y": []}"#
    );
    // A partial update without the value before it (binlog_row_image MINIMAL), and changes
    // that do not apply.
    let no_before = cat(&[
        &le(8, 6),
        &le(0, 2),
        &le(2, 2),
        &lenenc(2),
        &[1],
        &[3],
        &[0],
        &le(1, 4),
        &[1, 1],
        &[0],
        &le(1, 4),
        &le(diffs.len() as u64, 4),
        &diffs,
    ]);
    assert_eq!(
        kind(d.decode(&event(EventType::PARTIAL_UPDATE_ROWS, &no_before, true))),
        Some(ErrorKind::Unsupported)
    );
    for (name, ds) in [
        ("short", le(9, 2)),
        ("op", diff(7, "$.a", None)),
        (
            "value",
            cat(&[&[JSON_DIFF_REPLACE], &lstr("$.a"), &lenenc(0)]),
        ),
        (
            "bad value",
            diff(JSON_DIFF_REPLACE, "$.a", Some(J::Null))[..5].to_vec(),
        ),
        (
            "bad value doc",
            cat(&[&[JSON_DIFF_REPLACE], &lstr("$.a"), &lstr("\x33")]),
        ),
        ("path", diff(JSON_DIFF_REPLACE, "a", Some(J::I16(1)))),
        ("missing", diff(JSON_DIFF_REPLACE, "$.zz", Some(J::I16(1)))),
        (
            "missing parent",
            diff(JSON_DIFF_REPLACE, "$.zz.y", Some(J::I16(1))),
        ),
        ("remove missing", diff(JSON_DIFF_REMOVE, "$.zz", None)),
        ("insert root", diff(JSON_DIFF_INSERT, "$", Some(J::I16(1)))),
        (
            "insert index",
            diff(JSON_DIFF_INSERT, "$[0]", Some(J::I16(1))),
        ),
    ] {
        let b = if name == "short" {
            cat(&[&head, &[1, 1], &[0], &le(1, 4), &ds])
        } else {
            row(&ds)
        };
        assert!(
            d.decode(&event(
                EventType::PARTIAL_UPDATE_ROWS,
                &rows_body(8, true, true, 2, &b),
                true
            ))
            .is_err(),
            "{name}"
        );
    }
    // A bad document before.
    let bad = cat(&[
        &[0],
        &le(1, 4),
        &le(1, 4),
        &[0x33],
        &[1, 1],
        &[0],
        &le(1, 4),
        &le(diffs.len() as u64, 4),
        &diffs,
    ]);
    assert!(
        d.decode(&event(
            EventType::PARTIAL_UPDATE_ROWS,
            &rows_body(8, true, true, 2, &bad),
            true
        ))
        .is_err(),
        "a bad document before"
    );
    // The whole document replaced.
    let doc = apply_diff(
        JNode::Scalar("1".into()),
        JSON_DIFF_REPLACE,
        b"$",
        Some(JNode::Scalar("2".into())),
    );
    assert_eq!(doc.map(|d| d.to_text()), Ok("2".to_owned()));
    for p in ["$.a.b[3]", r#"$."a\"b".c"#, "$[ 2 ]", r#"$."é\x41\101""#] {
        assert!(parse_path(p.as_bytes()).is_ok(), "{p}");
    }
    for p in ["$.\"a", "$[x]", "$[1", "$x", r#"$."\q""#, "$[-1]"] {
        assert!(parse_path(p.as_bytes()).is_err(), "{p}");
    }
}

/// Removing a member of an object drops its key with its value, the others kept in order.
#[test]
fn json_diff_remove_key() {
    let doc = parse_json(&jdoc(&J::Obj(vec![
        ("a", J::I16(1)),
        ("b", js("x")),
        ("c", J::Arr(vec![J::Bool(true)])),
    ])))
    .unwrap();
    let doc = apply_diff(doc, JSON_DIFF_REMOVE, b"$.b", None).unwrap();
    assert_eq!(doc.to_text(), r#"{"a": 1, "c": [true]}"#);
    let doc = apply_diff(doc, JSON_DIFF_REMOVE, b"$.a", None).unwrap();
    assert_eq!(doc.to_text(), r#"{"c": [true]}"#);
}
