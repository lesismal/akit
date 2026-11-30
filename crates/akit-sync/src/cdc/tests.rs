//! fit's `sync/kafka/codecs_test.go` and `debezium_encode_test.go`, ported (I192b), and fit's
//! bytes: `testdata/golden-*.jsonl` were written by fit's codecs (a Go program run against fit's
//! `sync/kafka` at the commit akit ports, with `TZ=UTC`): records of every kind encoded by
//! `canal_json` and `debezium`, and TiCDC's messages, hand-made edges and mutations of each
//! (bytes changed, messages cut) decoded by `canal_json`, `debezium` and `ticdc_simple`. akit's
//! codecs give the same bytes and the same records, or fail where fit's fail.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

use std::sync::Arc;

use akio_crypto::base64::STANDARD;
use akit_observe::Zone;

use super::*;
use crate::connector::Codec;
use crate::json::{Kind as JKind, Node, parse};
use crate::record::{Op, Record};
use crate::value::{Date, Field, Time, Value};

const CANAL: &str = include_str!("testdata/ticdc-canal-json.jsonl");
const SIMPLE: &str = include_str!("testdata/ticdc-simple.jsonl");
const DEBEZIUM: &str = include_str!("testdata/ticdc-debezium.jsonl");
const GOLDEN_ENCODE: &str = include_str!("testdata/golden-encode.jsonl");
const GOLDEN_DECODE: &str = include_str!("testdata/golden-decode.jsonl");

fn member<'n>(n: &'n Node, k: &str) -> Option<&'n Node> {
    match &n.kind {
        JKind::Obj(m) => m.iter().find(|(name, _)| name == k).map(|(_, v)| v),
        _ => None,
    }
}

fn s_of(n: &Node, k: &str) -> String {
    match member(n, k).map(|v| &v.kind) {
        Some(JKind::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

fn i_of(n: &Node, k: &str, src: &str) -> i64 {
    member(n, k).map_or(0, |v| v.raw(src).parse().unwrap())
}

/// A TiCDC v8.5.3 message the interop test's setup recorded (fit's `sample`).
struct Sample {
    key: Option<String>,
    value: String,
}

fn samples(data: &str) -> Vec<Sample> {
    data.lines()
        .filter(|l| !l.is_empty())
        .map(|l| {
            let n = parse(l).unwrap();
            Sample {
                key: match member(&n, "key").map(|v| &v.kind) {
                    Some(JKind::Str(s)) => Some(s.clone()),
                    _ => None,
                },
                value: s_of(&n, "value"),
            }
        })
        .collect()
}

fn decode_all(c: &dyn Codec, ss: &[Sample]) -> Vec<Record> {
    let mut out = Vec::new();
    for s in ss {
        c.decode(s.value.as_bytes(), &mut |r| out.push(r))
            .unwrap_or_else(|e| panic!("{}: {e}", s.value));
    }
    out
}

fn js(v: &Value) -> String {
    v.to_json().unwrap()
}

fn get<'v>(row: &'v Value, name: &str) -> &'v Value {
    row.get(name)
        .unwrap_or_else(|| panic!("no {name} in {}", js(row)))
}

fn decode(c: &dyn Codec, msg: &str) -> Result<Vec<Record>, String> {
    let mut out = Vec::new();
    c.decode(msg.as_bytes(), &mut |r| out.push(r))?;
    Ok(out)
}

fn encode(c: &dyn Codec, recs: &[Record]) -> Result<Vec<u8>, String> {
    let recs: Vec<Arc<Record>> = recs.iter().cloned().map(Arc::new).collect();
    let mut b = Vec::new();
    c.encode(&mut b, &recs)?;
    Ok(b)
}

/// fit's `checkFirstRow`: the sample's first row, as every codec should read it, but for
/// `ENUM`, `SET` and `BIT`, which the formats write differently.
fn check_first_row(row: &Value, skip: &[&str]) {
    let want = [
        ("id", r#"{"int":1}"#),
        ("tiny", r#"{"int":-5}"#),
        ("f", r#"{"float":1.5}"#),
        ("d", r#"{"float":2.25}"#),
        ("vc", r#""héllo""#),
        ("txt", r#""text""#),
        ("bin", r#"{"bytes":"AP8Q"}"#),
        ("blb", r#"{"bytes":"3q2+7w=="}"#),
        ("dt", r#"{"time":"2024-02-03T04:05:06.123456Z"}"#),
        ("ts", r#"{"time":"2024-02-03T04:05:06.789Z"}"#),
        ("dte", r#"{"date":"2024-02-03"}"#),
        ("tm", r#""-12:34:56""#),
        ("yr", r#"{"int":2024}"#),
        ("nul", "null"),
    ];
    for (k, w) in want {
        if skip.contains(&k) {
            continue;
        }
        assert_eq!(js(get(row, k)), w, "{k}");
    }
}

fn ops(recs: &[Record]) -> String {
    recs.iter()
        .map(|r| r.op.map_or("", Op::name))
        .collect::<Vec<_>>()
        .join(",")
}

/// fit's `TestCanalJSONTiCDC`.
#[test]
fn canal_json_ticdc() {
    let c = CanalJsonCodec::named("").unwrap();
    let recs = decode_all(&c, &samples(CANAL));
    assert_eq!(
        ops(&recs),
        "insert,insert,delete,update,insert,delete,ddl,insert"
    );
    let first = &recs[0];
    assert_eq!(first.namespace, "s.t");
    assert_eq!(js(&first.key), r#"{"map":{"id":{"int":1}}}"#);
    assert_eq!(first.tx.id, "470326864360767496");
    assert_eq!(first.commit_time, Some(tso_time(470_326_864_360_767_496)));
    assert_eq!(
        unix_milli(first.commit_time.as_ref().unwrap()),
        470_326_864_360_767_496i64 >> 18
    );
    check_first_row(&first.after, &[]);
    for (k, w) in [
        ("u", r#"{"uint":4000000000}"#),
        ("dec1", r#"{"decimal":"-123.4500"}"#),
        ("bt", r#"{"uint":682}"#),
        ("en", r#""2""#),
        ("st", r#""3""#),
        ("js", r#"{"json":{"a":[1,2.5,"s"]}}"#),
    ] {
        assert_eq!(js(get(&first.after, k)), w, "{k}");
    }
    let up = &recs[3];
    assert_eq!(js(get(&up.before, "vc")), r#""héllo""#);
    assert_eq!(js(get(&up.after, "vc")), r#""bye""#);
    assert_eq!(js(get(&up.after, "u")), r#"{"uint":7}"#);
    let del = &recs[2];
    assert_eq!(js(&del.key), r#"{"map":{"id":{"int":2}}}"#);
    assert!(del.after.is_null() && !del.before.is_null());
    let ddl = &recs[6];
    assert!(get(&ddl.after, "sql").text().starts_with("ALTER TABLE"));

    // Encoded and read again: the same rows, keys and operations, ENUM and SET aside.
    for r in [first, up, del, ddl, &recs[7]] {
        let b = encode(&c, std::slice::from_ref(r)).unwrap();
        let back = decode(&c, std::str::from_utf8(&b).unwrap()).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].op, r.op);
        assert_eq!(back[0].namespace, r.namespace);
        if r.op != Some(Op::Ddl) {
            assert_eq!(back[0].key, r.key, "{}", String::from_utf8_lossy(&b));
            assert_eq!(back[0].after, r.after, "{}", String::from_utf8_lossy(&b));
        }
    }
}

/// fit's `TestCanalJSONEdges`.
#[test]
fn canal_json_edges() {
    let c = CanalJsonCodec::default();
    for bad in [
        "{",
        r#"{"type":"QUERYX"}"#,
        r#"{"type":"INSERT"}"#,
        r#"{"type":"INSERT","data":{}}"#,
        r#"{"type":"INSERT","data":[1]}"#,
        r#"{"type":"INSERT","data":[{"a":"1"}],"old":"x"}"#,
        r#"{"type":"INSERT","data":[{"a":"1""#,
    ] {
        assert!(decode(&c, bad).is_err(), "{bad} decoded");
    }
    // Canal's own form: types with their lengths, a binary column as ISO-8859-1, no TiDB
    // extension, the update's old with its changed columns alone, a table without a key.
    let msg = r#"{"database":"d","table":"x","pkNames":null,"isDdl":false,"type":"UPDATE","es":1700000000000,
        "mysqlType":{"a":"int(11) unsigned","b":"varbinary(4)","c":"varchar(4)","t":"datetime(3)"},
        "data":[{"a":"5","b":"ÿ\u0001","c":"x","t":"2024-01-02 03:04:05.5"}],"old":[{"c":"y"}]}"#;
    let c = CanalJsonCodec::named("Asia/Shanghai").unwrap();
    let r = &decode(&c, msg).unwrap()[0];
    assert!(r.key.is_null() && r.tx.id.is_empty());
    assert_eq!(
        unix_milli(r.commit_time.as_ref().unwrap()),
        1_700_000_000_000
    );
    assert_eq!(
        js(&r.after),
        r#"{"map":{"a":{"uint":5},"b":{"bytes":"/wE="},"c":"x","t":{"time":"2024-01-02T03:04:05.5+08:00"}}}"#
    );
    assert_eq!(js(get(&r.before, "c")), r#""y""#);
    assert_eq!(js(get(&r.before, "a")), r#"{"uint":5}"#);
    assert!(CanalJsonCodec::named("Nowhere/Never").is_err());
    // Every kind encodes; a record with no row does not.
    let row = Value::Map(vec![
        Field::new("b", Value::Bool(true)),
        Field::new("f", Value::Bool(false)),
        Field::new("n", Value::Null),
        Field::new("a", Value::Array(vec![Value::Int(1)])),
        Field::new(
            "m",
            Value::Map(vec![Field::new("x", Value::String("y".into()))]),
        ),
        Field::new("j", Value::Json(r#"{"z":1}"#.into())),
        Field::new("d", Value::Date(Date::new(2024, 2, 3))),
        Field::new(
            "t",
            Value::Time(at_local(
                akit_observe::time::days_from_civil(2024, 2, 3) * 86_400 + 4 * 3600 + 5 * 60 + 6,
                0,
                &Zone::utc(),
            )),
        ),
    ]);
    let b = encode(
        &CanalJsonCodec::default(),
        &[Record {
            namespace: "nodot".into(),
            op: Some(Op::Message),
            after: row,
            ..Record::default()
        }],
    )
    .unwrap();
    let s = String::from_utf8(b).unwrap();
    assert!(
        s.contains(r#""data":[{"b":"1","f":"0","n":null,"a":"[1]","m":"{\"x\":\"y\"}","j":"{\"z\":1}","d":"2024-02-03","t":"2024-02-03 04:05:06"}]"#),
        "{s}"
    );
    assert!(
        s.contains(r#""database":"""#) && s.contains(r#""es":0"#),
        "{s}"
    );
    let mut b = b"kept".to_vec();
    let insert = Arc::new(Record {
        op: Some(Op::Insert),
        ..Record::default()
    });
    assert!(CanalJsonCodec::default().encode(&mut b, &[insert]).is_err());
    assert_eq!(b, b"kept", "an error leaves the buffer as it was");
    // A delete of a key alone.
    let b = encode(
        &CanalJsonCodec::default(),
        &[Record {
            namespace: "d.t".into(),
            op: Some(Op::Delete),
            key: Value::Map(vec![Field::new("id", Value::Int(3))]),
            ..Record::default()
        }],
    )
    .unwrap();
    let s = String::from_utf8(b).unwrap();
    assert!(
        s.contains(r#""type":"DELETE""#) && s.contains(r#""data":[{"id":"3"}]"#),
        "{s}"
    );
}

/// fit's `TestSimpleTiCDC`.
#[test]
fn simple_ticdc() {
    let c = TicdcSimpleCodec::named("").unwrap();
    let ss = samples(SIMPLE);
    let recs = decode_all(&c, &ss);
    let got = ops(&recs);
    assert!(
        got == "insert,insert,delete,update,insert,delete,ddl,insert,ddl"
            || got == "insert,insert,delete,update,insert,delete,ddl,insert",
        "{got}"
    );
    let first = &recs[0];
    check_first_row(&first.after, &[]);
    for (k, w) in [
        ("u", r#"{"uint":4000000000}"#),
        ("dec1", r#"{"decimal":"-123.4500"}"#),
        ("bt", r#"{"uint":682}"#),
        ("en", r#""b""#),
        ("st", r#""x,y""#),
        ("js", r#"{"json":{"a":[1,2.5,"s"]}}"#),
    ] {
        assert_eq!(js(get(&first.after, k)), w, "{k}");
    }
    assert_eq!(first.namespace, "s.t");
    assert_eq!(js(&first.key), r#"{"map":{"id":{"int":1}}}"#);
    assert_eq!(first.tx.id, "470326864360767496");
    assert_eq!(first.after.fields()[0].name, "id", "the table's order");
    assert_eq!(js(&recs[2].key), r#"{"map":{"id":{"int":2}}}"#);
    assert!(recs[2].after.is_null());
    assert_eq!(js(get(&recs[7].after, "extra")), r#"{"int":10}"#);

    // Without the bootstrap: text, no key; a table given by set_table.
    let fresh = TicdcSimpleCodec::default();
    let rows = decode(&fresh, &ss[2].value).unwrap();
    assert!(rows[0].key.is_null());
    assert_eq!(js(get(&rows[0].after, "id")), r#""1""#);
    assert_eq!(
        js(get(&rows[0].after, "ts")),
        r#"{"time":"2024-02-03T04:05:06.789Z"}"#
    );
    fresh.set_table(
        "s.t",
        SimpleTable {
            key: Some(vec!["id".into()]),
            columns: vec![
                SimpleColumn {
                    name: "id".into(),
                    typ: MysqlType::parse("bigint"),
                    elements: Vec::new(),
                },
                SimpleColumn {
                    name: "en".into(),
                    typ: MysqlType::parse("enum"),
                    elements: vec!["a".into()],
                },
                SimpleColumn {
                    name: "st".into(),
                    typ: MysqlType::parse("set"),
                    elements: Vec::new(),
                },
            ],
        },
    );
    let rows = decode(&fresh, &ss[2].value).unwrap();
    assert_eq!(js(&rows[0].key), r#"{"map":{"id":{"int":1}}}"#);
    assert_eq!(js(get(&rows[0].after, "en")), r#""2""#);
    assert_eq!(js(get(&rows[0].after, "st")), r#""""#);
    assert_eq!(rows[0].after.fields()[0].name, "id");
    assert_eq!(rows[0].after.fields().len(), 20);
    assert!(encode(&c, &recs[..1]).is_err());
    assert!(TicdcSimpleCodec::named("Nowhere/Never").is_err());
    for bad in [
        "{",
        r#"{"type":"OTHER"}"#,
        r#"{"type":"INSERT","database":"a","table":"b"}"#,
        r#"{"type":"INSERT","data":[1]}"#,
        r#"{"type":"INSERT","data":{"a":1"#,
        r#"{"type":"UPDATE","data":{"a":"1"},"old":[1]}"#,
    ] {
        assert!(decode(&c, bad).is_err(), "{bad} decoded");
    }
    // A DDL of a table not seen, named by its schema; an ENUM's 0; a zone that does not load.
    let ddl = decode(&c, r#"{"type":"CREATE","sql":"CREATE TABLE x.y (a int)","tableSchema":{"schema":"x","table":"y","columns":[{"name":"e","dataType":{"mysqlType":"enum","elements":["p"]}}],"indexes":[{"unique":true,"columns":["e"]}]}}"#).unwrap();
    assert_eq!(ddl[0].namespace, "x.y");
    assert_eq!(ddl[0].op, Some(Op::Ddl));
    let ins = decode(&c, r#"{"type":"INSERT","database":"x","table":"y","data":{"e":"0","z":{"location":"Not/AZone","value":"2024-01-01 00:00:00"},"w":{"location":"UTC","value":"bad"}}}"#).unwrap();
    assert_eq!(
        js(&ins[0].after),
        r#"{"map":{"e":"","z":{"time":"2024-01-01T00:00:00Z"},"w":"bad"}}"#
    );
    assert_eq!(js(&ins[0].key), r#"{"map":{"e":""}}"#);
}

/// The simple codec's tables are bounded.
#[test]
fn simple_tables_bounded() {
    let c = TicdcSimpleCodec::default();
    for i in 0..MAX_SIMPLE_TABLES {
        c.set_table(&format!("d.t{i}"), SimpleTable::default());
    }
    c.set_table("d.over", SimpleTable::default());
    assert!(c.table("d.over").is_none());
    c.set_table(
        "d.t0",
        SimpleTable {
            key: Some(vec!["k".into()]),
            ..SimpleTable::default()
        },
    );
    assert_eq!(c.table("d.t0").unwrap().key, Some(vec!["k".into()]));
}

/// fit's `TestDebeziumTiCDC`.
#[test]
fn debezium_ticdc() {
    let c = DebeziumCodec;
    let ss = samples(DEBEZIUM);
    let recs = decode_all(&c, &ss);
    assert_eq!(recs.len(), 7);
    let first = &recs[0];
    check_first_row(&first.after, &["bin", "blb"]);
    for (k, w) in [
        ("u", r#"{"int":4000000000}"#),
        ("dec1", r#"{"float":-123.45}"#),
        ("bt", r#"{"uint":682}"#),
        ("en", r#""b""#),
        ("st", r#""x,y""#),
        ("js", r#"{"json":{"a":[1,2.5,"s"]}}"#),
    ] {
        assert_eq!(js(get(&first.after, k)), w, "{k}");
    }
    assert_eq!(first.namespace, "s.t");
    assert_eq!(first.tx.id, "470326864360767496");
    assert_eq!(first.op, Some(Op::Insert));
    assert_eq!(recs[3].op, Some(Op::Update));
    assert_eq!(recs[2].op, Some(Op::Delete));
    assert!(!recs[2].before.is_null());
    let k = c
        .decode_key(ss[0].key.as_deref().unwrap().as_bytes())
        .unwrap()
        .unwrap();
    assert_eq!(js(&k), r#"{"map":{"id":{"int":1}}}"#);
    assert!(c.decode_key(b"{").unwrap().is_err());

    // Without a schema, a transaction ID, a schema in the source; encoded and read back.
    let ev = r#"{"before":null,"after":{"id":3,"v":"x"},"op":"r","ts_ms":5,"source":{"db":"d","schema":"public","table":"t"},"transaction":{"id":"tx1"}}"#;
    let r = decode(&c, ev).unwrap().remove(0);
    assert_eq!(r.namespace, "public.t");
    assert_eq!(r.tx.id, "tx1");
    assert_eq!(unix_milli(r.commit_time.as_ref().unwrap()), 5);
    assert_eq!(js(&r.after), r#"{"map":{"id":{"int":3},"v":"x"}}"#);
    for op in [Op::Insert, Op::Update, Op::Delete, Op::Message] {
        let mut rec = Record {
            namespace: "d.t".into(),
            op: Some(op),
            after: r.after.clone(),
            before: r.after.clone(),
            commit_time: Some(time_millis(9)),
            ..Record::default()
        };
        if op == Op::Insert {
            rec.before = Value::Null;
            rec.commit_time = None;
        }
        let b = encode(&c, std::slice::from_ref(&rec)).unwrap();
        let back = decode(&c, std::str::from_utf8(&b).unwrap()).unwrap();
        assert_eq!(back[0].namespace, "d.t");
        assert_eq!(back[0].after, rec.after);
        assert_eq!(back[0].before, rec.before);
    }
    assert!(
        encode(
            &c,
            &[Record {
                op: Some(Op::Ddl),
                ..Record::default()
            }]
        )
        .is_err()
    );
    for bad in [
        "{",
        "[1]",
        r#"{"op":"x"}"#,
        r#"{"op":"c","after":{"a":"#,
        r#"{"schema":{"fields":1},"payload":{}}"#,
        r#"{"op":"c","before":[1,"#,
        r#"{"payload":[1],"schema":null}"#,
    ] {
        assert!(decode(&c, bad).is_err(), "{bad} decoded");
    }
}

/// fit's `TestDebeziumTypes`.
#[test]
fn debezium_types() {
    let f = |name: &str, typ: &str, params: &[(&str, &str)]| {
        let mut fields = vec![
            format!(r#""name":"{name}""#),
            format!(r#""type":"{typ}""#),
            r#""field":"v""#.to_owned(),
        ];
        if !params.is_empty() {
            let p: Vec<String> = params
                .iter()
                .map(|(k, v)| format!(r#""{k}":"{v}""#))
                .collect();
            fields.push(format!(r#""parameters":{{{}}}"#, p.join(",")));
        }
        format!("{{{}}}", fields.join(","))
    };
    let cases: [(&str, String, &str); 13] = [
        (
            "19756",
            f("io.debezium.time.Date", "int32", &[]),
            r#"{"date":"2024-02-03"}"#,
        ),
        (
            "1000",
            f("io.debezium.time.Timestamp", "int64", &[]),
            r#"{"time":"1970-01-01T00:00:01Z"}"#,
        ),
        (
            "1500",
            f("io.debezium.time.NanoTimestamp", "int64", &[]),
            r#"{"time":"1970-01-01T00:00:00.0000015Z"}"#,
        ),
        (
            r#""bad""#,
            f("io.debezium.time.ZonedTimestamp", "string", &[]),
            r#""bad""#,
        ),
        (
            "3600000",
            f("io.debezium.time.Time", "int32", &[]),
            r#""01:00:00""#,
        ),
        (
            "1500",
            f("io.debezium.time.NanoTime", "int64", &[]),
            r#""00:00:00.000001""#,
        ),
        (
            r#""AeI=""#,
            f(
                "org.apache.kafka.connect.data.Decimal",
                "bytes",
                &[("scale", "2")],
            ),
            r#"{"decimal":"4.82"}"#,
        ),
        (
            r#""/g==""#,
            f(
                "org.apache.kafka.connect.data.Decimal",
                "bytes",
                &[("scale", "3")],
            ),
            r#"{"decimal":"-0.002"}"#,
        ),
        (
            r#""Bw==""#,
            f("org.apache.kafka.connect.data.Decimal", "bytes", &[]),
            r#"{"decimal":"7"}"#,
        ),
        (
            r#""!""#,
            f("org.apache.kafka.connect.data.Decimal", "bytes", &[]),
            r#""!""#,
        ),
        (r#""!""#, f("io.debezium.data.Bits", "bytes", &[]), r#""!""#),
        (r#""!""#, f("", "bytes", &[]), r#""!""#),
        ("null", f("io.debezium.time.Date", "int32", &[]), "null"),
    ];
    for (v, field, want) in cases {
        let msg = format!(
            r#"{{"schema":{{"fields":[{{"field":"after","fields":[{field}]}}]}},"payload":{{"op":"c","after":{{"v":{v}}}}}}}"#
        );
        let r = decode(&DebeziumCodec, &msg).unwrap().remove(0);
        assert_eq!(js(get(&r.after, "v")), want, "{v} {field}");
    }
    // Decimals past the bounds stay their text.
    let long = STANDARD.encode(vec![1u8; MAX_DECIMAL_BYTES + 1]);
    let msg = format!(
        r#"{{"schema":{{"fields":[{{"field":"after","fields":[{}]}}]}},"payload":{{"op":"c","after":{{"v":"{long}"}}}}}}"#,
        f("org.apache.kafka.connect.data.Decimal", "bytes", &[])
    );
    let r = decode(&DebeziumCodec, &msg).unwrap().remove(0);
    assert_eq!(get(&r.after, "v").text(), long);
    let msg = format!(
        r#"{{"schema":{{"fields":[{{"field":"after","fields":[{}]}}]}},"payload":{{"op":"c","after":{{"v":"AQ=="}}}}}}"#,
        f(
            "org.apache.kafka.connect.data.Decimal",
            "bytes",
            &[("scale", "100000")]
        )
    );
    let r = decode(&DebeziumCodec, &msg).unwrap().remove(0);
    assert_eq!(get(&r.after, "v").text(), "AQ==");
    let msg = format!(
        r#"{{"schema":{{"fields":[{{"field":"after","fields":[{}]}}]}},"payload":{{"op":"c","after":{{"v":"AQ=="}}}}}}"#,
        f(
            "org.apache.kafka.connect.data.Decimal",
            "bytes",
            &[("scale", "40")]
        )
    );
    let r = decode(&DebeziumCodec, &msg).unwrap().remove(0);
    assert_eq!(
        get(&r.after, "v").text(),
        "0.0000000000000000000000000000000000000001"
    );
}

/// fit's `TestRawAndTypes`, its part of these codecs' helpers.
#[test]
fn mysql_text_and_helpers() {
    for (typ, s, want) in [
        ("int", "x", r#""x""#),
        ("bigint unsigned", "x", r#""x""#),
        ("year", "x", r#""x""#),
        ("bit(3)", "x", r#""x""#),
        ("double", "x", r#""x""#),
        ("decimal(4,2)", "x", r#""x""#),
        ("date", "x", r#""x""#),
        ("timestamp", "x", r#""x""#),
        ("geometry", "x", r#"{"bytes":"eA=="}"#),
        ("enum('a')", "a", r#""a""#),
    ] {
        assert_eq!(
            js(&mysql_text(
                &MysqlType::parse(typ),
                s,
                s.as_bytes(),
                &Zone::utc()
            )),
            want,
            "{typ} {s:?}"
        );
    }
    assert_eq!(unbase64("!x"), b"!x");
    assert_eq!(to_latin1(&[0xe9]), "é");
    assert_eq!(latin1("é"), vec![0xe9]);
    assert_eq!(split_namespace("t"), ("", "t"));
    assert!(key_of(&Value::Map(Vec::new()), &["a".to_owned()]).is_null());
    assert_eq!(go_base64("AQ=\n="), Some(vec![1]));
    assert_eq!(
        go_base64("AR=="),
        Some(vec![1]),
        "unused bits ignored, as Go's"
    );
    assert_eq!(go_base64("AQ"), None);
    assert_eq!(go_base64("A=Q="), None);
    assert_eq!(clock(-1), "-00:00:00.000001");
    assert_eq!(clock(90 * 60 * 1_000_000), "01:30:00");
    assert_eq!(go_parse_float("1e400"), None);
    assert_eq!(go_parse_float("-inf"), Some(f64::NEG_INFINITY));
    assert_eq!(go_parse_float("-nan"), None);
    assert_eq!(go_parse_uint("+1"), None);
    assert_eq!(go_parse_int("+1"), Some(1));
    assert_eq!(&*go_lossy(b"a\xe2\x82b\xff"), "a\u{fffd}\u{fffd}b\u{fffd}");
    let ny = Zone::load("America/New_York").unwrap();
    // A wall clock a DST change skips, and one it repeats, read as Go's time.Date reads them
    // (the golden file holds fit's reading of both).
    let gap = parse_datetime("2024-03-10 02:30:00", &ny).unwrap();
    assert_eq!(
        js(&Value::Time(gap)),
        r#"{"time":"2024-03-10T01:30:00-05:00"}"#
    );
    let rep = parse_datetime("2024-11-03 01:30:00", &ny).unwrap();
    assert_eq!(
        js(&Value::Time(rep)),
        r#"{"time":"2024-11-03T01:30:00-04:00"}"#
    );
    assert_eq!(format_datetime(&rep, &ny), "2024-11-03 01:30:00");
    let t = Time {
        secs: 0,
        nanos: 1_500,
        offset: 0,
    };
    assert_eq!(
        format_datetime(&t, &Zone::utc()),
        "1970-01-01 00:00:00.000001"
    );
}

/// The codecs as the config names them: made by `Registry::codec_of`, a bad zone refused when
/// made.
#[test]
fn codec_of_config() {
    use akit_config::sync::{Codec as Conf, ZoneCodec};
    let reg = crate::Registry::standard();
    let canal = reg
        .codec_of(Some(&Conf::CanalJson(ZoneCodec {
            time_zone: "Asia/Shanghai".into(),
        })))
        .unwrap();
    let r = decode(
        &*canal,
        r#"{"database":"d","table":"t","type":"INSERT","mysqlType":{"t":"datetime"},"data":[{"t":"2024-01-02 03:04:05"}]}"#,
    )
    .unwrap();
    assert_eq!(
        js(get(&r[0].after, "t")),
        r#"{"time":"2024-01-02T03:04:05+08:00"}"#
    );
    assert!(reg.codec_of(Some(&Conf::Debezium)).is_ok());
    assert!(
        reg.codec_of(Some(&Conf::TicdcSimple(ZoneCodec {
            time_zone: "No/Zone".into()
        })))
        .is_err()
    );
    assert!(
        reg.codec_of(Some(&Conf::CanalJson(ZoneCodec {
            time_zone: "No/Zone".into()
        })))
        .is_err()
    );
}

// ---- fit's bytes.

fn fnv64(s: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in s {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn codec(name: &str, zone: &str) -> Box<dyn Codec> {
    match name {
        "canal_json" => Box::new(CanalJsonCodec::named(zone).unwrap()),
        "ticdc_simple" => Box::new(TicdcSimpleCodec::named(zone).unwrap()),
        "debezium" => Box::new(DebeziumCodec),
        other => panic!("{other}"),
    }
}

/// fit names itself the events' connector; akit names itself (I192b's decision).
fn as_fit(b: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(b)
        .replace(r#""connector":"akit""#, r#""connector":"fit""#)
        .into_bytes()
}

/// What decoding `msg` gives, written as the golden file has it.
fn decode_result(c: &dyn Codec, key: bool, msg: &[u8]) -> String {
    if key {
        return match c.decode_key(msg).unwrap() {
            Err(_) => "error".to_owned(),
            Ok(v) => v.to_json().unwrap_or_else(|_| "unwritable".to_owned()),
        };
    }
    let mut recs = Vec::new();
    if c.decode(msg, &mut |r| recs.push(r)).is_err() {
        return "error".to_owned();
    }
    let mut out = String::from("[");
    for (i, r) in recs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if r.append_json(&mut out).is_err() {
            return "unwritable".to_owned();
        }
    }
    out.push(']');
    out
}

struct Base {
    codec: String,
    zone: String,
    msg: Vec<u8>,
    key: bool,
    pre: Vec<usize>,
}

/// TiCDC's messages, fit's edges and mutations of each decode as fit's codecs decode them.
#[test]
fn decode_as_fit() {
    let mut bases: Vec<Base> = Vec::new();
    let (mut n, mut mutations) = (0, 0);
    for line in GOLDEN_DECODE.lines() {
        let l = parse(line).unwrap();
        let of = usize::try_from(i_of(&l, "of", line)).unwrap();
        if let Some(b) = member(&l, "base") {
            let pre = match member(b, "pre").map(|p| &p.kind) {
                Some(JKind::Arr(items)) => {
                    items.iter().map(|i| i.raw(line).parse().unwrap()).collect()
                }
                _ => Vec::new(),
            };
            bases.push(Base {
                codec: s_of(b, "codec"),
                zone: s_of(b, "zone"),
                msg: STANDARD.decode(s_of(b, "msg")).unwrap(),
                key: matches!(member(b, "key").map(|k| &k.kind), Some(JKind::Bool(true))),
                pre,
            });
            assert_eq!(of, bases.len() - 1);
        }
        let b = &bases[of];
        let mut msg = b.msg.clone();
        let at = i_of(&l, "at", line);
        if at > 0 {
            msg[usize::try_from(at - 1).unwrap()] =
                u8::try_from(i_of(&l, "byte", line) - 1).unwrap();
        }
        let cut = i_of(&l, "cut", line);
        if cut > 0 {
            msg.truncate(usize::try_from(cut).unwrap());
        }
        let c = codec(&b.codec, &b.zone);
        for &p in &b.pre {
            let _ = c.decode(&bases[p].msg, &mut |_| {});
        }
        let got = decode_result(&*c, b.key, &msg);
        let want = s_of(&l, "result");
        if want.is_empty() {
            mutations += 1;
            assert_eq!(
                fnv64(got.as_bytes()),
                s_of(&l, "hash"),
                "{} of {:?} (base {of}, at {at}, cut {cut}): {got}",
                b.codec,
                String::from_utf8_lossy(&msg)
            );
        } else {
            assert_eq!(got, want, "{} {:?}", b.codec, String::from_utf8_lossy(&msg));
        }
        n += 1;
    }
    assert!(
        n > 3000 && mutations > 2500,
        "{n} cases, {mutations} mutations"
    );
}

fn f(name: &str, v: Value) -> Field {
    Field::new(name, v)
}

/// fit's `encodeValues`: a value of every kind, the awkward ones too.
fn encode_values() -> Vec<Value> {
    let day = |y, m, d| akit_observe::time::days_from_civil(y, m, d) * 86_400;
    let tm = Time {
        secs: day(2026, 11, 9) + 2 * 3600,
        nanos: 500,
        offset: 8 * 3600,
    };
    let s = |x: &str| Value::String(x.to_owned());
    vec![
        Value::Null,
        Value::Bool(true),
        Value::Bool(false),
        Value::Int(0),
        Value::Int(-5),
        Value::Int(i64::MIN),
        Value::Int(i64::MAX),
        Value::Uint(0),
        Value::Uint(u64::MAX),
        Value::Float(0.0),
        Value::Float(-1.5),
        Value::Float(1e21),
        Value::Float(1e-7),
        Value::Float(f64::from_bits(1)),
        Value::Float(f64::MAX),
        Value::Float(-0.0),
        Value::Decimal("12.30".into()),
        Value::Decimal("-0.002".into()),
        Value::Decimal("1e5".into()),
        Value::Decimal("1E-5".into()),
        Value::Decimal("0".into()),
        s(""),
        s("plain"),
        s(r#"q"b\s"#),
        s("<a>&b"),
        s("\x00\x1f\t\n"),
        s("中文 é"),
        s("  "),
        s("\x7f"),
        s("\u{2028}\u{2029}"),
        Value::Bytes(Vec::new()),
        Value::Bytes(vec![0, 0xff, 0xfe, b'<']),
        Value::Time(tm),
        Value::Time(Time { offset: 0, ..tm }),
        Value::Time(Time {
            secs: day(2024, 2, 3) + 4 * 3600 + 5 * 60 + 6,
            nanos: 123_456_789,
            offset: 0,
        }),
        Value::Date(Date::new(2026, 11, 9)),
        Value::Json(r#"{"a":[1,2.5,"s<"],"b":null}"#.into()),
        Value::Json(r#"" &""#.into()),
        Value::Json("1e400".into()),
        Value::Array(Vec::new()),
        Value::Array(vec![
            Value::Int(1),
            Value::Null,
            s("x"),
            Value::Array(vec![Value::Bool(true)]),
        ]),
        Value::Map(Vec::new()),
        Value::Map(vec![f(
            "n",
            Value::Map(vec![f(
                "deep",
                Value::Array(vec![Value::Map(vec![f("x<", Value::Uint(3))])]),
            )]),
        )]),
    ]
}

/// The batches of records the golden file encodes, in its order.
fn encode_cases() -> Vec<Vec<Record>> {
    let vals = encode_values();
    let full = Value::Map(
        vals.iter()
            .enumerate()
            .map(|(i, v)| {
                let name = format!(
                    "c{}{}",
                    "x".repeat(i % 3),
                    char::from(b'a' + u8::try_from(i % 26).unwrap())
                );
                f(&name, v.clone())
            })
            .collect(),
    );
    let ops = [
        Some(Op::Insert),
        Some(Op::Update),
        Some(Op::Delete),
        Some(Op::Message),
        Some(Op::Ddl),
        None,
    ];
    let times = [
        None,
        Some(time_millis(1_762_650_000_123)),
        Some(time_millis(-5)),
        Some(Time::utc(1_762_650_000, 123_456_000)),
    ];
    let spaces = ["shop.items", "nodot", "", "d.t.x", "<d>.\"t\"", "库.表"];
    let rec = |ns: &str, op, after: Value, before: Value, key: Value, ct| Record {
        namespace: ns.to_owned(),
        op,
        after,
        before,
        key,
        commit_time: ct,
        ..Record::default()
    };
    let mut cases = Vec::new();
    for op in ops {
        for ct in times {
            for ns in spaces {
                let key = Value::Map(vec![
                    f("id", Value::Int(3)),
                    f("k2", Value::String("b".into())),
                ]);
                cases.push(vec![rec(
                    ns,
                    op,
                    full.clone(),
                    full.clone(),
                    key.clone(),
                    ct,
                )]);
                cases.push(vec![rec(
                    ns,
                    op,
                    Value::Null,
                    full.clone(),
                    key.clone(),
                    ct,
                )]);
                cases.push(vec![rec(
                    ns,
                    op,
                    full.clone(),
                    Value::Null,
                    Value::Null,
                    ct,
                )]);
                cases.push(vec![rec(ns, op, Value::Null, Value::Null, key, ct)]);
                cases.push(vec![rec(ns, op, Value::Null, Value::Null, Value::Null, ct)]);
            }
        }
    }
    let one = |v: &Value| Value::Map(vec![f("v", v.clone())]);
    for v in &vals {
        cases.push(vec![rec(
            "d.t",
            Some(Op::Update),
            one(v),
            v.clone(),
            Value::Null,
            None,
        )]);
        cases.push(vec![rec(
            "d.t",
            Some(Op::Insert),
            v.clone(),
            Value::Null,
            Value::Null,
            None,
        )]);
        cases.push(vec![rec(
            "d.t",
            Some(Op::Delete),
            Value::Null,
            one(v),
            one(v),
            None,
        )]);
        cases.push(vec![rec(
            "d.t",
            Some(Op::Ddl),
            Value::Map(vec![f("sql", v.clone())]),
            Value::Null,
            Value::Null,
            None,
        )]);
    }
    let good = rec(
        "d.t",
        Some(Op::Insert),
        Value::Map(vec![f("id", Value::Int(1))]),
        Value::Null,
        Value::Null,
        None,
    );
    let d = |s: &str| Value::Decimal(s.to_owned());
    for bad in [
        Value::Float(f64::NAN),
        Value::Float(f64::INFINITY),
        Value::Float(f64::NEG_INFINITY),
        d("abc"),
        d("+1"),
        d(".5"),
        d("01"),
        d("1."),
        d("1e"),
        d("-"),
        d(""),
        d("1e+"),
        d(" 1"),
        d("1 "),
        d("1 2"),
    ] {
        cases.push(vec![
            good.clone(),
            rec(
                "d.t",
                Some(Op::Insert),
                one(&bad),
                Value::Null,
                Value::Null,
                None,
            ),
            good.clone(),
        ]);
        cases.push(vec![
            good.clone(),
            rec(
                "d.t",
                Some(Op::Delete),
                Value::Null,
                Value::Array(vec![bad.clone()]),
                Value::Null,
                None,
            ),
            good.clone(),
        ]);
        cases.push(vec![rec(
            "d.t",
            Some(Op::Update),
            Value::Map(vec![
                f("a", Value::Array(vec![bad.clone()])),
                f("m", Value::Map(vec![f("x", bad.clone())])),
            ]),
            Value::Null,
            Value::Null,
            None,
        )]);
    }
    cases.push(vec![
        good.clone(),
        rec(
            "",
            Some(Op::Ddl),
            Value::Null,
            Value::Null,
            Value::Null,
            None,
        ),
        good.clone(),
    ]);
    cases.push(vec![Record::default()]);
    cases.push(Vec::new());
    cases.push(vec![
        good.clone(),
        good.clone(),
        rec(
            "a.b",
            Some(Op::Update),
            Value::Map(vec![f("id", Value::Int(2))]),
            Value::String("x".into()),
            Value::Null,
            None,
        ),
    ]);
    cases.push(vec![rec(
        "",
        Some(Op::Insert),
        Value::Map(vec![f("big", Value::String("x<".repeat(40 << 10)))]),
        Value::Null,
        Value::Null,
        None,
    )]);
    cases
}

/// Records of every kind encode to fit's bytes, or fail where fit's fail.
#[test]
fn encode_as_fit() {
    let cases = encode_cases();
    let mut n = 0;
    for line in GOLDEN_ENCODE.lines() {
        let l = parse(line).unwrap();
        let name = s_of(&l, "codec");
        let c = codec(&name, &s_of(&l, "zone"));
        let i = usize::try_from(i_of(&l, "case", line)).unwrap();
        // As fit's, the records are read back from their canonical JSON first.
        let mut jsons = Vec::new();
        let recs: Vec<Record> = cases[i]
            .iter()
            .map(|r| {
                let j = r.to_json().unwrap();
                let back = Record::from_json(&j).unwrap();
                jsons.push(back.to_json().unwrap());
                back
            })
            .collect();
        assert_eq!(
            fnv64(jsons.join("\n").as_bytes()),
            s_of(&l, "in"),
            "case {i}: the records differ from fit's: {}",
            jsons.join("\n")
        );
        let mut b = b"before".to_vec();
        let arcs: Vec<Arc<Record>> = recs.into_iter().map(Arc::new).collect();
        let res = c.encode(&mut b, &arcs);
        if matches!(member(&l, "err").map(|e| &e.kind), Some(JKind::Bool(true))) {
            assert!(res.is_err(), "{name} case {i} encoded");
            assert_eq!(b, b"before");
        } else {
            res.unwrap_or_else(|e| panic!("{name} case {i}: {e}"));
            let got = as_fit(&b[6..]);
            let out = s_of(&l, "out");
            let hash = s_of(&l, "hash");
            if hash.is_empty() {
                assert_eq!(String::from_utf8_lossy(&got), out, "{name} case {i}");
            } else {
                assert_eq!(
                    fnv64(&got),
                    hash,
                    "{name} case {i}: {}",
                    String::from_utf8_lossy(&got)
                );
            }
        }
        n += 1;
    }
    assert!(n > 3000, "{n} cases");
}
