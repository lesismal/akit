//! fit's `sync/mongo/wire` tests of what needs no network, ported (I188): `bson_test.go`
//! (every case), `edge_test.go`'s malformed values, accessors, tagged values and JSON, and
//! `client_test.go`'s SCRAM vector, `OP_MSG`, connection strings and command errors; a
//! randomized run in place of `FuzzBSON`.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use std::time::Duration;

use akio_crypto::base64::STANDARD;
use akio_crypto::crc::crc32c;
use akio_crypto::hash::Sha256;
use akio_crypto::kdf::pbkdf2_hmac;
use akio_crypto::mac::Hmac;
use akit_sync::{Date, Field, Kind, Time, Value};

use super::bson::time_of_millis;
use super::encode::{append_string, itoa, unix_milli};
use super::value::date_ms;
use super::*;

/// A BSON string's bytes.
fn bstr(s: &str) -> Vec<u8> {
    let mut b = Vec::new();
    append_string(&mut b, s.as_bytes()).unwrap();
    b
}

/// A document of every BSON type.
fn all_types() -> Vec<u8> {
    let id = ObjectId::parse("65a1b2c3d4e5f60718293a4b").unwrap();
    let dec = Decimal128::parse("-12.3400").unwrap();
    let nan = Decimal128::parse("NaN").unwrap();
    let inner = marshal(&doc! {"x" => 1i32}).unwrap();
    let mut cws = vec![0; 4];
    cws.extend(bstr("x+1"));
    cws.extend(&inner);
    let n = cws.len() as i32;
    cws[..4].copy_from_slice(&n.to_le_bytes());
    let mut dbp = bstr("db.coll");
    dbp.extend(id.0);
    marshal(&doc! {
        "double" => 1.5,
        "string" => "héllo\0there",
        "doc" => doc! {"a" => 1i64, "b" => doc! {"c" => "deep"}},
        "array" => vec![Bson::Int32(1), "two".into(), doc! {"three" => 3.0}.into(), Bson::Array(vec![])],
        "bytes" => vec![0u8, 1, 2],
        "uuid" => Binary { subtype: 4, data: vec![7; 16] },
        "oldbin" => Binary { subtype: 2, data: b"old".to_vec() },
        "undefined" => Bson::Undefined,
        "oid" => id,
        "true" => true,
        "false" => false,
        "date" => Bson::DateTime(1_700_000_000_123),
        "before1970" => Bson::DateTime(-1_234_567),
        "null" => (),
        "regex" => Regex { pattern: "^a.*b$".into(), options: "im".into() },
        "dbptr" => Bson::RawValue(TYPE_DB_POINTER, dbp),
        "code" => Bson::RawValue(TYPE_JAVASCRIPT, bstr("function(){}")),
        "symbol" => Bson::RawValue(TYPE_SYMBOL, bstr("sym")),
        "codews" => Bson::RawValue(TYPE_CODE_WITH_SCOPE, cws),
        "int32" => -7i32,
        "ts" => Timestamp { t: 1_700_000_000, i: 3 },
        "int64" => i64::MIN,
        "dec" => dec,
        "decnan" => nan,
        "min" => Bson::MinKey,
        "max" => Bson::MaxKey,
        "raw" => Raw(&inner),
    })
    .unwrap()
}

fn m(fs: Vec<Field>) -> Value {
    Value::Map(fs)
}

fn f(n: &str, v: Value) -> Field {
    Field::new(n, v)
}

fn s(x: &str) -> Value {
    Value::String(x.to_owned())
}

fn json(x: &str) -> Value {
    Value::Json(x.to_owned())
}

fn dec(x: &str) -> Value {
    Value::Decimal(x.to_owned())
}

#[test]
fn bson_round_trip() {
    let b = all_types();
    let r = Raw(&b);
    r.validate().unwrap();
    let v = r.value().unwrap();
    let get = |k: &str| v.get(k).unwrap_or_else(|| panic!("no {k} in {r}")).clone();
    assert!(matches!(get("double"), Value::Float(x) if x == 1.5));
    assert_eq!(get("string").text(), "héllo\0there");
    assert!(matches!(get("int32"), Value::Int(-7)));
    assert_eq!(get("dec"), dec("-12.3400"));
    let Value::Time(t) = get("date") else {
        panic!("date: {:?}", get("date"))
    };
    assert_eq!(unix_milli(&t), 1_700_000_000_123);
    let Value::Time(t) = get("before1970") else {
        panic!("before1970")
    };
    assert_eq!(unix_milli(&t), -1_234_567);
    assert_eq!(get("bytes"), Value::Bytes(vec![0, 1, 2]));
    assert_eq!(
        get("oid").get("$oid").unwrap().text(),
        "65a1b2c3d4e5f60718293a4b"
    );
    assert_eq!(
        get("uuid").get("$binary").unwrap().fields()[1].value.text(),
        "04"
    );
    assert_eq!(get("decnan").get("$numberDecimal").unwrap().text(), "NaN");
    assert_eq!(
        get("codews").get("$scope").unwrap().kind(),
        Kind::Map,
        "{:?}",
        get("codews")
    );

    // Written back, the value is the same document, byte for byte but for the int32s, which
    // are written as int64s.
    let back = marshal_value(&v).unwrap();
    let v2 = Raw(&back).value().unwrap();
    assert_eq!(v, v2, "round trip:\n{r}\n{}", Raw(&back));
    let types: Vec<(String, u8)> = Raw(&back)
        .iter()
        .map(|e| {
            let (k, v) = e.unwrap();
            (k.into_owned(), v.typ)
        })
        .collect();
    for (e, (k2, t2)) in r.iter().zip(&types) {
        let (k, v) = e.unwrap();
        let want = if v.typ == TYPE_INT32 {
            TYPE_INT64
        } else {
            v.typ
        };
        assert_eq!(&*k, k2);
        assert_eq!(*t2, want, "{k}: written as type {t2:#x}, read as {want:#x}");
    }
    assert_eq!(types.len(), r.keys().unwrap().len());
    let s = r.to_string();
    assert!(s.contains(r#""$oid":"65a1b2c3d4e5f60718293a4b""#), "{s}");
}

#[test]
fn record_values_to_bson() {
    let day = date_ms(&Date::new(2024, 1, 2));
    let t = Time {
        secs: (day / 1000) + 3 * 3600 + 4 * 60 + 5 - 3600,
        nanos: 999_999_999,
        offset: 3600,
    };
    let v = m(vec![
        f("u", Value::Uint(u64::MAX)),
        f("small", Value::Uint(5)),
        f("d", Value::Date(Date::new(2024, 2, 29))),
        f("t", Value::Time(t)),
        f(
            "j",
            json(r#"{"a":[1,2.5,"x",null,true,{"b":12345678901234567890123}],"z":-3}"#),
        ),
        f("js", json(r#""just a string""#)),
        f("dec", dec("123456789012345678901234567890.1234")),
    ]);
    let b = marshal_value(&v).unwrap();
    let r = Raw(&b);
    let got = r.value().unwrap();
    assert_eq!(got.get("u").unwrap(), &dec("18446744073709551615"));
    assert_eq!(got.get("small").unwrap(), &Value::Int(5));
    assert_eq!(
        r.lookup("d").unwrap().datetime(),
        Some(date_ms(&Date::new(2024, 2, 29)))
    );
    assert_eq!(
        r.lookup("d").unwrap().datetime(),
        Some(1_709_164_800_000),
        "2024-02-29T00:00:00Z"
    );
    assert_eq!(
        r.lookup("t").unwrap().datetime(),
        Some(day + 2 * 3_600_000 + 4 * 60_000 + 5_999)
    );
    assert_eq!(
        got.get("t").unwrap(),
        &Value::Time(time_of_millis(day + 2 * 3_600_000 + 4 * 60_000 + 5_999))
    );
    let s = r.to_string();
    assert!(
        s.contains(r#""j":{"a":[1,2.5,"x",null,true,{"b":12345678901234567890123}],"z":-3}"#)
            && s.contains(r#""js":"just a string""#),
        "json: {s}"
    );
    assert_eq!(
        got.get("dec").unwrap().text(),
        "123456789012345678901234567890.1234"
    );
    for bad in [
        m(vec![f("x", dec("1234567890123456789012345678901234567"))]),
        m(vec![f("x\0", Value::Int(1))]),
        m(vec![f("x", json(r#"{"a":"#))]),
        Value::Int(1),
    ] {
        assert!(marshal_value(&bad).is_err(), "{bad:?} written");
    }
}

#[test]
fn decimal128() {
    for (input, out, h, l) in [
        ("1", "1", 0x3040000000000000u64, 1u64),
        ("0", "0", 0x3040000000000000, 0),
        ("-0", "-0", 0xB040000000000000, 0),
        ("-1", "-1", 0xB040000000000000, 1),
        ("0.1", "0.1", 0x303E000000000000, 1),
        ("-12.3400", "-12.3400", 0xB038000000000000, 123400),
        ("1E+3", "1E+3", 0x3046000000000000, 1),
        ("1.0E+3", "1.0E+3", 0x3044000000000000, 10),
        ("1000", "1000", 0x3040000000000000, 1000),
        ("0.000001", "0.000001", 0x3034000000000000, 1),
        ("0.0000001", "1E-7", 0x3032000000000000, 1),
        (
            "9.999999999999999999999999999999999E+6144",
            "9.999999999999999999999999999999999E+6144",
            0x5FFFED09BEAD87C0,
            0x378D8E63FFFFFFFF,
        ),
        ("1E-6176", "1E-6176", 0, 1),
        (
            "1E+6144",
            "1.000000000000000000000000000000000E+6144",
            0x5FFE314DC6448D93,
            0x38C15B0A00000000,
        ),
        ("0E+7000", "0E+6111", 0x5FFE000000000000, 0),
        ("10E-6177", "1E-6176", 0, 1),
        ("NaN", "NaN", 0x7C00000000000000, 0),
        ("Infinity", "Infinity", 0x7800000000000000, 0),
        ("-Inf", "-Infinity", 0xF800000000000000, 0),
    ] {
        let d = Decimal128::parse(input).unwrap_or_else(|e| panic!("{input}: {e}"));
        assert_eq!((d.h, d.l), (h, l), "{input}: {:#x} {:#x}", d.h, d.l);
        assert_eq!(d.to_string(), out, "{input}");
        assert_eq!(Decimal128::from_bytes(d.to_bytes()), d);
    }
    for bad in [
        "",
        "-",
        "1..2",
        "abc",
        "1E",
        "12345678901234567890123456789012345",
        "1E-6177",
        "1E+6145",
        "1e99999999",
    ] {
        assert!(Decimal128::parse(bad).is_err(), "{bad:?} read");
    }
    // A non-canonical coefficient reads as zero.
    assert_eq!(
        Decimal128 {
            h: 0x6C10000000000000,
            l: 0
        }
        .to_string(),
        "0"
    );
}

#[test]
fn malformed() {
    let good = marshal(&doc! {"a" => "x", "b" => doc! {"c" => 1i32}}).unwrap();
    for i in 0..good.len() {
        assert!(Raw(&good[..i]).validate().is_err(), "cut at {i}: valid");
    }
    let mut bad = good.clone();
    bad[4] = 0x42; // an unknown type
    assert!(Raw(&bad).validate().unwrap_err().is_malformed());
    // Deep nesting is refused, not recursed into without end.
    let mut deep = doc! {"x" => 1i32};
    for _ in 0..MAX_DEPTH + 5 {
        deep = doc! {"x" => deep};
    }
    let r = marshal(&deep).unwrap();
    assert!(Raw(&r).validate().is_err(), "deep: valid");
    assert!(Raw(&r).value().is_err(), "deep: read");
}

/// A document of one element of type `t` whose value is `data`.
fn doc1(t: u8, data: &[u8]) -> Vec<u8> {
    let mut b = vec![0, 0, 0, 0, t, b'k', 0];
    b.extend_from_slice(data);
    b.push(0);
    let n = b.len() as u32;
    b[..4].copy_from_slice(&n.to_le_bytes());
    b
}

fn le32(n: i32) -> Vec<u8> {
    n.to_le_bytes().to_vec()
}

fn cat(bs: &[&[u8]]) -> Vec<u8> {
    bs.concat()
}

#[test]
fn malformed_values() {
    let inner = marshal(&doc! {"x" => 1i32}).unwrap();
    let il = inner.len() as i32;
    let cases: Vec<(&str, u8, Vec<u8>)> = vec![
        ("bool 2", TYPE_BOOL, vec![2]),
        ("bool cut", TYPE_BOOL, vec![]),
        ("string cut", TYPE_STRING, vec![1, 0]),
        ("string len 0", TYPE_STRING, le32(0)),
        ("string len big", TYPE_STRING, cat(&[&le32(50), b"ab"])),
        ("string no nul", TYPE_STRING, cat(&[&le32(2), b"ab"])),
        ("binary cut", TYPE_BINARY, vec![1, 0]),
        ("binary len", TYPE_BINARY, cat(&[&le32(-1), &[0]])),
        (
            "old binary",
            TYPE_BINARY,
            cat(&[&le32(5), &[2], &le32(9), &[1]]),
        ),
        ("regex pattern", TYPE_REGEX, b"abc".to_vec()),
        ("regex options", TYPE_REGEX, b"abc\0im".to_vec()),
        ("dbpointer str", TYPE_DB_POINTER, le32(0)),
        (
            "dbpointer cut",
            TYPE_DB_POINTER,
            cat(&[&bstr("ns"), &[1, 2]]),
        ),
        ("cws cut", TYPE_CODE_WITH_SCOPE, vec![1]),
        (
            "cws len",
            TYPE_CODE_WITH_SCOPE,
            cat(&[&le32(3), &bstr("x"), &inner]),
        ),
        (
            "cws str",
            TYPE_CODE_WITH_SCOPE,
            cat(&[&le32(4 + 4 + 5), &le32(99), &[0], &[0; 4]]),
        ),
        (
            "cws doc",
            TYPE_CODE_WITH_SCOPE,
            cat(&[&le32(4 + 6 + 5), &bstr("x"), &[9, 0, 0, 0, 0]]),
        ),
        (
            "cws parts",
            TYPE_CODE_WITH_SCOPE,
            cat(&[&le32(4 + 6 + il + 1), &bstr("x"), &inner, &[0]]),
        ),
        ("int64 cut", TYPE_INT64, vec![1, 2]),
        ("unknown type", 0x42, vec![]),
        ("doc nested bad", TYPE_DOCUMENT, vec![5, 0, 0, 0, 1]),
        ("doc short", TYPE_DOCUMENT, vec![4, 0, 0, 0]),
        (
            "doc elems",
            TYPE_DOCUMENT,
            vec![8, 0, 0, 0, TYPE_INT32, b'a', 0, 0],
        ),
        (
            "doc key no nul",
            TYPE_DOCUMENT,
            vec![7, 0, 0, 0, TYPE_NULL, b'a', 0],
        ),
    ];
    for (name, t, data) in cases {
        let b = doc1(t, &data);
        let r = Raw(&b);
        assert!(r.validate().is_err(), "{name}: valid");
        assert!(r.value().is_err(), "{name}: read");
        assert!(r.keys().is_none(), "{name}: keys");
    }
    for b in [&[][..], &[9, 0, 0, 0, 0], &[5, 0, 0, 0, 1]] {
        assert!(Raw(b).each(|_, _| Ok(())).is_err(), "{b:x?}: walked");
    }
    let null = doc1(TYPE_NULL, &[]);
    assert!(Raw(&null).validate().is_ok());
    let mut trailing = null.clone();
    trailing.push(0);
    assert!(Raw(&trailing).validate().is_err(), "trailing bytes");
    assert!(
        RawValue {
            typ: TYPE_INT32,
            data: &[0; 5]
        }
        .value()
        .is_err(),
        "a value with bytes after it"
    );
    assert!(Raw(&[1]).to_string().starts_with('<'));
    let nan = marshal(&doc! {"n" => f64::NAN}).unwrap();
    assert!(Raw(&nan).to_string().starts_with('<'), "{}", Raw(&nan));
}

#[test]
fn accessors() {
    let b = all_types();
    let r = Raw(&b);
    let get = |k: &str| r.lookup(k).unwrap();
    assert!(r.lookup("missing").is_none());
    assert_eq!(get("int32").int(), Some(-7));
    assert_eq!(get("int64").int(), Some(i64::MIN));
    assert_eq!(get("double").int(), None, "1.5 an int");
    let three = 3f64.to_bits().to_le_bytes();
    assert_eq!(
        RawValue {
            typ: TYPE_DOUBLE,
            data: &three
        }
        .int(),
        Some(3)
    );
    let big = 9.3e18f64.to_bits().to_le_bytes();
    assert_eq!(
        RawValue {
            typ: TYPE_DOUBLE,
            data: &big
        }
        .int(),
        None,
        "past int64"
    );
    assert_eq!(get("string").int(), None);
    assert_eq!(get("int32").float(), Some(-7.0));
    assert_eq!(get("string").float(), None);
    assert_eq!(get("true").bool(), Some(true));
    assert_eq!(get("string").bool(), None);
    for (k, want) in [
        ("true", true),
        ("false", false),
        ("int32", true),
        ("null", false),
        ("undefined", false),
        ("string", true),
        ("double", true),
    ] {
        assert_eq!(get(k).truthy(), want, "truthy {k}");
    }
    assert!(!RawValue::default().truthy());
    assert!(get("oid").object_id().is_some());
    assert!(get("string").object_id().is_none());
    assert!(get("date").time().is_some());
    assert!(get("string").time().is_none());
    assert_eq!(get("ts").timestamp().map(|t| t.i), Some(3));
    assert!(get("string").timestamp().is_none());
    assert_eq!(get("oldbin").binary(), Some((2, &b"old"[..])));
    assert!(get("string").binary().is_none());
    assert!(get("string").document().is_none() && get("doc").document().is_some());
    assert!(get("doc").array().is_none());
    assert_eq!(get("array").array().unwrap().len(), 4);
    assert!(get("int32").string_value().is_none());
    assert_eq!(get("symbol").string_value().unwrap(), "sym");
    for bad in [
        "",
        "zz",
        "65a1b2c3d4e5f60718293a4g",
        "65a1b2c3d4e5f60718293aé",
    ] {
        assert!(ObjectId::parse(bad).is_err(), "oid {bad:?}");
    }
    assert_eq!(
        ObjectId::parse("65A1B2C3D4E5F60718293A4B")
            .unwrap()
            .to_string(),
        "65a1b2c3d4e5f60718293a4b"
    );
    // A coefficient past 34 digits reads as zero.
    assert_eq!(
        Decimal128 {
            h: 0x3041ED09BEAD87C0,
            l: u64::MAX
        }
        .to_string(),
        "0"
    );
    for bad in ["1".repeat(7001), "1x".to_owned()] {
        assert!(Decimal128::parse(&bad).is_err(), "{bad:.10} read");
    }
}

#[test]
fn tagged_and_json_edges() {
    let i = Value::Int;
    // Maps that look like tagged values but are not are written as documents.
    for v in [
        m(vec![f("$oid", s("zz"))]),
        m(vec![f("$oid", i(1))]),
        m(vec![f("$timestamp", m(vec![f("t", i(-1)), f("i", i(1))]))]),
        m(vec![f(
            "$timestamp",
            m(vec![f("t", Value::Uint(u64::MAX)), f("i", i(1))]),
        )]),
        m(vec![f("$timestamp", m(vec![f("t", s("x")), f("i", i(1))]))]),
        m(vec![f("$timestamp", m(vec![f("i", i(1))]))]),
        m(vec![f(
            "$binary",
            m(vec![f("base64", s("!!")), f("subType", s("00"))]),
        )]),
        m(vec![f(
            "$binary",
            m(vec![f("base64", s("AA==")), f("subType", s("+1"))]),
        )]),
        m(vec![f(
            "$regularExpression",
            m(vec![f("pattern", s("a\0")), f("options", s(""))]),
        )]),
        m(vec![f("$numberDecimal", s("x"))]),
        m(vec![f("$minKey", i(2))]),
        m(vec![f("$maxKey", i(2))]),
        m(vec![f("$undefined", Value::Bool(false))]),
        m(vec![f("$symbol", i(1))]),
        m(vec![f("$code", i(1))]),
        m(vec![f("$code", s("x")), f("$scope", i(1))]),
        m(vec![
            f("$code", s("x")),
            f("$scope", m(vec![f("a\0", i(1))])),
        ]),
        m(vec![f(
            "$dbPointer",
            m(vec![
                f("$ref", s("x")),
                f("$id", m(vec![f("$oid", s("zz"))])),
            ]),
        )]),
        m(vec![f(
            "$dbPointer",
            m(vec![
                f("$ref", s("x")),
                f("$id", m(vec![f("$minKey", i(1))])),
            ]),
        )]),
        m(vec![f("a", i(1)), f("b", i(2))]),
    ] {
        let d = m(vec![f("v", v.clone())]);
        let b = match marshal_value(&d) {
            Ok(b) => b,
            Err(e) if e.to_string().contains("0 byte") => continue,
            Err(e) => panic!("{v:?}: {e}"),
        };
        assert_eq!(
            Raw(&b).lookup("v").unwrap().typ,
            TYPE_DOCUMENT,
            "{v:?}: written as another type"
        );
    }
    assert!(
        marshal_value(&m(vec![f("$oid", s("65a1b2c3d4e5f60718293a4b"))])).is_err(),
        "a tagged value as a document"
    );
    // Uint timestamps, and a uint past int64 that is still written.
    let b = marshal_value(&m(vec![f(
        "ts",
        m(vec![f(
            "$timestamp",
            m(vec![f("t", Value::Uint(5)), f("i", Value::Uint(1))]),
        )]),
    )]))
    .unwrap();
    assert_eq!(Raw(&b).lookup("ts").unwrap().typ, TYPE_TIMESTAMP);
    // JSON edges.
    for (doc, want) in [
        ("12345678901234567890", TYPE_DECIMAL128),
        ("1e999", TYPE_DOUBLE),
        ("1.5", TYPE_DOUBLE),
        (r#"[1,[2,{"a":{}}]]"#, TYPE_ARRAY),
        ("false", TYPE_BOOL),
        ("null", TYPE_NULL),
        ("1234567890123456789012345678901234567890", TYPE_DOUBLE),
        (r#" "aé😀\ud800x" "#, TYPE_STRING),
        ("-0", TYPE_INT64),
    ] {
        let b = marshal_value(&m(vec![f("j", json(doc))])).unwrap_or_else(|e| panic!("{doc}: {e}"));
        assert_eq!(Raw(&b).lookup("j").unwrap().typ, want, "{doc}");
    }
    let b = marshal_value(&m(vec![f("j", json(r#""aé😀\ud800x""#))])).unwrap();
    assert_eq!(
        Raw(&b).lookup("j").unwrap().string_value().unwrap(),
        "aé😀\u{FFFD}x"
    );
    let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 2), "]".repeat(MAX_DEPTH + 2));
    for bad in [
        "1 2",
        r#"{"a":1"#,
        "[1,",
        r#"{"a":}"#,
        &deep,
        r#"[{"a\u0000":1}]"#,
        r#"{"a":[1}"#,
        "]",
        "",
        r#"{"a":1,}"#,
        "01",
        "1.",
        "tru",
        "\"\u{1}\"",
    ] {
        assert!(
            marshal_value(&m(vec![f("j", json(bad))])).is_err(),
            "{bad:.20}: written"
        );
    }
    // Values too deep, and errors inside arrays and maps.
    let mut v = i(1);
    for _ in 0..MAX_DEPTH + 2 {
        v = Value::Array(vec![v]);
    }
    for bad in [
        m(vec![f("deep", v)]),
        m(vec![f("a", Value::Array(vec![dec("x")]))]),
        m(vec![f("a", m(vec![f("b", dec("x"))]))]),
        m(vec![f("a\0", m(vec![]))]),
        m(vec![f("a\0", Value::Array(vec![]))]),
        m(vec![f("a\0", Value::Bytes(vec![]))]),
    ] {
        assert!(marshal_value(&bad).is_err(), "{bad:?} written");
    }
    for d in [
        doc! {"r" => Regex { pattern: "a\0".into(), options: String::new() }},
        doc! {"r" => Regex { pattern: String::new(), options: "a\0".into() }},
        doc! {"raw" => Bson::Raw(vec![1, 2])},
        doc! {"v" => dec("x")},
        doc! {"k\0" => 1},
    ] {
        assert!(marshal(&d).is_err(), "{d:?} written");
    }
    let empty = marshal(&D::new()).unwrap();
    let r = marshal(&doc! {
        "d" => vec![doc! {"x" => 1}],
        "r" => vec![Bson::from(Raw(&empty))],
        "v" => Value::Int(1),
        "i" => 5i64,
    })
    .unwrap();
    assert_eq!(Raw(&r).keys().unwrap().len(), 4, "slices of documents");
    assert_eq!(itoa(12345), "12345");
    // An error leaves the buffer as it was.
    let mut buf = vec![9];
    assert!(append_document(&mut buf, &doc! {"a" => 1, "b\0" => 2}).is_err());
    assert_eq!(buf, [9]);
}

#[test]
fn doc_macro() {
    let d = doc! {"a" => 1, "b" => "x"};
    assert_eq!(d.0.len(), 2);
    assert_eq!(d.0[1].key, "b");
    assert_eq!(d.0[1].value, Bson::String("x".into()));
    let mut d2 = D::new();
    d2.push("a", 1);
    d2.push("b", "x");
    assert_eq!(d, d2);
}

#[test]
fn options_defaults() {
    let o = Options {
        max_message_bytes: 1 << 40,
        ..Options::default()
    }
    .with_defaults();
    assert_eq!(o.max_message_bytes, 48_000_000);
    assert_eq!(o.auth_source, "admin");
    assert_eq!(o.max_conns, 4);
    assert_eq!(o.timeout, Duration::from_secs(60));
    assert_eq!(o.connect_timeout, Duration::from_secs(10));
    assert_eq!(o.server_selection_timeout, Duration::from_secs(30));
    let o = Options {
        password: "secret".into(),
        ..Options::default()
    };
    assert!(!format!("{o:?}").contains("secret"));
}

#[test]
fn uri() {
    let o = parse_uri(
        "mongodb://us%40r:p%3Ass@a,b:27018,[::1]/mydb?replicaSet=rs&authMechanism=SCRAM-SHA-256&tlsCAFile=/x/ca.pem\
         &tlsCertificateKeyFile=/x/pair.pem&connectTimeoutMS=1500&socketTimeoutMS=2000&serverSelectionTimeoutMS=3000&maxPoolSize=7&appName=fit",
    )
    .unwrap();
    assert_eq!(o.username, "us@r");
    assert_eq!(o.password, "p:ss");
    assert_eq!(o.hosts, ["a:27017", "b:27018", "[::1]:27017"]);
    assert_eq!(o.auth_source, "mydb");
    assert_eq!(o.replica_set, "rs");
    assert_eq!(o.connect_timeout, Duration::from_millis(1500));
    assert_eq!(o.timeout, Duration::from_secs(2));
    assert_eq!(o.server_selection_timeout, Duration::from_secs(3));
    assert_eq!(o.max_conns, 7);
    assert_eq!(o.app_name, "fit");
    assert_eq!(
        o.tls,
        Some(Tls {
            ca_file: "/x/ca.pem".into(),
            cert_key_file: "/x/pair.pem".into(),
            ..Tls::default()
        })
    );
    let o = parse_uri("mongodb://h/?ssl=true&authSource=other").unwrap();
    assert_eq!(o.tls, Some(Tls::default()));
    assert_eq!(o.auth_source, "other");
    assert_eq!(o.hosts, ["h:27017"]);
    let o = parse_uri("mongodb://h?TLS=false&maxPoolSize=-1").unwrap();
    assert_eq!(o.tls, None);
    assert_eq!(o.max_conns, 0);
    assert_eq!(with_port("::1"), "[::1]:27017");
    assert_eq!(with_port("h:1"), "h:1");
    assert_eq!(with_port("[::1]:5"), "[::1]:5");
    assert_eq!(with_port("[::1]"), "[::1]:27017");
    for bad in [
        "mongodb+srv://h",
        "mongodb://a,,b",
        "mongodb://h/?tlsInsecure=true",
        "mongodb://h/?tlsAllowInvalidCertificates=true",
        "mongodb://h/?authMechanism=SCRAM-SHA-1",
        "mongodb://h/?connectTimeoutMS=x",
        "mongodb://h/?connectTimeoutMS=-1",
        "mongodb://h/?maxPoolSize=x",
        "mongodb://%zz@h",
        "mongodb://u:%zz@h",
        "mongodb://h/%zz",
        "mongodb://h/?a=%zz",
        "mongodb://h/?a=1;b=2",
        "mongodb://%ff@h",
        "postgres://h",
    ] {
        assert!(parse_uri(bad).is_err(), "{bad}: read");
    }
}

#[test]
fn scram_vector() {
    // RFC 7677's example.
    let mut s = Scram::with_nonce("user", "pencil", "rOprNGfwEbeRWgbNEkqO");
    assert_eq!(s.client_first(), "n,,n=user,r=rOprNGfwEbeRWgbNEkqO");
    let fin = s
        .client_final(
            "r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096",
            None,
        )
        .unwrap();
    assert_eq!(
        fin,
        "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ="
    );
    s.verify("v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=")
        .unwrap();
    assert!(s.verify("v=AAAA").is_err(), "a wrong signature verified");
    assert!(s.verify("e=invalid-proof").is_err(), "an error verified");
    assert!(s.verify("").is_err());
    for bad in [
        "e=unknown-user",
        "r=other,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096",
        "r=rOprNGfwEbeRWgbNEkqO,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096",
        "r=rOprNGfwEbeRWgbNEkqOx,s=!!,i=4096",
        "r=rOprNGfwEbeRWgbNEkqOx,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=10",
        "r=rOprNGfwEbeRWgbNEkqOx,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=10000001",
        "r=rOprNGfwEbeRWgbNEkqOx,s=,i=4096",
    ] {
        assert!(s.client_final(bad, None).is_err(), "{bad}: accepted");
    }
    // A conversation before the server's first message verifies nothing.
    let s2 = Scram::with_nonce("user", "pencil", "n");
    assert!(
        s2.verify("v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=")
            .is_err()
    );
    // The user's = and , are escaped.
    let mut s3 = Scram::with_nonce("fit,=user", "p", "n");
    assert_eq!(s3.client_first(), "n,,n=fit=2C=3Duser,r=n");
    // The cache gives the same key, and keeps a few.
    let sc = SaltCache::new();
    let a = sc.salted("p", b"s", 4096);
    let b = sc.salted("p", b"s", 4096);
    assert_eq!(a, b, "cache");
    assert_eq!(sc.len(), 1);
    for i in 0..10u8 {
        let _ = sc.salted("p", &[i], 4096);
    }
    assert!(sc.len() <= 8, "cache of {}", sc.len());
    assert!(!sc.is_empty());
}

fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    Hmac::<Sha256>::new(key).chain(msg).finalize()
}

/// A whole conversation against the server's side of SCRAM-SHA-256 (fit's `scramServer`), with
/// a random nonce, through the commands and answers the connection carries.
#[test]
fn scram_conversation() {
    let salt = b"fit-mongowire-salt";
    let (user, pass, iter) = ("u", "pencil", 4096u32);
    let cache = SaltCache::new();
    for round in 0..2 {
        let mut s = Scram::new(user, pass).unwrap();
        let start = marshal(&sasl_start(&s.client_first())).unwrap();
        let start = Raw(&start);
        assert_eq!(
            start.lookup("mechanism").unwrap().string_value().unwrap(),
            "SCRAM-SHA-256"
        );
        let client_first = sasl_payload(start);
        let client_first_bare = client_first.strip_prefix("n,,").unwrap().to_owned();
        let r = client_first_bare
            .split(',')
            .nth(1)
            .unwrap()
            .strip_prefix("r=")
            .unwrap();
        let server_first = format!("r={r}srv,s={},i={iter}", STANDARD.encode(salt));
        let answer = marshal(&doc! {
            "conversationId" => 1i32, "done" => false, "payload" => server_first.as_bytes(),
        })
        .unwrap();
        let answer = Raw(&answer);
        let fin = s.client_final(&sasl_payload(answer), Some(&cache)).unwrap();
        let cont = marshal(&sasl_continue(
            answer.lookup("conversationId"),
            fin.as_bytes(),
        ))
        .unwrap();
        let cont = Raw(&cont);
        assert_eq!(cont.lookup("conversationId").unwrap().int(), Some(1));
        // The server checks the proof and signs.
        let fin = sasl_payload(cont);
        let at = fin.rfind(",p=").unwrap();
        let mut salted = [0u8; 32];
        pbkdf2_hmac::<Sha256>(pass.as_bytes(), salt, iter, &mut salted);
        let client_key = hmac(&salted, b"Client Key");
        let stored = Sha256::digest(&client_key);
        let auth = format!("{client_first_bare},{server_first},{}", &fin[..at]);
        let sig = hmac(&stored, auth.as_bytes());
        let mut proof = STANDARD.decode(&fin[at + 3..]).unwrap();
        for (p, s) in proof.iter_mut().zip(sig) {
            *p ^= s;
        }
        assert_eq!(proof, client_key, "round {round}: the proof");
        let v = STANDARD.encode(hmac(&hmac(&salted, b"Server Key"), auth.as_bytes()));
        s.verify(&format!("v={v}")).unwrap();
        assert!(
            s.verify(&format!("v={}", STANDARD.encode(b"wrong")))
                .is_err()
        );
        assert_eq!(cache.len(), 1);
    }
    assert!(sasl_continue(None, b"").0[1].value == Bson::Null);
}

#[test]
fn msg() {
    let body = marshal(&doc! {"insert" => "c"}).unwrap();
    let docs = [
        marshal(&doc! {"a" => 1}).unwrap(),
        marshal(&doc! {"b" => 2}).unwrap(),
    ];
    let seqs = [Sequence {
        id: "documents",
        docs: docs.iter().map(|d| Raw(d)).collect(),
    }];
    let mut m = Vec::new();
    append_msg(&mut m, 5, Raw(&body), &seqs).unwrap();
    assert_eq!(m.len(), msg_size(Raw(&body), &seqs), "size");
    let p = parse_msg(&m).unwrap();
    assert_eq!(p.body.0, &body[..]);
    assert_eq!(p.seqs.len(), 1);
    assert_eq!(p.seqs[0].id, "documents");
    assert_eq!(p.seqs[0].docs.len(), 2);
    assert_eq!(p.flags, 0);
    // The header read before the rest.
    let hdr: [u8; HEADER_SIZE] = m[..HEADER_SIZE].try_into().unwrap();
    assert_eq!(read_header(&hdr, 0, 1000).unwrap(), m.len());
    assert!(read_header(&hdr, 0, m.len() - 1).is_err(), "too large");
    assert!(read_header(&hdr, 1, 1000).is_err(), "another request");
    let mut h2 = hdr;
    h2[12] = 1;
    assert!(read_header(&h2, 0, 1000).is_err(), "another op code");
    h2 = hdr;
    h2[..4].copy_from_slice(&20i32.to_le_bytes());
    assert!(read_header(&h2, 0, 1000).is_err(), "too short");
    h2[..4].copy_from_slice(&(-1i32).to_le_bytes());
    assert!(read_header(&h2, 0, 1000).is_err(), "negative");
    assert!(check_size(m.len(), m.len()).is_ok());
    assert!(check_size(m.len() + 1, m.len()).is_err());
    // A sequence's name with a 0 byte is refused, the buffer as it was.
    let mut buf = vec![7];
    let bad = [Sequence {
        id: "a\0",
        docs: vec![],
    }];
    assert!(append_msg(&mut buf, 1, Raw(&body), &bad).is_err());
    assert_eq!(buf, [7]);

    // With a checksum.
    let mut cs = m.clone();
    cs[HEADER_SIZE] |= FLAG_CHECKSUM as u8;
    let sum = crc32c(&cs);
    cs.extend_from_slice(&sum.to_le_bytes());
    let p = parse_msg(&cs).unwrap();
    assert_eq!(p.seqs[0].docs.len(), 2);
    let last = cs.len() - 1;
    cs[last] ^= 1;
    assert!(parse_msg(&cs).is_err(), "bad checksum");
    // moreToCome is read.
    let mut more = m.clone();
    more[HEADER_SIZE] |= FLAG_MORE_TO_COME as u8;
    assert_eq!(parse_msg(&more).unwrap().flags, FLAG_MORE_TO_COME);

    let bl = body.len();
    let bad = |name: &str, x: Vec<u8>| {
        assert!(parse_msg(&x).is_err(), "{name}: read");
    };
    let h = HEADER_SIZE;
    bad("short", m[..h + 3].to_vec());
    bad("flags", {
        let mut x = m.clone();
        x[h] = 4;
        x
    });
    bad(
        "checksum cut",
        cat(&[&m[..h], &[FLAG_CHECKSUM as u8, 0, 0, 0, 0]]),
    );
    bad("two bodies", cat(&[&m, &[0], &body]));
    bad("body", cat(&[&m[..h + 5], &[3, 0, 0, 0]]));
    bad("no body", cat(&[&m[..h + 4], &m[h + 5 + bl..]]));
    bad("seq len cut", cat(&[&m[..h + 5 + bl], &[1, 0]]));
    bad("seq len", cat(&[&m[..h + 5 + bl], &[1, 99, 0, 0, 0]]));
    bad(
        "seq name",
        cat(&[&m[..h + 5 + bl], &[1, 6, 0, 0, 0, b'x', b'y']]),
    );
    bad(
        "seq doc",
        cat(&[&m[..h + 5 + bl], &[1, 8, 0, 0, 0, b'x', 0, 9]]),
    );
    bad("kind", cat(&[&m[..h + 5 + bl], &[2]]));
}

#[test]
fn command_errors() {
    let ok = marshal(&doc! {"ok" => 1.0}).unwrap();
    assert!(command_error(Raw(&ok)).is_ok());
    let reply = marshal(&doc! {
        "ok" => 0.0, "errmsg" => "no such command", "code" => 59i32,
        "codeName" => "CommandNotFound", "errorLabels" => vec![Bson::from("Lbl")],
    })
    .unwrap();
    let err = command_error(Raw(&reply)).unwrap_err();
    let Error::Command(ce) = &err else {
        panic!("{err}")
    };
    assert_eq!(ce.code, 59);
    assert!(ce.has_label("Lbl") && !ce.has_label("x"));
    assert!(err.to_string().contains("CommandNotFound"), "{err}");
    assert_eq!(ce.reply, reply);
    assert!(!is_not_primary(&err) && !is_net_error(&err));
    let e = CommandError {
        code: 2,
        message: "m".into(),
        ..CommandError::default()
    };
    assert_eq!(e.to_string(), "mongowire: m (2)");
    let none = marshal(&doc! {"ok" => 0}).unwrap();
    match command_error(Raw(&none)) {
        Err(Error::Command(ce)) => assert_eq!(ce.message, "command failed"),
        other => panic!("no message: {other:?}"),
    }
    let missing = marshal(&D::new()).unwrap();
    assert!(command_error(Raw(&missing)).is_err(), "no ok");
    let np = marshal(&doc! {"ok" => 0, "code" => 10107}).unwrap();
    assert!(is_not_primary(&command_error(Raw(&np)).unwrap_err()));
    let ne = Error::Net(NetError {
        addr: "h:1".into(),
        err: std::io::Error::other("cut"),
    });
    assert!(is_net_error(&ne));
    assert_eq!(ne.to_string(), "mongowire: h:1: cut");
    assert!(std::error::Error::source(&ne).is_some());
}

/// A small, seeded generator, so that a failure is repeated.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// `FuzzBSON`'s property on one input: reading never panics; `validate` and `value` agree on a
/// document whose length is its own; a value read, written and read again is stable.
fn fuzz_one(b: &[u8]) {
    let r = Raw(b);
    let v = r.value();
    let verr = r.validate();
    if verr.is_ok() != v.is_ok()
        && b.len() >= 5
        && u32::from_le_bytes(b[..4].try_into().unwrap()) as usize == b.len()
    {
        panic!("validate {verr:?}, value {v:?}: {b:x?}");
    }
    let _ = r.each(|_, _| Ok(()));
    let _ = r.keys();
    let _ = r.lookup("a");
    let _ = r.to_string();
    let Ok(v) = v else {
        return;
    };
    // Written and read back, a value is stable: the second writing is the first's. (The first
    // may differ from the input: an int32 is written as an int64, and a document shaped as a
    // tagged value as its type.)
    let w1 = match marshal_value(&v) {
        Ok(w) => w,
        Err(e) if e.to_string().contains("tagged") => return,
        Err(e) => panic!("writing {r}: {e}"),
    };
    let v1 = Raw(&w1)
        .value()
        .unwrap_or_else(|e| panic!("reading what was written: {e}"));
    let w2 = marshal_value(&v1).unwrap();
    assert_eq!(w1, w2, "unstable");
}

#[test]
fn fuzz_bson() {
    let seeds = [
        all_types(),
        marshal(&doc! {"a" => vec![doc! {"b" => ()}]}).unwrap(),
        vec![5, 0, 0, 0, 0],
    ];
    for s in &seeds {
        fuzz_one(s);
    }
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..30_000 {
        let mut b = seeds[rng.below(seeds.len())].clone();
        match rng.below(5) {
            0 => {
                for _ in 0..=rng.below(4) {
                    let i = rng.below(b.len());
                    b[i] = rng.next() as u8;
                }
            }
            1 => b.truncate(rng.below(b.len() + 1)),
            2 => {
                let i = rng.below(b.len() + 1);
                let x = rng.next() as u8;
                b.insert(i, x);
            }
            3 => {
                b = (0..rng.below(64)).map(|_| rng.next() as u8).collect();
            }
            _ => {
                let i = rng.below(b.len());
                b[i] = [0, 1, 2, 3, 4, 5, 0x10, 0x12, 0x13, 0x7F, 0xFF][rng.below(11)];
            }
        }
        // Mostly keep the length its own, so that the walk goes past the header.
        if b.len() >= 4 && rng.below(4) != 0 {
            let n = b.len() as u32;
            b[..4].copy_from_slice(&n.to_le_bytes());
        }
        fuzz_one(&b);
        let _ = parse_msg(&b);
        if let Ok(t) = std::str::from_utf8(&b) {
            let _ = Decimal128::parse(t);
            let _ = marshal_value(&m(vec![f("j", json(t))]));
            let _ = parse_uri(t);
        }
    }
    // Text close to the grammars the parsers read.
    let alphabet = b"0123456789.eE+-[]{}\":,nultrfasN \\u";
    for _ in 0..30_000 {
        let t: String = (0..rng.below(24))
            .map(|_| char::from(alphabet[rng.below(alphabet.len())]))
            .collect();
        let _ = Decimal128::parse(&t);
        let _ = marshal_value(&m(vec![f("j", json(&t))]));
        if let Ok(d) = Decimal128::parse(&t) {
            let again = Decimal128::parse(&d.to_string()).unwrap();
            assert_eq!(again.to_string(), d.to_string(), "{t}");
        }
    }
}
