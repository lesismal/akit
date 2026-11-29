//! fit's `types_test.go`.

use akit_sync::Value;

use super::super::types::{
    OID_BOOL, OID_BYTEA, OID_DATE, OID_FLOAT4, OID_FLOAT8, OID_INT2, OID_INT4, OID_INT8,
    OID_INTERVAL, OID_JSON, OID_JSONB, OID_NAME, OID_NUMERIC, OID_OID, OID_TEXT, OID_TIME,
    OID_TIMESTAMP, OID_TIMESTAMPTZ, OID_UUID, append_param, binary_oid, decode_binary,
};
use super::super::{INFINITY, NEG_INFINITY};
use super::wire::{numeric, time_at};
use super::{u16b, u32b, u64b};

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

#[test]
fn decode_binary_types() {
    let uuid = [
        0xa0, 0xee, 0xbc, 0x99, 0x9c, 0x0b, 0x4e, 0xf8, 0xbb, 0x6d, 0x6b, 0xb9, 0xbd, 0x38, 0x0a,
        0x11,
    ];
    let s = |x: &str| Value::String(x.into());
    for (oid, b, want) in [
        (OID_BOOL, vec![1], Value::Bool(true)),
        (OID_BYTEA, vec![1, 2], Value::Bytes(vec![1, 2])),
        (OID_NAME, b"n".to_vec(), s("n")),
        (OID_INT2, u16b(0xFFFF), Value::Int(-1)),
        (OID_INT4, u32b(0xFFFF_FFFE), Value::Int(-2)),
        (OID_OID, u32b(0xFFFF_FFFE), Value::Int(0xFFFF_FFFE)),
        (OID_INT8, u64b(5), Value::Int(5)),
        (OID_FLOAT4, u32b(0.5f32.to_bits()), Value::Float(0.5)),
        (OID_FLOAT8, u64b((-0.25f64).to_bits()), Value::Float(-0.25)),
        (
            OID_JSON,
            br#"{"a":1}"#.to_vec(),
            Value::Json(r#"{"a":1}"#.into()),
        ),
        (
            OID_JSONB,
            cat(&[&[1], br#"{"a": 1}"#]),
            Value::Json(r#"{"a": 1}"#.into()),
        ),
        (
            OID_UUID,
            uuid.to_vec(),
            s("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"),
        ),
        (OID_DATE, u32b(i32::MAX as u32), s(INFINITY)),
        (OID_DATE, u32b(0x8000_0000), s(NEG_INFINITY)),
        (OID_TIMESTAMP, u64b(1 << 63), s(NEG_INFINITY)),
        (
            OID_NUMERIC,
            numeric(0, 0xD000, 0, &[]),
            Value::Decimal("Infinity".into()),
        ),
    ] {
        assert_eq!(decode_binary(oid, &b).unwrap(), want, "{oid} {b:?}");
    }
    let hdr = |ndim: u32| cat(&[&u32b(ndim), &u32b(0), &u32b(OID_INT4)]);
    for (oid, b) in [
        (OID_BOOL, vec![]),
        (OID_INT2, vec![]),
        (OID_INT4, vec![]),
        (OID_OID, vec![]),
        (OID_INT8, vec![]),
        (OID_FLOAT4, vec![]),
        (OID_FLOAT8, vec![]),
        (OID_JSONB, vec![2]),
        (OID_UUID, vec![]),
        (OID_DATE, vec![]),
        (OID_TIMESTAMPTZ, vec![]),
        (OID_NUMERIC, numeric(0, 0x1234, 0, &[])),
        (OID_INTERVAL, vec![]),
        // Arrays: too many dimensions, a negative one, more elements than bytes, a bad
        // element, an element past the end.
        (1007, hdr(7)),
        (1007, cat(&[&hdr(1), &u32b(0xFFFF_FFFF), &u32b(1)])),
        (1007, cat(&[&hdr(1), &u32b(1000), &u32b(1)])),
        (
            1007,
            cat(&[&hdr(2), &u32b(30), &u32b(1), &u32b(30), &u32b(1)]),
        ),
        (1007, cat(&[&hdr(1), &u32b(1), &u32b(1), &u32b(2), &[0, 0]])),
        (1007, cat(&[&hdr(1), &u32b(1), &u32b(1), &u32b(9), &[0, 0]])),
        (1007, vec![0, 0]),
    ] {
        let r = decode_binary(oid, &b);
        assert!(r.is_err(), "{oid} {b:?} decoded: {r:?}");
    }
    assert!(binary_oid(1007));
    assert!(!binary_oid(OID_INTERVAL));
    assert!(binary_oid(OID_NUMERIC));
}

#[test]
fn append_param_types() {
    let s = |x: &str| Value::String(x.into());
    for (oid, v, want) in [
        (OID_BYTEA, Value::Bytes(vec![1, 2]), "\x01\x02"),
        (OID_TEXT, Value::Bytes(b"t".to_vec()), "t"),
        (0, Value::Json("{}".into()), "{}"),
        (0, Value::Bool(false), "f"),
        (0, Value::Bool(true), "t"),
        (0, Value::Int(-4), "-4"),
        (0, Value::Uint(1), "1"),
        (0, Value::Float(0.5), "0.5"),
        (0, Value::Float(f64::NAN), "NaN"),
        (0, Value::Float(f64::INFINITY), "Infinity"),
        (
            OID_TIME,
            Value::Time(time_at((1, 1, 1), (13, 14, 15), 0, 0)),
            "13:14:15",
        ),
        (
            0,
            Value::Date(akit_sync::Date {
                year: 2024,
                month: 2,
                day: 29,
            }),
            "2024-02-29",
        ),
        (
            0,
            Value::Array(vec![Value::Int(1), Value::Int(2)]),
            r#"{"1","2"}"#,
        ),
        (
            0,
            Value::Array(vec![Value::Null, Value::Array(vec![s("a")])]),
            r#"{NULL,{"a"}}"#,
        ),
        (
            0,
            Value::Array(vec![Value::Bool(true), Value::Float(1.5)]),
            r#"{"t","1.5"}"#,
        ),
        (
            OID_TIMESTAMPTZ,
            Value::Time(time_at((2026, 1, 2), (3, 4, 5), 6000, 0)),
            "2026-01-02 03:04:05.000006Z",
        ),
        (
            OID_TIMESTAMPTZ,
            Value::Time(time_at((2026, 1, 2), (3, 4, 5), 0, -(5 * 3600 + 30 * 60))),
            "2026-01-02 03:04:05-05:30",
        ),
    ] {
        let mut b = Vec::new();
        let not_null = append_param(&mut b, oid, &v).unwrap();
        assert!(not_null, "{v:?}");
        assert_eq!(String::from_utf8(b).unwrap(), want, "{v:?}");
    }
    assert!(!append_param(&mut Vec::new(), 0, &Value::Null).unwrap());
    for v in [
        Value::Map(vec![]),
        Value::Array(vec![Value::Map(vec![])]),
        Value::Array(vec![Value::Array(vec![Value::Map(vec![])])]),
    ] {
        assert!(
            append_param(&mut Vec::new(), 0, &v).is_err(),
            "{v:?} accepted"
        );
    }
}
