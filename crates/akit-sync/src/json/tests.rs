//! fit's `sync/json_test.go`, ported, and the bytes fit writes for each kind.

use super::*;
use crate::value::{Date, Field, Kind as VKind, Time};

fn f(name: &str, v: Value) -> Field {
    Field::new(name, v)
}

/// fit's `everyKind`.
pub(crate) fn every_kind() -> Value {
    Value::Map(vec![
        f("null", Value::Null),
        f("true", Value::Bool(true)),
        f("false", Value::Bool(false)),
        f("int", Value::Int(i64::MIN)),
        f("uint", Value::Uint(u64::MAX)),
        f("float", Value::Float(-1.25e-300)),
        f("nan", Value::Float(f64::NAN)),
        f("inf", Value::Float(f64::INFINITY)),
        f("-inf", Value::Float(f64::NEG_INFINITY)),
        f(
            "decimal",
            Value::Decimal("-12345678901234567890.0100".into()),
        ),
        f("string", Value::String("a \"quoted\"\nline, 中文".into())),
        f("bytes", Value::Bytes(vec![0, 1, 0xfe, 0xff])),
        // 2026-11-08T10:00:00.0000005+08:00
        f(
            "time",
            Value::Time(Time {
                secs: 1_794_103_200,
                nanos: 500,
                offset: 8 * 3600,
            }),
        ),
        f("utc", Value::Time(Time::utc(1_794_103_200, 0))),
        f("date", Value::Date(Date::new(2026, 2, 28))),
        f("json", Value::Json(r#"{"a":[1,2,{"b":null}]}"#.into())),
        f(
            "array",
            Value::Array(vec![
                Value::Int(1),
                Value::String("x".into()),
                Value::Array(vec![]),
                Value::Map(vec![]),
            ]),
        ),
        f(
            "map",
            Value::Map(vec![f("z", Value::Int(1)), f("a", Value::Int(2))]),
        ),
    ])
}

/// What fit's `Value.MarshalJSON` writes for [`every_kind`], byte for byte.
const EVERY_KIND_JSON: &str = r#"{"map":{"null":null,"true":true,"false":false,"int":{"int":-9223372036854775808},"uint":{"uint":18446744073709551615},"float":{"float":-1.25e-300},"nan":{"float":"NaN"},"inf":{"float":"+Inf"},"-inf":{"float":"-Inf"},"decimal":{"decimal":"-12345678901234567890.0100"},"string":"a \"quoted\"\nline, 中文","bytes":{"bytes":"AAH+/w=="},"time":{"time":"2026-11-08T10:00:00.0000005+08:00"},"utc":{"time":"2026-11-08T02:00:00Z"},"date":{"date":"2026-02-28"},"json":{"json":{"a":[1,2,{"b":null}]}},"array":[{"int":1},"x",[],{"map":{}}],"map":{"map":{"z":{"int":1},"a":{"int":2}}}}}"#;

/// fit's `TestValueRoundTrip`.
#[test]
fn value_round_trip() {
    let v = every_kind();
    let b = v.to_json().unwrap();
    assert_eq!(b, EVERY_KIND_JSON);
    let w = Value::from_json(&b).unwrap_or_else(|e| panic!("{e} in {b}"));
    assert_eq!(v, w, "round trip changed it:\n{b}");
    assert_eq!(b, w.to_json().unwrap(), "not canonical");
    assert_eq!(w.get("map").unwrap().fields()[0].name, "z");
    for fl in w.fields() {
        assert_ne!(fl.value.kind().name(), "unknown", "{}", fl.name);
    }
}

/// fit's `TestRecordRoundTrip`.
#[test]
fn record_round_trip() {
    let r = Record {
        source: "generate".into(),
        namespace: "db.t".into(),
        op: Some(Op::Update),
        key: Value::Map(vec![f("id", Value::Int(7))]),
        before: Value::Map(vec![
            f("id", Value::Int(7)),
            f("v", Value::String("a".into())),
        ]),
        after: every_kind(),
        // 2026-11-08T01:02:03.000000004Z
        commit_time: Some(Time::utc(1_794_099_723, 4)),
        tx: Tx {
            id: "gtid:5".into(),
            first: true,
            last: false,
        },
        position: Some(r#"{ "file": "binlog.000001", "offset": 42 }"#.into()),
        pipeline: None,
        lineage: None,
        origin: crate::Origin::default(),
        sub: 0,
        pos_only: false,
    };
    let b = r.to_json().unwrap();
    assert!(
        b.starts_with(r#"{"source":"generate","namespace":"db.t","op":"update","key":{"map":{"id":{"int":7}}},"#),
        "{b}"
    );
    assert!(
        b.ends_with(r#","commit_time":"2026-11-08T01:02:03.000000004Z","tx":{"id":"gtid:5","first":true},"position":{"file":"binlog.000001","offset":42}}"#),
        "{b}"
    );
    let got = Record::from_json(&b).unwrap_or_else(|e| panic!("{e} in {b}"));
    assert_eq!(
        (&got.source, &got.namespace, got.op),
        (&r.source, &r.namespace, r.op)
    );
    assert_eq!(
        (&got.key, &got.before, &got.after),
        (&r.key, &r.before, &r.after)
    );
    assert_eq!((got.commit_time, &got.tx), (r.commit_time, &r.tx));
    assert_eq!(
        got.position.as_deref(),
        Some(r#"{"file":"binlog.000001","offset":42}"#)
    );
    let empty = Record::from_json(r#"{"op":"message","after":"a line"}"#).unwrap();
    assert_eq!(empty.op, Some(Op::Message));
    assert_eq!(empty.after.text(), "a line");
    assert!(empty.key.is_null());
    // A tx of a last record alone, and one of no ID.
    let t = Record {
        tx: Tx {
            id: String::new(),
            first: true,
            last: true,
        },
        ..Record::default()
    };
    assert_eq!(t.to_json().unwrap(), r#"{"tx":{"first":true,"last":true}}"#);
}

/// fit's `TestJSONRefused`.
#[test]
fn json_refused() {
    for s in [
        "5",
        r#"{"int":"5"}"#,
        r#"{"int":5,"uint":5}"#,
        r#"{"thing":1}"#,
        r#"{"map":{"a":null,"a":null}}"#,
        r#"{"bytes":"!!"}"#,
        r#"{"time":"yesterday"}"#,
        r#"{"date":"2026-13-01"}"#,
        r#"{"float":"Inf"}"#,
        "[1",
        "null null",
        "{}",
        r#"{"int":5.5}"#,
        r#"{"uint":-1}"#,
        r#"{"float":1e400}"#,
    ] {
        assert!(Value::from_json(s).is_err(), "{s}: no error");
    }
    for s in [
        r#"{"op":"upsert"}"#,
        r#"{"who":1}"#,
        r#"{"commit_time":"x"}"#,
        "[]",
    ] {
        assert!(Record::from_json(s).is_err(), "{s}: no error");
    }
    assert!(
        Value::Json("{bad".into()).to_json().is_err(),
        "a bad JSON value was written"
    );
    let e = Record {
        position: Some("{bad".into()),
        ..Record::default()
    }
    .to_json()
    .unwrap_err();
    assert!(e.contains("position"), "{e}");
    let e = Value::from_json("5").unwrap_err();
    assert!(e.contains("does not say its kind"), "{e}");
}

/// fit's `TestValueAccessors`.
#[test]
fn value_accessors() {
    assert!(Value::Bool(true).as_bool());
    assert_eq!(Value::Int(-3).as_int(), -3);
    assert_eq!(Value::Uint(3).as_uint(), 3);
    assert!((Value::Float(1.5).as_float() - 1.5).abs() < f64::EPSILON);
    assert_eq!(Value::String("s".into()).text(), "s");
    assert_eq!(Value::Int(1).text(), "");
    assert_eq!(Value::String("s".into()).as_int(), 0);
    assert_eq!(Value::Int(1).as_uint(), 0);
    assert!(Value::Int(1).get("x").is_none());
    assert_ne!(
        Value::Time(Time {
            secs: 0,
            nanos: 0,
            offset: 3600
        }),
        Value::Time(Time::utc(0, 0)),
        "times of different offsets are equal"
    );
    assert_eq!(Value::Int(1).kind(), VKind::Int);
    let r = Record {
        after: every_kind(),
        ..Record::default()
    };
    assert!(r.size() > crate::record::RECORD_OVERHEAD);
}

/// Floats as Go's `strconv.FormatFloat(f, 'g', -1, 64)` writes them.
#[test]
fn floats_as_go() {
    for (f, want) in [
        (0.0, "0"),
        (-0.0, "-0"),
        (1.5, "1.5"),
        (0.25, "0.25"),
        (100.0, "100"),
        (123_456.0, "123456"),
        (1e6, "1e+06"),
        (1_234_567.0, "1.234567e+06"),
        (1e20, "1e+20"),
        (0.0001, "0.0001"),
        (0.00001, "1e-05"),
        (1.5e-7, "1.5e-07"),
        (-1.25e-300, "-1.25e-300"),
        (1.7976931348623157e308, "1.7976931348623157e+308"),
        (12.75, "12.75"),
    ] {
        let mut b = String::new();
        append_float(&mut b, f);
        assert_eq!(b, want, "{f}");
    }
}

/// Times and dates read as Go reads them.
#[test]
fn times() {
    let t = parse_time("2026-11-08T10:00:00.5+08:00").unwrap();
    assert_eq!(
        (t.secs, t.nanos, t.offset),
        (1_794_103_200, 500_000_000, 28_800)
    );
    let mut b = String::new();
    append_time(&mut b, &t);
    assert_eq!(b, "2026-11-08T10:00:00.5+08:00");
    for bad in [
        "2026-11-08",
        "2026-11-08T10:00:00",
        "2026-11-31T10:00:00Z",
        "2026-11-08T24:00:00Z",
        "2026-11-08T10:00:00.Z",
        "2026-11-08T10:00:00+0800",
        "2026-11-08t10:00:00Z",
    ] {
        assert!(parse_time(bad).is_err(), "{bad}");
    }
    assert_eq!(parse_date("2024-02-29").unwrap(), Date::new(2024, 2, 29));
    assert!(parse_date("2026-02-29").is_err());
    // Go's time.Date carries a day past the month's end on.
    assert_eq!(Date::new(2026, 1, 365), Date::new(2026, 12, 31));
}

/// JSON compacted and indented as Go's `json.Compact` and `json.Indent` write it.
#[test]
fn compact_and_indent() {
    assert_eq!(
        compact(" { \"a\" : [ 1 , \"x y\" ] , \"b\":{} } ").unwrap(),
        r#"{"a":[1,"x y"],"b":{}}"#
    );
    assert_eq!(
        indent(r#"{"a":[1,"x,y"],"b":{},"c":[]}"#, "  "),
        "{\n  \"a\": [\n    1,\n    \"x,y\"\n  ],\n  \"b\": {},\n  \"c\": []\n}"
    );
    assert_eq!(
        escape_html(r#"{"a":"<&>"}"#),
        r#"{"a":"\u003c\u0026\u003e"}"#
    );
    let mut b = String::new();
    append_string(&mut b, "<a&b>\u{1}\u{2028}");
    assert_eq!(b, r#""\u003ca\u0026b\u003e\u0001\u2028""#);
    assert!(parse(&"[".repeat(MAX_DEPTH + 1)).is_err());
}
