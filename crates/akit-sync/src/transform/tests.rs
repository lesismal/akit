//! fit's `sync/transform_test.go`, ported (I171): every transform over every value kind and
//! operation, their params' checks, the key's chain check, and a chain copying a record once.

use std::collections::{BTreeMap, BTreeSet};

use akio_crypto::hash::Sha256;
use akio_crypto::mac::Hmac;

use super::cast::{convert, hex};
use super::*;
use crate::json::tests::every_kind;
use crate::record::Tx;
use crate::value::{Date, Time};
use crate::{Registry, check};

/// An environment variable every test process has, the HMAC key of the tests: Rust's
/// `set_var` is `unsafe`, which akit forbids.
const KEY_ENV: &str = "CARGO_PKG_NAME";

/// Loads the transform `name` with `params`, or returns its error, as fit's `loadTransform`.
fn load_transform(name: &str, params: &str) -> Result<Box<dyn Transform>, String> {
    let src = format!(
        r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}},
		"transforms": [{{"module": {name:?}, "params": {params}}}], "sinks": [{{"name": "m", "sink": {{"module": "memory"}}}}]}}]}}}}"#
    );
    let c = akit_config::from_json(&src, None).map_err(|e| e.to_string())?;
    let t = c.sync.unwrap().pipelines.remove(0).transforms.remove(0);
    match build(&t) {
        Some(Ok(t)) => Ok(t),
        Some(Err((path, e))) => Err(format!("{path}: {e}")),
        None => Err("not a built-in transform".to_owned()),
    }
}

fn must(name: &str, params: &str) -> Box<dyn Transform> {
    load_transform(name, params).unwrap_or_else(|e| panic!("{name} {params}: {e}"))
}

fn apply(t: &mut dyn Transform, r: &Arc<Record>) -> Result<Vec<Arc<Record>>, String> {
    let mut out = Vec::new();
    t.apply(Arc::clone(r), &mut |o| out.push(o))?;
    Ok(out)
}

fn js(v: &Value) -> String {
    v.to_json().unwrap_or_else(|e| format!("error: {e}"))
}

fn jstr(s: &str) -> String {
    let mut b = String::new();
    append_string(&mut b, s);
    b
}

fn text(v: &Value) -> String {
    String::from_utf8_lossy(&text_of(v)).into_owned()
}

fn int_map(pairs: &[(&str, Value)]) -> Value {
    Value::Map(
        pairs
            .iter()
            .map(|(n, v)| Field::new(*n, v.clone()))
            .collect(),
    )
}

/// A row with an id and a field of every kind (fit's `testRow`).
fn test_row() -> Value {
    let mut fs = vec![Field::new("id", Value::Int(7))];
    fs.extend(every_kind().fields().iter().cloned());
    Value::Map(fs)
}

const ALL_OPS: [Op; 5] = [Op::Insert, Op::Update, Op::Delete, Op::Ddl, Op::Message];

/// 2026-11-08T01:02:03Z.
const AT: i64 = 1_794_099_723;

/// A record of each operation, of namespace shop.orders (fit's `opRecords`).
fn op_record(op: Op) -> Arc<Record> {
    let (before, after) = match op {
        Op::Insert => (Value::Null, test_row()),
        Op::Update => (
            int_map(&[
                ("id", Value::Int(7)),
                ("string", Value::String("old".into())),
            ]),
            test_row(),
        ),
        Op::Delete => (test_row(), Value::Null),
        Op::Ddl => (
            Value::Null,
            Value::String("ALTER TABLE orders ADD x INT".into()),
        ),
        Op::Message => (
            Value::Null,
            int_map(&[("line", Value::String("hello".into()))]),
        ),
    };
    let key = if matches!(op, Op::Ddl | Op::Message) {
        Value::Null
    } else {
        int_map(&[("id", Value::Int(7))])
    };
    Arc::new(Record {
        source: "mysql".into(),
        namespace: "shop.orders".into(),
        op: Some(op),
        key,
        before,
        after,
        commit_time: Some(Time::utc(AT, 0)),
        tx: Tx {
            id: "tx1".into(),
            first: true,
            last: true,
        },
        position: Some("1".into()),
        pipeline: None,
        lineage: None,
        origin: crate::Origin::default(),
        sub: 0,
        pos_only: false,
    })
}

/// fit's `TestTextOf`.
#[test]
fn text_of_every_kind() {
    let want: BTreeMap<&str, &str> = [
        ("id", "7"),
        ("null", ""),
        ("true", "true"),
        ("false", "false"),
        ("int", "-9223372036854775808"),
        ("uint", "18446744073709551615"),
        ("float", "-1.25e-300"),
        ("nan", "NaN"),
        ("inf", "+Inf"),
        ("-inf", "-Inf"),
        ("decimal", "-12345678901234567890.0100"),
        ("string", "a \"quoted\"\nline, 中文"),
        ("time", "2026-11-08T10:00:00.0000005+08:00"),
        ("utc", "2026-11-08T02:00:00Z"),
        ("date", "2026-02-28"),
        ("json", r#"{"a":[1,2,{"b":null}]}"#),
        ("array", r#"[{"int":1},"x",[],{"map":{}}]"#),
        ("map", r#"{"map":{"z":{"int":1},"a":{"int":2}}}"#),
    ]
    .into_iter()
    .collect();
    for f in test_row().fields() {
        if f.name == "bytes" {
            assert_eq!(*text_of(&f.value), [0u8, 1, 0xfe, 0xff]);
            continue;
        }
        assert_eq!(text(&f.value), want[f.name.as_str()], "{}", f.name);
    }
}

/// fit's `TestFilter`.
#[test]
fn filter() {
    let cases: &[(&str, &str)] = &[
        (r#"{"ops": ["insert", "delete"]}"#, "insert delete"),
        (
            r#"{"ops": ["ddl"], "action": "drop"}"#,
            "insert update delete message",
        ),
        (
            r#"{"namespaces": ["shop.*"]}"#,
            "insert update delete ddl message",
        ),
        (
            r#"{"namespaces": ["other.*", "shop.ord?rs"]}"#,
            "insert update delete ddl message",
        ),
        (r#"{"exclude_namespaces": ["*.orders"]}"#, ""),
        (
            r#"{"namespaces": ["shop.*"], "exclude_namespaces": ["shop.items"]}"#,
            "insert update delete ddl message",
        ),
        (r#"{"where": [{"field": "string", "equals": "old"}]}"#, ""),
        (
            r#"{"where": [{"field": "string", "in": ["x", "a \"quoted\"\nline, 中文"]}]}"#,
            "insert update delete",
        ),
        (
            r#"{"where": [{"field": "line", "present": true}]}"#,
            "message",
        ),
        (
            r#"{"where": [{"field": "line", "present": false}]}"#,
            "insert update delete ddl",
        ),
        (r#"{"where": [{"field": "null", "present": true}]}"#, ""),
        (
            r#"{"where": [{"field": "id", "equals": "7"}, {"field": "true", "equals": "true"}], "ops": ["update", "delete"]}"#,
            "update delete",
        ),
        (
            r#"{"where": [{"field": "id", "equals": "7"}], "action": "drop"}"#,
            "ddl message",
        ),
    ];
    for (params, keeps) in cases {
        let mut f = must("filter", params);
        let mut kept = Vec::new();
        for op in ALL_OPS {
            let r = op_record(op);
            let out = apply(f.as_mut(), &r).unwrap();
            if out.len() == 1 {
                assert!(
                    Arc::ptr_eq(&out[0], &r),
                    "{params}: a filter changed the record"
                );
                kept.push(op.name());
            }
        }
        assert_eq!(kept.join(" "), *keeps, "{params}");
    }
    // Every kind but bytes, whose text JSON cannot hold, equals its text, and is present but
    // for null.
    let r = op_record(Op::Insert);
    for fl in r.after.fields() {
        let mut f = must(
            "filter",
            &format!(
                r#"{{"where": [{{"field": {:?}, "present": {}}}]}}"#,
                fl.name,
                !fl.value.is_null()
            ),
        );
        assert_eq!(
            apply(f.as_mut(), &r).unwrap().len(),
            1,
            "{}: present",
            fl.name
        );
        if fl.name == "bytes" || fl.value.is_null() {
            continue;
        }
        let mut f = must(
            "filter",
            &format!(
                r#"{{"where": [{{"field": {:?}, "equals": {}}}]}}"#,
                fl.name,
                jstr(&text(&fl.value))
            ),
        );
        assert_eq!(
            apply(f.as_mut(), &r).unwrap().len(),
            1,
            "{}: equals",
            fl.name
        );
    }
}

/// fit's `TestRoute`.
#[test]
fn route() {
    let cases: &[(&str, &str, &str)] = &[
        (
            r#"{"map": {"shop.orders": "orders"}}"#,
            "shop.orders",
            "orders",
        ),
        (
            r#"{"map": {"shop.items": "items"}}"#,
            "shop.orders",
            "shop.orders",
        ),
        (
            r#"{"map": {"shop.items": "items"}, "unmatched": "drop"}"#,
            "shop.orders",
            "",
        ),
        (
            r#"{"rules": [{"match": "shop.*", "to": "{first}-{rest}"}]}"#,
            "shop.orders",
            "shop-orders",
        ),
        (
            r#"{"rules": [{"match": "a.*", "to": "x"}, {"match": "*.*", "to": "idx_{last}"}]}"#,
            "shop.orders",
            "idx_orders",
        ),
        (
            r#"{"rules": [{"match": "*", "to": "{namespace}"}]}"#,
            "logs",
            "logs",
        ),
        (
            r#"{"rules": [{"match": "*", "to": "{first}/{rest}/{last}"}]}"#,
            "logs",
            "logs//logs",
        ),
        (
            r#"{"map": {"shop.orders": "o"}, "rules": [{"match": "*", "to": "x"}]}"#,
            "shop.orders",
            "o",
        ),
    ];
    for (params, ns, want) in cases {
        let mut rt = must("route", params);
        for op in ALL_OPS {
            let mut r = op_record(op);
            Arc::make_mut(&mut r).namespace = (*ns).to_owned();
            let out = apply(rt.as_mut(), &r).unwrap();
            let got = out.first().map_or("", |o| o.namespace.as_str());
            assert_eq!(got, *want, "{params} {op}");
            assert_eq!(
                r.namespace, *ns,
                "{params} {op}: the source's record changed"
            );
        }
    }
}

/// fit's `TestFields`.
#[test]
#[allow(clippy::too_many_lines)]
fn fields() {
    let r = Arc::new(Record {
        op: Some(Op::Update),
        key: int_map(&[
            ("id", Value::Int(1)),
            ("region", Value::String("eu".into())),
        ]),
        before: int_map(&[("id", Value::Int(1)), ("a", Value::Int(2))]),
        after: int_map(&[
            ("id", Value::Int(1)),
            ("a", Value::Int(3)),
            (
                "meta",
                int_map(&[("x", Value::Bool(true)), ("y", Value::Null)]),
            ),
            ("b", Value::String("s".into())),
        ]),
        ..Record::default()
    });
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            r#"{"drop": ["a", "id"]}"#,
            r#"{"map":{}}"#,
            r#"{"map":{"meta":{"map":{"x":true,"y":null}},"b":"s"}}"#,
            "",
        ),
        (
            r#"{"keep": ["a"]}"#,
            r#"{"map":{"a":{"int":2}}}"#,
            r#"{"map":{"a":{"int":3}}}"#,
            "",
        ),
        (
            r#"{"rename": {"id": "order_id", "a": "id"}}"#,
            r#"{"map":{"order_id":{"int":1},"id":{"int":2}}}"#,
            r#"{"map":{"order_id":{"int":1},"id":{"int":3},"meta":{"map":{"x":true,"y":null}},"b":"s"}}"#,
            r#"{"map":{"order_id":{"int":1},"region":"eu"}}"#,
        ),
        (
            r#"{"unnest": ["meta"]}"#,
            r#"{"map":{"id":{"int":1},"a":{"int":2}}}"#,
            r#"{"map":{"id":{"int":1},"a":{"int":3},"x":true,"y":null,"b":"s"}}"#,
            "",
        ),
        (
            r#"{"nest": [{"into": "meta", "fields": ["a", "b"]}]}"#,
            r#"{"map":{"id":{"int":1},"meta":{"map":{"a":{"int":2}}}}}"#,
            r#"{"map":{"id":{"int":1},"meta":{"map":{"x":true,"y":null,"a":{"int":3},"b":"s"}}}}"#,
            "",
        ),
        (
            r#"{"nest": [{"into": "n", "fields": ["zz"]}]}"#,
            r#"{"map":{"id":{"int":1},"a":{"int":2}}}"#,
            "",
            "",
        ),
        (
            r#"{"set": {"region": "eu", "v": {"int": 2}, "a": null}}"#,
            r#"{"map":{"id":{"int":1},"a":null,"region":"eu","v":{"int":2}}}"#,
            r#"{"map":{"id":{"int":1},"a":null,"meta":{"map":{"x":true,"y":null}},"b":"s","region":"eu","v":{"int":2}}}"#,
            "",
        ),
        (
            r#"{"unnest": ["meta"], "rename": {"x": "flag"}, "keep": ["id", "flag"], "set": {"k": true}}"#,
            r#"{"map":{"id":{"int":1},"k":true}}"#,
            r#"{"map":{"id":{"int":1},"flag":true,"k":true}}"#,
            "",
        ),
    ];
    for (params, before, after, key) in cases {
        let mut f = must("fields", params);
        let out = apply(f.as_mut(), &r).unwrap_or_else(|e| panic!("{params}: {e}"));
        assert_eq!(out.len(), 1);
        let after = if after.is_empty() {
            js(&r.after)
        } else {
            (*after).to_owned()
        };
        let key = if key.is_empty() {
            js(&r.key)
        } else {
            (*key).to_owned()
        };
        assert_eq!(js(&out[0].before), *before, "{params}: before");
        assert_eq!(js(&out[0].after), after, "{params}: after");
        assert_eq!(js(&out[0].key), key, "{params}: key");
    }
    // Every operation: a delete keeps its key whatever fields drops.
    let mut f = must("fields", r#"{"drop": ["id"], "keep": []}"#);
    for op in ALL_OPS {
        let rec = op_record(op);
        let out = apply(f.as_mut(), &rec).unwrap();
        assert!(out.len() == 1 && out[0].key == rec.key, "{op}");
        assert!(row_of(&out[0]).get("id").is_none(), "{op}: id kept");
        if op == Op::Ddl {
            assert_eq!(out[0].after, rec.after, "a ddl's statement changed");
        }
    }
    let failing: &[(&str, &str)] = &[
        (
            r#"{"rename": {"a": "b"}}"#,
            "renamed to b, which the row has already",
        ),
        (r#"{"unnest": ["b"]}"#, "a string, not a map to unnest"),
        (
            r#"{"nest": [{"into": "b", "fields": ["a"]}]}"#,
            "a string, not a map to nest into",
        ),
        (
            r#"{"nest": [{"into": "meta", "fields": ["x2"]}], "unnest": ["meta"]}"#,
            "",
        ),
    ];
    for (params, want) in failing {
        let got = apply(must("fields", params).as_mut(), &r);
        match (want.is_empty(), got) {
            (true, Ok(_)) => {}
            (false, Err(e)) if e.contains(want) => {}
            (_, got) => panic!("{params}: {got:?}"),
        }
    }
    let bad = Arc::new(Record {
        op: Some(Op::Insert),
        after: int_map(&[
            ("x", Value::Int(1)),
            ("meta", int_map(&[("x", Value::Int(2))])),
        ]),
        ..Record::default()
    });
    let e = apply(must("fields", r#"{"unnest": ["meta"]}"#).as_mut(), &bad).unwrap_err();
    assert!(e.contains("in the row already"), "{e}");
    let e = apply(
        must("fields", r#"{"nest": [{"into": "meta", "fields": ["x"]}]}"#).as_mut(),
        &bad,
    )
    .unwrap_err();
    assert!(e.contains("in meta already"), "{e}");
}

/// fit's `TestKey`.
#[test]
fn key() {
    for f in test_row().fields() {
        if f.value.is_null() {
            continue;
        }
        let mut k = must(
            "key",
            &format!(r#"{{"fields": [{:?}], "format": "value"}}"#, f.name),
        );
        for op in ALL_OPS {
            let rec = op_record(op);
            let got = apply(k.as_mut(), &rec);
            match op {
                Op::Ddl => assert!(Arc::ptr_eq(&got.unwrap()[0], &rec), "a ddl"),
                Op::Message => {
                    let e = got.unwrap_err();
                    assert!(
                        e.contains("missing or null"),
                        "a message without {}: {e}",
                        f.name
                    );
                }
                // The update's row is after, which has every field.
                _ => {
                    let out = got.unwrap_or_else(|e| panic!("{op} {}: {e}", f.name));
                    assert_eq!(out[0].key, f.value, "{op} {}", f.name);
                }
            }
        }
    }
    let cases: &[(&str, &str)] = &[
        (
            r#"{"fields": ["string", "id"]}"#,
            r#"{"map":{"string":"a \"quoted\"\nline, 中文","id":{"int":7}}}"#,
        ),
        (
            r#"{"fields": ["id", "date", "decimal"], "format": "join"}"#,
            r#""7:2026-02-28:-12345678901234567890.0100""#,
        ),
        (
            r#"{"fields": ["id", "true"], "format": "join", "separator": "/"}"#,
            r#""7/true""#,
        ),
    ];
    for (params, want) in cases {
        let out = apply(must("key", params).as_mut(), &op_record(Op::Insert)).unwrap();
        assert_eq!(js(&out[0].key), *want, "{params}");
    }
    // A delete whose before lacks the fields keeps its key; one with no key fails, as an insert
    // would.
    let mut k = must("key", r#"{"fields": ["region"]}"#);
    let mut del = op_record(Op::Delete);
    let out = apply(k.as_mut(), &del).unwrap();
    assert!(Arc::ptr_eq(&out[0], &del), "a delete lost its key");
    Arc::make_mut(&mut del).key = Value::Null;
    assert!(
        apply(k.as_mut(), &del).is_err(),
        "a delete with no key and no fields"
    );
    assert!(
        apply(k.as_mut(), &op_record(Op::Insert)).is_err(),
        "an insert without the field"
    );
}

/// fit's `TestCast`: the table of every kind to every type.
#[test]
#[allow(clippy::too_many_lines)]
fn cast() {
    // 2026-11-08T23:30:00+08:00
    let at = Time {
        secs: akit_observe::time::days_from_civil(2026, 11, 8) * 86_400 + 23 * 3600 + 1800
            - 8 * 3600,
        nanos: 0,
        offset: 8 * 3600,
    };
    let all = [
        Value::Null,
        Value::Bool(true),
        Value::Int(-3),
        Value::Uint(3),
        Value::Float(2.5),
        Value::Decimal("4.00".into()),
        Value::String("12".into()),
        Value::Bytes(b"ab".to_vec()),
        Value::Time(at),
        Value::Date(Date::new(2026, 11, 8)),
        Value::Json(r#"{"a":1}"#.into()),
        Value::Array(vec![Value::Int(1)]),
        int_map(&[("a", Value::Int(1))]),
    ];
    let e = "error";
    let want: &[(&str, [&str; 13])] = &[
        (
            "string",
            [
                "null",
                r#""true""#,
                r#""-3""#,
                r#""3""#,
                r#""2.5""#,
                r#""4.00""#,
                r#""12""#,
                r#""ab""#,
                r#""2026-11-08T23:30:00+08:00""#,
                r#""2026-11-08""#,
                r#""{\"a\":1}""#,
                e,
                e,
            ],
        ),
        (
            "int",
            [
                "null",
                r#"{"int":1}"#,
                r#"{"int":-3}"#,
                r#"{"int":3}"#,
                e,
                r#"{"int":4}"#,
                r#"{"int":12}"#,
                e,
                e,
                e,
                e,
                e,
                e,
            ],
        ),
        (
            "uint",
            [
                "null",
                r#"{"uint":1}"#,
                e,
                r#"{"uint":3}"#,
                e,
                r#"{"uint":4}"#,
                r#"{"uint":12}"#,
                e,
                e,
                e,
                e,
                e,
                e,
            ],
        ),
        (
            "float",
            [
                "null",
                r#"{"float":1}"#,
                r#"{"float":-3}"#,
                r#"{"float":3}"#,
                r#"{"float":2.5}"#,
                r#"{"float":4}"#,
                r#"{"float":12}"#,
                e,
                e,
                e,
                e,
                e,
                e,
            ],
        ),
        (
            "decimal",
            [
                "null",
                e,
                r#"{"decimal":"-3"}"#,
                r#"{"decimal":"3"}"#,
                r#"{"decimal":"2.5"}"#,
                r#"{"decimal":"4.00"}"#,
                r#"{"decimal":"12"}"#,
                e,
                e,
                e,
                e,
                e,
                e,
            ],
        ),
        ("bool", ["null", "true", e, e, e, e, e, e, e, e, e, e, e]),
        (
            "bytes",
            [
                "null",
                e,
                e,
                e,
                e,
                r#"{"bytes":"NC4wMA=="}"#,
                r#"{"bytes":"MTI="}"#,
                r#"{"bytes":"YWI="}"#,
                e,
                e,
                r#"{"bytes":"eyJhIjoxfQ=="}"#,
                e,
                e,
            ],
        ),
        (
            "time",
            [
                "null",
                e,
                r#"{"time":"1969-12-31T23:59:57Z"}"#,
                r#"{"time":"1970-01-01T00:00:03Z"}"#,
                e,
                e,
                e,
                e,
                r#"{"time":"2026-11-08T23:30:00+08:00"}"#,
                r#"{"time":"2026-11-08T00:00:00Z"}"#,
                e,
                e,
                e,
            ],
        ),
        (
            "date",
            [
                "null",
                e,
                e,
                e,
                e,
                e,
                e,
                e,
                r#"{"date":"2026-11-08"}"#,
                r#"{"date":"2026-11-08"}"#,
                e,
                e,
                e,
            ],
        ),
        (
            "json",
            [
                "null",
                r#"{"json":true}"#,
                r#"{"json":-3}"#,
                r#"{"json":3}"#,
                r#"{"json":2.5}"#,
                r#"{"json":4.00}"#,
                r#"{"json":12}"#,
                e,
                r#"{"json":"2026-11-08T23:30:00+08:00"}"#,
                r#"{"json":"2026-11-08"}"#,
                r#"{"json":{"a":1}}"#,
                r#"{"json":[1]}"#,
                r#"{"json":{"a":1}}"#,
            ],
        ),
    ];
    let cast_to = |v: &Value, to: &str| -> String {
        match convert(v, kind_named(to).unwrap()) {
            Ok(v) => js(&v),
            Err(_) => "error".to_owned(),
        }
    };
    for (to, ws) in want {
        for (v, w) in all.iter().zip(ws) {
            assert_eq!(cast_to(v, to), *w, "{} to {to}", js(v));
        }
    }
    let more: &[(Value, &str, &str)] = &[
        (Value::String("true".into()), "bool", "true"),
        (Value::String("yes".into()), "bool", e),
        (Value::Int(0), "bool", "false"),
        (Value::Int(2), "bool", e),
        (
            Value::String("2026-11-08T01:02:03.5Z".into()),
            "time",
            r#"{"time":"2026-11-08T01:02:03.5Z"}"#,
        ),
        (
            Value::String("2026-11-08".into()),
            "date",
            r#"{"date":"2026-11-08"}"#,
        ),
        (Value::String("x".into()), "time", e),
        (Value::String("x".into()), "date", e),
        (Value::String("x".into()), "json", e),
        (Value::String("[1]".into()), "json", r#"{"json":[1]}"#),
        (
            Value::String("-1.50".into()),
            "decimal",
            r#"{"decimal":"-1.50"}"#,
        ),
        (Value::String("1e3".into()), "decimal", e),
        (Value::String("x".into()), "float", e),
        (Value::Uint(u64::MAX), "int", e),
        (Value::Int(-1), "uint", e),
        (Value::Float(1e30), "int", e),
        (Value::Float(-2.0), "int", r#"{"int":-2}"#),
        (Value::Float(f64::NAN), "decimal", e),
        (Value::Float(f64::INFINITY), "json", e),
        (Value::String("-12.0".into()), "int", r#"{"int":-12}"#),
        (Value::String("99999999999999999999".into()), "int", e),
        (Value::String("-99999999999999999999".into()), "int", e),
        (Value::String("1.5".into()), "int", e),
        (Value::Uint(u64::MAX), "time", e),
        (Value::Bytes(vec![0xff]), "string", e),
        (Value::Bytes(b"{}".to_vec()), "json", r#"{"json":{}}"#),
        (
            int_map(&[
                ("b", Value::Bytes(vec![1])),
                ("n", Value::Null),
                ("d", Value::Date(Date::new(2026, 1, 2))),
            ]),
            "json",
            r#"{"json":{"b":"AQ==","n":null,"d":"2026-01-02"}}"#,
        ),
        // Beyond fit's table: the edges of the integer and float casts.
        (
            Value::Float(-9.223_372_036_854_776e18),
            "int",
            r#"{"int":-9223372036854775808}"#,
        ),
        (Value::Float(1.844_674_407_370_955_2e19), "uint", e),
        (Value::String("+5".into()), "uint", r#"{"uint":5}"#),
        (Value::String("++5".into()), "uint", e),
        (Value::String("1e400".into()), "float", e),
        (Value::String("-inf".into()), "float", r#"{"float":"-Inf"}"#),
        (
            Value::Float(1e21),
            "decimal",
            r#"{"decimal":"1000000000000000000000"}"#,
        ),
        (Value::String(".5".into()), "decimal", r#"{"decimal":".5"}"#),
        (Value::String(".".into()), "decimal", e),
    ];
    for (v, to, w) in more {
        assert_eq!(cast_to(v, to), *w, "{} to {to}", js(v));
    }
    // Times past the ends of the calendar are clamped, never a panic.
    for v in [Value::Int(i64::MIN), Value::Int(i64::MAX)] {
        let t = convert(&v, Kind::Time).unwrap();
        assert_eq!(convert(&t, Kind::Date).unwrap().kind(), Kind::Date);
        assert!(convert(&t, Kind::String).is_ok());
    }
    // A record's rows and key are cast; one it cannot fails the record.
    let mut c = must("cast", r#"{"fields": {"id": "string", "uint": "decimal"}}"#);
    for op in ALL_OPS {
        let rec = op_record(op);
        let out = apply(c.as_mut(), &rec).unwrap_or_else(|e| panic!("{op}: {e}"));
        if let Some(v) = row_of(&out[0]).get("id") {
            assert_eq!(v.kind(), Kind::String, "{op}: id");
        }
        if let Some(v) = out[0].key.get("id") {
            assert_eq!(v.kind(), Kind::String, "{op}: the key's id");
        }
        if op == Op::Ddl {
            assert!(Arc::ptr_eq(&out[0], &rec), "a ddl copied");
        }
    }
    let e = apply(
        must("cast", r#"{"fields": {"string": "int"}}"#).as_mut(),
        &op_record(Op::Insert),
    )
    .unwrap_err();
    assert!(e.contains("after: field string:"), "{e}");
}

/// A hash of a text, in hex.
type Hasher<'a> = &'a dyn Fn(&[u8]) -> String;

/// fit's `TestMask`.
#[test]
fn mask() {
    let secret = std::env::var(KEY_ENV).unwrap();
    let mac = |s: &[u8]| {
        hex(Hmac::<Sha256>::new(secret.as_bytes())
            .chain(s)
            .finalize()
            .as_ref())
    };
    let sum = |s: &[u8]| hex(Sha256::digest(s).as_ref());
    let names: Vec<String> = test_row().fields().iter().map(|f| jstr(&f.name)).collect();
    let names = format!("[{}]", names.join(","));
    let cases: Vec<(String, Option<Hasher<'_>>)> = vec![
        (
            format!(r#"{{"fields": {names}, "key_env": "{KEY_ENV}"}}"#),
            Some(&mac),
        ),
        (
            format!(r#"{{"fields": {names}, "with": "sha256"}}"#),
            Some(&sum),
        ),
        (format!(r#"{{"fields": {names}, "with": "null"}}"#), None),
    ];
    for (params, hash) in &cases {
        let mut m = must("mask", params);
        for op in ALL_OPS {
            let rec = op_record(op);
            let out = apply(m.as_mut(), &rec).unwrap();
            let o = &out[0];
            for (was, now) in [(&rec.before, &o.before), (&rec.after, &o.after)] {
                if was.kind() != Kind::Map {
                    assert_eq!(was, now, "{op}: not a map, changed");
                    continue;
                }
                for (i, f) in was.fields().iter().enumerate() {
                    let got = &now.fields()[i].value;
                    let want = match hash {
                        _ if f.name == "line" => f.value.clone(),
                        Some(h) if !f.value.is_null() => Value::String(h(&text_of(&f.value))),
                        _ => Value::Null,
                    };
                    assert_eq!(*got, want, "{op} {}", f.name);
                }
            }
            if !matches!(op, Op::Ddl | Op::Message) {
                let id = o.key.get("id").unwrap();
                assert_eq!(
                    hash.is_none(),
                    *id == Value::Int(7),
                    "{op}: the key {}",
                    js(&o.key)
                );
            }
        }
    }
    let refused: &[(&str, &str)] = &[
        (r#"{"fields": ["a"]}"#, "needs key_env"),
        (
            r#"{"fields": ["a"], "key_env": "AKIT_TEST_UNSET_KEY_7Q"}"#,
            "is not set",
        ),
        (
            r#"{"fields": ["a"], "key_env": "1X"}"#,
            "not an environment variable",
        ),
        (
            r#"{"fields": ["a"], "with": "sha256", "key_env": "X"}"#,
            "key_env is for hmac_sha256",
        ),
        (r#"{"fields": []}"#, "no fields"),
    ];
    for (params, want) in refused {
        let e = load_transform("mask", params).err().unwrap_or_default();
        assert!(e.contains(want), "{params}: {e}");
    }
}

/// fit's `TestEnvelope`.
#[test]
#[allow(clippy::too_many_lines)]
fn envelope() {
    let small = |op: Op| {
        let mut r = (*op_record(op)).clone();
        if !r.before.is_null() {
            r.before = int_map(&[("id", Value::Int(7)), ("a", Value::Int(1))]);
        }
        if matches!(op, Op::Insert | Op::Update) {
            r.after = int_map(&[("id", Value::Int(7)), ("a", Value::Int(2))]);
        }
        Arc::new(r)
    };
    let src = r#""source":{"map":{"name":"mysql","namespace":"shop.orders","db":"shop","table":"orders","ts_ms":{"int":1794099723000}}},"#;
    let tail = r#""ts_ms":{"int":1794099723000},"transaction":{"map":{"id":"tx1"}}}}"#;
    let cases: Vec<(&str, [String; 3])> = vec![
        (
            "{}",
            [
                r#"insert:{"map":{"id":{"int":7},"a":{"int":2}}}"#.to_owned(),
                r#"update:{"map":{"id":{"int":7},"a":{"int":2}}}"#.to_owned(),
                r#"delete:{"map":{"id":{"int":7},"a":{"int":1}}}"#.to_owned(),
            ],
        ),
        (
            r#"{"meta": {"op": "__op", "deleted": "__deleted", "namespace": "__table", "commit_time": "ts", "tx_id": "tx", "source": "a"}, "deletes": "rewrite"}"#,
            [
                r#"insert:{"map":{"id":{"int":7},"a":"mysql","__op":"insert","__table":"shop.orders","ts":{"time":"2026-11-08T01:02:03Z"},"tx":"tx1","__deleted":false}}"#.to_owned(),
                r#"update:{"map":{"id":{"int":7},"a":"mysql","__op":"update","__table":"shop.orders","ts":{"time":"2026-11-08T01:02:03Z"},"tx":"tx1","__deleted":false}}"#.to_owned(),
                r#"update:{"map":{"id":{"int":7},"a":"mysql","__op":"delete","__table":"shop.orders","ts":{"time":"2026-11-08T01:02:03Z"},"tx":"tx1","__deleted":true}}"#.to_owned(),
            ],
        ),
        (
            r#"{"shape": "pair", "deletes": "drop", "meta": {"op": "op"}}"#,
            [
                r#"insert:{"map":{"before":null,"after":{"map":{"id":{"int":7},"a":{"int":2}}},"op":"insert"}}"#.to_owned(),
                r#"update:{"map":{"before":{"map":{"id":{"int":7},"a":{"int":1}}},"after":{"map":{"id":{"int":7},"a":{"int":2}}},"op":"update"}}"#.to_owned(),
                String::new(),
            ],
        ),
        (
            r#"{"shape": "debezium"}"#,
            [
                format!(r#"insert:{{"map":{{"before":null,"after":{{"map":{{"id":{{"int":7}},"a":{{"int":2}}}}}},{src}"op":"c",{tail}"#),
                format!(r#"update:{{"map":{{"before":{{"map":{{"id":{{"int":7}},"a":{{"int":1}}}}}},"after":{{"map":{{"id":{{"int":7}},"a":{{"int":2}}}}}},{src}"op":"u",{tail}"#),
                format!(r#"delete:{{"map":{{"before":{{"map":{{"id":{{"int":7}},"a":{{"int":1}}}}}},"after":null,{src}"op":"d",{tail}"#),
            ],
        ),
    ];
    for (params, want) in &cases {
        let mut e = must("envelope", params);
        for op in ALL_OPS {
            let r = small(op);
            let out = apply(e.as_mut(), &r).unwrap_or_else(|e| panic!("{params} {op}: {e}"));
            if matches!(op, Op::Ddl | Op::Message) {
                assert!(
                    out.len() == 1 && Arc::ptr_eq(&out[0], &r),
                    "{params}: {op} changed"
                );
                continue;
            }
            let got = match out.first() {
                Some(o) => {
                    assert!(
                        o.before.is_null() && o.key == r.key,
                        "{params} {op}: before or key"
                    );
                    format!(
                        "{}:{}",
                        o.op.map(Op::name).unwrap_or_default(),
                        js(&o.after)
                    )
                }
                None => String::new(),
            };
            let i = ALL_OPS.iter().position(|o| *o == op).unwrap();
            assert_eq!(got, want[i], "{params} {op}");
        }
    }
    // A flat delete without before is its key; a row that is not a map fails.
    let mut e = must("envelope", r#"{"meta": {"deleted": "d"}}"#);
    let mut r = small(Op::Delete);
    Arc::make_mut(&mut r).before = Value::Null;
    let out = apply(e.as_mut(), &r).unwrap();
    assert_eq!(js(&out[0].after), r#"{"map":{"id":{"int":7},"d":true}}"#);
    let mut r = small(Op::Insert);
    Arc::make_mut(&mut r).after = Value::String("x".into());
    assert!(apply(e.as_mut(), &r).is_err(), "a string row");
}

/// fit's `TestTransformParams`.
#[test]
fn transform_params() {
    let cases: &[(&str, &str, &str)] = &[
        ("filter", "{}", "needs namespaces"),
        ("filter", r#"{"namespaces": ["["]}"#, r#""[" is not a glob"#),
        (
            "filter",
            r#"{"ops": ["upsert"]}"#,
            r#""upsert" is not one of"#,
        ),
        ("filter", r#"{"where": [{"field": "a"}]}"#, "exactly one of"),
        (
            "filter",
            r#"{"where": [{"field": "a", "equals": "1", "present": true}]}"#,
            "exactly one of",
        ),
        ("filter", r#"{"where": [{"equals": "1"}]}"#, "field"),
        ("route", "{}", "needs map or rules"),
        ("route", r#"{"map": {"a": ""}}"#, "an empty namespace"),
        (
            "route",
            r#"{"rules": [{"match": "*", "to": "{table}"}]}"#,
            "starts none of",
        ),
        (
            "route",
            r#"{"rules": [{"match": "*", "to": ""}]}"#,
            "an empty template",
        ),
        (
            "route",
            r#"{"rules": [{"match": "[", "to": "x"}]}"#,
            "not a glob",
        ),
        ("fields", "{}", "needs unnest"),
        (
            "fields",
            r#"{"drop": ["a"], "keep": ["b"]}"#,
            "drop or keep",
        ),
        (
            "fields",
            r#"{"rename": {"a": "c", "b": "c"}}"#,
            "both renamed to c",
        ),
        ("fields", r#"{"rename": {"a": ""}}"#, "an empty name"),
        (
            "fields",
            r#"{"nest": [{"into": "a", "fields": ["a"]}]}"#,
            "into itself",
        ),
        ("fields", r#"{"set": {"a": 5}}"#, "canonical JSON"),
        ("key", r#"{"fields": []}"#, "no fields"),
        ("key", r#"{"fields": ["a", "a"]}"#, "named twice"),
        (
            "key",
            r#"{"fields": ["a", "b"], "format": "value"}"#,
            "a single field",
        ),
        (
            "cast",
            r#"{"fields": {"a": "text"}}"#,
            r#""text" is not one of"#,
        ),
        ("cast", r#"{"fields": {}}"#, "no fields"),
        (
            "envelope",
            r#"{"meta": {"lsn": "x"}}"#,
            r#""lsn" is not one of"#,
        ),
        ("envelope", r#"{"meta": {"op": ""}}"#, "an empty name"),
        (
            "envelope",
            r#"{"shape": "debezium", "meta": {"op": "o"}}"#,
            "meta is for flat and pair",
        ),
        (
            "envelope",
            r#"{"deletes": "rewrite"}"#,
            "needs meta's deleted",
        ),
        // Beyond fit's table: akit reads the params strictly.
        ("key", r#"{"fields": ["a"], "sep": ":"}"#, "unknown field"),
        ("filter", r#"{"ops": "insert"}"#, "expected an array"),
    ];
    for (module, params, want) in cases {
        let e = load_transform(module, params).err().unwrap_or_default();
        assert!(e.contains(want), "{module} {params}: {e}");
    }
}

/// Loads a config of `transforms` and checks it as `akit validate` does.
fn check_transforms(transforms: &str) -> Result<(), String> {
    let src = format!(
        r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "transforms": [{transforms}], "sinks": [{{"name": "m", "sink": {{"module": "memory"}}}}]}}]}}}}"#
    );
    let c = akit_config::from_json(&src, None).map_err(|e| e.to_string())?;
    check(c.sync.as_ref(), &Registry::standard()).map_err(|e| e.to_string())
}

/// fit's `TestKeyAfterRemoval`: a key built from a field a transform before it removes is
/// refused, and one built before it is not.
#[test]
fn key_after_removal() {
    let cases: Vec<(String, &str)> = vec![
        (
            r#"{"module": "fields", "params": {"drop": ["id"]}}, {"module": "key", "params": {"fields": ["id"]}}"#.into(),
            r#"the key's field "id" is gone after transform 0 (fields)"#,
        ),
        (
            r#"{"module": "fields", "params": {"keep": ["a"]}}, {"module": "key", "params": {"fields": ["id"]}}"#.into(),
            r#""id" is gone"#,
        ),
        (
            r#"{"module": "fields", "params": {"rename": {"id": "x"}}}, {"module": "key", "params": {"fields": ["id"]}}"#.into(),
            r#""id" is gone"#,
        ),
        (
            r#"{"module": "fields", "params": {"nest": [{"into": "m", "fields": ["id"]}]}}, {"module": "key", "params": {"fields": ["id"]}}"#.into(),
            r#""id" is gone"#,
        ),
        (
            r#"{"module": "fields", "params": {"unnest": ["id"]}}, {"module": "key", "params": {"fields": ["id"]}}"#.into(),
            r#""id" is gone"#,
        ),
        (
            r#"{"module": "mask", "params": {"fields": ["id"], "with": "null"}}, {"module": "key", "params": {"fields": ["id"]}}"#.into(),
            r#""id" is gone after transform 0 (mask)"#,
        ),
        (
            r#"{"module": "envelope", "params": {"shape": "pair"}}, {"module": "key", "params": {"fields": ["id"]}}"#.into(),
            r#""id" is gone"#,
        ),
        (
            r#"{"module": "key", "params": {"fields": ["id"]}}, {"module": "fields", "params": {"drop": ["id"]}}"#.into(),
            "",
        ),
        (
            r#"{"module": "fields", "params": {"rename": {"id": "x", "x": "id"}, "drop": ["y"], "set": {"z": 1}}}, {"module": "key", "params": {"fields": ["id"]}}"#.into(),
            "canonical",
        ),
        (
            r#"{"module": "fields", "params": {"rename": {"id": "x", "x": "id"}, "drop": ["y"]}}, {"module": "key", "params": {"fields": ["id"]}}"#.into(),
            "",
        ),
        (
            format!(
                r#"{{"module": "fields", "params": {{"keep": ["a"], "set": {{"id": "1"}}}}}}, {{"module": "mask", "params": {{"fields": ["id"], "key_env": "{KEY_ENV}"}}}}, {{"module": "envelope", "params": {{}}}}, {{"module": "key", "params": {{"fields": ["id"]}}}}"#
            ),
            "",
        ),
    ];
    for (transforms, want) in &cases {
        let got = check_transforms(transforms);
        match (want.is_empty(), got) {
            (true, Ok(())) => {}
            (false, Err(e)) if e.contains(want) => {}
            (_, got) => panic!("{transforms}: {got:?}"),
        }
    }
}

/// The transforms of every kind, in order (fit's `chain`).
fn chain() -> Vec<Box<dyn Transform>> {
    [
        (
            "filter",
            r#"{"exclude_namespaces": ["other.*"]}"#.to_owned(),
        ),
        (
            "route",
            r#"{"rules": [{"match": "shop.*", "to": "{rest}"}]}"#.to_owned(),
        ),
        (
            "fields",
            r#"{"rename": {"string": "text"}, "drop": ["nan"], "set": {"region": "eu"}}"#
                .to_owned(),
        ),
        (
            "key",
            r#"{"fields": ["id", "region"], "format": "join"}"#.to_owned(),
        ),
        ("cast", r#"{"fields": {"uint": "decimal"}}"#.to_owned()),
        (
            "mask",
            format!(r#"{{"fields": ["text"], "key_env": "{KEY_ENV}"}}"#),
        ),
        ("envelope", r#"{"meta": {"op": "__op"}}"#.to_owned()),
    ]
    .iter()
    .map(|(m, p)| must(m, p))
    .collect()
}

/// Puts `r` through `ts` as the pipeline's dispatcher does, noting each record a transform
/// hands on.
fn run_chain(
    ts: &mut [Box<dyn Transform>],
    r: &Arc<Record>,
    emitted: &mut dyn FnMut(&Arc<Record>),
) -> Result<Vec<Arc<Record>>, String> {
    let mut outs = vec![Arc::clone(r)];
    for t in ts {
        let mut next = Vec::new();
        for o in outs {
            t.apply(o, &mut |x| {
                emitted(&x);
                next.push(x);
            })?;
        }
        outs = next;
    }
    Ok(outs)
}

/// fit's `TestChainCopiesOnce`: a chain of every transform copies a record of each operation
/// once, and leaves the source's record as it was read. A copy is a record allocation of its
/// own: the records emitted are counted by where they are.
#[test]
fn chain_copies_once() {
    let mut ts = chain();
    for op in ALL_OPS {
        let r = op_record(op);
        let was = r.to_json().unwrap();
        let mut copies = BTreeSet::new();
        let got = run_chain(&mut ts, &r, &mut |o| {
            if !Arc::ptr_eq(o, &r) {
                copies.insert(Arc::as_ptr(o) as usize);
            }
        });
        let outs = match got {
            Err(e) if op == Op::Message && e.contains("missing or null") => continue,
            got => got.unwrap_or_else(|e| panic!("{op}: {e}")),
        };
        assert!(
            copies.len() == 1
                && outs.len() == 1
                && copies.contains(&(Arc::as_ptr(&outs[0]) as usize)),
            "{op}: {} copies",
            copies.len()
        );
        assert_eq!(
            r.to_json().unwrap(),
            was,
            "{op}: the source's record changed"
        );
        if op == Op::Insert {
            assert_ne!(outs[0].to_json().unwrap(), was, "unchanged");
        }
    }
    // Transforms that change only the record copy it once, and change the copy in place.
    let mut ts = vec![
        must("filter", r#"{"ops": ["insert"]}"#),
        must("route", r#"{"map": {"shop.orders": "orders"}}"#),
        must("route", r#"{"map": {"orders": "o"}}"#),
        must("filter", r#"{"where": [{"field": "id", "present": true}]}"#),
    ];
    let r = op_record(Op::Insert);
    for _ in 0..100 {
        let mut copies = BTreeSet::new();
        let outs = run_chain(&mut ts, &r, &mut |o| {
            if !Arc::ptr_eq(o, &r) {
                copies.insert(Arc::as_ptr(o) as usize);
            }
        })
        .unwrap();
        assert_eq!(copies.len(), 1);
        assert_eq!(outs[0].namespace, "o");
        assert_eq!(r.namespace, "shop.orders");
    }
}
