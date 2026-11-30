//! fit's `sync/codec_test.go`, ported (I173): the codecs `line`, `json` and `csv`.

use std::sync::Arc;

use akit_config::sync::{Codec as Conf, Source};

use super::*;
use crate::testconn::generate_record;
use crate::value::{Date, Kind, Time};

fn decode_all(c: &dyn Codec, line: &str) -> Vec<Record> {
    let mut recs = Vec::new();
    c.decode(line.as_bytes(), &mut |r| recs.push(r))
        .unwrap_or_else(|e| panic!("{line:?}: {e}"));
    recs
}

fn encode(c: &dyn Codec, recs: Vec<Record>) -> String {
    let recs: Vec<Arc<Record>> = recs.into_iter().map(Arc::new).collect();
    let mut b = Vec::new();
    c.encode(&mut b, &recs).unwrap();
    String::from_utf8(b).unwrap()
}

/// The codec a `file` source's params name, read by akit-config.
fn conf(codec: &str) -> Result<Conf, String> {
    let src = format!(
        r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "file", "params": {{"paths": ["a"], "codec": {codec}}}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#
    );
    let c = akit_config::from_json(&src, None).map_err(|e| e.to_string())?;
    match &c.sync.unwrap().pipelines[0].source {
        Source::File(f) => Ok(f.codec.clone().unwrap()),
        other => panic!("{other:?}"),
    }
}

fn text(v: &Value) -> String {
    String::from_utf8(text_of(v).into_owned()).unwrap()
}

/// fit's `TestLineCodec`.
#[test]
fn line_codec() {
    let c = LineCodec::default();
    let recs = decode_all(&c, "hello world");
    assert_eq!(recs.len(), 1);
    assert_eq!(recs[0].op, Some(Op::Message));
    assert_eq!(text(recs[0].after.get("line").unwrap()), "hello world");
    let other = Record {
        op: Some(Op::Insert),
        after: Value::Map(vec![Field::new("id", Value::Int(1))]),
        ..Record::default()
    };
    assert_eq!(
        encode(&c, vec![recs[0].clone(), other.clone()]),
        "hello world\n{\"op\":\"insert\",\"after\":{\"map\":{\"id\":{\"int\":1}}}}\n"
    );
    let Conf::Line(l) = conf(r#"{"module": "line", "params": {"field": "id"}}"#).unwrap() else {
        panic!("not line");
    };
    assert_eq!(encode(&LineCodec::new(&l), vec![other]), "1\n");
    // A line that is not UTF-8 is kept, its bad bytes replaced.
    let mut recs = Vec::new();
    c.decode(b"a\xffb", &mut |r| recs.push(r)).unwrap();
    assert_eq!(text(recs[0].after.get("line").unwrap()), "a\u{fffd}b");
}

/// fit's `TestJSONCodec`.
#[test]
fn json_codec() {
    let c = JsonCodec::default();
    let recs = decode_all(
        &c,
        r#"{"a":1,"b":-2,"c":18446744073709551615,"d":1.5,"e":"x","f":true,"g":null,"h":[1,{"i":2}],"j":1e400}"#,
    );
    let want = [
        ("a", Kind::Int),
        ("b", Kind::Int),
        ("c", Kind::Uint),
        ("d", Kind::Float),
        ("e", Kind::String),
        ("f", Kind::Bool),
        ("g", Kind::Null),
        ("h", Kind::Array),
        ("j", Kind::Decimal),
    ];
    let fields = recs[0].after.fields();
    for (i, (name, kind)) in want.iter().enumerate() {
        assert_eq!(fields[i].name, *name, "field {i}");
        assert_eq!(fields[i].value.kind(), *kind, "field {i}");
    }
    for bad in [
        r#"[1]"#,
        r#"{"a":1} {}"#,
        r#"{"a":"#,
        "nope",
        "{\"a\":\"\u{0}\"}",
    ] {
        assert!(
            c.decode(bad.as_bytes(), &mut |_| {}).is_err(),
            "{bad:?} decoded"
        );
    }
    assert!(c.decode(b"{\"a\":\"\xff\"}", &mut |_| {}).is_err());
    let del = Record {
        op: Some(Op::Delete),
        before: Value::Map(vec![
            Field::new("id", Value::Int(7)),
            Field::new("at", Value::Date(Date::new(2026, 11, 8))),
        ]),
        ..Record::default()
    };
    assert_eq!(encode(&c, vec![del]), "{\"id\":7,\"at\":\"2026-11-08\"}\n");
    // The record form keeps everything but the position.
    let Conf::Json(j) = conf(r#"{"module": "json", "params": {"form": "record"}}"#).unwrap() else {
        panic!("not json");
    };
    let rc = JsonCodec::new(j.form);
    let input = generate_record("", 5, 0, 1);
    let line = encode(&rc, vec![input.clone()]);
    let out = decode_all(&rc, line.trim_end_matches('\n')).remove(0);
    assert_eq!(out.position, None);
    assert_eq!(out.op, input.op);
    assert_eq!(out.after, input.after);
    assert_eq!(out.key, input.key);
    assert!(rc.decode(b"{", &mut |_| {}).is_err());
    assert!(conf(r#"{"module": "json", "params": {"form": "rows"}}"#).is_err());
    // A codec fails a record it cannot encode, and leaves the buffer as it was.
    let bad = Arc::new(Record {
        after: Value::Map(vec![Field::new("f", Value::Float(f64::NAN))]),
        ..Record::default()
    });
    let mut b = b"kept".to_vec();
    assert!(c.encode(&mut b, &[bad]).is_err());
    assert_eq!(b, b"kept");
}

/// fit's `TestCSVCodec`.
#[test]
fn csv_codec() {
    let Conf::Csv(cc) = conf(r#"{"module": "csv", "params": {"columns": ["a", "b"]}}"#).unwrap()
    else {
        panic!("not csv");
    };
    let c = CsvCodec::new(&cc);
    let recs = decode_all(&c, r#"1,"x,y",3"#);
    let fs = recs[0].after.fields();
    assert_eq!(fs.len(), 3);
    assert_eq!(fs[0].name, "a");
    assert_eq!(text(&fs[1].value), "x,y");
    assert_eq!(fs[2].name, "c3");
    let r = Record {
        op: Some(Op::Insert),
        after: Value::Map(vec![
            Field::new("b", Value::String("q\"r".into())),
            Field::new("a", Value::Float(1.5)),
            Field::new("z", Value::Time(Time::utc(1_767_323_045, 0))),
        ]),
        ..Record::default()
    };
    assert_eq!(encode(&c, vec![r.clone()]), "1.5,\"q\"\"r\"\n");
    assert_eq!(
        encode(&CsvCodec::new(&CsvConf::default()), vec![r]),
        "\"q\"\"r\",1.5,2026-01-02T03:04:05Z\n"
    );
    // The comma is checked.
    for (comma, ok) in [(";", true), ("\t", true), ("\"", false), ("ab", false)] {
        let got = conf(&format!(
            r#"{{"module": "csv", "params": {{"comma": {comma:?}}}}}"#
        ));
        assert_eq!(got.is_ok(), ok, "comma {comma:?}: {got:?}");
        if let Ok(Conf::Csv(cc)) = got {
            let recs = decode_all(&CsvCodec::new(&cc), &format!("a{comma}b"));
            assert_eq!(recs[0].after.fields().len(), 2, "comma {comma:?}");
        }
    }
    assert!(c.decode(b"\"open", &mut |_| {}).is_err());
    assert!(c.decode(b"a\"b", &mut |_| {}).is_err());
    // Quoted fields: doubled quotes, a CRLF ending, an empty last field, leading spaces.
    let recs = decode_all(&c, "\"a\"\"b\",,\" c\"\r\n");
    let vals: Vec<String> = recs[0]
        .after
        .fields()
        .iter()
        .map(|f| text(&f.value))
        .collect();
    assert_eq!(vals, ["a\"b", "", " c"]);
    let r = Record {
        after: Value::Map(vec![
            Field::new("a", Value::String(" lead".into())),
            Field::new("b", Value::String(String::new())),
        ]),
        ..Record::default()
    };
    assert_eq!(encode(&c, vec![r]), "\" lead\",\n");
}

/// A codec of the registry's, by name, and the built-ins by their params (I173).
#[test]
fn codec_of() {
    let reg = Registry::standard();
    assert!(reg.codec_of(None).is_ok());
    let m = conf(r#"{"module": "mine"}"#).unwrap();
    let err = reg.codec_of(Some(&m)).err().unwrap();
    assert!(err.contains("no module \"mine\" in sync.codecs"), "{err}");
    let reg = reg.codec("mine", |_| {
        Ok(Arc::new(LineCodec::default()) as Arc<dyn Codec>)
    });
    assert!(reg.codec_of(Some(&m)).is_ok());
    // fit's change codecs (I192b), by their params.
    let d = conf(r#"{"module": "debezium"}"#).unwrap();
    assert!(reg.codec_of(Some(&d)).is_ok());
    let c = conf(r#"{"module": "canal_json", "params": {"time_zone": "Asia/Shanghai"}}"#).unwrap();
    assert!(reg.codec_of(Some(&c)).is_ok());
}

#[test]
fn parse_plain_values() {
    assert_eq!(parse_plain("-0").unwrap(), Value::Int(0));
    assert_eq!(parse_plain("1e2").unwrap(), Value::Float(100.0));
    assert_eq!(
        parse_plain("123456789012345678901234567890").unwrap(),
        Value::Float(1.234_567_890_123_456_8e29)
    );
    assert_eq!(
        parse_plain("[1, 2] 3").unwrap_err(),
        "more than one JSON value"
    );
}
